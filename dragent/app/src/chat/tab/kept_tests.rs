//! What is drawn anew, and what is shown again as it was.

use std::time::Duration;

use warpui::r#async::Timer;
use warpui::App;

use super::acts::Act;
use super::control_tests::ended;
use super::tests::*;
use super::view_tests::Screen;
use crate::theme::Theme;
use dragent_host::chat::*;

const REPLY: &str = "Plain words here.\n\n## A heading\n\n- first item\n- second item\n\n```rust\nfn main() {}\n```\n\nThe last words.";

async fn open(app: App) -> Screen {
    let log = vec![
        entry(1, 1, you(1, "What I asked for")),
        entry(2, 1, ChatEvent::TurnStarted),
        entry(3, 1, reply("a", REPLY)),
        ended(4, 1),
    ];
    // Its own chat: what is typed here is kept as that chat's draft.
    let chat = Some(uuid::Uuid::from_u128(78));
    let mut screen = Screen::open_chat(app, FakeHost::with(log), None, chat);
    // As wide as its window: at two widths in turn nothing could be kept.
    screen.width = 1024.0;
    screen.until("loaded", |view, _| view.loaded()).await;
    drawn(&mut screen).await;
    screen
}

/// Draw until it has settled: the blocks of the reply drawn on the way.
async fn drawn(screen: &mut Screen) -> usize {
    for _ in 0..10 {
        screen.draw();
        Timer::after(Duration::from_millis(5)).await;
    }
    let rows = screen.with(|view, _| view.rows.kept.drawn.take());
    rows.iter()
        .filter(|key| !key.starts_with("you:") && !key.starts_with("clock"))
        .count()
}

#[test]
fn a_finished_reply_is_drawn_once_until_it_looks_different() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = open(app).await;
        assert_eq!(drawn(&mut screen).await, 0, "nothing happened");
        // Typing and scrolling ask for frame after frame.
        screen.with(|view, ctx| view.act(Act::Typed("hello".into()), ctx));
        assert_eq!(drawn(&mut screen).await, 0, "typing");
        screen.with(|view, ctx| view.act(Act::Scrolled, ctx));
        assert_eq!(drawn(&mut screen).await, 0, "scrolling");

        screen.with(|view, ctx| view.copy("chat-copy:a".into(), "x".into(), ctx));
        assert!(
            drawn(&mut screen).await > 0,
            "the button says that it copied"
        );
        screen.with(|view, ctx| view.set_theme(Theme::light(), ctx));
        assert!(drawn(&mut screen).await > 0, "other colours");
    });
}

#[test]
fn a_search_marks_a_reply_and_closing_it_takes_the_marks_away() {
    use super::find::FindAct;
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = open(app).await;
        screen.with(|view, ctx| {
            view.act(Act::Find(FindAct::Open), ctx);
            view.look_for("words", ctx);
        });
        assert!(drawn(&mut screen).await > 0, "the matches are marked");
        assert_eq!(drawn(&mut screen).await, 0, "and stay so");
        screen.with(|view, ctx| view.act(Act::Find(FindAct::Close), ctx));
        assert!(drawn(&mut screen).await > 0, "no marks are left");
    });
}
