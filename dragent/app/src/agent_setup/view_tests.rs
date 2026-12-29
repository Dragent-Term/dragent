use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use warpui::platform::WindowStyle;
use warpui::App;

use super::*;

#[derive(Debug, PartialEq)]
enum Heard {
    Ready(PromptAgent),
    BringIn(Vec<PathBuf>),
    Next,
    Back,
}

fn with(scene: &'static str, test: impl FnOnce(&mut App, ViewHandle<AgentSetupView>, Arc<Mutex<Vec<Heard>>>) + 'static) {
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        let app = &mut app;
        let (_, view) = app.add_window(WindowStyle::NotStealFocus, move |ctx| AgentSetupView::posed(scene, Theme::default(), ctx));
        let heard: Arc<Mutex<Vec<Heard>>> = Arc::default();
        let hears = heard.clone();
        app.update(|ctx| {
            ctx.subscribe_to_view(&view, move |_, event, _| {
                hears.lock().unwrap().push(match event {
                    SetupEvent::Ready(agent) => Heard::Ready(*agent),
                    SetupEvent::BringIn(projects) => Heard::BringIn(projects.clone()),
                    SetupEvent::Next => Heard::Next,
                    _ => Heard::Back,
                });
            });
        });
        test(app, view, heard);
    });
}

fn press(app: &mut App, view: &ViewHandle<AgentSetupView>, action: SetupAction) {
    view.update(app, |view, ctx| view.handle_action(&action, ctx));
}

#[test]
fn the_welcome_goes_from_the_agent_to_the_projects_and_on() {
    with("start", |app, view, heard| {
        view.read(app, |view, _| {
            assert_eq!(view.listed(), offers::FIRST);
            assert!(!view.some_ready() && view.has_projects());
        });
        press(app, &view, SetupAction::Next);
        view.read(app, |view, _| assert_eq!(view.page, Page::Projects));
        press(app, &view, SetupAction::Back);
        view.read(app, |view, _| assert_eq!(view.page, Page::Agents));
        press(app, &view, SetupAction::Next);
        press(app, &view, SetupAction::Next);
        press(app, &view, SetupAction::Back);
        press(app, &view, SetupAction::Back);
        assert_eq!(*heard.lock().unwrap(), [Heard::Next, Heard::Back]);
    });
}

#[test]
fn projects_in_use_are_ticked_and_come_in_newest_first() {
    with("projects", |app, view, heard| {
        let home = dirs::home_dir().unwrap();
        press(app, &view, SetupAction::Toggle(home.join("code/website")));
        press(app, &view, SetupAction::Toggle(home.join("code/old-game")));
        // Found again, what was ticked stays as it is.
        view.update(app, |view, ctx| {
            let again = view.projects.clone().unwrap();
            view.found_projects(again, ctx);
        });
        press(app, &view, SetupAction::BringIn);
        let wanted = ["code/shop", "work/reports", "code/old-game"].map(|path| home.join(path));
        assert_eq!(*heard.lock().unwrap(), [Heard::BringIn(wanted.to_vec())]);
    });
}

#[test]
fn one_set_up_here_is_told_of_once_it_is_ready() {
    with("working", |app, view, heard| {
        // Codex was installing; Antigravity could be used before.
        view.update(app, |view, ctx| {
            view.engine = Engine::still([(PromptAgent::Codex, Stage::Ready), (PromptAgent::Antigravity, Stage::Ready)]);
            view.heard(ctx);
            view.heard(ctx);
        });
        assert_eq!(*heard.lock().unwrap(), [Heard::Ready(PromptAgent::Codex)]);
    });
}

#[test]
fn opened_for_one_agent_it_shows_that_one_alone() {
    with("code", |app, view, _| {
        view.read(app, |view, _| assert_eq!(view.listed(), [PromptAgent::Copilot]));
        press(app, &view, SetupAction::More);
        view.read(app, |view, _| {
            let listed = view.listed();
            assert_eq!(listed[0], PromptAgent::Copilot);
            assert_eq!(listed.iter().filter(|agent| **agent == PromptAgent::Copilot).count(), 1);
            assert!(listed.contains(&PromptAgent::Cline));
        });
    });
}
