//! Clicks on what a terminal names, from the press to what they ask for.

use warpui::event::{Event, ModifiersState};
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::{App, UpdateModel, UpdateView, ViewHandle, WindowId};
use warpui_core::presenter::DispatchedActionKind;

use super::actions::TerminalAction;
use super::terminal_flood_tests::{drawn, feed, with_pane, with_scene};
use super::TerminalView;

/// What is opened when the pointer goes down at `from` and up at `to`.
fn click(app: &mut App, window: WindowId, pane: &ViewHandle<TerminalView>, from: Vector2F, to: Vector2F) -> Vec<String> {
    with_scene(app, window, pane, |_| ());
    let presenter = app.presenter(window).unwrap();
    let (modifiers, mut opened) = (ModifiersState::default(), Vec::new());
    for event in [
        Event::MouseMoved { position: from, cmd: false, shift: false, is_synthetic: false },
        Event::LeftMouseDown { position: from, modifiers, click_count: 1, is_first_mouse: false },
        Event::LeftMouseUp { position: to, modifiers },
    ] {
        let result = app.update(|ctx| presenter.borrow_mut().dispatch_event(event, ctx));
        for action in result.actions {
            if let DispatchedActionKind::Typed(action) = action.kind {
                if let Some(TerminalAction::OpenLink { url, .. }) = action.as_any().downcast_ref() {
                    opened.push(url.clone());
                }
            }
        }
    }
    opened
}

#[test]
fn a_click_on_a_file_in_output_opens_it() {
    with_pane(|app, window, pane| {
        pane.update(app, |view, ctx| ctx.update_model(&view.model, |model, ctx| model.begin_command("make".into(), ctx)));
        feed(app, pane, b"make\r\n\x1b]7979;preexec;make\x07src/pay/checkout.ts:12 failed\r\nplain words here\r\n\x1b]7979;precmd;0;/repo\x07");
        pane.update(app, |view, ctx| {
            view.handle_terminal_wakeup(ctx);
            view.rebuild_height_index(ctx);
            view.scroll_to_bottom();
        });
        for _ in 0..3 {
            drawn(app, window, pane);
        }
        let mut hits = Vec::new();
        for y in (0..600).step_by(6) {
            let at = vec2f(60.0, y as f32);
            let opened = click(app, window, pane, at, at);
            if !opened.is_empty() {
                hits.push((at, opened));
            }
        }
        let (at, opened) = hits.first().expect("the file can be clicked").clone();
        assert_eq!(opened, ["src/pay/checkout.ts:12"]);
        assert!(hits.len() <= 4, "only where it is written: {hits:?}");
        assert!(click(app, window, pane, at, at + vec2f(40.0, 0.0)).is_empty(), "a drag selects");
    });
}

/// In a program that fills the screen: an agent's files open with a plain
/// click, an editor that uses the mouse keeps its clicks.
#[test]
fn a_full_screen_program_keeps_the_clicks_it_needs() {
    with_pane(|app, _, pane| {
        feed(app, pane, b"\x1b]7979;precmd;0;/repo\x07\x1b]7979;preexec;claude\x07");
        feed(app, pane, b"\x1b[?1049h\x1b[2J\x1b[Hwrote src/pay/checkout.ts:3\r\n\x1b]8;;file:///a/b.md\x07the notes\x1b]8;;\x07 here");
        pane.update(app, |view, ctx| {
            assert_eq!(view.alt_screen_link_at(0, 10, ctx).as_deref(), Some("src/pay/checkout.ts:3"));
            assert_eq!(view.alt_screen_link_at(1, 4, ctx).as_deref(), Some("file:///a/b.md"));
            assert_eq!(view.alt_screen_link_at(0, 2, ctx), None);
            let (none, cmd) = (ModifiersState::default(), ModifiersState { cmd: true, ..Default::default() });
            view.current_running_command = Some("claude".into());
            assert!(view.alt_click_opens(true, none));
            view.current_running_command = Some("vim".into());
            assert!(!view.alt_click_opens(true, none));
            assert!(view.alt_click_opens(true, cmd));
            assert!(view.alt_click_opens(false, none), "one that doesn't use the mouse");
        });
    });
}
