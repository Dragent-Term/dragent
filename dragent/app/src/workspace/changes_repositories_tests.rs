//! The Changes column of a workspace holding several repositories, driven
//! through the real actions in a private home.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use warpui::platform::WindowStyle;
use warpui::{App, AppContext, TypedActionView, UpdateModel, UpdateView, ViewContext, ViewHandle};

use super::action::WorkspaceAction;
use super::environment_panel::EnvironmentPage;
use super::pane::WorkspacePane;
use super::view::{PaneTab, WorkspaceView};
use crate::git_status::GitOperation;
use crate::realtime::manager::SessionManager;
use crate::terminal::TerminalView;

/// The changed file `web` and `mobile` share.
const SHARED: &str = "src/main.ts";

#[test]
fn every_repository_is_listed_and_the_first_with_changes_is_active() {
    run("isolated_every_repository_is_listed_and_the_first_with_changes_is_active");
}

#[test]
fn staging_acts_in_the_named_repository_only() {
    run("isolated_staging_acts_in_the_named_repository_only");
}

#[test]
fn a_discard_armed_in_one_repository_never_fires_in_another() {
    run("isolated_a_discard_armed_in_one_repository_never_fires_in_another");
}

#[test]
fn each_repository_keeps_its_commit_message() {
    run("isolated_each_repository_keeps_its_commit_message");
}

#[test]
fn an_edit_shows_in_a_repository_that_is_not_active() {
    run("isolated_an_edit_shows_in_a_repository_that_is_not_active");
}

#[test]
fn a_single_repository_has_no_list() {
    run("isolated_a_single_repository_has_no_list");
}

fn run(name: &str) {
    let sandbox = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("workspace::changes_repositories_tests::{name}"),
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

fn git(root: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?} {output:?}");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn staged(root: &Path) -> String {
    git(root, &["diff", "--cached", "--name-only"])
}

fn commits(root: &Path) -> String {
    git(root, &["rev-list", "--count", "HEAD"])
}

/// Empty for the moment git takes to put the file back.
fn text(root: &Path) -> String {
    std::fs::read_to_string(root.join(SHARED)).unwrap_or_default()
}

/// `shop/api` (clean), `shop/web` and `shop/mobile` (one edited file each),
/// saved as the project's members in that order.
fn shop() -> PathBuf {
    let shop = dragent_paths::home().canonicalize().unwrap().join("shop");
    let mut members = Vec::new();
    for name in ["api", "web", "mobile"] {
        let repo = shop.join(name);
        std::fs::create_dir_all(repo.join("src")).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        // The app commits here too, without the person's own settings.
        git(&repo, &["config", "user.name", "Test"]);
        git(&repo, &["config", "user.email", "test@example.com"]);
        git(&repo, &["config", "commit.gpgsign", "false"]);
        std::fs::write(repo.join(SHARED), format!("{name}\nold\n")).unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-qm", "first"]);
        if name != "api" {
            std::fs::write(repo.join(SHARED), format!("{name}\nnew\n")).unwrap();
        }
        members.push(crate::settings::project_members::member_at_path(&repo).unwrap());
    }
    crate::settings::RepoSettingsStore::mutate(&shop, |settings| settings.members = members);
    shop
}

fn open(app: &mut App, root: &Path) -> ViewHandle<WorkspaceView> {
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
        view.environment_page = EnvironmentPage::Files;
        view.sync_folder_git_model(ctx);
    });
    workspace
}

/// Wait for `ready`, letting background work land.
async fn until(
    app: &mut App,
    workspace: &ViewHandle<WorkspaceView>,
    what: &str,
    ready: impl Fn(&WorkspaceView, &AppContext) -> bool,
) {
    let started = Instant::now();
    while !workspace.read(app, |view, ctx| ready(view, ctx)) {
        assert!(started.elapsed() < Duration::from_secs(20), "never: {what}");
        pause(20).await;
    }
}

async fn pause(millis: u64) {
    warpui::r#async::Timer::after(Duration::from_millis(millis)).await;
}

/// The three repositories' own statuses have been read, and the column has
/// settled on `web`.
async fn arrived(app: &mut App, workspace: &ViewHandle<WorkspaceView>, shop: &Path) {
    for name in ["api", "web", "mobile"] {
        until(app, workspace, name, |view, ctx| {
            changed(view, ctx, name).is_some()
        })
        .await;
    }
    until(app, workspace, "web is active", |view, _| {
        active(view, shop) == "web"
    })
    .await;
}

