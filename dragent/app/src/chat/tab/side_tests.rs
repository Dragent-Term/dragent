//! The side chat beside a conversation, on the made-up host.

use std::time::Duration;

use dragent_host::chat::*;
use uuid::Uuid;
use warpui::r#async::Timer;
use warpui::{App, UpdateView, ViewAsRef};

use super::acts::Act;
use super::side::SideAct;
use super::tests::turns;
use super::view_tests::Screen;
use crate::chat::actions::ChatAction;

fn asked_for(screen: &Screen, wanted: impl Fn(&ChatRequest) -> bool) -> usize {
    screen.host.requests().iter().filter(|r| wanted(r)).count()
}

#[test]
fn a_side_question_opens_beside_the_chat_with_the_quote() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = Screen::open(app, turns(2), None);
        screen.until("loaded", |view, _| view.loaded()).await;
        screen.with(|view, ctx| {
            let action = ChatAction::AskAside {
                quote: Some("the page is measured".into()),
            };
            view.act(Act::Row(action), ctx)
        });
        screen
            .until("the side chat", |view, _| view.side.view.is_some())
            .await;
        assert!(screen.with(|view, _| view.side.open));
        assert_eq!(
            asked_for(&screen, |r| matches!(r, ChatRequest::Side { .. })),
            1
        );
        let drafted = screen.with(|view, ctx| {
            let side = view.side.view.clone().expect("side chat");
            side.update(ctx, |side, ctx| {
                side.message_box.as_ref(ctx).draft(ctx).quotes
            })
        });
        assert_eq!(drafted, ["the page is measured"]);

        // Asking again while it is open goes into the same one.
        screen.with(|view, ctx| {
            let action = ChatAction::AskAside {
                quote: Some("and this".into()),
            };
            view.act(Act::Row(action), ctx)
        });
        assert_eq!(
            asked_for(&screen, |r| matches!(r, ChatRequest::Side { .. })),
            1
        );
    });
}

#[test]
fn slash_side_asks_at_once_and_a_side_chat_has_none_of_its_own() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = Screen::open(app, turns(2), None);
        screen.until("loaded", |view, _| view.loaded()).await;
        screen.with(|view, ctx| view.ask_side_question("why so long?".into(), ctx));
        screen
            .until("asked in the side chat", |_, host| {
                host.requests().iter().any(|r| {
                    matches!(r, ChatRequest::Send { chat, text, .. }
                        if *chat == Uuid::from_u128(8) && text == "why so long?")
                })
            })
            .await;
        let mut own = super::tests::chat(ChatState::Idle);
        own.more.side_of = Some(Uuid::from_u128(99));
        screen.with(|view, ctx| {
            view.side = Default::default();
            view.hear_news(super::state::News::Chat(own), ctx);
            view.ask_aside(None, ctx);
            assert!(!view.side.asking);
        });
    });
}

#[test]
fn escape_closes_the_boxs_menu_before_it_leaves() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = Screen::open(app, turns(2), None);
        screen.until("loaded", |view, _| view.loaded()).await;
        screen.with(|view, ctx| view.ask_aside(None, ctx));
        screen
            .until("the side chat", |view, _| view.side.view.is_some())
            .await;
        screen.with(|view, ctx| {
            let side = view.side.view.clone().expect("side chat");
            side.update(ctx, |side, ctx| {
                side.message_box.update(ctx, |message_box, ctx| message_box.preview_slash(ctx));
                assert!(!side.message_box.as_ref(ctx).escape_leaves(ctx));
            });
        });
    });
}

#[test]
fn escape_returns_to_the_main_message_box() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = Screen::open(app, turns(2), None);
        screen.until("loaded", |view, _| view.loaded()).await;
        screen.with(|view, ctx| view.ask_aside(None, ctx));
        screen
            .until("the side chat", |view, _| view.side.view.is_some())
            .await;
        screen.press("escape");
        for _ in 0..200 {
            if screen.with(|view, ctx| view.message_box.as_ref(ctx).has_focus(ctx)) {
                return;
            }
            Timer::after(Duration::from_millis(5)).await;
        }
        panic!("the main message box never got the focus");
    });
}

fn deleted(host: &super::tests::FakeHost) -> bool {
    host.requests()
        .iter()
        .any(|r| matches!(r, ChatRequest::Delete { chat } if *chat == Uuid::from_u128(8)))
}

