//! A workspace whose folder holds several repositories and isn't one
//! itself, driven through the real actions in a private home.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use warpui::platform::WindowStyle;
use warpui::{App, ReadModel, TypedActionView, UpdateModel, ViewHandle};

use super::action::WorkspaceAction;
use super::pane::WorkspacePane;
use super::review_tabs::{ReviewKind, ReviewTab};
use super::view::{PaneTab, WorkspaceView};
use super::workspace_repos::WorkspaceRepo;
use crate::git_status::diff_head::GitDiffTarget;
use crate::realtime::manager::SessionManager;
use crate::terminal::TerminalView;

#[test]
fn a_git_tab_keeps_its_repository_and_reads_back() {
    let repo = Some(PathBuf::from("/work/two words/pay 100%"));
    for repo in [None, repo] {
        for kind in [
            ReviewKind::File {
                rel_path: "src/a b.ts".into(),
                staged: true,
            },
            ReviewKind::File {
                rel_path: "src/a b.ts".into(),
                staged: false,
            },
            ReviewKind::AllChanges,
            ReviewKind::Commit {
                sha: "ab12cd3".into(),
            },
        ] {
            let tab = ReviewTab {
                repo: repo.clone(),
                kind,
            };
            assert_eq!(ReviewTab::parse(&tab.path()), Some(tab));
        }
    }
    // Saved by earlier versions, one of them running in French.
    for path in [
        ".git-diff/file/working/src/a.ts",
        ".git-diff/file/En cours/src/a.ts",
    ] {
        assert_eq!(
            ReviewTab::parse(Path::new(path)).unwrap().kind,
            ReviewKind::File {
                rel_path: "src/a.ts".into(),
                staged: false
            }
        );
    }
    assert_eq!(ReviewTab::parse(Path::new("src/a.ts")), None);
}

#[test]
fn several_repositories_show_their_changes() {
    run("isolated_several_repositories_show_their_changes");
}

#[test]
fn a_closed_sidebar_stays_closed() {
    run("isolated_a_closed_sidebar_stays_closed");
}

fn run(name: &str) {
    let sandbox = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("workspace::review_tabs_tests::{name}"),
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("DRAGENT_HOME", sandbox.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

pub(super) fn git(root: &Path, args: &[&str]) {
    let output = std::process::Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(args)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?} {output:?}");
}

/// `shop/api` and `shop/web`, each with one edited `src/main.ts`.
fn shop() -> PathBuf {
    let shop = dragent_paths::home().canonicalize().unwrap().join("shop");
    for name in ["api", "web"] {
        let repo = shop.join(name);
        std::fs::create_dir_all(repo.join("src")).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("src/main.ts"), format!("{name}\nold\n")).unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-qm", "first"]);
        std::fs::write(repo.join("src/main.ts"), format!("{name}\nnew\n")).unwrap();
    }
    shop
}

pub(super) fn open(app: &mut App, root: &Path) -> ViewHandle<WorkspaceView> {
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
    let (_, workspace) = app.add_window(WindowStyle::NotStealFocus, |ctx| {
        WorkspaceView::build_prepared(
            ctx,
            true,
            (None, dragent_persistence::WriterHandles::noop()),
        )
    });
    workspace.update(app, |view, ctx| {
        view.persists_session_snapshot = false;
        view.project_start_visible = false;
        let terminal = ctx.add_typed_action_view(|ctx| {
            TerminalView::new_remote(root.to_path_buf(), Arc::new(|_| {}), ctx)
        });
        let id = view.next_tab_id;
        view.next_tab_id += 1;
        let pane = WorkspacePane::Terminal(terminal.clone());
        let surface_id = view.register_surface(&pane, ctx);
        super::tabs_panes::subscribe_workspace_pane(
            id,
            &pane,
            view.persistence_writer.sender(),
            ctx,
        );
        view.tabs.push(PaneTab {
            id,
            surface_id,
            title: "terminal".into(),
            custom_label: None,
            color: None,
            work_item_id: None,
            project_root: Some(root.to_path_buf()),
            hidden_from_sidebar: false,
            pane,
        });
        view.active_tab_id = id;
        view.active_pane_id = Some(terminal.id());
        view.right_panel_visible = true;
        view.right_panel_user_closed = false;
        let repos = ["api", "web"].map(|name| WorkspaceRepo {
            root: root.join(name),
            name: name.into(),
            is_git: true,
        });
        *view.workspace_repos_cache.borrow_mut() =
            Some((root.to_path_buf(), std::rc::Rc::new(repos.to_vec())));
    });
    workspace
}