/// The files `name`'s own model reports, as `index work path`.
fn changed(view: &WorkspaceView, ctx: &AppContext, name: &str) -> Option<Vec<String>> {
    let repository = view
        .changes_repositories()
        .into_iter()
        .find(|repository| repository.name == name)?;
    repository.model.read(ctx, |model, _| {
        model.status.as_ref().map(|status| {
            status
                .entries
                .iter()
                .map(|entry| format!("{}{} {}", entry.index, entry.work, entry.rel_path))
                .collect()
        })
    })
}

/// The name of the repository the commit box commits to.
fn active(view: &WorkspaceView, shop: &Path) -> String {
    let root = view.changes_shown_root().unwrap();
    root.strip_prefix(shop)
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn within(repo: PathBuf, action: WorkspaceAction) -> WorkspaceAction {
    WorkspaceAction::InGitRepository {
        repo,
        action: Box::new(action),
    }
}

fn message(view: &WorkspaceView, ctx: &AppContext) -> String {
    view.project_sidebar_view.read(ctx, |sidebar, ctx| {
        sidebar
            .git_commit_editor
            .read(ctx, |editor, _| editor.get_text().to_string())
    })
}

fn type_message(view: &WorkspaceView, text: &str, ctx: &mut ViewContext<WorkspaceView>) {
    let editor = view
        .project_sidebar_view
        .read(ctx, |sidebar, _| sidebar.git_commit_editor.clone());
    ctx.update_view(&editor, |editor, ctx| editor.set_text(text, ctx));
}

#[test]
#[ignore = "launched by every_repository_is_listed_and_the_first_with_changes_is_active in a private DRAGENT_HOME"]
fn isolated_every_repository_is_listed_and_the_first_with_changes_is_active() {
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        let shop = shop();
        let workspace = open(&mut app, &shop);
        arrived(&mut app, &workspace, &shop).await;
        workspace.read(&app, |view, ctx| {
            let listed: Vec<_> = view
                .changes_repositories()
                .into_iter()
                .map(|repository| (repository.name, repository.root))
                .collect();
            let expected = ["api", "web", "mobile"].map(|name| (name.to_string(), shop.join(name)));
            assert_eq!(listed, expected);
            let edited = vec![format!(" M {SHARED}")];
            assert_eq!(changed(view, ctx, "api"), Some(Vec::new()));
            assert_eq!(changed(view, ctx, "web"), Some(edited.clone()));
            assert_eq!(changed(view, ctx, "mobile"), Some(edited));
            for repository in view.changes_repositories() {
                repository
                    .model
                    .read(ctx, |model, _| assert_eq!(model.cwd, repository.root));
            }
            assert_eq!(
                view.environment_page,
                EnvironmentPage::Files,
                "arriving moved the sidebar to another page"
            );
        });

        // The clean repository the person picks stays, whatever changes.
        workspace.update(&mut app, |view, ctx| {
            let repo = shop.join("api");
            view.handle_action(&WorkspaceAction::FocusChangesRepository { repo }, ctx);
            assert_eq!(active(view, &shop), "api");
        });
        std::fs::write(shop.join("web/src/more.ts"), "more\n").unwrap();
        workspace.update(&mut app, |view, ctx| {
            for repository in view.changes_repositories() {
                ctx.update_model(&repository.model, |model, model_ctx| {
                    model.refresh_bypass_throttle(repository.root.clone(), model_ctx)
                });
            }
        });
        until(&mut app, &workspace, "web's second change", |view, ctx| {
            changed(view, ctx, "web").is_some_and(|files| files.len() == 2)
        })
        .await;
        workspace.update(&mut app, |view, ctx| view.sync_folder_git_model(ctx));
        pause(300).await;
        workspace.read(&app, |view, _| assert_eq!(active(view, &shop), "api"));
    });
}

