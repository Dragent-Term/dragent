use super::*;

#[test]
fn a_chat_is_marked_like_a_terminal_agent() {
    let stop = |seen_at_ms, failed| AgentStopState {
        stopped_at_ms: 10,
        seen_at_ms,
        failed,
    };
    let marked = |state, working, stop: Option<AgentStopState>| {
        status_of(state, working, "Codex".into(), stop.as_ref())
    };
    let working = WorktreeAgentStatus::Working {
        label: "Codex".into(),
    };
    assert_eq!(marked(ChatState::Working, true, None), working);
    // An earlier finish doesn't hide the turn that runs now.
    assert_eq!(
        marked(ChatState::Starting, true, Some(stop(0, false))),
        working
    );
    assert_eq!(
        marked(ChatState::NeedsYou, true, None),
        WorktreeAgentStatus::Permission
    );
    assert_eq!(
        marked(ChatState::Idle, false, Some(stop(0, false))),
        WorktreeAgentStatus::Review
    );
    assert_eq!(
        marked(ChatState::Interrupted, false, Some(stop(0, true))),
        WorktreeAgentStatus::Failed
    );
    assert_eq!(
        marked(ChatState::Idle, false, Some(stop(11, false))),
        WorktreeAgentStatus::Idle
    );
}

#[test]
fn a_changed_file_is_named_from_the_folder() {
    let folder = Path::new("/work/app");
    assert_eq!(repository_and_path("/work/app/src/main.rs", folder).1, "src/main.rs");
    assert_eq!(repository_and_path("src/main.rs", folder).1, "src/main.rs");
}