/// Wait for `ready`, letting background work land.
pub(super) async fn until(
    app: &mut App,
    workspace: &ViewHandle<WorkspaceView>,
    what: &str,
    ready: impl Fn(&WorkspaceView, &warpui::AppContext) -> bool,
) {
    let started = Instant::now();
    while !workspace.read(app, |view, ctx| ready(view, ctx)) {
        assert!(started.elapsed() < Duration::from_secs(20), "never: {what}");
        warpui::r#async::Timer::after(Duration::from_millis(20)).await;
    }
}

/// The new text of the one file whose changes are shown.
fn shown(view: &WorkspaceView, ctx: &warpui::AppContext) -> Option<String> {
    view.project_sidebar_model.read(ctx, |model, _| {
        model
            .git_file_diff
            .as_ref()
            .map(|diff| diff.new_text.clone())
    })
}

fn file_diff(repo: Option<PathBuf>) -> WorkspaceAction {
    WorkspaceAction::OpenGitDiff {
        repo,
        rel_path: "src/main.ts".into(),
        staged: false,
    }
}

#[test]
#[ignore = "launched by several_repositories_show_their_changes in a private DRAGENT_HOME"]
fn isolated_several_repositories_show_their_changes() {
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        let shop = shop();
        let workspace = open(&mut app, &shop);
        // A plain file is open first, from the workspace folder.
        workspace.update(&mut app, |view, ctx| {
            view.open_document_path("api/src/main.ts".into(), false, ctx)
        });
        for name in ["api", "web"] {
            workspace.update(&mut app, |view, ctx| {
                view.handle_action(&file_diff(Some(shop.join(name))), ctx)
            });
            let text = format!("{name}\nnew\n");
            until(&mut app, &workspace, name, |view, ctx| {
                shown(view, ctx).as_deref() == Some(text.as_str())
            })
            .await;
        }
        workspace.read(&app, |view, ctx| {
            assert_eq!(view.document_open_paths.len(), 3, "one tab each");
            assert_eq!(view.document_owner_root.as_deref(), Some(shop.as_path()));
            assert_eq!(view.open_buffer_root(ctx), shop.join("web"));
            assert_eq!(view.language_root(), Some(shop.join("web")));
        });

        // An edit is saved into the repository it was made in.
        workspace.update(&mut app, |view, ctx| {
            let model = view.project_sidebar_model.clone();
            ctx.update_model(&model, |model, _| {
                model.buffer.as_mut().unwrap().replace_text("web\nedited\n");
            });
            view.save_open_document(false, false, ctx);
        });
        let started = Instant::now();
        while std::fs::read_to_string(shop.join("web/src/main.ts")).unwrap() != "web\nedited\n" {
            assert!(started.elapsed() < Duration::from_secs(20), "never saved");
            warpui::r#async::Timer::after(Duration::from_millis(20)).await;
        }
        assert_eq!(
            std::fs::read_to_string(shop.join("api/src/main.ts")).unwrap(),
            "api\nnew\n"
        );

        // All changes, then going back by the tab itself.
        workspace.update(&mut app, |view, ctx| {
            view.handle_action(
                &WorkspaceAction::OpenGitWorktreeDiff {
                    repo: Some(shop.join("api")),
                },
                ctx,
            )
        });
        until(&mut app, &workspace, "all changes", |view, ctx| {
            view.project_sidebar_model.read(ctx, |model, _| {
                model.git_multi_diff.as_ref().is_some_and(|diff| {
                    diff.files.len() == 1
                        && diff.files[0].change.target == GitDiffTarget::Unstaged
                        && diff.files[0].diff.is_ok()
                })
            })
        })
        .await;
        workspace.update(&mut app, |view, ctx| {
            let web = view.document_open_paths[2].clone();
            view.handle_action(
                &WorkspaceAction::SelectOpenDocument { relative_path: web },
                ctx,
            )
        });
        until(&mut app, &workspace, "web again", |view, ctx| {
            shown(view, ctx).as_deref() == Some("web\nedited\n")
        })
        .await;

        // Without a repository named, the one the Changes column shows.
        workspace.update(&mut app, |view, ctx| {
            view.changes_repo = Some(shop.join("api"));
            view.handle_action(&file_diff(None), ctx)
        });
        until(
            &mut app,
            &workspace,
            "the picked repository",
            |view, ctx| shown(view, ctx).as_deref() == Some("api\nnew\n"),
        )
        .await;

        // Its file opened from there joins the other tabs.
        workspace.update(&mut app, |view, ctx| {
            view.open_document_path_at_root(shop.join("web"), "src/main.ts".into(), false, ctx)
        });
        workspace.read(&app, |view, _| {
            assert_eq!(view.document_open_paths.len(), 5);
            assert_eq!(
                view.document_requested_path.as_deref(),
                Some(Path::new("web/src/main.ts"))
            );
        });

        // Text read from the workspace folder never lands in a
        // repository's file of the same name.
        workspace.update(&mut app, |view, ctx| {
            view.handle_action(&file_diff(Some(shop.join("web"))), ctx)
        });
        until(&mut app, &workspace, "web once more", |view, ctx| {
            shown(view, ctx).as_deref() == Some("web\nedited\n")
        })
        .await;
        workspace.update(&mut app, |view, ctx| {
            let other = super::project_documents::ReadOnlyDocument {
                relative_path: "src/main.ts".into(),
                text: "not this one".into(),
                visual_path: None,
                error: None,
                fingerprint: None,
            };
            ctx.update_model(&view.project_sidebar_model.clone(), |model, model_ctx| {
                assert!(!model.reload_clean_document(&shop, &other, model_ctx));
            });
        });

        // The file list marks changes of every repository.
        workspace.update(&mut app, |view, ctx| {
            let roots = vec![shop.join("api"), shop.join("web")];
            let folder = shop.clone();
            ctx.update_model(&view.project_sidebar_model.clone(), |model, model_ctx| {
                model.refresh_all_cwds(&[folder.clone()], Some(folder), model_ctx);
                model.set_member_repositories(roots, model_ctx);
                model.refresh_git_status(model_ctx);
            });
        });
        until(&mut app, &workspace, "marks", |view, ctx| {
            view.project_sidebar_model.read(ctx, |model, _| {
                ["api/src/main.ts", "web/src/main.ts"]
                    .iter()
                    .all(|path| model.git_changed_paths.contains(Path::new(path)))
            })
        })
        .await;
    });
}

