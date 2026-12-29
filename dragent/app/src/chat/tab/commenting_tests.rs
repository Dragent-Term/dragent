//! Commenting on a diff in the conversation with the mouse and the keys.

use std::time::Duration;

use dragent_host::chat::{ChatEvent, FileChange, Tool, ToolStatus};
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::r#async::Timer;
use warpui::App;

use super::acts::Act;
use super::tests::{entry, you};
use super::view_tests::Screen;
use crate::chat::actions::ChatAction;
use crate::chat::diff_comment::PLUS;
use crate::chat::line_comment::LineComment;

const DIFF: &str = "@@ -8,3 +8,3 @@\n one\n-two\n+deux\n three\n";

async fn open(app: App) -> Screen {
    let edit = Tool {
        id: "1".into(),
        title: String::new(),
        kind: "edit".into(),
        status: ToolStatus::Done,
        name: "Edit".into(),
        files: vec![],
        changes: vec![FileChange { path: "/work/app/src/a.rs".into(), diff: DIFF.into() }],
        parent: None,
        input: Some(serde_json::json!({ "file_path": "/work/app/src/a.rs" })),
    };
    let log = vec![
        entry(1, 1, you(100, "Go")),
        entry(2, 1, ChatEvent::TurnStarted),
        entry(3, 1, ChatEvent::Tool(edit)),
    ];
    let mut screen = Screen::open(app, log, None);
    screen.until("loaded", |view, _| view.loaded()).await;
    screen.with(|view, ctx| view.act(Act::Row(ChatAction::Toggle("chat-step:tool:1".into())), ctx));
    screen
}

/// What the rows ask for arrives a moment later.
async fn settle(screen: &mut Screen) {
    for _ in 0..5 {
        Timer::after(Duration::from_millis(5)).await;
        screen.draw();
    }
}

/// Moves down the conversation to the first line with a +, and presses it.
async fn press_plus(screen: &mut Screen) -> Vector2F {
    for y in (4..600).step_by(6) {
        screen.point(vec2f(400.0, y as f32));
        let mark = screen.with(|_, ctx| ctx.element_position_by_id(PLUS));
        if let Some(mark) = mark {
            let at = mark.center();
            screen.hold(at);
            settle(screen).await;
            assert!(range(screen).is_some(), "the + took the press");
            return at;
        }
    }
    panic!("no + anywhere");
}

fn range(screen: &mut Screen) -> Option<(usize, usize, bool)> {
    screen.with(|view, _| view.commenting.offered().on.map(|on| (on.from, on.to, on.dragging)))
}

fn write(screen: &mut Screen, words: &str) {
    screen.with(|view, ctx| {
        let field = view.commenting.field().clone();
        field.update(ctx, |field, ctx| field.insert_text_at_cursor(words, ctx));
    });
}

fn quotes(screen: &mut Screen) -> Vec<String> {
    screen.with(|view, ctx| view.message_box.as_ref(ctx).draft(ctx).quotes)
}

#[test]
fn lines_are_dragged_over_written_about_and_added_to_the_message() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = open(app).await;
        let from = press_plus(&mut screen).await;
        let (first, ..) = range(&mut screen).unwrap();
        screen.drag_to(from + vec2f(200.0, 24.0));
        settle(&mut screen).await;
        let (_, last, dragging) = range(&mut screen).unwrap();
        assert!(last > first, "the drag covers more lines");
        assert!(dragging);
        // Let go below everything: it still counts.
        screen.let_go(vec2f(500.0, 640.0));
        settle(&mut screen).await;
        assert_eq!(range(&mut screen), Some((first, last, false)));
        assert!(!screen.with(|view, _| view.highlight.has_bar()), "nothing got highlighted");

        // Nothing written, nothing added.
        screen.press("cmd-enter");
        settle(&mut screen).await;
        assert!(quotes(&mut screen).is_empty());
        write(&mut screen, "Keep this name");
        screen.press("cmd-enter");
        settle(&mut screen).await;
        assert_eq!(range(&mut screen), None);
        let added = quotes(&mut screen);
        assert_eq!(added.len(), 1);
        let comment = LineComment::read(&added[0]).expect("a comment");
        assert_eq!(comment.path, "src/a.rs", "named from the chat's folder");
        assert_eq!(comment.text, "Keep this name");
        assert!(comment.lines.is_some_and(|(first, _)| first >= 8));
        assert!(!comment.code.is_empty());
        // The next one starts empty.
        assert!(screen.with(|view, _| !view.commenting.offered().ready));
    });
}

#[test]
fn escape_leaves_the_message_as_it_was() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = open(app).await;
        let at = press_plus(&mut screen).await;
        screen.let_go(at);
        settle(&mut screen).await;
        write(&mut screen, "Never mind");
        screen.press("escape");
        settle(&mut screen).await;
        assert_eq!(range(&mut screen), None);
        assert!(quotes(&mut screen).is_empty());
    });
}