async fn with_side_open(app: App, host: super::tests::FakeHost) -> Screen {
    let mut screen = Screen::open_with(app, host, None);
    screen.until("loaded", |view, _| view.loaded()).await;
    screen.with(|view, ctx| view.ask_aside(None, ctx));
    screen
        .until("the side chat", |view, _| view.side.view.is_some())
        .await;
    for _ in 0..200 {
        let there = screen.with(|view, ctx| {
            view.side.view.as_ref().is_some_and(|side| side.as_ref(ctx).loaded())
        });
        if there {
            return screen;
        }
        Timer::after(Duration::from_millis(5)).await;
    }
    panic!("the side chat never loaded");
}

#[test]
fn a_side_chat_put_away_stays_and_opens_again() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let host = super::tests::FakeHost::with(turns(2));
        let mut screen = with_side_open(app, host).await;
        screen.with(|view, ctx| view.act(Act::Side(SideAct::Close), ctx));
        assert!(!screen.with(|view, _| view.side.open));
        Timer::after(Duration::from_millis(50)).await;
        assert!(!deleted(&screen.host));
        assert_eq!(screen.with(|view, _| view.side.all.len()), 1);
        screen.with(|view, ctx| view.act(Act::Side(SideAct::Reopen), ctx));
        assert!(screen.with(|view, _| view.side.open && view.side.view.is_some()));
        assert_eq!(asked_for(&screen, |r| matches!(r, ChatRequest::Side { .. })), 1);

        // Asking something while it is away starts one that knows what was
        // said since.
        screen.with(|view, ctx| view.act(Act::Side(SideAct::Toggle), ctx));
        assert!(!screen.with(|view, _| view.side.open));
        screen.with(|view, ctx| view.ask_aside(Some("this".into()), ctx));
        screen
            .until("another", |_, host| {
                let asked = host.requests();
                asked.iter().filter(|r| matches!(r, ChatRequest::Side { .. })).count() == 2
            })
            .await;
    });
}

#[test]
fn a_side_chat_nothing_was_asked_in_goes_when_it_is_put_away() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let host = super::tests::FakeHost::with(turns(2)).with_empty_sides();
        let mut screen = with_side_open(app, host).await;
        screen.with(|view, ctx| view.act(Act::Side(SideAct::Close), ctx));
        screen.until("deleted", |_, host| deleted(host)).await;
        assert!(screen.with(|view, _| view.side.all.is_empty() && !view.side.open));
    });
}

#[test]
fn deleting_a_side_chat_is_asked_about_first() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let host = super::tests::FakeHost::with(turns(2));
        let mut screen = with_side_open(app, host).await;
        screen.with(|view, ctx| view.act(Act::Side(SideAct::AskDelete), ctx));
        assert!(screen.with(|view, _| view.side.deleting && view.side.open));
        screen.with(|view, ctx| view.act(Act::Side(SideAct::KeepIt), ctx));
        assert!(!screen.with(|view, _| view.side.deleting));
        screen.with(|view, ctx| view.act(Act::Side(SideAct::AskDelete), ctx));
        screen.with(|view, ctx| view.act(Act::Side(SideAct::Delete), ctx));
        screen.until("deleted", |_, host| deleted(host)).await;
        assert!(screen.with(|view, _| view.side.all.is_empty() && !view.side.open));
    });
}

#[test]
fn what_a_side_chat_said_can_be_quoted_in_the_main_one() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let host = super::tests::FakeHost::with(turns(2));
        let mut screen = with_side_open(app, host).await;
        screen.with(|view, ctx| view.act(Act::Side(SideAct::AddToChat), ctx));
        let quotes =
            screen.with(|view, ctx| view.message_box.as_ref(ctx).draft(ctx).quotes);
        assert_eq!(quotes, ["Next\n\nDone.\n\nNext\n\nDone."]);
    });
}

#[test]
fn a_chat_without_a_message_has_no_side_chats_and_says_why() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = Screen::open_new(app, super::tests::FakeHost::with(vec![]));
        screen.with(|view, ctx| view.act(Act::Side(SideAct::Toggle), ctx));
        assert!(screen.with(|view, _| view.notice.is_some() && !view.side.asking));
    });
}

#[test]
fn a_side_chat_on_record_is_offered_again_after_a_restart() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut record = super::tests::chat(ChatState::Idle);
        record.more.side_of = Some(record.id);
        let host = super::tests::FakeHost::with(turns(2)).with_side(record);
        let mut screen = Screen::open_with(app, host, None);
        screen.until("loaded", |view, _| view.loaded()).await;
        screen
            .until("the side chat on record", |view, _| {
                !view.side.all.is_empty()
            })
            .await;
        assert!(!screen.with(|view, _| view.side.open), "it opens closed");
        screen.with(|view, ctx| view.ask_aside(None, ctx));
        assert!(screen.with(|view, _| view.side.open));
        assert_eq!(
            asked_for(&screen, |r| matches!(r, ChatRequest::Side { .. })),
            0
        );
    });
}