#[test]
#[ignore = "launched by staging_acts_in_the_named_repository_only in a private DRAGENT_HOME"]
fn isolated_staging_acts_in_the_named_repository_only() {
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        let shop = shop();
        let workspace = open(&mut app, &shop);
        arrived(&mut app, &workspace, &shop).await;
        workspace.update(&mut app, |view, ctx| {
            let stage = WorkspaceAction::StageGitFile {
                rel_path: SHARED.into(),
            };
            view.handle_action(&within(shop.join("mobile"), stage), ctx);
            assert_eq!(active(view, &shop), "mobile");
            assert!(view.right_panel_visible);
            assert!(!view.right_panel_user_closed);
            assert_eq!(view.environment_page, EnvironmentPage::Files);
        });
        until(&mut app, &workspace, "staged in mobile", |view, ctx| {
            changed(view, ctx, "mobile") == Some(vec![format!("M  {SHARED}")])
        })
        .await;
        assert_eq!(staged(&shop.join("mobile")), SHARED);
        assert_eq!(staged(&shop.join("web")), "");
        assert_eq!(staged(&shop.join("api")), "");

        // A closed sidebar stays closed.
        workspace.update(&mut app, |view, ctx| {
            view.right_panel_visible = false;
            view.right_panel_user_closed = true;
            let repo = shop.join("web");
            view.handle_action(&WorkspaceAction::FocusChangesRepository { repo }, ctx);
        });
        pause(100).await;
        workspace.read(&app, |view, _| {
            assert_eq!(active(view, &shop), "web");
            assert!(!view.right_panel_visible);
            assert!(view.right_panel_user_closed);
            assert_eq!(view.environment_page, EnvironmentPage::Files);
        });
    });
}

#[test]
#[ignore = "launched by a_discard_armed_in_one_repository_never_fires_in_another in a private DRAGENT_HOME"]
fn isolated_a_discard_armed_in_one_repository_never_fires_in_another() {
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        let shop = shop();
        let workspace = open(&mut app, &shop);
        arrived(&mut app, &workspace, &shop).await;
        let discard = |repo: &str| {
            let rel_path = SHARED.into();
            within(
                shop.join(repo),
                WorkspaceAction::DiscardGitFile { rel_path },
            )
        };
        workspace.update(&mut app, |view, ctx| {
            for repo in ["web", "mobile"] {
                view.handle_action(&discard(repo), ctx);
                assert!(
                    view.git_panel_state.borrow().armed_discard.is_some(),
                    "the first click in {repo} already discarded"
                );
            }
        });
        // Long enough for a discard that wrongly ran, short of the
        // confirmation expiring.
        pause(700).await;
        assert_eq!(text(&shop.join("web")), "web\nnew\n");
        assert_eq!(text(&shop.join("mobile")), "mobile\nnew\n");

        workspace.update(&mut app, |view, ctx| {
            view.handle_action(&discard("mobile"), ctx)
        });
        until(&mut app, &workspace, "discarded in mobile", |view, ctx| {
            text(&shop.join("mobile")) == "mobile\nold\n"
                && changed(view, ctx, "mobile") == Some(Vec::new())
        })
        .await;
        assert_eq!(text(&shop.join("web")), "web\nnew\n");
    });
}

