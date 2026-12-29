//! The whole share through a relay like the real one: owner, guests, frames,
//! replay, reordering, removal and rekeying.

use dragent_host::chat::{ChatEvent, Choice, Entry, FileChange, Question, Tool, ToolStatus};
use dragent_session_protocol::{Message, Role, TerminalDelta};
use uuid::Uuid;

use super::guest;
use super::guest::guest_hex;
use super::hub::{Hub, LIMIT};
use super::owner::Outbound;
use super::*;

fn meta() -> SharedMeta {
    SharedMeta {
        title: "A chat".into(),
        agent: "Claude".into(),
    }
}

fn folder() -> std::path::PathBuf {
    std::path::PathBuf::from("/work/app")
}

fn owner() -> OwnerShare {
    OwnerShare::start(meta(), folder(), Some("/Users/me".into())).unwrap()
}

fn said(seq: u64, text: &str) -> Entry {
    Entry {
        seq,
        at_ms: 0,
        turn: 1,
        event: ChatEvent::Text {
            reply: "r".into(),
            text: text.into(),
        },
    }
}

fn link(owner: &OwnerShare) -> ChatShareLink {
    owner.link("session-1", "secret-1")
}

struct Joined {
    at: usize,
    id: [u8; 8],
}

/// Deliver every waiting sealed frame for `guest`, handling replies as the
/// app does. Frames for other guests or from the history before this
/// connection are ignored by the guest.
fn drain(hub: &mut Hub, guest: &mut GuestShare, at: usize) -> Vec<GuestEvent> {
    let mut events = Vec::new();
    for data in hub.take_sealed(at) {
        if data.starts_with(handshake::REPLY_PREFIX) {
            let _ = guest.accept(&data);
        } else {
            events.extend(guest.receive(&data));
        }
    }
    events
}

fn send(
    hub: &mut Hub,
    guest: &mut GuestShare,
    at: usize,
    frames: Vec<Outbound>,
) -> Vec<GuestEvent> {
    for frame in frames {
        hub.host_to_viewers(frame.frame);
    }
    drain(hub, guest, at)
}

fn join(hub: &mut Hub, owner: &mut OwnerShare, guest: &mut GuestShare, name: &str) -> Joined {
    let at = hub.join(name);
    let hello = guest.start(name).unwrap();
    assert!(
        hub.viewer_to_host(at, &hello),
        "the relay carries the hello"
    );
    let query = hub
        .host_queries()
        .pop()
        .expect("the hello reached the host");
    let hs1 = handshake::read_hello(&query).unwrap();
    let reply = owner.accept(&hs1).expect("the handshake");
    hub.host_to_viewers(handshake::reply_text(reply.guest, &reply.hs2));
    // Everything replayed before our reply (old replies, old frames) is
    // skipped; our reply joins the guest.
    let mut events = drain(hub, guest, at);
    let frames = owner.greet(reply.guest);
    events.extend(send(hub, guest, at, frames));
    assert!(events
        .iter()
        .any(|event| matches!(event, GuestEvent::Meta(_))));
    Joined {
        at,
        id: reply.guest,
    }
}

fn guest_of(link: &ChatShareLink) -> GuestShare {
    GuestShare::new(link)
}

fn deliver_host_frames(hub: &mut Hub, frames: Vec<Outbound>) {
    for frame in frames {
        hub.host_to_viewers(frame.frame);
    }
}

#[test]
fn a_guest_reads_the_snapshot_then_entries() {
    let mut owner = owner();
    let mut hub = Hub::new();
    owner.record(&said(1, "before"));
    let mut guest = guest_of(&link(&owner));
    let joined = join(&mut hub, &mut owner, &mut guest, "Ada");
    assert_eq!(guest.status(), &GuestStatus::Here);
    assert_eq!(guest.entries().len(), 1);
    let frames = owner.record(&said(2, "after"));
    let events = send(&mut hub, &mut guest, joined.at, frames);
    assert!(events
        .iter()
        .any(|event| matches!(event, GuestEvent::Entry(entry) if entry.seq == 2)));
    assert_eq!(guest.entries().last().unwrap().seq, 2);
}

