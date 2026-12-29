use dragent_host::chat::*;
use uuid::Uuid;
use warpui::App;

use super::acts::Act;
use super::state::News;
use super::tests::{chat, entry, reply, turns, you};
use super::view_tests::Screen;
use crate::chat::actions::ChatAction;
use crate::chat::composer::ComposerEvent;
use crate::chat::from_events::Conversation;

fn asked_for(screen: &Screen, wanted: impl Fn(&ChatRequest) -> bool) -> usize {
    screen.host.requests().iter().filter(|r| wanted(r)).count()
}

fn sends(screen: &Screen) -> Vec<ChatRequest> {
    let sent = |r: &ChatRequest| matches!(r, ChatRequest::Send { .. } | ChatRequest::SendOn { .. });
    screen.host.requests().into_iter().filter(sent).collect()
}

fn write(id: u128) -> ComposerEvent {
    ComposerEvent::Send { id: Uuid::from_u128(id), text: "go on".into(), files: vec![], steer: false }
}

#[test]
fn another_agent_goes_on_with_the_next_message_and_not_before() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = Screen::open(app, turns(1), None);
        screen.until("loaded", |view, _| view.loaded()).await;
        screen.with(|view, ctx| view.hear_news(News::Chat(chat(ChatState::Idle)), ctx));

        // Picked: the box is Codex's, the chat still Claude's.
        let pick = |agent: &str| ComposerEvent::HandOverAgent(agent.into());
        screen.with(|view, ctx| view.from_box(pick("codex"), ctx));
        assert_eq!(screen.with(|view, _| view.agent().to_string()), "claude");
        let shown = screen.with(|view, _| view.box_state());
        assert_eq!((shown.agent.as_str(), shown.account.as_str()), ("codex", "work"));
        // Cancelled, or the first one picked again: nothing changes.
        screen.with(|view, ctx| view.act(Act::HandOverCancel, ctx));
        assert!(!screen.with(|view, _| view.has_hand_over()));
        screen.with(|view, ctx| view.from_box(pick("codex"), ctx));
        screen.with(|view, ctx| view.from_box(pick("claude"), ctx));
        assert!(!screen.with(|view, _| view.has_hand_over()));

        // The model picked meanwhile is the next agent's.
        screen.with(|view, ctx| view.from_box(pick("codex"), ctx));
        screen.with(|view, ctx| view.from_box(ComposerEvent::Model("gpt-5.4".into()), ctx));
        assert_eq!(asked_for(&screen, |r| matches!(r, ChatRequest::SetModel { .. })), 0);
        screen.with(|view, ctx| view.from_box(write(900), ctx));
        screen.until("sent", |_, host| {
            host.requests().iter().any(|r| matches!(r, ChatRequest::SendOn { .. }))
        }).await;
        let sent = sends(&screen);
        assert!(matches!(
            &sent[..],
            [ChatRequest::SendOn { to, text, .. }]
                if to.agent == "codex" && to.account == "work" && text == "go on"
                    && to.model.as_deref() == Some("gpt-5.4")
        ), "{sent:?}");

        // It didn't arrive: sent again, it still goes to Codex.
        screen.with(|view, ctx| {
            let id = Uuid::from_u128(900);
            view.hear(super::link::Heard::CouldNotSend { id, why: "no".into() }, ctx);
            view.act(Act::Row(ChatAction::Retry { id: id.to_string() }), ctx);
        });
        screen.until("sent again", |_, host| {
            host.requests().iter().filter(|r| matches!(r, ChatRequest::SendOn { .. })).count() == 2
        }).await;

        // Once the chat is Codex's, messages are sent as ever.
        let now = Chat { agent: "codex".into(), account: "work".into(), ..chat(ChatState::Idle) };
        screen.with(|view, ctx| {
            view.hear_news(News::Chat(now), ctx);
            view.settle(ctx);
            assert!(!view.has_hand_over());
            view.from_box(write(901), ctx);
        });
        screen.until("sent plainly", |_, host| {
            host.requests().iter().any(|r| matches!(r, ChatRequest::Send { .. }))
        }).await;
    });
}

/// A large chat of Claude's, left alone since long ago.
#[test]
fn compact_and_send_sums_up_before_the_message() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut log = turns(1);
        let seq = log.len() as u64 + 1;
        log.push(entry(seq, 1, ChatEvent::ContextUsed { used: 260_000, size: 1_000_000, parts: Vec::new() }));
        let mut screen = Screen::open(app, log, None);
        screen.until("loaded", |view, _| view.loaded()).await;
        screen.with(|view, ctx| view.hear_news(News::Chat(chat(ChatState::Idle)), ctx));
        assert!(screen.with(|view, _| view.to_compact().is_some()));

        // Nothing written: nothing happens but a word about it.
        screen.with(|view, ctx| view.act(Act::CompactAndSend, ctx));
        assert_eq!(asked_for(&screen, |r| matches!(r, ChatRequest::Compact { .. })), 0);

        screen.with(|view, ctx| view.type_for_test("carry on", ctx));
        screen.with(|view, ctx| view.act(Act::CompactAndSend, ctx));
        screen.until("sent", |_, host| {
            host.requests().iter().any(|r| matches!(r, ChatRequest::Send { .. }))
        }).await;
        let asked: Vec<&str> = screen.host.requests().iter().filter_map(|r| match r {
            ChatRequest::Compact { .. } => Some("compact"),
            ChatRequest::Send { .. } => Some("send"),
            _ => None,
        }).collect();
        assert_eq!(asked, ["compact", "send"]);

        // Handing over needs no summing up, and "Keep it whole" is heard.
        screen.with(|view, ctx| view.from_box(ComposerEvent::HandOverAgent("codex".into()), ctx));
        assert!(screen.with(|view, _| view.to_compact().is_none()));
        screen.with(|view, ctx| view.act(Act::HandOverCancel, ctx));
        screen.with(|view, ctx| view.act(Act::KeepWhole, ctx));
        assert!(screen.with(|view, _| view.to_compact().is_none()));
    });
}

