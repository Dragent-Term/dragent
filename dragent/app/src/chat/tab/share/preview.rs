//! Sample shares for the previews.

use std::path::PathBuf;

use dragent_host::chat::{Access, Chat, ChatEvent, ChatState, Entry};
use uuid::Uuid;
use warpui::ViewContext;

use super::super::state::News;
use super::super::view::ChatTabView;
use super::SHARED_AGENT;
use crate::realtime::chat_share::guest::GuestShare;
use crate::realtime::chat_share::keys::{ChatShareLink, GuestAccess};
use crate::realtime::chat_share::owner::OwnerShare;
use crate::realtime::chat_share::{handshake, SharedMeta};

impl ChatTabView {
    /// Draw a preview of the share panel, the shared line or a guest's tab.
    pub(crate) fn preview_share(&mut self, state: &str, ctx: &mut ViewContext<Self>) {
        let folder = PathBuf::from("/work/app");
        let meta = SharedMeta {
            title: "Shorten the tour".to_string(),
            agent: "Claude Code".to_string(),
        };
        let guest = state.starts_with("share_guest");
        if guest {
            let link = ChatShareLink {
                session: Uuid::from_u128(1).to_string(),
                secret: "preview".to_string(),
                share: crate::realtime::chat_share::ShareId::new(),
                owner: dragent_e2ee::noise::keys::StaticKeypair::generate()
                    .unwrap()
                    .public(),
                epoch: 1,
                key: crate::realtime::chat_share::ShareKey::generate().unwrap(),
            };
            let access = if state == "share_guest_write" {
                GuestAccess::Write
            } else {
                GuestAccess::Read
            };
            let mut joining = GuestShare::new(&link);
            joining.preview_here(access);
            self.share.guest_tab = true;
            self.share.guest = Some(joining);
            self.share.access = access;
            self.share.guest_meta = Some(meta.clone());
            self.ensure_guest_chat(&meta);
            self.chat.set_agent_label(&meta.agent);
            self.message_box
                .update(ctx, |message_box, ctx| message_box.set_guest(true, ctx));
        } else {
            let mut owner =
                OwnerShare::start(meta.clone(), folder.clone(), Some(PathBuf::from("/Users")))
                    .unwrap();
            let link = owner.link("session", "secret");
            for name in ["Ada Lovelace", "Grace Hopper"] {
                let mut guest = GuestShare::new(&link);
                if let Ok(hello) = guest.start(name) {
                    if let Some(hs1) = handshake::read_hello(&hello) {
                        if let Ok(reply) = owner.accept(&hs1) {
                            let _ = owner.greet(reply.guest);
                        }
                    }
                }
            }
            self.share.owner = Some(owner);
            self.share.link = Some(link.to_url(
                "https://example.test/join?session=00000000-0000-4000-8000-000000000001&secret=demo",
            ));
            self.share.refresh_guests();
            self.share.panel = state == "share_panel";
            if self.share.panel {
                self.share.access = GuestAccess::Write;
            }
        }
        let chat = Chat {
            id: Uuid::from_u128(7),
            workspace: None,
            folder: folder.clone(),
            agent: if guest {
                SHARED_AGENT.to_string()
            } else {
                "claude".to_string()
            },
            account: String::new(),
            session: None,
            title: meta.title.clone(),
            model: None,
            effort: None,
            access: Access::Ask,
            created_at_ms: 0,
            updated_at_ms: 0,
            state: ChatState::Idle,
            waiting: Vec::new(),
            paused: None,
            sign_ins: Vec::new(),
            more: Default::default(),
        };
        self.chat.take(News::Chat(chat));
        if guest {
            self.chat.set_agent_label(&meta.agent);
            self.chat.set_read_only();
        }
        let entries = preview_entries(guest);
        for entry in entries {
            self.chat.take(News::Entries(vec![entry]));
        }
        self.settle(ctx);
    }
}

/// A short sample conversation for the share previews.
fn preview_entries(guest: bool) -> Vec<Entry> {
    use dragent_host::chat::TurnEnd;
    let mut entries = vec![Entry {
        seq: 1,
        at_ms: 0,
        turn: 1,
        event: ChatEvent::You {
            id: Uuid::from_u128(11),
            text: "Why does the tour skip step 3 when the sidebar is closed?".into(),
            files: Vec::new(),
            steered: false,
            from: None,
        },
    }];
    if guest {
        entries.push(Entry {
            seq: 2,
            at_ms: 0,
            turn: 1,
            event: ChatEvent::You {
                id: Uuid::from_u128(12),
                text: "Could we add a test for the closed sidebar?".into(),
                files: Vec::new(),
                steered: false,
                from: Some("guest:Ada Lovelace".to_string()),
            },
        });
    }
    entries.push(Entry {
        seq: if guest { 3 } else { 2 },
        at_ms: 0,
        turn: 1,
        event: ChatEvent::TurnStarted,
    });
    entries.push(Entry {
        seq: if guest { 4 } else { 3 },
        at_ms: 0,
        turn: 1,
        event: ChatEvent::Text {
            reply: "r1".into(),
            text: "The tour checked the sidebar before it opened. I fixed that check and added a test for it.".into(),
        },
    });
    entries.push(Entry {
        seq: if guest { 5 } else { 4 },
        at_ms: 0,
        turn: 1,
        event: ChatEvent::TurnEnded {
            end: TurnEnd::Finished,
        },
    });
    entries
}
