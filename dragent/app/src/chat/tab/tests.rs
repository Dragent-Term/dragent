use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use dragent_host::chat::*;
use dragent_host::client::ChatFollow;
use dragent_host::provider_accounts::Probe;
use uuid::Uuid;

use super::link::{Heard, Host, Link, Start, PAGE, PER_FRAME};
use super::state::*;
use crate::chat::layout::{Line, YouNote};

pub(super) fn chat(state: ChatState) -> Chat {
    Chat {
        id: Uuid::from_u128(1),
        workspace: None,
        folder: "/work/app".into(),
        agent: "claude".into(),
        account: "system".into(),
        session: None,
        title: "Fix the login".into(),
        model: None,
        effort: None,
        access: Access::Ask,
        created_at_ms: 0,
        updated_at_ms: 0,
        state,
        waiting: Vec::new(),
        paused: None,
            sign_ins: Vec::new(),
            more: Default::default(),
    }
}

pub(super) fn entry(seq: u64, turn: u64, event: ChatEvent) -> Entry {
    Entry {
        seq,
        turn,
        at_ms: seq as i64 * 1000,
        event,
    }
}

pub(super) fn you(id: u128, text: &str) -> ChatEvent {
    ChatEvent::You {
        id: Uuid::from_u128(id),
        text: text.into(),
        files: Vec::new(),
        steered: false,
        from: None,
    }
}

pub(super) fn reply(id: &str, text: &str) -> ChatEvent {
    ChatEvent::Text {
        reply: id.into(),
        text: text.into(),
    }
}

pub(super) fn question(id: &str) -> ChatEvent {
    ChatEvent::Asked(Question {
        id: id.into(),
        tool: None,
        choices: vec![
            Choice {
                id: "yes".into(),
                name: "Allow once".into(),
                kind: "allow_once".into(),
            },
            Choice {
                id: "no".into(),
                name: "Don't allow".into(),
                kind: "reject_once".into(),
            },
        ],
        form: None,
    })
}

/// `count` finished turns: you, a reply, an end each.
pub(super) fn turns(count: u64) -> Vec<Entry> {
    (0..count)
        .flat_map(|turn| {
            let first = turn * 4 + 1;
            [
                entry(first, turn + 1, you(100 + turn as u128, "Next")),
                entry(first + 1, turn + 1, ChatEvent::TurnStarted),
                entry(first + 2, turn + 1, reply(&format!("r{turn}"), "Done.")),
                entry(
                    first + 3,
                    turn + 1,
                    ChatEvent::TurnEnded {
                        end: TurnEnd::Finished,
                    },
                ),
            ]
        })
        .collect()
}

fn page(entries: Vec<Entry>, more: bool) -> Page {
    Page::new("claude", entries.into_iter().map(Arc::new).collect(), more)
}

