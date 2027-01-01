//! Chats opened from another project, and Home, driven in a private home
//! with real folders.

use std::path::{Path, PathBuf};
use std::time::Duration;

use uuid::Uuid;
use warpui::platform::WindowStyle;
use warpui::{App, AppContext, TypedActionView, ViewHandle};

use super::chat_list::ChatListAction;
use super::home;
use super::pane::WorkspacePane;
use super::review_tabs_tests::{git, open, until};
use super::view::WorkspaceView;
use super::WorkspaceAction;
use crate::chat::tab::link::{Host, LocalHost};
use crate::chat::tab::Address;

fn run(name: &str) {
    let sandbox = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("workspace::open_in_owner_tests::{name}"),
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("DRAGENT_HOME", sandbox.path())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && said.contains("1 passed"),
        "{said}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_chat_opens_in_the_workspace_of_its_folder() {
    run("isolated_a_chat_opens_in_the_workspace_of_its_folder");
}

#[test]
fn a_chat_without_a_workspace_gets_one() {
    run("isolated_a_chat_without_a_workspace_gets_one");
}

#[test]
fn home_is_no_project() {
    run("isolated_home_is_no_project");
}

#[test]
fn a_new_chat_moves_to_a_project_and_back() {
    run("isolated_a_new_chat_moves_to_a_project_and_back");
}

#[test]
fn the_chat_clicked_last_is_in_front() {
    run("isolated_the_chat_clicked_last_is_in_front");
}

/// Folder `name` in the private home, a git repository.
fn repository(name: &str) -> PathBuf {
    let root = plain(name);
    git(&root, &["init", "-q", "-b", "main"]);
    root
}

