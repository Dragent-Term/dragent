use super::steps::{to_show, Place, Step, ASK_AGENT, ASK_BOX_STEP, CHAT_OR_TERMINAL, STEPS};
use super::*;

fn ids(place: Place, settings: &UiSettings) -> Vec<&'static str> {
    to_show(place, |step| seen(settings, step), |_| true)
        .into_iter()
        .map(|step| step.id)
        .collect()
}

#[test]
fn a_new_person_is_shown_every_step() {
    let settings = UiSettings::default();
    let shown: usize = [Place::Creation, Place::LaunchCard, Place::Workspace]
        .into_iter()
        .map(|place| ids(place, &settings).len())
        .sum();
    assert_eq!(shown, STEPS.len());
}

#[test]
fn someone_who_took_the_first_tour_gets_only_what_was_added() {
    let settings: UiSettings = UiSettings {
        app_tour_seen: true,
        ..Default::default()
    };
    assert_eq!(
        ids(Place::Creation, &settings),
        [
            "project",
            "agent",
            CHAT_OR_TERMINAL,
            "access",
            "own-copy",
            "team",
            "chats",
            "chat-project"
        ]
    );
    assert_eq!(
        ids(Place::Workspace, &settings),
        [
            "chats",
            "chat-project",
            ASK_AGENT,
            ASK_BOX_STEP,
            "agent-row",
            "usage"
        ]
    );
}

#[test]
fn chat_or_terminal_is_explained_once_wherever_it_comes_up_first() {
    let settings = UiSettings {
        tour_steps_seen: vec![CHAT_OR_TERMINAL.into()],
        ..Default::default()
    };
    assert!(ids(Place::LaunchCard, &settings).is_empty());
    assert!(!ids(Place::Creation, &settings).contains(&CHAT_OR_TERMINAL));
}

#[test]
fn a_step_with_nothing_to_point_at_waits() {
    let nothing_on_screen = to_show(
        Place::Workspace,
        |_| false,
        |step: &Step| step.id != "sidebar",
    );
    assert!(nothing_on_screen.iter().all(|step| step.id != "sidebar"));
    assert!(ids(Place::Workspace, &UiSettings::default()).contains(&"sidebar"));
}

#[test]
fn every_step_has_words() {
    for step in STEPS {
        assert!(
            !step.title().is_empty() && !step.body().is_empty(),
            "{}",
            step.id
        );
    }
}

/// The tour in a real workspace window, in a process and home folder of its
/// own: it saves what was seen.
#[test]
fn the_tour_in_a_window() {
    let home = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "workspace::tour::tests::isolated_tour",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("DRAGENT_HOME", home.path())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stdout) + String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && said.contains("1 passed"),
        "{said}"
    );
}