/// Opens, restores, finds, recolours and closes chat tabs in a real
/// workspace, in a process and home folder of its own.
#[test]
fn chat_tabs_in_a_workspace() {
    let home = tempfile::tempdir().unwrap();
    let output = home.path().join("test.log");
    let log = std::fs::File::create(&output).unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "workspace::chat_tabs::tests::isolated_chat_tabs",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("DRAGENT_HOME", home.path())
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .spawn()
        .unwrap();
    let started = std::time::Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if started.elapsed() > std::time::Duration::from_secs(60) {
            let _ = child.kill();
            let _ = child.wait();
            panic!(
                "never finished: {}",
                std::fs::read_to_string(&output).unwrap()
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let said = std::fs::read_to_string(output).unwrap();
    assert!(status.success() && said.contains("1 passed"), "{said}");
}

fn working_chat(id: Uuid, folder: &Path, state: ChatState) -> dragent_host::chat::Chat {
    dragent_host::chat::Chat {
        id,
        workspace: None,
        folder: folder.to_path_buf(),
        agent: "codex".into(),
        account: "system".into(),
        session: None,
        title: "Fix the login".into(),
        model: None,
        effort: None,
        access: Default::default(),
        created_at_ms: 0,
        updated_at_ms: 0,
        state,
        waiting: Vec::new(),
        paused: None,
            sign_ins: Vec::new(),
            more: Default::default(),
    }
}

#[test]
#[ignore = "run by chat_tabs_in_a_workspace in a private DRAGENT_HOME"]
fn isolated_chat_tabs() {
    use crate::chat::tab::state::{News, Page};
    use crate::realtime::manager::SessionManager;
    use crate::theme::Theme;
    use warpui::platform::WindowStyle;
    use warpui::App;

    App::test(dragent_assets::DragentAssets, |mut app| async move {
        let root = dragent_paths::home().join("fixture-project");
        std::fs::create_dir_all(&root).unwrap();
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
        let id = Uuid::from_u128(77);
        let address = || Address {
            chat: Some(id),
            agent: "codex".into(),
            reading: Some(crate::chat::tab::Reading {
                row: "you:12".into(),
                top: -40.0,
            }),
            seen: 9,
        };
        let shown = |view: &WorkspaceView, ctx: &ViewContext<WorkspaceView>| {
            view.tabs
                .iter()
                .find(|tab| tab.id == view.active_tab_id)
                .and_then(|tab| match &tab.pane {
                    WorkspacePane::Chat(chat) => Some(chat.clone()),
                    _ => None,
                })
                .map(|chat| (chat.read(ctx, |chat, _| chat.chat_id()), chat))
        };

        let (first, saved) = workspace.update(&mut app, |view, ctx| {
            view.persists_session_snapshot = false;
            view.open_chat(address(), Some(root.clone()), ctx);
            let (open, chat) = shown(view, ctx).expect("the chat's tab is in front");
            assert_eq!(open, Some(id));
            let tab = view.active_tab_id;
            // Another one, then the first again: it comes to the front.
            view.handle_action(&WorkspaceAction::AgentChat(ChatTabAction::New), ctx);
            assert_ne!(view.active_tab_id, tab);
            assert_eq!(shown(view, ctx).unwrap().0, None);
            view.open_chat(address(), Some(root.clone()), ctx);
            assert_eq!(view.active_tab_id, tab);
            assert_eq!(shown(view, ctx).unwrap().0, Some(id));
            let pane = view.tabs[0].pane.clone();
            (chat, WorkspaceView::serialize_tab_pane(&pane, ctx, None))
        });

        // The launch card's chat opens a chat tab, never a terminal, with
        // what the card picked.
        workspace.update(&mut app, |view, ctx| {
            let front = view.active_tab_id;
            let surface = view.active_workspace_tab_id;
            let open = |id: &str| WorkspaceAction::OpenAgentAccountPicker { agent_id: id.into() };
            view.handle_action(&open("codex"), ctx);
            assert!(view.agent_account_picker.is_some());
            view.handle_action(
                &WorkspaceAction::AgentPickerSelectModel { model: Some("gpt-5.4".into()) },
                ctx,
            );
            view.agent_account_picker.as_mut().unwrap().effort = Some("high".into());
            view.handle_action(&WorkspaceAction::AgentPickerLaunch { chat: true }, ctx);
            assert!(view.agent_account_picker.is_none());
            assert_ne!(view.active_tab_id, front);
            let (id, chat) = shown(view, ctx).expect("a chat, not a terminal");
            assert_eq!(id, None);
            chat.read(ctx, |chat, _| {
                assert_eq!(chat.agent(), "codex");
                let set = chat.box_state();
                assert_eq!(set.model.as_deref(), Some("gpt-5.4"));
                assert_eq!(set.effort.as_deref(), Some("high"));
            });
            view.handle_action(
                &WorkspaceAction::SelectWorkspaceTab { workspace_tab_id: surface },
                ctx,
            );
            assert_eq!(view.active_tab_id, front);
        });

        // The saved layout brings back the same chat at the same place.
        workspace.update(&mut app, |view, ctx| {
            let (pane, _) = WorkspaceView::reconstruct_pane(
                &saved,
                &Default::default(),
                &Default::default(),
                view.theme,
                view.ui_font,
                None,
                ctx,
            );
            let WorkspacePane::Chat(restored) = pane else {
                panic!("a chat comes back as a chat");
            };
            assert_eq!(restored.read(ctx, |chat, _| chat.address()), address());
        });

        // A theme change reaches the open chat.
        workspace.update(&mut app, |view, ctx| {
            for (theme, id) in [(Theme::light(), "light"), (Theme::dark(), "dark")] {
                view.apply_theme(theme, id, ctx);
                let shown = first.read(ctx, |chat, _| chat.theme());
                assert_eq!(shown.pane_surface(), theme.pane_surface());
            }
        });

        // Every state draws, wide and narrow.
        let presenter = app.presenter(window).unwrap();
        for state in [
            ChatState::Idle,
            ChatState::NotInstalled,
            ChatState::NeedsSignIn,
            ChatState::NeedsYou,
        ] {
            app.update(|ctx| {
                first.update(ctx, |chat, ctx| {
                    chat.hear_news(News::Loaded(Page::new("codex", Vec::new(), false)), ctx);
                    chat.hear_news(News::Chat(working_chat(id, &root, state.clone())), ctx);
                });
            });
            for width in [1400.0, 700.0] {
                app.update(|ctx| {
                    let mut presenter = presenter.borrow_mut();
                    presenter.invalidate(
                        warpui_core::WindowInvalidation {
                            updated: [workspace.id(), first.id()].into_iter().collect(),
                            ..Default::default()
                        },
                        ctx,
                    );
                    presenter.build_scene(
                        warpui::geometry::vector::vec2f(width, 900.0),
                        1.0,
                        None,
                        ctx,
                    );
                });
            }
        }

        // The card offers a terminal once something was said, to every agent
        // that worked in the chat, and draws them.
        workspace.update(&mut app, |view, ctx| {
            assert!(view.move_offer(ctx).is_none());
            let you = dragent_host::chat::Entry {
                seq: 1,
                at_ms: 0,
                turn: 1,
                event: dragent_host::chat::ChatEvent::You {
                    id: Uuid::from_u128(1),
                    text: "Hello".into(),
                    files: Vec::new(),
                    steered: false,
                    from: None,
                },
            };
            first.update(ctx, |chat, ctx| {
                let mut known = working_chat(id, &root, ChatState::Idle);
                known.more.earlier = vec!["claude".into()];
                chat.hear_news(News::Loaded(Page::new("codex", vec![you.into()], false)), ctx);
                chat.hear_news(News::Chat(known), ctx);
            });
            assert!(view.move_offer(ctx).is_some_and(|offer| offer.offers(&["codex", "claude"])));
            view.handle_action(&WorkspaceAction::AgentChat(ChatTabAction::ChooseAgent), ctx);
            assert!(view.chat_tabs.choosing);
        });
        app.update(|ctx| {
            let mut presenter = presenter.borrow_mut();
            let updated = [workspace.id(), first.id()].into_iter().collect();
            let changed = warpui_core::WindowInvalidation { updated, ..Default::default() };
            presenter.invalidate(changed, ctx);
            presenter.build_scene(warpui::geometry::vector::vec2f(1400.0, 900.0), 1.0, None, ctx);
        });

        // The chat and the terminal that went on from it lead to each other
        // while both are open, and that is saved with the tabs.
        workspace.update(&mut app, |view, ctx| {
            let to_terminal = |key: &str| {
                let agent = super::super::action_projects::prompt_agent_for_key(key).unwrap();
                WorkspaceAction::AgentChat(ChatTabAction::ContinueInTerminal(agent))
            };
            let to_chat = WorkspaceAction::AgentChat(ChatTabAction::ContinueInChat);
            let chat_tab = view.active_tab_id;
            let terminal = ctx.add_typed_action_view(|ctx| {
                crate::terminal::TerminalView::new_remote(root.clone(), std::sync::Arc::new(|_| {}), ctx)
            });
            let pane = WorkspacePane::Terminal(terminal);
            pane.set_agent_id(ctx, Some("codex".into()));
            let copy = pane.pane_uuid(ctx);
            let tab_id = view.next_tab_id;
            view.next_tab_id += 1;
            let surface_id = view.register_surface(&pane, ctx);
            view.tabs.push(PaneTab {
                id: tab_id,
                surface_id,
                title: "Codex".into(),
                custom_label: None,
                color: None,
                work_item_id: None,
                project_root: Some(root.clone()),
                hidden_from_sidebar: false,
                pane,
            });
            view.went_on_from(copy, id, ctx);
            assert_eq!(view.copies_to_save(ctx).into_iter().collect::<Vec<_>>(), [(copy, id)]);
            let tabs = view.tabs.len();

            view.handle_action(&to_terminal("codex"), ctx);
            assert_eq!((view.active_tab_id, view.tabs.len()), (tab_id, tabs));
            assert!(!view.chat_tabs.moving, "nothing new is made");
            view.handle_action(&to_chat, ctx);
            assert_eq!((view.active_tab_id, view.tabs.len()), (chat_tab, tabs));
            assert!(!view.chat_tabs.moving);

            // With the chat closed the terminal has nothing to go back to.
            assert_eq!(view.open_chat_behind(copy, ctx), Some(id));
            view.chat_tabs.copies.insert(copy, Uuid::from_u128(404));
            assert_eq!(view.open_chat_behind(copy, ctx), None);
            assert!(view.open_copies_of(id, ctx).is_empty());

            view.close_agent_tab(copy, ctx);
            assert!(view.copies_to_save(ctx).is_empty(), "a closed terminal is forgotten");
            assert_eq!(view.active_tab_id, chat_tab);
        });

        // A chat that took over a tab's conversation is in front, and the
        // tab is gone with the place it had.
        workspace.update(&mut app, |view, ctx| {
            let front = view.active_tab_id;
            let surface = view.active_workspace_tab_id;
            view.handle_action(&WorkspaceAction::AgentChat(ChatTabAction::New), ctx);
            let place = view.active_workspace_tab_id;
            let places = view.workspace_tab_order.len();
            let in_front = |view: &WorkspaceView, ctx: &ViewContext<WorkspaceView>| {
                let tab = view.tabs.iter().find(|tab| tab.id == view.active_tab_id).unwrap();
                tab.pane.pane_uuid(ctx)
            };
            let taken = in_front(view, ctx);
            let new = Uuid::from_u128(78);
            view.chat_took_over(working_chat(new, &root, ChatState::Idle), taken, ctx);
            assert_eq!(shown(view, ctx).unwrap().0, Some(new));
            assert_eq!((view.tabs.len(), view.active_workspace_tab_id), (1, place));

            // Also when the person went to another tab meanwhile.
            let taken = in_front(view, ctx);
            let select = WorkspaceAction::SelectWorkspaceTab { workspace_tab_id: surface };
            view.handle_action(&select, ctx);
            let new = Uuid::from_u128(79);
            view.chat_took_over(working_chat(new, &root, ChatState::Idle), taken, ctx);
            assert_eq!(shown(view, ctx).unwrap().0, Some(new));
            assert_eq!(view.workspace_tab_order.len(), places);
            assert!(!view.workspace_tab_order.contains(&place));
            view.handle_action(
                &WorkspaceAction::SelectWorkspaceTab { workspace_tab_id: surface },
                ctx,
            );
            assert_eq!(view.active_tab_id, front);
        });

        // Working: closing asks, and nothing closes until it is answered.
        workspace.update(&mut app, |_, ctx| {
            first.update(ctx, |chat, ctx| {
                chat.hear_news(News::Chat(working_chat(id, &root, ChatState::Working)), ctx)
            });
        });
        workspace.update(&mut app, |view, ctx| {
            let tab = view.active_tab_id;
            let close = WorkspaceAction::CloseTab { tab_id: tab };
            let asked = |view: &WorkspaceView| view.chat_tabs.asked.is_some();
            let there = |view: &WorkspaceView| view.tabs.iter().any(|open| open.id == tab);
            assert_eq!(
                super::super::worktree_status::pane_agent_status(&view.tabs[0].pane, None, ctx),
                WorktreeAgentStatus::Working {
                    label: "Codex".into()
                }
            );
            view.handle_action(&close, ctx);
            assert!(asked(view) && there(view));
            let answer = |stop| WorkspaceAction::AgentChat(ChatTabAction::AnswerClose { stop });
            view.handle_action(&answer(false), ctx);
            assert!(!asked(view) && there(view));
            view.handle_action(&close, ctx);
            assert!(asked(view));
            view.handle_action(&answer(true), ctx);
            assert!(!there(view));
            assert!(!open_chats().contains(&id));
        });
    });
}