#[test]
#[ignore = "launched by each_repository_keeps_its_commit_message in a private DRAGENT_HOME"]
fn isolated_each_repository_keeps_its_commit_message() {
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        let shop = shop();
        let (web, mobile) = (shop.join("web"), shop.join("mobile"));
        let workspace = open(&mut app, &shop);
        arrived(&mut app, &workspace, &shop).await;
        let focus = |repo: &Path| WorkspaceAction::FocusChangesRepository {
            repo: repo.to_path_buf(),
        };
        workspace.update(&mut app, |view, ctx| {
            type_message(view, "for web", ctx);
            view.handle_action(&focus(&mobile), ctx);
        });
        workspace.read(&app, |view, ctx| assert_eq!(message(view, ctx), ""));
        workspace.update(&mut app, |view, ctx| {
            type_message(view, "for mobile", ctx);
            view.handle_action(&focus(&web), ctx);
        });
        workspace.read(&app, |view, ctx| assert_eq!(message(view, ctx), "for web"));

        // Both have something staged, so a commit in the wrong one shows.
        for repo in [&web, &mobile] {
            git(repo, &["add", "."]);
        }
        workspace.update(&mut app, |view, ctx| {
            for repository in view.changes_repositories() {
                ctx.update_model(&repository.model, |model, model_ctx| {
                    model.refresh_bypass_throttle(repository.root.clone(), model_ctx)
                });
            }
        });
        for name in ["web", "mobile"] {
            until(&mut app, &workspace, "staged", |view, ctx| {
                changed(view, ctx, name) == Some(vec![format!("M  {SHARED}")])
            })
            .await;
        }

        // The person moves on to mobile while web's commit is running.
        workspace.update(&mut app, |view, ctx| {
            let commit = WorkspaceAction::CommitGitStaged {
                message: "for web".into(),
                push: false,
            };
            view.handle_action(&within(web.clone(), commit), ctx);
            view.handle_action(&focus(&mobile), ctx);
        });
        until(&mut app, &workspace, "web's commit", |view, ctx| {
            commits(&web) == "2"
                && changed(view, ctx, "web") == Some(Vec::new())
                && view.changes_repositories().iter().all(|repository| {
                    repository
                        .model
                        .read(ctx, |model, _| model.operation == GitOperation::Idle)
                })
        })
        .await;
        assert_eq!(git(&web, &["log", "-1", "--format=%s"]), "for web");
        assert_eq!(commits(&mobile), "1");
        assert_eq!(staged(&mobile), SHARED);
        workspace.read(&app, |view, ctx| {
            assert_eq!(active(view, &shop), "mobile");
            assert_eq!(message(view, ctx), "for mobile");
        });

        // What was committed isn't offered again.
        workspace.update(&mut app, |view, ctx| view.handle_action(&focus(&web), ctx));
        workspace.read(&app, |view, ctx| assert_eq!(message(view, ctx), ""));

        // Committing the repository in front empties its box.
        workspace.update(&mut app, |view, ctx| {
            view.handle_action(&focus(&mobile), ctx);
            let commit = WorkspaceAction::CommitGitStaged {
                message: message(view, ctx),
                push: false,
            };
            view.handle_action(&within(mobile.clone(), commit), ctx);
        });
        until(&mut app, &workspace, "mobile's commit", |view, ctx| {
            commits(&mobile) == "2" && message(view, ctx).is_empty()
        })
        .await;
        assert_eq!(git(&mobile, &["log", "-1", "--format=%s"]), "for mobile");
        assert_eq!(commits(&web), "2");
    });
}

#[test]
#[ignore = "launched by an_edit_shows_in_a_repository_that_is_not_active in a private DRAGENT_HOME"]
fn isolated_an_edit_shows_in_a_repository_that_is_not_active() {
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        let shop = shop();
        let workspace = open(&mut app, &shop);
        arrived(&mut app, &workspace, &shop).await;
        workspace.update(&mut app, |view, ctx| {
            let repo = shop.join("mobile");
            view.handle_action(&WorkspaceAction::FocusChangesRepository { repo }, ctx);
        });
        // Written again every second: the first writes may come before the
        // folder is being watched.
        let started = Instant::now();
        let mut written: Option<Instant> = None;
        loop {
            if written.is_none_or(|at| at.elapsed() > Duration::from_secs(1)) {
                let text = format!("{:?}\n", started.elapsed());
                std::fs::write(shop.join("web/src/more.ts"), text).unwrap();
                written = Some(Instant::now());
            }
            let seen = workspace.read(&app, |view, ctx| {
                changed(view, ctx, "web")
                    .is_some_and(|files| files.iter().any(|file| file == "?? src/more.ts"))
            });
            if seen {
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "web's new file never showed"
            );
            pause(20).await;
        }
        workspace.read(&app, |view, ctx| {
            assert_eq!(active(view, &shop), "mobile");
            assert_eq!(
                changed(view, ctx, "mobile"),
                Some(vec![format!(" M {SHARED}")])
            );
            assert_eq!(changed(view, ctx, "api"), Some(Vec::new()));
        });
    });
}

#[test]
#[ignore = "launched by a_single_repository_has_no_list in a private DRAGENT_HOME"]
fn isolated_a_single_repository_has_no_list() {
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        let web = shop().join("web");
        let workspace = open(&mut app, &web);
        pause(300).await;
        workspace.update(&mut app, |view, ctx| view.sync_folder_git_model(ctx));
        workspace.read(&app, |view, _| {
            assert!(view.changes_repositories().is_empty());
            assert!(view.member_git_models.is_empty());
            assert!(view.git_panel_state.borrow().repositories.is_empty());
            assert_eq!(view.changes_shown_root(), Some(web.clone()));
        });
    });
}