#[test]
#[ignore = "run by the_tour_in_a_window in a private DRAGENT_HOME"]
fn isolated_tour() {
    use crate::realtime::manager::SessionManager;
    use warpui::geometry::vector::vec2f;
    use warpui::platform::WindowStyle;
    use warpui::App;
    use warpui_core::Event;

    App::test(dragent_assets::DragentAssets, |mut app| async move {
        let root = dragent_paths::home().join("fixture-project");
        std::fs::create_dir_all(&root).unwrap();
        UiSettings {
            app_tour_seen: true,
            ..Default::default()
        }
        .save();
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
                _forward_tunnel: None,
                idle_epoch: 0,
                share_busy: None,
                viewer_theme_id: None,
            });
        });
        let fixture = dragent_persistence::PersistedSession {
            session: dragent_persistence::SerializedSession {
                tabs: Vec::new(),
                active_tab_id: 0,
                active_pane_uuid: None,
                chrome: Default::default(),
                layouts: Default::default(),
                document: dragent_persistence::SerializedDocumentSession {
                    root: root.clone(),
                    project_start_visible: true,
                    ..Default::default()
                },
            },
            blocks: Default::default(),
            agent_blocks: Default::default(),
            working_copies: Vec::new(),
            workspace_work_items: Vec::new(),
            workspace_events: Vec::new(),
            canonical_workspace_events: Vec::new(),
        };
        let (window, workspace) = app.add_window(WindowStyle::NotStealFocus, |ctx| {
            WorkspaceView::build_prepared(
                ctx,
                true,
                (Some(fixture), dragent_persistence::WriterHandles::noop()),
            )
        });
        workspace.update(&mut app, |view, _| {
            view.persists_session_snapshot = false;
            view.left_panel_visible = true;
            view.prompt_agent = crate::workspace::PromptAgent::Codex;
        });
        let presenter = app.presenter(window).unwrap();
        // Twice: a menu is placed by the frame before it.
        let draw = |app: &mut App| {
            for _ in 0..2 {
                workspace.update(app, |view, ctx| {
                    ctx.notify();
                    ctx.update_view(&view.left_panel_view, |_, ctx| ctx.notify());
                });
                app.update(|ctx| ctx.simulate_render_frame(window));
            }
        };
        draw(&mut app);
        let on_screen = |id: &str| presenter.borrow().position_cache().get_position(id);
        for step in STEPS.iter().filter(|step| step.place == Place::Creation) {
            assert!(
                step.opens.is_some() || on_screen(step.anchor).is_some(),
                "{}",
                step.id
            );
        }
        // What a click there asks for.
        let press = |app: &mut App, position| {
            let modifiers = Default::default();
            let down = Event::LeftMouseDown {
                position,
                modifiers,
                click_count: 1,
                is_first_mouse: false,
            };
            let up = Event::LeftMouseUp {
                position,
                modifiers,
            };
            app.update(|ctx| {
                let mut presenter = presenter.borrow_mut();
                let mut asked = presenter.dispatch_event(down, ctx).actions;
                asked.extend(presenter.dispatch_event(up, ctx).actions);
                asked
                    .iter()
                    .filter_map(|action| match &action.kind {
                        warpui_core::presenter::DispatchedActionKind::Typed(action) => {
                            action.as_any().downcast_ref::<WorkspaceAction>().cloned()
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            })
        };
        let step = |app: &App| {
            workspace.read(app, |view, _| {
                view.tour.run.as_ref().map(|run| run.step().id)
            })
        };
        workspace.update(&mut app, |view, ctx| {
            view.tour.run = Some(Run {
                place: Place::Creation,
                steps: to_show(Place::Creation, |step| step.first_tour, |_| true),
                index: 0,
                returning: true,
            });
            view.tour_show(ctx);
            view.tour_next(ctx);
            view.tour_next(ctx);
        });
        assert_eq!(step(&app), Some(CHAT_OR_TERMINAL));
        // It opened the agent menu, and points at the switch in it.
        draw(&mut app);
        let switch = on_screen(super::steps::MODE_ROW).expect("the switch");
        // A press on the switch or beside it changes nothing and leaves the
        // menu open.
        for at in [switch.center(), vec2f(4.0, 4.0)] {
            assert!(
                press(&mut app, at).is_empty(),
                "pressed through the tour at {at:?}"
            );
        }
        let next = on_screen(card::NEXT_BUTTON).expect("Next").center();
        let pressed = press(&mut app, next);
        assert!(
            matches!(pressed[..], [WorkspaceAction::TourNext]),
            "{pressed:?}"
        );

        workspace.update(&mut app, |view, ctx| {
            view.tour_next(ctx);
            assert!(view.prompt_menu.is_none(), "the menu closes with its step");
            let settings = UiSettings::load();
            assert_eq!(
                settings.tour_steps_seen,
                ["project", "agent", CHAT_OR_TERMINAL]
            );
            view.tour_back(ctx);
            assert!(view.prompt_menu.is_some());
            // The last step opens the projects a chat can start in.
            while view
                .tour
                .run
                .as_ref()
                .is_some_and(|run| run.step().id != "chat-project")
            {
                view.tour_next(ctx);
            }
        });
        draw(&mut app);
        assert!(on_screen(super::steps::CHAT_PROJECTS).is_some());
        assert!(on_screen(card::NEXT_BUTTON).is_some());
        workspace.update(&mut app, |view, ctx| {
            view.tour_dismiss(ctx);
            assert!(view.tour.run.is_none() && view.prompt_menu.is_none());
            let menu = view
                .left_panel_view
                .read(ctx, |panel, _| panel.chats_state.menu);
            assert_eq!(menu, None);
        });
        let settings = UiSettings::load();
        assert!(ids(Place::Creation, &settings).is_empty());
        assert_eq!(
            ids(Place::Workspace, &settings),
            [ASK_AGENT, ASK_BOX_STEP, "agent-row", "usage"]
        );

        // A prompt half written is left alone; Replay shows it all again.
        workspace.update(&mut app, |view, ctx| {
            view.tour_start(ctx);
            view.prompt_text = "Fix the".into();
            assert!(!view.tour_begin(ctx));
            view.prompt_text.clear();
        });
        let settings = UiSettings::load();
        assert_eq!(ids(Place::Creation, &settings).len(), 9);
    });
}