#[test]
fn a_late_guest_gets_a_snapshot_after_the_replay() {
    let mut owner = owner();
    let mut hub = Hub::new();
    let mut first = guest_of(&link(&owner));
    let first_join = join(&mut hub, &mut owner, &mut first, "Ada");
    for seq in 1..=5 {
        let frames = owner.record(&said(seq, "word"));
        deliver_host_frames(&mut hub, frames);
        let _ = drain(&mut hub, &mut first, first_join.at);
    }
    assert!(hub.history_len() >= 5);
    // The history now holds Ada's reply and frames, which the late guest is
    // replayed before its own reply.
    let mut late = guest_of(&link(&owner));
    join(&mut hub, &mut owner, &mut late, "Grace");
    assert_eq!(late.entries().len(), 5);
    assert_eq!(late.entries().last().unwrap().seq, 5);
}

#[test]
fn a_read_only_guest_cannot_write_and_the_owner_refuses_anyway() {
    let mut owner = owner();
    let mut hub = Hub::new();
    let mut guest = guest_of(&link(&owner));
    let joined = join(&mut hub, &mut owner, &mut guest, "Ada");
    assert_eq!(guest.write("hello"), Ok(None));

    // The guest is told it may write...
    let frames = owner.set_access(GuestAccess::Write);
    send(&mut hub, &mut guest, joined.at, frames);
    assert_eq!(guest.access(), GuestAccess::Write);
    // ...but the owner's downgrade is still in flight when it writes.
    let _ = owner.set_access(GuestAccess::Read);
    let frame = guest.write("sneaky").unwrap().unwrap();
    assert!(hub.viewer_to_host(joined.at, &frame));
    let query = hub.host_queries().pop().unwrap();
    let (_, events) = owner.receive_any(&query).unwrap();
    assert!(matches!(
        events.as_slice(),
        [OwnerEvent::RefusedWrite { name, .. }] if name == "Ada"
    ));
}

#[test]
fn a_guest_may_write_when_the_owner_allows_it() {
    let mut owner = owner();
    let mut hub = Hub::new();
    let mut guest = guest_of(&link(&owner));
    let joined = join(&mut hub, &mut owner, &mut guest, "Ada");
    let frames = owner.set_access(GuestAccess::Write);
    send(&mut hub, &mut guest, joined.at, frames);
    let frame = guest.write("please fix the test").unwrap().unwrap();
    assert!(hub.viewer_to_host(joined.at, &frame));
    let query = hub.host_queries().pop().unwrap();
    let (id, events) = owner.receive_any(&query).unwrap();
    assert_eq!(id, joined.id);
    assert_eq!(
        events,
        vec![OwnerEvent::Write {
            guest: joined.id,
            name: "Ada".into(),
            text: "please fix the test".into(),
        }]
    );
}

#[test]
fn a_view_only_relay_role_cannot_send_a_frame() {
    let mut owner = owner();
    let mut hub = Hub::new();
    let mut guest = guest_of(&link(&owner));
    let at = hub.join_as("Ada", Role::Viewer);
    let hello = guest.start("Ada").unwrap();
    // hub.go denies AgentQuery from a view-only participant.
    assert!(!hub.viewer_to_host(at, &hello));
    assert!(hub.host_queries().is_empty());
    assert!(owner
        .accept(&handshake::read_hello(&hello).unwrap())
        .is_ok());
    // The share link asks the relay for the role that can send frames.
    assert_eq!(
        crate::chat::tab::share::LINK_ACCESS,
        crate::realtime::rest::ACCESS_EDIT
    );
    let controller = hub.join("Ada again");
    assert!(!hub.viewer_to_host(controller, &"x".repeat(super::hub::AGENT_QUERY_LIMIT + 1)));
}

#[test]
fn a_guest_frame_is_not_taken_as_the_owner_by_another_guest() {
    let mut owner = owner();
    let mut hub = Hub::new();
    let link = link(&owner);
    let mut ada = guest_of(&link);
    let ada_join = join(&mut hub, &mut owner, &mut ada, "Ada");
    let mut grace = guest_of(&link);
    let grace_join = join(&mut hub, &mut owner, &mut grace, "Grace");
    let before = grace.entries().len();
    let frames = owner.set_access(GuestAccess::Write);
    deliver_host_frames(&mut hub, frames);
    let _ = drain(&mut hub, &mut ada, ada_join.at);
    let _ = drain(&mut hub, &mut grace, grace_join.at);
    let spam = ada.write("I am the owner").unwrap().unwrap();
    let events = grace.receive(&spam);
    assert!(events.is_empty(), "{events:?}");
    assert_eq!(grace.entries().len(), before);
    assert_eq!(grace.access(), GuestAccess::Write);
}