#[test]
fn a_limit_card_hands_over_at_once() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut log = turns(1);
        let seq = log.len() as u64;
        log.push(entry(seq + 1, 2, you(200, "keep going")));
        log.push(entry(seq + 2, 2, ChatEvent::TurnStarted));
        log.push(entry(
            seq + 3,
            2,
            ChatEvent::TurnEnded {
                end: TurnEnd::LimitReached {
                    message: "Usage limit reached".into(),
                    resets_at_ms: None,
                },
            },
        ));
        let mut screen = Screen::open(app, log, None);
        screen.host.let_in();
        screen.until("loaded", |view, _| view.loaded()).await;
        screen.with(|view, ctx| view.hear_news(News::Chat(chat(ChatState::Idle)), ctx));
        screen
            .until("offers", |view, _| {
                !view.chat.conversation().hand_over_offers().is_empty()
            })
            .await;
        let offers = screen.with(|view, _| view.chat.conversation().hand_over_offers().to_vec());
        assert_eq!(offers[0].1.agent, "codex", "{offers:?}");
        let on = |agent: &str| crate::agent_offer::is_on(agent);
        assert!(offers.iter().all(|(_, to)| on(&to.agent)), "only agents that are switched on: {offers:?}");
        assert_eq!(offers[0].0, "Codex");

        let to = offers[0].1.clone();
        screen.with(|view, ctx| view.act(Act::Row(ChatAction::HandOver(to)), ctx));
        screen
            .until("handed over", |_, host| {
                host.requests().iter().any(|r| {
                    matches!(
                        r,
                        ChatRequest::HandOver { to, .. } if to.agent == "codex"
                    )
                })
            })
            .await;
    });
}

#[test]
fn after_a_hand_over_the_new_agent_is_the_one_named() {
    let mut conversation = Conversation::new("Claude Code");
    for entry in [
        entry(1, 1, you(1, "first")),
        entry(2, 1, ChatEvent::TurnStarted),
        entry(3, 1, reply("r", "done")),
        entry(
            4,
            1,
            ChatEvent::TurnEnded {
                end: TurnEnd::Finished,
            },
        ),
        entry(
            5,
            2,
            ChatEvent::HandedOver {
                from: "claude".into(),
                to: "codex".into(),
                more: None,
            },
        ),
        entry(6, 2, you(2, "second")),
        entry(7, 2, ChatEvent::TurnStarted),
        entry(8, 2, reply("r2", "on it")),
        entry(
            9,
            2,
            ChatEvent::TurnEnded {
                end: TurnEnd::Interrupted {
                    reason: "stopped".into(),
                },
            },
        ),
    ] {
        conversation.apply(&entry);
    }
    assert_eq!(conversation.agent(), "Codex");
    let cards: Vec<String> = conversation
        .rows()
        .iter()
        .filter_map(|row| match row {
            crate::chat::layout::Entry::Card { card, .. } => Some(format!("{card:?}")),
            _ => None,
        })
        .collect();
    assert!(
        cards
            .iter()
            .any(|card| card.contains("HandedOver") && card.contains("codex")),
        "{cards:?}"
    );
    // The stopped card after the hand-over names the new agent.
    assert!(
        cards
            .iter()
            .any(|card| card.contains("Codex stopped before finishing")),
        "{cards:?}"
    );
}

/// Accounts belong to one agent: Codex is never started under Claude's.
#[test]
fn another_agent_goes_on_under_its_own_account() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = Screen::open(app, turns(1), None);
        screen.until("loaded", |view, _| view.loaded()).await;
        let mut now = chat(ChatState::Idle);
        now.account = "claude-work".into();
        screen.with(|view, ctx| view.hear_news(News::Chat(now), ctx));
        screen.with(|view, ctx| {
            view.accounts.insert("codex".into(), (Vec::new(), "codex-home".into()));
            view.from_box(ComposerEvent::HandOverAgent("codex".into()), ctx);
            assert_eq!(view.hand_over.as_ref().unwrap().account, "codex-home");
            view.accounts.remove("codex");
            view.from_box(ComposerEvent::HandOverAgent("codex".into()), ctx);
            assert_eq!(view.hand_over.as_ref().unwrap().account, "system");
        });
    });
}