fn sends(orders: &[Order]) -> Vec<&str> {
    orders
        .iter()
        .filter_map(|order| match order {
            Order::Ask(ChatRequest::Send { text, .. }) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_first_message_makes_one_chat_however_often_enter_is_pressed() {
    let mut tab = ChatTab::new("claude");
    assert!(tab.is_new());
    let first = tab.send(Uuid::from_u128(10), "Fix it".into(), vec![], false, 0);
    assert_eq!(first, vec![Order::Create]);
    // The same message again, and another one, while the chat is being made.
    assert!(tab
        .send(Uuid::from_u128(10), "Fix it".into(), vec![], false, 0)
        .is_empty());
    assert!(tab
        .send(Uuid::from_u128(11), "And test it".into(), vec![], false, 0)
        .is_empty());
    assert!(tab.working() && !tab.is_new());
    let orders = tab.created(chat(ChatState::Idle));
    assert_eq!(sends(&orders), ["Fix it", "And test it"]);
    assert_eq!(orders.len(), 2);
}

#[test]
fn a_chat_that_could_not_be_made_keeps_the_message_to_send_again() {
    let mut tab = ChatTab::new("claude");
    let id = Uuid::from_u128(10);
    tab.send(id, "Fix it".into(), vec![], false, 0);
    tab.could_not_create("Can't reach the background service.".into());
    assert!(!tab.working());
    let failed = |tab: &ChatTab| {
        tab.lines().iter().any(|line| {
            matches!(line, Line::You { note: Some(YouNote::Failed(why)), .. } if why.contains("reach"))
        })
    };
    assert!(failed(&tab));
    assert_eq!(tab.retry(&id.to_string()), vec![Order::Create]);
    assert!(!failed(&tab));
    // Pressing it twice asks once.
    assert!(tab.retry(&id.to_string()).is_empty());
}

#[test]
fn entries_are_taken_in_once_whatever_the_batches() {
    let all = turns(40);
    let mut whole = ChatTab::reopened(Uuid::from_u128(1), "claude", SEEN_ALL);
    whole.take(News::Loaded(page(all.clone(), false)));

    // Restored part way, then caught up in overlapping batches.
    let mut parts = ChatTab::reopened(Uuid::from_u128(1), "claude", SEEN_ALL);
    parts.take(News::Loaded(page(all[..37].to_vec(), false)));
    parts.take(News::Entries(all[30..90].to_vec()));
    parts.take(News::Entries(all[85..].to_vec()));
    assert_eq!(
        format!("{:?}", whole.lines()),
        format!("{:?}", parts.lines())
    );
    assert_eq!(parts.conversation().last_seq(), 160);
}

#[test]
fn earlier_messages_join_on_without_losing_what_arrived_meanwhile() {
    let all = turns(30);
    let mut tab = ChatTab::reopened(Uuid::from_u128(1), "claude", SEEN_ALL);
    tab.take(News::Loaded(page(all[80..].to_vec(), true)));
    let (_, before, held) = tab.earlier().unwrap();
    assert_eq!(before, 81);
    // Once at a time.
    assert!(tab.earlier().is_none());
    let new = entry(121, 31, you(999, "One more thing"));
    tab.take(News::Entries(vec![new.clone()]));
    let mut joined: Vec<Arc<Entry>> = all[..80].iter().cloned().map(Arc::new).collect();
    joined.extend(held);
    tab.take(News::Earlier(Page::new("claude", joined, false)));
    assert!(!tab.has_earlier() && !tab.loading_earlier());

    let mut whole = ChatTab::reopened(Uuid::from_u128(1), "claude", SEEN_ALL);
    whole.take(News::Loaded(page(
        all.into_iter().chain([new]).collect(),
        false,
    )));
    assert_eq!(format!("{:?}", whole.lines()), format!("{:?}", tab.lines()));
}

#[test]
fn a_question_is_answered_once_and_again_only_when_it_did_not_arrive() {
    let mut tab = ChatTab::reopened(Uuid::from_u128(1), "claude", SEEN_ALL);
    tab.take(News::Loaded(page(
        vec![
            entry(1, 1, you(1, "Test it")),
            entry(2, 1, ChatEvent::TurnStarted),
            entry(3, 1, question("q1")),
        ],
        false,
    )));
    assert_eq!(tab.numbered_choice(0), None);
    assert_eq!(tab.numbered_choice(9), None);
    let (question, choice) = tab.numbered_choice(1).unwrap();
    assert!(matches!(
        tab.answer(&question, &choice),
        Some(ChatRequest::Answer { .. })
    ));
    // Neither a second click nor the number key answers again.
    assert_eq!(tab.answer(&question, "no"), None);
    assert_eq!(tab.numbered_choice(1), None);
    tab.could_not_answer(&question);
    assert!(tab.answer(&question, &choice).is_some());
    // Nor does something nobody asked.
    assert_eq!(tab.answer("other", "yes"), None);
}

#[test]
fn only_what_happens_live_is_news() {
    let mut tab = ChatTab::reopened(Uuid::from_u128(1), "claude", 4);
    // Read again after a restart: seen up to 4, a turn ended after it.
    let happened = tab.take(News::Loaded(page(turns(2), false)));
    assert_eq!(happened, vec![Happened::EndedBefore { failed: false }]);
    tab.saw_everything();
    assert_eq!(tab.seen(), 8);

    let live = tab.take(News::Entries(vec![
        entry(9, 3, you(7, "Go on")),
        entry(10, 3, ChatEvent::TurnStarted),
        entry(11, 3, question("q")),
    ]));
    assert_eq!(live, vec![Happened::NeedsYou]);
    let ended = tab.take(News::Entries(vec![
        entry(12, 3, reply("r", "All green.")),
        entry(
            13,
            3,
            ChatEvent::TurnEnded {
                end: TurnEnd::Finished,
            },
        ),
    ]));
    assert_eq!(
        ended,
        vec![Happened::Finished {
            reply: Some("All green.".into())
        }]
    );
    // Stopping it oneself isn't news.
    let stopped = tab.take(News::Entries(vec![
        entry(14, 4, ChatEvent::TurnStarted),
        entry(
            15,
            4,
            ChatEvent::TurnEnded {
                end: TurnEnd::Stopped,
            },
        ),
    ]));
    assert!(stopped.is_empty());

    // Opened from Past sessions, the past is only the past.
    let mut past = ChatTab::reopened(Uuid::from_u128(1), "claude", SEEN_ALL);
    assert!(past.take(News::Loaded(page(turns(2), false))).is_empty());
    assert_eq!(past.seen(), 8);
}

#[test]
fn a_message_shows_once_from_sending_to_said() {
    let mut tab = ChatTab::reopened(Uuid::from_u128(1), "claude", SEEN_ALL);
    tab.take(News::Loaded(page(turns(1), false)));
    tab.take(News::Chat(chat(ChatState::Idle)));
    let id = Uuid::from_u128(50);
    tab.send(id, "And now this".into(), vec![], false, 9000);
    let shown = |tab: &ChatTab| {
        tab.lines()
            .iter()
            .filter(|line| matches!(line, Line::You { text, .. } if text == "And now this"))
            .count()
    };
    let waiting = |tab: &ChatTab| tab.chat_for_box().unwrap().waiting.len();
    assert_eq!((shown(&tab), waiting(&tab)), (1, 0));
    // It passes through the waiting list with no turn running.
    let mut passing = chat(ChatState::Idle);
    passing.waiting = vec![Waiting {
        id,
        text: "And now this".into(),
        files: vec![],
        from: None,
    }];
    tab.take(News::Chat(passing.clone()));
    assert_eq!((shown(&tab), waiting(&tab)), (1, 0));
    tab.take(News::Entries(vec![entry(5, 2, you(50, "And now this"))]));
    assert_eq!(shown(&tab), 1);

    // While a turn runs it waits above the box, and only there.
    let late = Uuid::from_u128(51);
    tab.send(late, "Later".into(), vec![], false, 9500);
    let mut busy = chat(ChatState::Working);
    busy.waiting = vec![Waiting {
        id: late,
        text: "Later".into(),
        files: vec![],
        from: None,
    }];
    tab.take(News::Chat(busy));
    assert_eq!(waiting(&tab), 1);
    assert!(!tab
        .lines()
        .iter()
        .any(|line| matches!(line, Line::You { text, .. } if text == "Later")));
}

#[test]
fn pictures_are_found_by_the_step_and_message_they_belong_to() {
    let tool = |id: &str| -> ChatEvent {
        serde_json::from_value(serde_json::json!({
            "type": "tool", "id": id, "title": "Screenshot", "kind": "other", "status": "running"
        }))
        .unwrap()
    };
    let update = |id: &str, image: &str| ChatEvent::ToolUpdate {
        id: id.into(),
        title: None,
        status: None,
        output: None,
        exit_code: None,
        changes: vec![],
        images: vec![image.into()],
    };
    let mut pictures = Pictures::default();
    pictures.apply(&entry(
        1,
        1,
        ChatEvent::You {
            id: Uuid::from_u128(5),
            text: "See".into(),
            files: vec!["/tmp/a.png".into(), "/tmp/notes.md".into()],
            steered: false,
            from: None,
        },
    ));
    pictures.apply(&entry(2, 1, tool("t")));
    pictures.apply(&entry(3, 1, update("t", "/tmp/one.png")));
    // The agent counts its tools from the start again in the next turn.
    pictures.apply(&entry(9, 2, tool("t")));
    pictures.apply(&entry(10, 2, update("t", "/tmp/two.png")));
    assert_eq!(
        pictures.of_message(&Uuid::from_u128(5).to_string()),
        [PathBuf::from("/tmp/a.png")]
    );
    assert_eq!(pictures.of_step("tool:t"), [PathBuf::from("/tmp/one.png")]);
    assert_eq!(
        pictures.of_step("tool:t@9"),
        [PathBuf::from("/tmp/two.png")]
    );
    assert!(pictures.of_step("tool:other").is_empty());
}

// ── The line to the host ──

#[derive(Default)]
struct Said {
    requests: Vec<ChatRequest>,
    /// What followers get, one batch at a time; an error ends the connection.
    news: VecDeque<Result<ChatNews, String>>,
    followed_from: Vec<u64>,
    /// Teams led, and how much had been asked by then.
    seats: Vec<(String, usize)>,
}

/// A host that keeps what it was asked and says what it is told to.
#[derive(Default)]
pub(super) struct FakeHost {
    said: Mutex<Said>,
    changed: Condvar,
    log: Vec<Entry>,
    /// A side chat of the chat in the log, on record.
    side: Option<Chat>,
    /// Side chats have nothing in them yet.
    empty_sides: bool,
    /// What undoing would find, for any range asked about.
    undoable: Mutex<Vec<UndoFile>>,
    let_in: std::sync::atomic::AtomicBool,
    /// Signed out whatever the others are.
    shut: Mutex<Vec<String>>,
}

impl FakeHost {
    pub(super) fn with(log: Vec<Entry>) -> Self {
        FakeHost {
            log,
            ..Default::default()
        }
    }

    pub(super) fn with_side(mut self, side: Chat) -> Self {
        self.side = Some(side);
        self
    }

    pub(super) fn with_empty_sides(mut self) -> Self {
        self.empty_sides = true;
        self
    }

    pub(super) fn say(&self, news: Result<ChatNews, String>) {
        self.said.lock().unwrap().news.push_back(news);
        self.changed.notify_all();
    }

    pub(super) fn requests(&self) -> Vec<ChatRequest> {
        self.said.lock().unwrap().requests.clone()
    }

    pub(super) fn let_in(&self) {
        self.let_in.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// Every agent is signed in, but for `agents`.
    pub(super) fn shut_out(&self, agents: &[&str]) {
        self.let_in();
        *self.shut.lock().unwrap() = agents.iter().map(|agent| agent.to_string()).collect();
    }

    pub(super) fn set_undoable(&self, files: Vec<UndoFile>) {
        *self.undoable.lock().unwrap() = files;
    }
}

impl Host for FakeHost {
    fn chat(&self, request: ChatRequest) -> Result<ChatAnswer, String> {
        self.said.lock().unwrap().requests.push(request.clone());
        Ok(match request {
            ChatRequest::Create(new) => ChatAnswer::Chat(Chat {
                account: new.account,
                access: new.access,
                ..chat(ChatState::Idle)
            }),
            ChatRequest::Read { chat, .. } if self.empty_sides && chat == Uuid::from_u128(8) => {
                ChatAnswer::Entries { entries: Vec::new(), more: false }
            }
            ChatRequest::Read { before, limit, .. } => {
                let end = before.map_or(self.log.len(), |before| before as usize - 1);
                let start = end.saturating_sub(limit);
                ChatAnswer::Entries {
                    entries: self.log[start..end].to_vec(),
                    more: start > 0,
                }
            }
            ChatRequest::Undoable { .. } => ChatAnswer::Undoable {
                files: self.undoable.lock().unwrap().clone(),
            },
            ChatRequest::Branch { .. } => ChatAnswer::Chat(Chat {
                id: Uuid::from_u128(2),
                ..chat(ChatState::Idle)
            }),
            ChatRequest::Side { .. } => ChatAnswer::Chat(Chat {
                id: Uuid::from_u128(8),
                more: More {
                    side_of: Some(Uuid::from_u128(1)),
                    ..Default::default()
                },
                ..chat(ChatState::Idle)
            }),
            ChatRequest::Answer { .. } => return Err("That was answered already.".into()),
            ChatRequest::List => ChatAnswer::Chats {
                chats: self.side.clone().into_iter().collect(),
            },
            _ => ChatAnswer::Done,
        })
    }

    fn follow(
        &self,
        _chat: Uuid,
        after: u64,
        follow: &ChatFollow,
        on_news: &mut dyn FnMut(ChatNews),
    ) -> Result<(), String> {
        self.said.lock().unwrap().followed_from.push(after);
        loop {
            if follow.is_stopped() {
                return Ok(());
            }
            let next = {
                let said = self.said.lock().unwrap();
                let (mut said, _) = self
                    .changed
                    .wait_timeout_while(said, Duration::from_millis(20), |said| {
                        said.news.is_empty()
                    })
                    .unwrap();
                said.news.pop_front()
            };
            match next {
                Some(Ok(news)) => on_news(news),
                Some(Err(error)) => return Err(error),
                None => {}
            }
        }
    }

    fn account(&self, _agent: &str, _folder: &Path) -> Result<String, String> {
        Ok("work".into())
    }

    fn installed(&self, _agent: &str) -> bool {
        true
    }

    fn sign_in(&self, agent: &str, _account: Option<Uuid>) -> Result<String, String> {
        Ok(format!("{agent} auth login"))
    }

    fn signed_in(&self, agent: &str, _account: Option<Uuid>) -> Option<Probe> {
        let signed_in = self.let_in.load(std::sync::atomic::Ordering::Relaxed)
            && !self.shut.lock().unwrap().iter().any(|one| one == agent);
        Some(Probe { signed_in, ..Probe::default() })
    }

    fn lead(&self, team: &str, _chat: &Chat, _model: Option<&str>) -> Result<(), String> {
        let mut said = self.said.lock().unwrap();
        let before = said.requests.len();
        said.seats.push((team.to_string(), before));
        if team == "gone" {
            return Err("That team ended.".into());
        }
        Ok(())
    }
}

fn hear_until(link: &Link, mut done: impl FnMut(&Heard) -> bool) -> Vec<Heard> {
    let until = Instant::now() + Duration::from_secs(10);
    let mut all = Vec::new();
    while Instant::now() < until {
        let (heard, _) = link.heard();
        let found = heard.iter().any(&mut done);
        all.extend(heard);
        if found {
            return all;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the host's news never came");
}

fn seqs(heard: &[Heard]) -> Vec<u64> {
    heard
        .iter()
        .filter_map(|heard| match heard {
            Heard::News(News::Entries(entries)) => Some(entries),
            _ => None,
        })
        .flatten()
        .map(|entry| entry.seq)
        .collect()
}

#[test]
fn a_dropped_connection_goes_on_after_the_last_entry() {
    let host = Arc::new(FakeHost {
        log: turns(1),
        ..Default::default()
    });
    let (mut link, _woken) = Link::new(host.clone());
    link.follow(Uuid::from_u128(1), "claude", None);
    hear_until(
        &link,
        |heard| matches!(heard, Heard::News(News::Loaded(page)) if page.entries.len() == 4),
    );
    let news = |seqs: std::ops::Range<u64>| {
        Ok(ChatNews::Entries {
            chat: Uuid::from_u128(1),
            entries: seqs.map(|seq| entry(seq, 2, reply("r", "x"))).collect(),
        })
    };
    host.say(news(5..8));
    host.say(Err("connection lost".into()));
    host.say(news(8..9));
    let heard = hear_until(
        &link,
        |heard| matches!(heard, Heard::News(News::Entries(entries)) if entries.iter().any(|e| e.seq == 8)),
    );
    assert_eq!(seqs(&heard), [5, 6, 7, 8]);
    assert!(heard
        .iter()
        .any(|heard| matches!(heard, Heard::News(News::Unreachable(Some(_))))));
    assert_eq!(host.said.lock().unwrap().followed_from, [4, 7]);
}

#[test]
fn hours_of_news_arrive_in_frames_of_a_bounded_size() {
    let host = Arc::new(FakeHost::default());
    let (mut link, _woken) = Link::new(host.clone());
    link.follow(Uuid::from_u128(1), "claude", Some(0));
    for batch in 0..5u64 {
        host.say(Ok(ChatNews::Entries {
            chat: Uuid::from_u128(1),
            entries: (1..=200)
                .map(|n| entry(batch * 200 + n, 1, reply("r", "x")))
                .collect(),
        }));
    }
    let until = Instant::now() + Duration::from_secs(10);
    while !host.said.lock().unwrap().news.is_empty() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(50));
    let mut seen = Vec::new();
    let mut frames = 0;
    loop {
        let (heard, more) = link.heard();
        let frame = seqs(&heard);
        assert!(frame.len() <= PER_FRAME);
        seen.extend(frame);
        frames += 1;
        if !more {
            break;
        }
    }
    assert!(frames >= 4);
    assert_eq!(seen, (1..=1000).collect::<Vec<u64>>());
}

#[test]
fn a_long_chat_opens_on_its_newest_entries_and_reads_back() {
    let host = Arc::new(FakeHost {
        log: turns(300),
        ..Default::default()
    });
    let (mut link, _woken) = Link::new(host.clone());
    let id = Uuid::from_u128(1);
    link.follow(id, "claude", None);
    let mut tab = ChatTab::reopened(id, "claude", SEEN_ALL);
    for heard in hear_until(&link, |heard| matches!(heard, Heard::News(News::Loaded(_)))) {
        if let Heard::News(news) = heard {
            tab.take(news);
        }
    }
    assert!(tab.has_earlier());
    while let Some((chat, before, after)) = tab.earlier() {
        link.read_earlier(chat, "claude", before, after);
        for heard in hear_until(&link, |heard| {
            matches!(heard, Heard::News(News::Earlier(_)))
        }) {
            if let Heard::News(news) = heard {
                tab.take(news);
            }
        }
    }
    assert_eq!(1200usize.div_ceil(PAGE), 3);
    let you = tab
        .lines()
        .iter()
        .filter(|line| matches!(line, Line::You { .. }))
        .count();
    assert_eq!(you, 300);
}

#[test]
fn a_lead_has_its_seat_before_its_chat_is_there_to_write_to() {
    let start = |team: &str| Start {
        account: None,
        leads: Some(team.into()),
        folder: "/work/app".into(),
        agent: "claude".into(),
        model: None,
        effort: None,
        access: Access::Ask,
        fast: false,
        ultracode: false,
    };
    let host = Arc::new(FakeHost::default());
    let (link, _woken) = Link::new(host.clone());
    link.create(start("t1"));
    let heard = hear_until(&link, |heard| matches!(heard, Heard::Created(_)));
    assert!(matches!(heard.last(), Some(Heard::Created(Ok(_)))));
    // Right after the chat was made, with nothing asked of it yet.
    assert_eq!(host.said.lock().unwrap().seats, [("t1".to_string(), 1)]);

    // Without a seat it would answer as an ordinary chat: it goes.
    let host = Arc::new(FakeHost::default());
    let (link, _woken) = Link::new(host.clone());
    link.create(start("gone"));
    let heard = hear_until(&link, |heard| matches!(heard, Heard::Created(_)));
    assert!(matches!(heard.last(), Some(Heard::Created(Err(why))) if why == "That team ended."));
    assert!(matches!(host.requests().last(), Some(ChatRequest::Delete { .. })));
}

#[test]
fn a_chat_is_made_with_the_projects_account_and_messages_keep_their_order() {
    let host = Arc::new(FakeHost::default());
    let (link, _woken) = Link::new(host.clone());
    link.create(Start {
        account: None,
        leads: None,
        folder: "/work/app".into(),
        agent: "claude".into(),
        model: None,
        effort: None,
        access: Access::Ask,
        fast: false,
        ultracode: false,
    });
    for n in 0..20 {
        link.ask(ChatRequest::Send {
            chat: Uuid::from_u128(1),
            id: Uuid::from_u128(n),
            text: n.to_string(),
            files: vec![],
            steer: false,
            from: None,
        });
    }
    link.ask(ChatRequest::Answer {
        chat: Uuid::from_u128(1),
        question: "q".into(),
        choice: "yes".into(),
    });
    hear_until(
        &link,
        |heard| matches!(heard, Heard::CouldNotAnswer { question, .. } if question == "q"),
    );
    let until = Instant::now() + Duration::from_secs(10);
    while host.requests().len() < 22 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    let requests = host.requests();
    assert!(requests
        .iter()
        .any(|request| matches!(request, ChatRequest::Create(new) if new.account == "work" && new.access == Access::Ask)));
    let texts: Vec<String> = requests
        .iter()
        .filter_map(|request| match request {
            ChatRequest::Send { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, (0..20).map(|n| n.to_string()).collect::<Vec<_>>());
}

#[test]
fn only_closing_the_tab_stops_the_chat() {
    let host = Arc::new(FakeHost::default());
    let (mut link, _woken) = Link::new(host.clone());
    link.follow(Uuid::from_u128(1), "claude", Some(0));
    let handle = link.close_handle();
    // The app quits: the view goes away.
    drop(link);
    std::thread::sleep(Duration::from_millis(80));
    assert!(host.requests().is_empty());
    handle.close();
    let until = Instant::now() + Duration::from_secs(10);
    while host.requests().is_empty() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(matches!(
        host.requests().as_slice(),
        [ChatRequest::Close { .. }]
    ));
}
