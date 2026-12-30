//! Project actions through the real workspace view: a finished agent turn
//! settles its hooks once, and a dynamic `script.<id>.run` binding dispatches
//! its action. Runs in an isolated process with a private Dragent home and
//! HOME.

use super::view::WorkspaceView;
use crate::realtime::manager::SessionManager;
use std::path::Path;
use warpui::platform::WindowStyle;
use warpui::{App, TypedActionView, UpdateView};

#[test]
fn project_actions_settle_and_bind() {
    let sandbox = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "workspace::project_action_tests::isolated_project_actions_settle_and_bind",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("DRAGENT_HOME", sandbox.path())
        .env("HOME", sandbox.path())
        .env("DRAGENT_INDEX_DISABLE", "1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn write_project_config(root: &Path) {
    let dir = root.join(".dragent");
    std::fs::create_dir_all(&dir).unwrap();
    // run-by-default: automatic runs (settle) need no content approval.
    std::fs::write(
        dir.join("workspace.json"),
        r#"{"version":1,"setup_policy":"run-by-default","actions":[
            {"id":"settle","name":"Settle","command":"true","run_on_settle":true},
            {"id":"bound","name":"Bound","command":"true"}
        ]}"#,
    )
    .unwrap();
}

#[test]
#[ignore = "launched by project_actions_settle_and_bind in a private DRAGENT_HOME"]
fn isolated_project_actions_settle_and_bind() {
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        let home = dragent_paths::home();
        let root = home.join("project");
        std::fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        write_project_config(&root);

        app.update(|ctx| {
            ctx.add_singleton_model(crate::auth::AuthManager::preview);
            ctx.add_singleton_model(crate::settings::AccountStore::new);
            ctx.add_singleton_model(crate::settings::OrgStore::new);
            ctx.add_singleton_model(crate::organisation_context::OrganisationContext::preview);
            ctx.add_singleton_model(crate::settings::machines_store::MachinesStore::preview);
            ctx.add_singleton_model(crate::automations::AutomationRuntime::preview);
            ctx.add_singleton_model(crate::cli::inbox::CliInbox::preview);
            ctx.add_singleton_model(|_| SessionManager {
                session: None,
                forwards: Vec::new(),
                forward_error: None,
                forward_busy: false,
                #[cfg(not(target_family = "wasm"))]
                _forward_tunnel: None,
                idle_epoch: 0,
                share_busy: None,
                viewer_theme_id: None,
            });
        });
        let (window, workspace) = app.add_window(WindowStyle::NotStealFocus, |ctx| {
            WorkspaceView::build_prepared(
                ctx,
                true,
                (None, dragent_persistence::WriterHandles::noop()),
            )
        });
        let pane = workspace.update(&mut app, |view, ctx| {
            view.persists_session_snapshot = false;
            let tab = view.create_tab_with_cwd_focus(
                ctx,
                None,
                None,
                root.clone(),
                Some(root.clone()),
                false,
            );
            view.active_tab_id = tab.id;
            view.active_pane_id = Some(tab.pane.id());
            view.active_workspace_tab_id = tab.id;
            view.tabs = vec![tab];
            view.workspaces.clear();
            view.reconcile_workspace_ownership();
            view.tabs[0].pane.pane_uuid(ctx)
        });

        // A provider hook reports the turn finished (the sidebar poll's
        // event): the run_on_settle action gets its terminal exactly once.
        let finish = super::action::WorkspaceAction::AgentTurnSettled { pane, at_ms: 1_000 };
        workspace.update(&mut app, |view, ctx| view.handle_action(&finish, ctx));
        let runs = workspace.read(&app, |view, _| view.project_action_runs.clone());
        assert_eq!(runs.len(), 1, "{runs:?}");
        assert!(runs.contains_key(&(root.clone(), "settle".to_string())));
        // Its visible terminal exists (the run entry is only written after
        // the tab is created).
        let settle_tabs = |app: &App| {
            workspace.read(app, |view, _| {
                view.tabs
                    .iter()
                    .chain(
                        view.parked_workspace_tabs
                            .iter()
                            .flat_map(|surface| surface.panes.iter()),
                    )
                    .filter(|tab| tab.custom_label.as_deref() == Some("Settle"))
                    .count()
            })
        };
        assert_eq!(settle_tabs(&app), 1);

        // The same finished turn reported again (another completion path
        // for the same pane) must not run the hooks a second time.
        let tabs_before = workspace.read(&app, |view, _| {
            view.tabs.len()
                + view
                    .parked_workspace_tabs
                    .iter()
                    .map(|surface| surface.panes.len())
                    .sum::<usize>()
        });
        workspace.update(&mut app, |view, ctx| view.handle_action(&finish, ctx));
        assert_eq!(
            workspace.read(&app, |view, _| view.project_action_runs.len()),
            1
        );
        assert_eq!(
            workspace.read(&app, |view, _| {
                view.tabs.len()
                    + view
                        .parked_workspace_tabs
                        .iter()
                        .map(|surface| surface.panes.len())
                        .sum::<usize>()
            }),
            tabs_before
        );
        assert_eq!(settle_tabs(&app), 1);

        // The action's dynamic command binds and dispatches through the
        // real keymap to the workspace's run handler.
        app.update(|ctx| {
            super::bindings::register_script_bindings(ctx, &["bound".to_string()]);
            ctx.set_custom_trigger(
                "script.bound.run".to_string(),
                warpui::keymap::Trigger::Keystrokes(vec![warpui::keymap::Keystroke::parse(
                    "ctrl-alt-shift-Y",
                )
                .unwrap()]),
            );
        });
        let chord = warpui::keymap::Keystroke::parse("ctrl-alt-shift-Y").unwrap();
        let handled = app
            .dispatch_keystroke(window, &[workspace.id()], &chord, false)
            .unwrap();
        assert!(handled, "the action's chord wasn't matched");
        assert!(
            workspace.read(&app, |view, _| view
                .project_action_runs
                .contains_key(&(root.clone(), "bound".to_string()))),
            "the bound chord didn't run the action"
        );
        assert!(
            workspace.read(&app, |view, _| {
                view.tabs
                    .iter()
                    .chain(
                        view.parked_workspace_tabs
                            .iter()
                            .flat_map(|surface| surface.panes.iter()),
                    )
                    .any(|tab| tab.custom_label.as_deref() == Some("Bound"))
            }),
            "the bound action's terminal wasn't created"
        );

        // Each script's row opens its own terminal, from another tab of the
        // workspace too.
        workspace.update(&mut app, |view, ctx| {
            let terminals = |view: &WorkspaceView| -> Vec<usize> {
                let rows = view.project_action_rows(&root);
                rows.iter().filter_map(|row| row.terminal).collect()
            };
            let open = terminals(view);
            assert_eq!(open.len(), 2);
            assert_ne!(open[0], open[1]);
            view.handle_action(&super::action::WorkspaceAction::NewWorkspaceTab, ctx);
            assert!(open.iter().all(|tab| view.tabs.iter().all(|t| t.id != *tab)));
            for tab_id in [open[0], open[1], open[0]] {
                view.handle_action(&super::action::WorkspaceAction::SelectTab { tab_id }, ctx);
                assert_eq!(view.active_tab_id, tab_id);
                assert!(view.tabs.iter().any(|tab| tab.id == tab_id));
            }
            assert_eq!(terminals(view), open);

            // A closed terminal has nothing to open.
            view.project_action_runs.values_mut().for_each(|run| run.tab_id = usize::MAX);
            assert!(terminals(view).is_empty());

            // The setup card opens its run's terminal the same way, while it
            // runs and once it has finished.
            assert_eq!(view.setup_terminal_tab(), None);
            let config = super::workspace_setup::effective_config(&root).expect("the workspace has a config");
            view.start_setup_run(root.clone(), root.clone(), String::new(), config, ctx);
            let setup = view.setup_running_tab.expect("setup has a terminal");
            view.handle_action(&super::action::WorkspaceAction::NewWorkspaceTab, ctx);
            assert_ne!(view.active_tab_id, setup);
            view.on_project_action_block_completed(setup, "setup", Some(0), ctx);
            assert_eq!(view.setup_running_tab, None);
            let tab_id = view.setup_terminal_tab().expect("a finished setup keeps its terminal");
            assert_eq!(tab_id, setup);
            assert_eq!(view.left_panel_view.read(ctx, |panel, _| panel.setup_terminal), Some(setup));
            view.handle_action(&super::action::WorkspaceAction::SelectTab { tab_id }, ctx);
            assert_eq!(view.active_tab_id, setup);
            view.setup_tabs.values_mut().for_each(|tab| *tab = usize::MAX);
            assert_eq!(view.setup_terminal_tab(), None);
        });
    });
}