#[test]
fn a_wrong_key_link_is_refused() {
    let mut owner = owner();
    let mut wrong = link(&owner);
    wrong.key = ShareKey::new([9u8; 32]);
    let mut guest = guest_of(&wrong);
    let hello = guest.start("Ada").unwrap();
    let hs1 = handshake::read_hello(&hello).unwrap();
    assert!(owner.accept(&hs1).is_err());
}

#[test]
fn a_reply_from_another_owner_key_is_refused() {
    use dragent_e2ee::noise::keys::StaticKeypair;
    let real = StaticKeypair::generate().unwrap();
    let fake = StaticKeypair::generate().unwrap();
    let key = ShareKey::generate().unwrap();
    let share = ShareId::new();
    let (hs, hs1) = handshake::guest_start(&real.public(), &key, share, 1, "Ada").unwrap();
    // Another owner key cannot even read the hello sealed to the real one.
    assert!(handshake::owner_accept(&fake, &key, share, 1, &hs1).is_err());
    // Nor can the guest accept a reply from a key other than the link's.
    let (other_hs, other_hs1) =
        handshake::guest_start(&fake.public(), &key, share, 1, "Ada").unwrap();
    let other_reply = handshake::owner_accept(&fake, &key, share, 1, &other_hs1).unwrap();
    assert!(other_hs.finish(&other_reply.hs2).is_ok());
    assert!(hs.finish(&other_reply.hs2).is_err());
    let (hs, hs1) = handshake::guest_start(&real.public(), &key, share, 1, "Ada").unwrap();
    let real_reply = handshake::owner_accept(&real, &key, share, 1, &hs1).unwrap();
    assert!(hs.finish(&real_reply.hs2).is_ok());
}

#[test]
fn a_tampered_or_cut_frame_is_refused_and_does_not_break_the_next_one() {
    let mut owner = owner();
    let mut hub = Hub::new();
    let mut guest = guest_of(&link(&owner));
    let joined = join(&mut hub, &mut owner, &mut guest, "Ada");
    let frames = owner.record(&said(2, "kept"));
    let frame = frames[0].frame.clone();
    let cut = &frame[..frame.len() / 2];
    assert!(guest.receive(cut).is_empty());
    let mut changed = frame.into_bytes();
    let middle = changed.len() / 2;
    changed[middle] = if changed[middle] == b'A' { b'B' } else { b'A' };
    assert!(guest
        .receive(&String::from_utf8(changed).unwrap())
        .is_empty());
    assert_eq!(guest.entries().len(), 0);
    let events = send(&mut hub, &mut guest, joined.at, frames);
    assert!(events
        .iter()
        .any(|event| matches!(event, GuestEvent::Entry(entry) if entry.seq == 2)));
}

#[test]
fn a_replayed_frame_is_not_shown_twice() {
    let mut owner = owner();
    let mut hub = Hub::new();
    let mut guest = guest_of(&link(&owner));
    let joined = join(&mut hub, &mut owner, &mut guest, "Ada");
    let frames = owner.record(&said(2, "once"));
    let frame = frames[0].frame.clone();
    let _ = send(&mut hub, &mut guest, joined.at, frames);
    assert_eq!(guest.entries().len(), 1);
    assert!(guest.receive(&frame).is_empty());
    assert_eq!(guest.entries().len(), 1);
}

#[test]
fn a_lost_frame_does_not_end_the_conversation() {
    let mut owner = owner();
    let mut hub = Hub::new();
    let mut guest = guest_of(&link(&owner));
    let joined = join(&mut hub, &mut owner, &mut guest, "Ada");
    let lost = owner.record(&said(2, "lost"));
    let next = owner.record(&said(3, "next"));
    let events = send(&mut hub, &mut guest, joined.at, next);
    assert_eq!(guest.entries().last().unwrap().seq, 3);
    // The guest is told to join again, and what was lost never comes late.
    assert!(events.contains(&GuestEvent::Missed));
    assert!(send(&mut hub, &mut guest, joined.at, lost).is_empty());

    // Joining again on the same connection replaces the old one.
    let hello = guest.start("Ada").unwrap();
    let reply = owner
        .accept(&handshake::read_hello(&hello).unwrap())
        .unwrap();
    let participant = Uuid::new_v4();
    let old = owner.guests()[0].id;
    owner.came_as(old, participant);
    owner.came_as(reply.guest, participant);
    guest
        .accept(&handshake::reply_text(reply.guest, &reply.hs2))
        .unwrap();
    let frames = owner.greet(reply.guest);
    let events = send(&mut hub, &mut guest, joined.at, frames);
    assert_eq!(owner.guests().len(), 1);
    assert!(!events.contains(&GuestEvent::Missed));
    let seen: Vec<u64> = guest.entries().iter().map(|entry| entry.seq).collect();
    assert_eq!(seen, [2, 3]);

    // A guest's own frame the relay dropped doesn't stop the next one either.
    owner.set_access(GuestAccess::Write);
    let access = owner.set_access(GuestAccess::Write);
    let _ = send(&mut hub, &mut guest, joined.at, access);
    let _dropped = guest.write("one").unwrap().unwrap();
    let second = guest.write("two").unwrap().unwrap();
    let (_, events) = owner.receive_any(&second).expect("it opens");
    assert!(matches!(&events[0], OwnerEvent::Write { text, .. } if text == "two"));
    assert!(owner.receive_any(&second).is_none(), "but only once");
}

