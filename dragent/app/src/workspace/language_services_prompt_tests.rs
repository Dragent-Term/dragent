//! The Language Servers panel opens by itself until it is closed once, in a
//! real workspace view with a private home.

use std::sync::atomic::Ordering;
use std::time::Duration;

use warpui::{App, TypedActionView, UpdateView};
use warpui_core::r#async::Timer;

use super::action::WorkspaceAction;
use super::language_services_prompt::{marker, CLOSED};
use super::review_tabs_tests::{open, until};

#[test]
fn a_closed_panel_stays_closed_until_its_button_is_clicked() {
    super::pane_focus_tests::run_isolated(
        "workspace::language_services_prompt_tests::isolated_closed_panel",
        "the panel never settled",
    );
}

#[test]
#[ignore = "launched by a_closed_panel_stays_closed_until_its_button_is_clicked in a private DRAGENT_HOME"]
fn isolated_closed_panel() {
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        let root = dragent_paths::home().join("project");
        std::fs::create_dir_all(&root).unwrap();
        let workspace = open(&mut app, &root);
        let toggle = WorkspaceAction::ToggleLanguageServicesPanel;

        // A server is missing: it shows itself, the first time.
        workspace.update(&mut app, |view, ctx| view.offer_language_services(ctx));
        until(&mut app, &workspace, "the panel shows", |view, _| view.language_services_open).await;
        workspace.update(&mut app, |view, ctx| view.handle_action(&toggle, ctx));
        for _ in 0..200 {
            if marker().exists() {
                break;
            }
            Timer::after(Duration::from_millis(10)).await;
        }
        assert!(marker().exists());

        // Now, and after a restart, another missing server leaves it shut.
        for restarted in [false, true] {
            if restarted {
                CLOSED.store(false, Ordering::Relaxed);
            }
            workspace.update(&mut app, |view, ctx| view.offer_language_services(ctx));
            Timer::after(Duration::from_millis(300)).await;
            workspace.update(&mut app, |view, _| assert!(!view.language_services_open));
        }
        assert!(CLOSED.load(Ordering::Relaxed), "read back from the file");

        // The button still opens and hides it.
        for open in [true, false] {
            workspace.update(&mut app, |view, ctx| {
                view.handle_action(&toggle, ctx);
                assert_eq!(view.language_services_open, open);
            });
        }
    });
}
