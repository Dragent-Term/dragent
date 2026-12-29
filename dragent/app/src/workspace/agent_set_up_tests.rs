use warpui::App;

use super::*;

#[test]
fn the_set_up_opens_over_the_window_and_brings_projects_in() {
    super::super::pane_focus_tests::run_isolated(
        "workspace::agent_set_up::tests::isolated_set_up",
        "the agent set-up did not open or bring projects in",
    );
}

#[test]
#[ignore = "launched by the_set_up_opens_over_the_window_and_brings_projects_in in a private DRAGENT_HOME"]
fn isolated_set_up() {
    // Nothing here may find, start or sign in a real agent.
    std::env::set_var("ZDOTDIR", dragent_paths::home());
    std::env::set_var("HOME", dragent_paths::home());
    std::env::set_var("PATH", "/usr/bin:/bin");
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        let app = &mut app;
        let (_, workspace, _) = super::super::dock_fit_tests::open_workspace(app);
        workspace.update(app, |view, ctx| {
            assert!(!view.agent_set_up.is_open());
            view.set_up_agent(None, ctx);
            assert!(view.agent_set_up.is_open() && view.agent_set_up.shown().is_some());
            view.on_set_up(&SetupEvent::Close, ctx);
            assert!(!view.agent_set_up.is_open());
            // One that only signs in inside a terminal isn't promised here.
            assert!(!view.set_up_for_chat("cline", ctx) && !view.agent_set_up.is_open());
        });

        let made = |name: &str| {
            let root = dragent_paths::home().join("code").join(name);
            std::fs::create_dir_all(root.join(".git")).unwrap();
            root.canonicalize().unwrap()
        };
        let (shop, site) = (made("shop"), made("site"));
        let gone = dragent_paths::home().join("gone");
        workspace.update(app, |view, ctx| view.bring_in_projects(vec![shop.clone(), gone.clone(), site.clone()], ctx));
        workspace.read(app, |view, _| {
            assert!(view.open_project_roots.contains(&shop) && view.open_project_roots.contains(&site));
            assert!(!view.open_project_roots.contains(&gone));
            assert_eq!(view.selected_project_root.as_ref(), Some(&shop));
            // Nothing asks about them again.
            assert!(view.pending_workspace_trust.is_none() && view.pending_git_init_root.is_none());
            assert!(view.workspace_trust.is_trusted(&site));
        });
    });
}