#[test]
fn a_guest_who_left_is_off_the_list() {
    let mut owner = owner();
    let mut hub = Hub::new();
    let share = link(&owner);
    let (mut ada, mut grace) = (guest_of(&share), guest_of(&share));
    let first = join(&mut hub, &mut owner, &mut ada, "Ada");
    let second = join(&mut hub, &mut owner, &mut grace, "Grace");
    let (one, two) = (Uuid::new_v4(), Uuid::new_v4());
    owner.came_as(first.id, one);
    owner.came_as(second.id, two);
    assert!(owner.only_these(&[one, two].into()).is_empty());
    assert_eq!(owner.only_these(&[two].into()).len(), 1);
    let left: Vec<String> = owner.guests().into_iter().map(|guest| guest.name).collect();
    assert_eq!(left, ["Grace"]);
}

#[test]
fn what_the_owner_went_back_on_is_not_given_to_a_later_guest() {
    let mut owner = owner();
    let mut hub = Hub::new();
    let to = Uuid::new_v4();
    let entry = |seq, event| Entry {
        seq,
        at_ms: 0,
        turn: 1,
        event,
    };
    let said_by_owner = ChatEvent::You {
        id: to,
        text: "the password is hunter2".into(),
        files: Vec::new(),
        steered: false,
        from: None,
    };
    owner.record(&said(5, "kept"));
    owner.record(&entry(6, said_by_owner));
    owner.record(&said(7, "noted"));
    owner.record(&entry(8, ChatEvent::WentBack { to }));
    owner.record(&said(9, "after"));
    // Scrolling up brings older entries, which neither replace newer ones nor
    // reach the guests as news.
    assert!(owner.record(&said(2, "earlier")).is_empty());

    let mut guest = guest_of(&link(&owner));
    join(&mut hub, &mut owner, &mut guest, "Ada");
    let seen: Vec<u64> = guest.entries().iter().map(|entry| entry.seq).collect();
    assert_eq!(seen, [2, 5, 8, 9]);
    let all = serde_json::to_string(guest.entries()).unwrap();
    assert!(!all.contains("hunter2"));
}

