//! The full screen button after an install, in the real workspace.

use std::time::{Duration, Instant};

use warpui::r#async::Timer;
use warpui::{App, ViewHandle};

use super::installs::{InstallAct, What};
use super::view::WorkspaceView;
use super::PromptAgent;
use crate::autoupdate::NoticeTone;

#[test]
fn an_installed_agent_offers_its_full_screen_setting() {
    super::pane_focus_tests::run_isolated(
        "workspace::full_screen_offer_tests::isolated_offer",
        "the full screen setting was not offered or not added",
    );
}

async fn until(app: &mut App, workspace: &ViewHandle<WorkspaceView>, what: &str, met: impl Fn(&WorkspaceView) -> bool) {
    let started = Instant::now();
    while !workspace.read(app, |view, _| met(view)) {
        let now = workspace.read(app, |view, _| view.update_notice.clone());
        assert!(started.elapsed() < Duration::from_secs(20), "{what}: {now:?}");
        Timer::after(Duration::from_millis(20)).await;
    }
}

#[test]
#[ignore = "launched by an_installed_agent_offers_its_full_screen_setting in a private DRAGENT_HOME"]
fn isolated_offer() {
    let home = dragent_paths::home().join("person");
    std::fs::create_dir_all(home.join(".gemini")).unwrap();
    // Never the person's own settings.
    std::env::set_var("HOME", &home);
    std::env::set_var("ZDOTDIR", &home);
    let settings = home.join(".gemini/settings.json");
    std::fs::write(&settings, "{\n  \"theme\": \"x\"\n}\n").unwrap();
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        let app = &mut app;
        let (_, workspace, _) = super::dock_fit_tests::open_workspace(app);
        let offered = |view: &WorkspaceView| view.update_notice.as_ref()?.button.clone();

        // One that has no such setting offers nothing; Gemini does, once.
        workspace.update(app, |view, ctx| {
            view.offer_full_screen(&What::Agent(PromptAgent::Codex), ctx);
            view.offer_full_screen(&What::Agent(PromptAgent::Gemini), ctx);
        });
        until(app, &workspace, "it is offered", |view| offered(view).is_some()).await;
        let act = workspace.read(app, |view, _| offered(view).unwrap().act);
        assert_eq!(act, InstallAct::FullScreen { agent: "gemini".into(), machine: None });

        workspace.update(app, |view, ctx| view.on_install_act(&act, ctx));
        until(app, &workspace, "it says so", |view| {
            view.update_notice.as_ref().is_some_and(|notice| notice.button.is_none() && notice.tone == NoticeTone::Good)
        })
        .await;
        let text = std::fs::read_to_string(&settings).unwrap();
        assert_eq!(text, "{\n  \"theme\": \"x\",\n  \"ui\": {\n    \"useAlternateBuffer\": true\n  }\n}\n");

        // It is on: nothing left to offer.
        workspace.update(app, |view, ctx| {
            view.dismiss_update_notice(ctx);
            view.offer_full_screen(&What::Agent(PromptAgent::Gemini), ctx);
        });
        Timer::after(Duration::from_millis(500)).await;
        assert!(workspace.read(app, |view, _| view.update_notice.is_none()));
    });
}
