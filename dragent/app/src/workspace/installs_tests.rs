//! Installs in the real workspace with a real shell: out of sight, until
//! something asks the person.

use std::time::{Duration, Instant};

use warpui::r#async::Timer;
use warpui::{App, UpdateView, ViewHandle};

use super::installs::{InstallAct, State, What};
use super::view::WorkspaceView;

type Workspace = ViewHandle<WorkspaceView>;

#[test]
fn installs_run_out_of_sight_until_they_ask() {
    super::pane_focus_tests::run_isolated(
        "workspace::installs_tests::isolated_installs",
        "an install did not behave in the background",
    );
}

fn begin(app: &mut App, workspace: &Workspace, agent: &str, command: &str) -> u64 {
    workspace.update(app, |view, ctx| {
        let what = What::Adapter { agent: agent.into() };
        view.begin_install(what, command.into(), None, false, ctx);
        view.installs.list.last().unwrap().id
    })
}

async fn until(app: &mut App, workspace: &Workspace, what: &str, met: impl Fn(&WorkspaceView) -> bool) {
    let started = Instant::now();
    while !workspace.read(app, |view, _| met(view)) {
        let now = workspace.read(app, |view, _| {
            view.installs.list.iter().map(|one| format!("{}: {:?}", one.name(), one.state)).collect::<Vec<_>>()
        });
        assert!(started.elapsed() < Duration::from_secs(20), "{what}: {now:?}");
        Timer::after(Duration::from_millis(20)).await;
    }
}

fn state(view: &WorkspaceView, id: u64) -> Option<State> {
    view.installs.get(id).map(|one| one.state.clone())
}

#[test]
#[ignore = "launched by installs_run_out_of_sight_until_they_ask in a private DRAGENT_HOME"]
fn isolated_installs() {
    // Not the person's own shell setup: it takes seconds a terminal.
    std::env::set_var("ZDOTDIR", dragent_paths::home());
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        let app = &mut app;
        let (window, workspace, terminal) = super::dock_fit_tests::open_workspace(app);
        let folder = dragent_paths::home();
        terminal.update(app, |_, ctx| ctx.focus_self());
        Timer::after(Duration::from_millis(200)).await;
        let focused = app.focused_view_id(window);
        assert!(focused.is_some());

        // It runs with no window, one after the other.
        let go = folder.join("go");
        let made = folder.join("made");
        let first = begin(app, &workspace, "one", &format!("until [ -e {} ]; do sleep 0.1; done; touch {}", go.display(), made.display()));
        let second = begin(app, &workspace, "two", "echo the disk is full; false");
        workspace.read(app, |view, _| {
            assert_eq!(state(view, first), Some(State::Running));
            assert_eq!(state(view, second), Some(State::Waiting));
            assert!(view.prompt_install_terminal.is_none());
            assert!(view.installs.installing("one", None) && !view.installs.installing("one", Some("box")));
        });
        // Asked for again, it isn't started twice.
        begin(app, &workspace, "one", "true");
        assert_eq!(workspace.read(app, |view, _| view.installs.list.len()), 2);
        assert_eq!(app.focused_view_id(window), focused);

        Timer::after(Duration::from_millis(300)).await;
        assert_eq!(app.focused_view_id(window), focused);

        // Looked at and closed again, it goes on.
        workspace.update(app, |view, ctx| view.on_install_act(&InstallAct::Show(first), ctx));
        workspace.update(app, |view, ctx| {
            assert!(view.prompt_install_terminal.is_some());
            view.close_prompt_agent_install(ctx);
            assert!(view.prompt_install_terminal.is_none());
        });
        assert_eq!(workspace.read(app, |view, _| state(view, first)), Some(State::Running));
        std::fs::write(&go, "").unwrap();
        until(app, &workspace, "the first ends", |view| state(view, first).is_none()).await;
        assert!(made.exists());

        // The second had waited; it failed, and says why.
        until(app, &workspace, "the second fails", |view| matches!(state(view, second), Some(State::Failed(_)))).await;
        workspace.update(app, |view, ctx| {
            let Some(State::Failed(why)) = state(view, second) else { unreachable!() };
            assert!(why.contains("the disk is full"), "{why}");
            assert!(view.prompt_install_terminal.is_none());
            assert!(view.update_notice.is_some());
            assert!(!view.installs.installing("two", None));
            view.on_install_act(&InstallAct::Again(second), ctx);
            assert!(view.installs.get(second).is_none());
            assert_eq!(view.installs.list.len(), 1);
        });
        until(app, &workspace, "it fails again", |view| !view.installs.busy()).await;
        workspace.update(app, |view, ctx| {
            let id = view.installs.list[0].id;
            view.on_install_act(&InstallAct::Stop(id), ctx);
            assert!(view.installs.list.is_empty());
        });

        // A question brings its terminal up, without the keyboard.
        // It hands the keyboard on to its input a moment later.
        workspace.update(app, |_, ctx| ctx.focus(&terminal));
        Timer::after(Duration::from_millis(200)).await;
        let focused = app.focused_view_id(window);
        let asking = begin(app, &workspace, "three", "printf 'Password:'; read -r answer; test \"$answer\" = yes");
        until(app, &workspace, "it asks", |view| state(view, asking) == Some(State::Asks)).await;
        assert!(workspace.read(app, |view, _| view.installs.shown == Some(asking) && view.prompt_install_terminal.is_some()));
        assert_eq!(app.focused_view_id(window), focused);
        workspace.update(app, |view, ctx| {
            let terminal = view.prompt_install_terminal.clone().unwrap();
            ctx.update_view(&terminal, |terminal, _| terminal.write_pty_bytes(b"yes\r"));
        });
        until(app, &workspace, "it goes on", |view| view.installs.list.is_empty()).await;
        assert!(workspace.read(app, |view, _| view.prompt_install_terminal.is_none() && view.installs.shown.is_none()));
    });
}