#[test]
fn a_removed_guest_loses_the_link_and_the_rest_are_rekeyed() {
    let mut owner = owner();
    let mut hub = Hub::new();
    let old_link = link(&owner);
    let mut ada = guest_of(&old_link);
    let ada_join = join(&mut hub, &mut owner, &mut ada, "Ada");
    let mut grace = guest_of(&old_link);
    let grace_join = join(&mut hub, &mut owner, &mut grace, "Grace");
    let _ = drain(&mut hub, &mut ada, ada_join.at);
    let _ = drain(&mut hub, &mut grace, grace_join.at);

    let frames = owner.remove_guest(ada_join.id);
    // Ada is told she was removed.
    let for_ada: Vec<_> = frames
        .iter()
        .filter(|frame| frame.guest == ada_join.id)
        .map(|frame| frame.frame.clone())
        .collect();
    for frame in for_ada {
        let events = ada.receive(&frame);
        assert!(
            events
                .iter()
                .any(|event| matches!(event, GuestEvent::Removed(_))),
            "{events:?}"
        );
    }
    assert_eq!(
        ada.status(),
        &GuestStatus::Removed("The owner removed you from this chat.".into())
    );
    // Grace gets the new key, owner key and epoch, never the removed guest.
    let for_grace: Vec<_> = frames
        .into_iter()
        .filter(|frame| frame.guest == grace_join.id)
        .collect();
    let events = send(&mut hub, &mut grace, grace_join.at, for_grace);
    assert!(events
        .iter()
        .any(|event| matches!(event, GuestEvent::Rekey { .. })));
    assert!(grace.epoch() > old_link.epoch);
    assert_ne!(grace.owner(), old_link.owner);
    assert_ne!(grace.link().key(), old_link.key());

    // The old link cannot open a new connection any more.
    let mut intruder = guest_of(&old_link);
    let hello = intruder.start("Ada again").unwrap();
    let hs1 = handshake::read_hello(&hello).unwrap();
    assert!(owner.accept(&hs1).is_err());

    // A new link can, and Grace can reconnect with her rekeyed link.
    let new_link = owner.link("session-1", "secret-1");
    assert!(new_link.epoch > old_link.epoch);
    let mut next = guest_of(&new_link);
    join(&mut hub, &mut owner, &mut next, "Lin");
    assert_eq!(next.status(), &GuestStatus::Here);
    let grace_link = grace.link();
    let mut grace_again = guest_of(&grace_link);
    let grace_again_join = join(&mut hub, &mut owner, &mut grace_again, "Grace");
    assert_eq!(grace_again.status(), &GuestStatus::Here);

    // Future entries reach Grace's new connection, not Ada's old one.
    let frames = owner.record(&said(4, "after the removal"));
    let events = send(&mut hub, &mut grace_again, grace_again_join.at, frames);
    assert!(events
        .iter()
        .any(|event| matches!(event, GuestEvent::Entry(entry) if entry.seq == 4)));
    let replayed = hub.take_sealed(ada_join.at);
    for frame in replayed {
        assert!(ada.receive(&frame).is_empty());
    }
    assert_eq!(ada.entries().len(), 0);
}

#[test]
fn removing_the_only_guest_still_kills_the_old_link() {
    let mut owner = owner();
    let mut hub = Hub::new();
    let old_link = link(&owner);
    let mut ada = guest_of(&old_link);
    let ada_join = join(&mut hub, &mut owner, &mut ada, "Ada");
    let _ = drain(&mut hub, &mut ada, ada_join.at);
    let _ = owner.remove_guest(ada_join.id);
    assert!(owner.guests().is_empty());
    let mut next = guest_of(&old_link);
    let hello = next.start("Ada again").unwrap();
    let hs1 = handshake::read_hello(&hello).unwrap();
    assert!(owner.accept(&hs1).is_err());
    let new_link = owner.link("session-1", "secret-1");
    let mut fresh = guest_of(&new_link);
    join(&mut hub, &mut owner, &mut fresh, "Grace");
    assert_eq!(fresh.status(), &GuestStatus::Here);
}

#[test]
fn a_reconnect_is_a_new_connection_with_its_own_counters() {
    let mut owner = owner();
    let mut hub = Hub::new();
    let mut guest = guest_of(&link(&owner));
    let joined = join(&mut hub, &mut owner, &mut guest, "Ada");
    for seq in 1..=3 {
        let frames = owner.record(&said(seq, "word"));
        let _ = send(&mut hub, &mut guest, joined.at, frames);
    }
    // The connection drops and the same guest joins again with a fresh handshake.
    let mut again = guest_of(&link(&owner));
    join(&mut hub, &mut owner, &mut again, "Ada");
    assert_eq!(again.status(), &GuestStatus::Here);
    let frames = owner.record(&said(4, "after"));
    let at = hub.viewers.len() - 1;
    let events = send(&mut hub, &mut again, at, frames);
    assert!(events
        .iter()
        .any(|event| matches!(event, GuestEvent::Entry(entry) if entry.seq == 4)));
    // The old connection's frames cannot be replayed into the new one.
    assert!(again.receive("AAAA").is_empty());
}