#[test]
#[ignore = "launched by a_closed_sidebar_stays_closed in a private DRAGENT_HOME"]
fn isolated_a_closed_sidebar_stays_closed() {
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        let shop = shop();
        let workspace = open(&mut app, &shop);
        workspace.update(&mut app, |view, ctx| {
            view.handle_action(&file_diff(Some(shop.join("api"))), ctx)
        });
        until(&mut app, &workspace, "the file", |view, ctx| {
            shown(view, ctx).as_deref() == Some("api\nnew\n")
        })
        .await;
        workspace.update(&mut app, |view, ctx| {
            view.handle_action(&WorkspaceAction::ToggleRightPanel, ctx);
            assert!(!view.right_panel_visible);
        });
        let closed = |view: &WorkspaceView| {
            assert!(!view.right_panel_visible, "the sidebar opened by itself");
            assert!(view.right_panel_user_closed);
            assert!(!view.editor_pane_focused, "the keyboard was taken");
        };

        // Git reports a change while that file's tab is in front.
        std::fs::write(shop.join("api/src/main.ts"), "api\nnewer\n").unwrap();
        workspace.update(&mut app, |view, ctx| {
            let WorkspacePane::Terminal(terminal) = view.tabs.last().unwrap().pane.clone() else {
                unreachable!()
            };
            let status = terminal.read(ctx, |terminal, _| terminal.git_repo_status());
            let root = shop.join("api");
            ctx.update_model(&status, |model, model_ctx| {
                model.refresh_bypass_throttle(root, model_ctx)
            });
        });
        until(&mut app, &workspace, "the newer text", |view, ctx| {
            shown(view, ctx).as_deref() == Some("api\nnewer\n")
        })
        .await;
        workspace.read(&app, |view, _| closed(view));

        // Its tab is restored after a visit elsewhere or a restart.
        workspace.update(&mut app, |view, ctx| {
            let tab = view.document_requested_path.clone().unwrap();
            view.restore_saved_document(shop.clone(), tab, ctx);
            closed(view);
            view.restore_saved_document(shop.clone(), "api/src/main.ts".into(), ctx);
            closed(view);
        });

        // An agent that is finished closes the page it had open.
        workspace.update(&mut app, |view, ctx| {
            view.ensure_dock_browser(ctx);
            let page = view.dock_browsers[0].id;
            view.environment_page = super::environment_panel::EnvironmentPage::Browser;
            view.close_dock_browser(page, ctx);
            assert!(view.dock_browsers.is_empty());
            closed(view);
        });

        // Another tab, or another workspace that had its sidebar open.
        workspace.update(&mut app, |view, ctx| {
            let mut state = view.capture_surface_ui();
            state.right_visible = true;
            state.right_closed = false;
            view.apply_surface_ui(&state);
            super::view_tabs::apply_sidebar_visibility(view, ctx);
            closed(view);
        });

        // Asking for a file still opens it.
        workspace.update(&mut app, |view, ctx| {
            view.handle_action(&file_diff(Some(shop.join("web"))), ctx);
            assert!(view.right_panel_visible);
        });
    });
}