fn plain(name: &str) -> PathBuf {
    let root = dragent_paths::home().canonicalize().unwrap().join("work").join(name);
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn saved(id: u128) -> Address {
    Address { chat: Some(Uuid::from_u128(id)), agent: "codex".into(), reading: None, seen: 0 }
}

fn trust_asked(asked: bool) {
    let mut settings = (*crate::settings::AppSettings::global()).clone();
    settings.agent.workspace_trust_enabled = asked;
    settings.save();
}

/// The chat in front: its id, folder and project, and its workspace's root.
type Front = (Option<Uuid>, PathBuf, Option<PathBuf>, Option<PathBuf>);

fn front(view: &WorkspaceView, ctx: &AppContext) -> Option<Front> {
    let tab = view.tabs.iter().find(|tab| tab.id == view.active_tab_id)?;
    let WorkspacePane::Chat(chat) = &tab.pane else { return None };
    let chat = chat.as_ref(ctx);
    assert_eq!(chat.project_root(), tab.project_root);
    assert!(!view.project_start_visible);
    Some((
        chat.chat_id(),
        chat.folder().to_path_buf(),
        tab.project_root.clone(),
        view.active_workspace_root(),
    ))
}

fn in_project(id: u128, folder: &Path, root: &Path) -> Option<Front> {
    let root = root.to_path_buf();
    Some((Some(Uuid::from_u128(id)), folder.to_path_buf(), Some(root.clone()), Some(root)))
}

fn go(app: &mut App, workspace: &ViewHandle<WorkspaceView>, id: u128, folder: &Path) {
    workspace.update(app, |view, ctx| {
        view.open_chat_in_its_place(saved(id), folder.to_path_buf(), ctx)
    });
}

/// Bring `folder` to the front: whether it is there, once that is known.
fn ask_for(
    view: &mut WorkspaceView,
    folder: &Path,
    ctx: &mut warpui::ViewContext<WorkspaceView>,
) -> std::rc::Rc<std::cell::Cell<Option<bool>>> {
    let said = std::rc::Rc::new(std::cell::Cell::new(None));
    let heard = said.clone();
    view.with_folder_in_front(folder, ctx, move |_, there, _| heard.set(Some(there)));
    said
}

fn chats_open(view: &WorkspaceView) -> usize {
    let parked = view.parked_workspace_tabs.iter().filter(|tab| tab.id != view.active_workspace_tab_id);
    parked
        .flat_map(|tab| &tab.panes)
        .chain(&view.tabs)
        .filter(|tab| matches!(tab.pane, WorkspacePane::Chat(_)))
        .count()
}

#[test]
#[ignore = "launched in a private DRAGENT_HOME"]
fn isolated_a_chat_opens_in_the_workspace_of_its_folder() {
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        trust_asked(false);
        let (a, b, shop) = (repository("a"), repository("b"), plain("shop"));
        let elsewhere = repository("elsewhere/api");
        let inner = repository("b/vendor/inner");
        let workspace = open(&mut app, &a);
        workspace.update(&mut app, |view, _| view.reconcile_workspace_ownership());
        for (id, root) in [(1, &b), (2, &shop)] {
            go(&mut app, &workspace, id, root);
            until(&mut app, &workspace, "its own workspace", |view, ctx| {
                front(view, ctx) == in_project(id, root, root)
            })
            .await;
        }
        let member = crate::settings::project_members::ProjectMember {
            source_path: elsewhere.display().to_string(),
            ..serde_json::from_str(r#"{"source_path":""}"#).unwrap()
        };
        crate::settings::RepoSettingsStore::mutate(&shop, |settings| settings.members = vec![member]);
        let select = |view: &mut WorkspaceView, root: &Path, ctx: &mut warpui::ViewContext<WorkspaceView>| {
            let id = view.workspaces.iter().find(|known| known.root == root).unwrap().id;
            view.handle_action(&WorkspaceAction::SelectProjectWorkspace { workspace_id: id }, ctx);
            assert_eq!(view.active_workspace_root().as_deref(), Some(root));
        };

        workspace.update(&mut app, |view, ctx| {
            assert_eq!(view.workspaces.len(), 3);
            // A is in front: B's chats open in B at once.
            select(view, &a, ctx);
            view.open_chat_in_its_place(saved(3), b.clone(), ctx);
            assert_eq!(front(view, ctx), in_project(3, &b, &b));
            // A folder inside B, from A.
            select(view, &a, ctx);
            view.open_chat_in_its_place(saved(4), b.join("vendor"), ctx);
            assert_eq!(front(view, ctx), in_project(4, &b.join("vendor"), &b));
            // Another repository of the shop.
            view.open_chat_in_its_place(saved(5), elsewhere.clone(), ctx);
            assert_eq!(front(view, ctx), in_project(5, &elsewhere, &shop));
            assert_eq!(view.workspaces.len(), 3);
            assert_eq!(chats_open(view), 5);

            // Already open: no second copy.
            select(view, &a, ctx);
            view.open_chat_in_its_place(saved(3), b.clone(), ctx);
            assert_eq!(front(view, ctx), in_project(3, &b, &b));
            assert_eq!(chats_open(view), 5);

            // Without opening anything, for a terminal agent to go on in.
            select(view, &a, ctx);
            let tabs = view.workspace_tab_order.len();
            assert_eq!(ask_for(view, &b, ctx).get(), Some(true));
            assert_eq!(view.active_project_root(), Some(b.clone()));
            assert_eq!(view.workspace_tab_order.len(), tabs);

            // A project that was hidden is listed again.
            view.workspace_trust.hide(&b);
            select(view, &a, ctx);
            assert_eq!(ask_for(view, &b, ctx).get(), Some(true));
            assert!(!view.workspace_trust.is_hidden(&b));
        });

        // The deepest workspace that holds the folder.
        workspace.update(&mut app, |view, ctx| {
            let title = "inner".to_string();
            assert!(view.make_place(inner.clone(), Some(inner.clone()), title, ctx));
            view.open_new_chat(saved(6), None, ctx);
            select(view, &b, ctx);
            view.open_chat_in_its_place(saved(7), inner.join("src"), ctx);
            assert_eq!(front(view, ctx), in_project(7, &inner.join("src"), &inner));
            select(view, &a, ctx);
        });

        // Open in another window: that one shows it, this one stays.
        let (_, other) = app.add_window(WindowStyle::NotStealFocus, |ctx| {
            WorkspaceView::build_prepared(
                ctx,
                true,
                (None, dragent_persistence::WriterHandles::noop()),
            )
        });
        other.update(&mut app, |view, ctx| {
            view.persists_session_snapshot = false;
            view.open_chat_in_its_place(saved(3), b.clone(), ctx);
            assert_eq!(chats_open(view), 0);
        });
        workspace.read(&app, |view, ctx| {
            assert_eq!(front(view, ctx), in_project(3, &b, &b));
            assert_eq!(chats_open(view), 7);
        });
    });
}