#[test]
fn what_is_not_shared_in_a_snapshot() {
    let mut owner = owner();
    let mut hub = Hub::new();
    let entries = vec![
        Entry {
            seq: 1,
            at_ms: 0,
            turn: 1,
            event: ChatEvent::Asked(Question {
                id: "q".into(),
                tool: Some(Tool {
                    id: "t".into(),
                    title: "Read /work/app/main.rs".into(),
                    kind: "read".into(),
                    status: ToolStatus::Done,
                    name: "Read".into(),
                    files: vec![
                        "/work/app/main.rs".into(),
                        "/Users/me/.ssh/id_ed25519".into(),
                    ],
                    changes: vec![FileChange {
                        path: "/Users/me/notes".into(),
                        diff: "secret".into(),
                    }],
                    parent: None,
                    input: Some(serde_json::json!({"command": "cat /etc/passwd"})),
                }),
                choices: vec![Choice {
                    id: "allow".into(),
                    name: "Allow".into(),
                    kind: "allow_once".into(),
                }],
                form: Some(dragent_host::chat::Form {
                    from: None,
                    message: "sign in".into(),
                    fields: Vec::new(),
                    url: Some("https://example.test/login".into()),
                }),
            }),
        },
        Entry {
            seq: 2,
            at_ms: 0,
            turn: 1,
            event: ChatEvent::Replied {
                question: "q".into(),
                answers: Some(vec![("password".into(), "hunter2".into())]),
            },
        },
        Entry {
            seq: 3,
            at_ms: 0,
            turn: 1,
            event: ChatEvent::Tool(Tool {
                id: "t2".into(),
                title: "Read /Users/me/secret".into(),
                kind: "read".into(),
                status: ToolStatus::Done,
                name: "Read".into(),
                files: vec!["/Users/me/secret".into(), "/work/app/src/lib.rs".into()],
                changes: Vec::new(),
                parent: None,
                input: None,
            }),
        },
    ];
    owner.seed(&entries);
    let mut guest = guest_of(&link(&owner));
    join(&mut hub, &mut owner, &mut guest, "Ada");
    assert_eq!(guest.entries().len(), 2, "the form answer is left out");
    let ChatEvent::Asked(question) = &guest.entries()[0].event else {
        panic!("asked kept");
    };
    assert!(question.choices.is_empty());
    assert!(question.form.is_none());
    let text = serde_json::to_string(guest.entries()).unwrap();
    assert!(!text.contains("hunter2"));
    assert!(!text.contains("/Users/me"));
    assert!(!text.contains("/etc/passwd"));
    assert!(text.contains("src/lib.rs"));
}

#[test]
fn a_picture_is_asked_for_and_size_limited() {
    use base64::Engine as _;
    let mut owner = owner();
    let mut hub = Hub::new();
    owner.record(&Entry {
        seq: 1,
        at_ms: 0,
        turn: 1,
        event: ChatEvent::You {
            id: Uuid::from_u128(5),
            text: "look".into(),
            files: vec![std::path::PathBuf::from("/work/app/shot.png")],
            steered: false,
            from: None,
        },
    });
    let mut guest = guest_of(&link(&owner));
    let joined = join(&mut hub, &mut owner, &mut guest, "Ada");
    let text = serde_json::to_string(guest.entries()).unwrap();
    assert!(text.contains("shot.png"), "the name stays with the entry");
    assert!(
        !text.contains("iVBOR"),
        "the bytes do not come until asked for"
    );

    let request = guest.pictures(&["shot.png".into()]).unwrap();
    assert!(hub.viewer_to_host(joined.at, &request));
    let query = hub.host_queries().pop().unwrap();
    let (_, events) = owner.receive_any(&query).unwrap();
    assert_eq!(
        events,
        vec![OwnerEvent::PicturesRequested {
            guest: joined.id,
            of: vec!["shot.png".into()],
        }]
    );

    let bytes = base64::engine::general_purpose::STANDARD.encode(b"png bytes");
    let frames = owner.send_picture(joined.id, "shot.png", "image/png", &bytes);
    let events = send(&mut hub, &mut guest, joined.at, frames);
    assert!(events
        .iter()
        .any(|event| matches!(event, GuestEvent::Picture { of, .. } if of == "shot.png")));

    // Too big, or the wrong kind, is refused.
    let too_big =
        base64::engine::general_purpose::STANDARD.encode(vec![0u8; guest::MAX_PICTURE + 1]);
    let frames = owner.send_picture(joined.id, "shot.png", "image/png", &too_big);
    let events = send(&mut hub, &mut guest, joined.at, frames);
    assert!(events
        .iter()
        .any(|event| matches!(event, GuestEvent::Trouble(_))));
    let frames = owner.send_picture(joined.id, "shot.png", "text/html", &bytes);
    let events = send(&mut hub, &mut guest, joined.at, frames);
    assert!(events.is_empty());
}

