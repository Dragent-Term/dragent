//! Copying words out of the conversation with the mouse and the keyboard.

use std::time::Duration;

use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::r#async::Timer;
use warpui::{App, ViewAsRef};

use super::acts::Act;
use super::control_tests::ended;
use super::highlight::HighlightAct;
use super::tests::*;
use super::view::ChatTabEvent;
use super::view_tests::Screen;
use dragent_host::chat::*;

const REPLY: &str = "Plain words here.\n\n## A heading\n\n- first item\n- second item\n\n1. numbered one\n2. numbered two\n\nUse `inline code` and **bold** and [a link](https://example.com).\n\n```rust\nfn main() {}\nlet x = 1;\n```\n\n> quoted words\n\n| Name | Size |\n|---|---|\n| alpha | 10 |\n\nThe last words.";

async fn open(app: App) -> Screen {
    let log = vec![
        entry(1, 1, you(1, "What I asked for")),
        entry(2, 1, ChatEvent::TurnStarted),
        entry(3, 1, reply("a", REPLY)),
        ended(4, 1),
    ];
    let mut screen = Screen::open(app, log, None);
    screen.until("loaded", |view, _| view.loaded()).await;
    for _ in 0..20 {
        screen.draw();
        Timer::after(Duration::from_millis(10)).await;
    }
    screen
}

fn clipboard(screen: &mut Screen) -> String {
    screen.with(|_, ctx| ctx.clipboard().read().plain_text)
}

fn put(screen: &mut Screen, words: &str) {
    let content = warpui_core::clipboard::ClipboardContent::plain_text(words.to_string());
    screen.with(|_, ctx| ctx.clipboard().write(content));
}

async fn settle(screen: &mut Screen) {
    for _ in 0..5 {
        Timer::after(Duration::from_millis(5)).await;
        screen.draw();
    }
}

async fn drag(screen: &mut Screen, from: Vector2F, to: Vector2F) -> String {
    put(screen, "");
    screen.mouse(from, to);
    settle(screen).await;
    assert_eq!(clipboard(screen), "", "highlighting alone copies nothing");
    assert!(screen.with(|view, _| view.highlight.has_bar()));
    screen.with(|view, ctx| view.act(Act::Highlight(HighlightAct::Copy), ctx));
    assert!(!screen.with(|view, _| view.highlight.has_bar()));
    clipboard(screen)
}

// Text has no width in tests: a line gives its first letter.

#[test]
fn the_bar_copies_every_kind_of_text() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = open(app).await;
        let all = drag(&mut screen, vec2f(30.0, 4.0), vec2f(780.0, 560.0)).await;
        assert_eq!(
            all,
            "W\nP\nA\n• f\n• s\n1 n\n2 n\nU\nf\nq\nN S\na 1\nT",
            "the message, headings, lists, code, a quote, a table, and no button's name"
        );
        // One line in the middle.
        let one = drag(&mut screen, vec2f(30.0, 34.0), vec2f(780.0, 34.0)).await;
        assert_eq!(one, "P");
    });
}

#[test]
fn the_copy_keys_copy_what_is_highlighted() {
    let copy = if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-c" };
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = open(app).await;
        screen.with(|view, ctx| view.focus_for_test(ctx));
        put(&mut screen, "before");
        screen.press(copy);
        settle(&mut screen).await;
        assert_eq!(clipboard(&mut screen), "before", "nothing is highlighted");

        assert_eq!(drag(&mut screen, vec2f(30.0, 34.0), vec2f(780.0, 34.0)).await, "P");
        put(&mut screen, "from elsewhere");
        screen.press(copy);
        settle(&mut screen).await;
        assert_eq!(clipboard(&mut screen), "P");
    });
}

#[test]
fn a_later_click_leaves_the_clipboard_alone() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = open(app).await;
        drag(&mut screen, vec2f(30.0, 34.0), vec2f(780.0, 34.0)).await;
        put(&mut screen, "copied later");
        // Let go over something that took the press itself.
        screen.let_go(vec2f(400.0, 690.0));
        settle(&mut screen).await;
        assert_eq!(clipboard(&mut screen), "copied later");
        // A click in the conversation takes the highlight away.
        screen.mouse(vec2f(30.0, 48.0), vec2f(30.0, 48.0));
        settle(&mut screen).await;
        assert_eq!(clipboard(&mut screen), "copied later");
        assert!(screen.with(|view, _| view.highlighted_words().is_none()));
    });
}