#[test]
#[ignore = "launched in a private DRAGENT_HOME"]
fn isolated_a_chat_without_a_workspace_gets_one() {
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        trust_asked(true);
        let (a, b) = (repository("a"), repository("b"));
        let (notes, gone) = (plain("notes"), plain("gone"));
        std::fs::remove_dir(&gone).unwrap();
        std::fs::create_dir_all(b.join("src")).unwrap();
        let workspace = open(&mut app, &a);
        workspace.update(&mut app, |view, _| view.reconcile_workspace_ownership());

        // The person is asked first whether they trust it.
        go(&mut app, &workspace, 1, &b.join("src"));
        until(&mut app, &workspace, "the question", |view, _| {
            view.pending_workspace_trust.as_deref() == Some(b.as_path())
        })
        .await;
        workspace.update(&mut app, |view, ctx| {
            assert_eq!(chats_open(view), 0);
            view.handle_action(&WorkspaceAction::DismissWorkspaceTrust, ctx);
            assert!(!view.open_chat_now_trusted(&b, ctx), "it was refused");
            view.workspace_trust.trust(&notes);
        });
        go(&mut app, &workspace, 1, &b.join("src"));
        until(&mut app, &workspace, "the question again", |view, _| {
            view.pending_workspace_trust.is_some()
        })
        .await;
        workspace.update(&mut app, |view, ctx| {
            view.handle_action(&WorkspaceAction::TrustPendingWorkspace, ctx)
        });
        // Its workspace is the repository, as when that is opened.
        until(&mut app, &workspace, "the trusted project", |view, ctx| {
            front(view, ctx) == in_project(1, &b.join("src"), &b)
        })
        .await;
        workspace.read(&app, |view, _| assert!(view.open_project_roots.contains(&b)));

        // A folder nobody owns that is no repository.
        go(&mut app, &workspace, 2, &notes);
        until(&mut app, &workspace, "the notes", |view, ctx| {
            front(view, ctx) == in_project(2, &notes, &notes)
        })
        .await;
        workspace.read(&app, |view, _| assert!(view.pending_git_init_root.is_none()));

        // A folder that is gone: the chat opens and says so.
        go(&mut app, &workspace, 3, &gone);
        until(&mut app, &workspace, "what is wrong", |view, ctx| {
            let Some(tab) = view.tabs.first() else { return false };
            let WorkspacePane::Chat(chat) = &tab.pane else { return false };
            let said = chat.as_ref(ctx).notice().unwrap_or_default();
            said.contains("no longer exists") && said.contains("gone")
        })
        .await;
        workspace.update(&mut app, |view, ctx| {
            let (id, folder, project, _) = front(view, ctx).unwrap();
            assert_eq!((id, folder, project), (Some(Uuid::from_u128(3)), gone.clone(), None));
            assert!(!view.open_project_roots.contains(&gone));
            assert!(!gone.exists(), "nothing is made for it");
        });
        let missing = plain("x").join("missing");
        let said = workspace.update(&mut app, |view, ctx| ask_for(view, &missing, ctx));
        until(&mut app, &workspace, "an answer", |_, _| said.get() == Some(false)).await;

        // Nothing was open in a new place: the next tab takes it.
        let own = plain("own");
        let said = workspace.update(&mut app, |view, ctx| {
            view.workspace_trust.trust(&own);
            ask_for(view, &own, ctx)
        });
        until(&mut app, &workspace, "its place", |_, _| said.get() == Some(true)).await;
        workspace.update(&mut app, |view, ctx| {
            let tabs = view.workspace_tab_order.len();
            assert_eq!(view.active_project_root(), Some(own.clone()));
            assert_eq!(view.begin_fresh_surface(ctx), Some(own.clone()));
            assert_eq!(view.workspace_tab_order.len(), tabs);
            assert_eq!(view.active_workspace_root(), Some(own));
        });
    });
}