#[test]
fn an_unknown_delta_is_an_error_not_a_crash_for_an_old_decoder() {
    use serde::Deserialize;
    #[derive(Debug, Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case")]
    enum OldDelta {
        OutputChunk {
            #[allow(dead_code)]
            block_id: String,
            #[allow(dead_code)]
            seq: u64,
            #[allow(dead_code)]
            data_base64: String,
        },
    }
    let sealed = TerminalDelta::Sealed { data: "abc".into() };
    let json = sealed.to_json().unwrap();
    assert_eq!(TerminalDelta::from_json(&json).unwrap(), sealed);
    assert!(serde_json::from_str::<OldDelta>(&json).is_err());
    assert!(TerminalDelta::from_json(r#"{"kind":"a_future_thing","x":1}"#).is_err());
}

#[test]
fn the_owner_names_which_guest_wrote() {
    let mut owner = owner();
    let mut hub = Hub::new();
    let link = link(&owner);
    let mut ada = guest_of(&link);
    let ada_join = join(&mut hub, &mut owner, &mut ada, "Ada");
    let mut grace = guest_of(&link);
    let grace_join = join(&mut hub, &mut owner, &mut grace, "Grace");
    let _ = drain(&mut hub, &mut ada, ada_join.at);
    let _ = drain(&mut hub, &mut grace, grace_join.at);
    let frames = owner.set_access(GuestAccess::Write);
    deliver_host_frames(&mut hub, frames);
    let _ = drain(&mut hub, &mut ada, ada_join.at);
    let _ = drain(&mut hub, &mut grace, grace_join.at);
    let frame = grace.write("from grace").unwrap().unwrap();
    assert!(hub.viewer_to_host(grace_join.at, &frame));
    let query = hub.host_queries().pop().unwrap();
    let (_, events) = owner.receive_any(&query).unwrap();
    assert!(matches!(
        events.as_slice(),
        [OwnerEvent::Write { name, .. }] if name == "Grace"
    ));
    assert_eq!(guest_hex(grace_join.id).len(), 16);
}

#[test]
fn a_stopped_share_tells_everyone_and_takes_nothing_more() {
    let mut owner = owner();
    let mut hub = Hub::new();
    let mut guest = guest_of(&link(&owner));
    let joined = join(&mut hub, &mut owner, &mut guest, "Ada");
    let frames = owner.stop();
    let events = send(&mut hub, &mut guest, joined.at, frames);
    assert!(events
        .iter()
        .any(|event| matches!(event, GuestEvent::Ended(_))));
    assert!(owner.stopped());
    assert!(owner.record(&said(9, "nothing")).is_empty());
    let hello = guest_of(&link(&owner)).start("Ada").unwrap();
    let hs1 = handshake::read_hello(&hello).unwrap();
    assert!(owner.accept(&hs1).is_err());
}

#[test]
fn a_frame_for_another_guest_is_not_read() {
    let mut owner = owner();
    let mut hub = Hub::new();
    let link = link(&owner);
    let mut ada = guest_of(&link);
    let ada_join = join(&mut hub, &mut owner, &mut ada, "Ada");
    let mut grace = guest_of(&link);
    let grace_join = join(&mut hub, &mut owner, &mut grace, "Grace");
    let _ = drain(&mut hub, &mut ada, ada_join.at);
    let _ = drain(&mut hub, &mut grace, grace_join.at);
    let frames = owner.record(&said(1, "for both"));
    assert_eq!(frames.len(), 2);
    let for_ada = frames
        .iter()
        .find(|frame| frame.guest == ada_join.id)
        .unwrap()
        .frame
        .clone();
    assert!(grace.receive(&for_ada).is_empty());
}

#[test]
fn the_hub_refuses_a_frame_over_its_limit() {
    let mut hub = Hub::new();
    let too_big = TerminalDelta::Sealed {
        data: "A".repeat(LIMIT),
    };
    assert!(hub.host_frame(too_big).is_err());
    assert_eq!(hub.history_len(), 0);
}

#[test]
fn the_session_title_never_names_the_chat() {
    assert_eq!(crate::chat::tab::share::SESSION_TITLE, "Shared chat");
    let owner = owner();
    let link = link(&owner);
    let url = link.to_url("https://example.test/join?session=1&secret=2");
    let before = url.split('#').next().unwrap();
    assert!(!before.contains("A chat"));
    assert!(!before.contains("Claude"));
    assert!(!before.contains(&Uuid::nil().to_string()));
}