#[test]
fn the_bar_is_over_the_words_and_each_button_takes_them_along() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = open(app).await;
        let highlight = |screen: &mut Screen| {
            screen.mouse(vec2f(30.0, 34.0), vec2f(780.0, 34.0));
        };
        highlight(&mut screen);
        settle(&mut screen).await;
        assert!(screen.with(|view, _| view.highlight.has_bar()));
        // Scrolled away from it, the bar goes and the words stay highlighted.
        screen.with(|view, ctx| view.act(Act::Scrolled, ctx));
        assert!(!screen.with(|view, _| view.highlight.has_bar()));
        assert_eq!(screen.with(|view, _| view.highlighted_words().map(str::to_string)).as_deref(), Some("P"));

        let heard: std::rc::Rc<std::cell::RefCell<Vec<ChatTabEvent>>> = Default::default();
        let (tab, kept) = (screen.tab.clone(), heard.clone());
        screen.app.update(|ctx| {
            ctx.subscribe_to_view(&tab, move |_, event, _| kept.borrow_mut().push(event.clone()))
        });
        screen.with(|view, ctx| view.act(Act::Highlight(HighlightAct::NewChat), ctx));
        assert!(heard.borrow().iter().any(
            |event| matches!(event, ChatTabEvent::NewChatAbout { words, .. } if words == "P")
        ));
        assert!(quotes(&mut screen).is_empty(), "this chat's box is as it was");

        highlight(&mut screen);
        settle(&mut screen).await;
        screen.with(|view, ctx| view.act(Act::Highlight(HighlightAct::Quote), ctx));
        assert_eq!(quotes(&mut screen), ["P"]);
        assert!(screen.with(|view, _| view.highlighted_words().is_none()));
    });
}

fn quotes(screen: &mut Screen) -> Vec<String> {
    screen.with(|view, ctx| view.message_box.as_ref(ctx).draft(ctx).quotes)
}

#[test]
fn a_turn_or_all_of_the_chat_is_copied_as_markdown() {
    use super::menu::{MenuItem, MenuOn};
    App::test(dragent_assets::DragentAssets, |app| async move {
        // Longer than what is loaded at first.
        let mut log = Vec::new();
        for turn in 0..200u64 {
            let seq = turn * 4;
            log.push(entry(seq + 1, turn + 1, you(turn as u128 + 1, &format!("Question {turn}"))));
            log.push(entry(seq + 2, turn + 1, ChatEvent::TurnStarted));
            log.push(entry(seq + 3, turn + 1, reply("a", &format!("Answer {turn}"))));
            log.push(ended(seq + 4, turn + 1));
        }
        let mut screen = Screen::open(app, log, None);
        screen.until("loaded", |view, _| view.loaded()).await;
        assert!(screen.with(|view, _| view.chat.has_earlier()));
        let last = screen.with(|view, _| {
            let rows = view.chat.conversation().rows();
            rows.iter().rev().find_map(|row| match row {
                crate::chat::layout::Entry::Reply { id, .. } => Some(id.clone()),
                _ => None,
            })
        });
        let on = MenuOn::Reply(last.unwrap());
        let pick = |screen: &mut Screen, item| {
            let on = on.clone();
            screen.with(move |view, ctx| {
                view.open_menu(on, vec2f(10.0, 10.0), ctx);
                view.pick_from_menu(item, ctx);
            });
        };
        pick(&mut screen, MenuItem::CopyTurn);
        let turn = clipboard(&mut screen);
        assert!(turn.starts_with("## You\n\nQuestion 199\n\n## ") && turn.ends_with("\n\nAnswer 199\n"), "{turn}");

        put(&mut screen, "");
        pick(&mut screen, MenuItem::CopyChat);
        screen.until("all of it was read", |view, _| view.whole.is_none()).await;
        let all = clipboard(&mut screen);
        assert!(all.contains("Question 0\n") && all.contains("Answer 0\n") && all.ends_with("Answer 199\n"), "{all}");

        pick(&mut screen, MenuItem::CopyChatLink);
        assert!(clipboard(&mut screen).starts_with("dragent://chat/"));
    });
}