#[test]
#[ignore = "launched in a private DRAGENT_HOME"]
fn isolated_home_is_no_project() {
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        trust_asked(true);
        // Something else is every project's account.
        let other = dragent_host::agent_accounts::Registry::update(|registry| {
            let other = registry.add("claude", "Work", Default::default())?.id;
            registry.set_default("claude", None, dragent_host::agent_accounts::Selection::Profile(other))?;
            Ok(other.to_string())
        })
        .unwrap();
        let a = repository("a");
        let workspace = open(&mut app, &a);
        let database = dragent_paths::home().join("test.sqlite");
        workspace.update(&mut app, |view, _| {
            view.workspace_trust.trust(&a);
            view.reconcile_workspace_ownership();
            view.persistence_writer = dragent_persistence::start_writer(database.clone()).unwrap();
            view.persists_session_snapshot = true;
        });
        assert!(!home::folder().exists());
        let new = WorkspaceAction::ChatList(ChatListAction::New);
        // Clicked twice: one chat.
        workspace.update(&mut app, |view, ctx| {
            view.handle_action(&new, ctx);
            view.handle_action(&new, ctx);
        });
        let real = || home::folder().canonicalize().unwrap();
        let at_home = |view: &WorkspaceView, ctx: &AppContext| {
            front(view, ctx) == Some((None, home::folder(), None, Some(real())))
        };
        until(&mut app, &workspace, "Home", |view, ctx| home::folder().exists() && at_home(view, ctx)).await;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(home::folder()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
        assert_eq!(LocalHost::default().account("claude", &home::folder()).unwrap(), "system");
        assert_eq!(LocalHost::default().account("claude", &a).unwrap(), other, "a project's own is used");

        let is_no_project = |view: &WorkspaceView| {
            assert_eq!(view.active_project_root(), None);
            assert!(view.sidebar_project_roots().iter().all(|root| !home::is_home(root)));
            assert!(view.open_project_roots.iter().all(|root| !home::is_home(root)));
            assert!(view.workspace_trust.recent_roots().iter().all(|root| !home::is_home(root)));
            assert!(view.workspace_trust.is_trusted(&home::folder()));
            let homes: Vec<_> = view.workspaces.iter().filter(|known| home::is_home(&known.root)).collect();
            assert_eq!(homes.len(), 1);
            assert_eq!(homes[0].title, "No project");
        };
        workspace.update(&mut app, |view, ctx| {
            is_no_project(view);
            assert_eq!(chats_open(view), 1);
            assert_eq!(view.pending_workspace_trust, None);
            // Another chat from A joins the same Home.
            let id = view.workspaces.iter().find(|known| known.root == a).unwrap().id;
            view.handle_action(&WorkspaceAction::SelectProjectWorkspace { workspace_id: id }, ctx);
            assert_eq!(view.active_project_root(), Some(a.clone()));
            view.handle_action(&new, ctx);
        });
        until(&mut app, &workspace, "Home again", |view, ctx| {
            chats_open(view) == 2 && at_home(view, ctx)
        })
        .await;
        workspace.update(&mut app, |view, ctx| {
            is_no_project(view);
            view.save_session(ctx);
            view.persistence_writer.flush();
        });

        // After a restart.
        let mut connection = dragent_persistence::setup_connection(&database).unwrap();
        let session = dragent_persistence::load_session(&mut connection).unwrap().unwrap();
        let (_, again) = app.add_window(WindowStyle::NotStealFocus, |ctx| {
            WorkspaceView::build_prepared(
                ctx,
                true,
                (Some(session), dragent_persistence::WriterHandles::noop()),
            )
        });
        again.update(&mut app, |view, ctx| {
            view.persists_session_snapshot = false;
            is_no_project(view);
            assert_eq!(chats_open(view), 2);
            assert!(at_home(view, ctx));
        });

        // Its last chat closed, Home is gone until the next one.
        workspace.update(&mut app, |view, ctx| {
            for _ in 0..2 {
                assert!(at_home(view, ctx));
                let workspace_tab_id = view.active_workspace_tab_id;
                view.handle_action(&WorkspaceAction::CloseWorkspaceTab { workspace_tab_id }, ctx);
            }
            assert!(view.workspaces.iter().all(|known| !home::is_home(&known.root)));
            assert_eq!(view.active_workspace_root(), Some(a.clone()));
            view.handle_action(&new, ctx);
        });
        until(&mut app, &workspace, "Home once more", at_home).await;
        // The same with its only tab's pane closed.
        workspace.update(&mut app, |view, ctx| {
            view.handle_action(&WorkspaceAction::CloseTabConfirmed { tab_id: view.active_tab_id }, ctx);
            assert!(view.project_start_visible);
            assert!(view.workspaces.iter().all(|known| !home::is_home(&known.root)));
        });
        workspace.update(&mut app, |view, ctx| view.handle_action(&new, ctx));
        until(&mut app, &workspace, "Home at last", at_home).await;
        warpui::r#async::Timer::after(Duration::from_millis(50)).await;
        workspace.read(&app, |view, _| is_no_project(view));
    });
}

#[test]
#[ignore = "launched in a private DRAGENT_HOME"]
fn isolated_a_new_chat_moves_to_a_project_and_back() {
    use crate::chat::tab::ChatTabEvent;
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        trust_asked(true);
        let (a, b) = (repository("a"), repository("b"));
        let workspace = open(&mut app, &a);
        workspace.update(&mut app, |view, ctx| {
            view.workspace_trust.trust(&a);
            view.reconcile_workspace_ownership();
            view.handle_action(&WorkspaceAction::ChatList(ChatListAction::New), ctx);
        });
        let chat_in_front = |view: &WorkspaceView| {
            let tab = view.tabs.iter().find(|tab| tab.id == view.active_tab_id)?;
            match &tab.pane {
                WorkspacePane::Chat(chat) => Some(chat.clone()),
                _ => None,
            }
        };
        let at_home = |view: &WorkspaceView, ctx: &AppContext| {
            front(view, ctx).is_some_and(|(_, folder, project, _)| home::is_home(&folder) && project.is_none())
        };
        // Ready to move once it is known that nothing was said in it.
        until(&mut app, &workspace, "the chat", |view, ctx| {
            at_home(view, ctx) && chat_in_front(view).is_some_and(|chat| chat.as_ref(ctx).can_move())
        })
        .await;
        let ask = |view: &mut WorkspaceView, to: Option<&PathBuf>, ctx: &mut warpui::ViewContext<WorkspaceView>| {
            let chat = chat_in_front(view).unwrap();
            chat.update(ctx, |_, ctx| ctx.emit(ChatTabEvent::MoveTo(to.cloned())));
        };
        workspace.update(&mut app, |view, ctx| {
            let chat = chat_in_front(view).unwrap();
            chat.update(ctx, |chat, ctx| chat.quote("take me along", ctx));
            ask(view, Some(&b), ctx);
        });

        // The person is asked first, and the chat stays until they say yes.
        until(&mut app, &workspace, "the question", |view, _| view.pending_workspace_trust.is_some()).await;
        workspace.update(&mut app, |view, ctx| {
            view.handle_action(&WorkspaceAction::DismissWorkspaceTrust, ctx);
            assert!(at_home(view, ctx));
            assert_eq!(chats_open(view), 1);
            ask(view, Some(&b), ctx);
        });
        until(&mut app, &workspace, "the question again", |view, _| view.pending_workspace_trust.is_some()).await;
        workspace.update(&mut app, |view, ctx| view.handle_action(&WorkspaceAction::TrustPendingWorkspace, ctx));
        let words = |view: &WorkspaceView, ctx: &AppContext| {
            chat_in_front(view).map(|chat| chat.as_ref(ctx).unsent(ctx).quotes)
        };
        until(&mut app, &workspace, "the project", |view, ctx| {
            front(view, ctx) == Some((None, b.clone(), Some(b.clone()), Some(b.clone())))
        })
        .await;
        workspace.read(&app, |view, ctx| {
            assert_eq!(words(view, ctx).unwrap(), ["take me along"]);
            assert_eq!(chats_open(view), 1, "the first one closed");
            assert!(view.workspaces.iter().all(|known| !home::is_home(&known.root)));
        });

        // And back to no project.
        until(&mut app, &workspace, "it to be ready", |view, ctx| {
            chat_in_front(view).is_some_and(|chat| chat.as_ref(ctx).can_move())
        })
        .await;
        workspace.update(&mut app, |view, ctx| ask(view, None, ctx));
        until(&mut app, &workspace, "no project", |view, ctx| at_home(view, ctx)).await;
        workspace.read(&app, |view, ctx| {
            assert_eq!(words(view, ctx).unwrap(), ["take me along"]);
            assert_eq!(chats_open(view), 1);
            assert!(view.open_project_roots.contains(&b), "the project stays listed");
        });
    });
}

#[test]
#[ignore = "launched in a private DRAGENT_HOME"]
fn isolated_the_chat_clicked_last_is_in_front() {
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        trust_asked(false);
        let (a, b) = (repository("a"), repository("b"));
        let workspace = open(&mut app, &a);
        workspace.update(&mut app, |view, ctx| {
            for id in [1, 1, 2] {
                view.open_chat_in_its_place(saved(id), b.clone(), ctx);
            }
            // The last one's folder is known first.
            for id in [2, 1, 1] {
                let looked = super::open_in_owner::look(&b, &[], &view.workspace_trust);
                view.chat_looked_at(saved(id), b.clone(), looked, None, ctx);
                assert_eq!(front(view, ctx), in_project(2, &b, &b), "after {id}");
            }
            assert_eq!(chats_open(view), 2);
        });
    });
}
