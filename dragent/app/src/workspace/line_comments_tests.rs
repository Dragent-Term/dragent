//! From the card in the editor to an open chat's message box, in a whole
//! workspace with a private home.

use std::path::{Path, PathBuf};

use uuid::Uuid;
use warpui::{App, TypedActionView, UpdateModel, UpdateView};

use super::line_comments::chat_of;
use super::pane::WorkspacePane;
use super::project_sidebar::sidebar_diff_comments::DiffCommentAgent;
use super::project_documents::ReadOnlyDocument;
use super::review_tabs_tests::{git, open, until};
use super::view::WorkspaceView;
use super::WorkspaceAction;
use crate::chat::line_comment::LineComment;
use crate::chat::tab::{Address, ChatTabView};

#[test]
fn a_comment_goes_into_the_open_chat() {
    alone("isolated_a_comment_goes_into_the_open_chat");
}

#[test]
fn a_comment_opens_a_new_chat() {
    alone("isolated_a_comment_opens_a_new_chat");
}

#[test]
fn a_chat_behind_the_start_screen_is_drawn_again_beside_the_editor() {
    alone("isolated_a_chat_behind_the_start_screen_is_drawn_again_beside_the_editor");
}

/// Run the ignored test `name` with a home of its own.
fn alone(name: &str) {
    let sandbox = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("workspace::line_comments_tests::{name}"),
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

fn chat(view: &WorkspaceView) -> Option<warpui::ViewHandle<ChatTabView>> {
    view.tabs.iter().find_map(|tab| match &tab.pane {
        WorkspacePane::Chat(chat) => Some(chat.clone()),
        _ => None,
    })
}

fn show(view: &WorkspaceView, root: &Path, ctx: &mut warpui::ViewContext<WorkspaceView>) {
    let text = "one\ntwo\nthree\nfour\n";
    ctx.update_model(&view.project_sidebar_model, |model, ctx| {
        model.begin_document_load(root.to_path_buf(), ctx);
        let document = ReadOnlyDocument {
            relative_path: "src/a.rs".into(),
            text: text.into(),
            visual_path: None,
            error: None,
            fingerprint: None,
        };
        model.set_preview(document, ctx);
    });
    ctx.update_view(&view.project_sidebar_view, |view, ctx| view.set_document_editor_text(text, ctx));
}

#[test]
#[ignore = "launched in a private DRAGENT_HOME"]
fn isolated_a_comment_goes_into_the_open_chat() {
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        let mut settings = (*crate::settings::AppSettings::global()).clone();
        settings.agent.workspace_trust_enabled = false;
        settings.save();
        let root: PathBuf = dragent_paths::home().canonicalize().unwrap().join("work/a");
        std::fs::create_dir_all(&root).unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        let workspace = open(&mut app, &root);
        workspace.update(&mut app, |view, ctx| {
            view.reconcile_workspace_ownership();
            let saved = Address {
                chat: Some(Uuid::from_u128(1)),
                agent: "codex".into(),
                reading: None,
                seen: 0,
            };
            view.open_chat_in_its_place(saved, root.clone(), ctx);
        });
        until(&mut app, &workspace, "the chat", |view, _| chat(view).is_some()).await;

        workspace.update(&mut app, |view, ctx| {
            show(view, &root, ctx);
            ctx.update_view(&view.project_sidebar_view, |view, ctx| view.begin_file_comment(2, 3, ctx));
            view.handle_diff_comment_action(&WorkspaceAction::RefreshDiffCommentAgents, ctx);
        });
        let field = workspace.read(&app, |view, ctx| {
            let sidebar = view.project_sidebar_view.as_ref(ctx);
            let comment = sidebar.diff_comment.as_ref().expect("the card is open");
            // The chat beside the file is who it goes to, unless told otherwise.
            assert!(comment.selected.as_deref().and_then(chat_of).is_some(), "{:?}", comment.selected);
            sidebar.diff_comment_editor.clone()
        });
        field.update(&mut app, |field, ctx| field.insert_text_at_cursor("Say it in French", ctx));
        workspace.update(&mut app, |view, ctx| {
            view.handle_diff_comment_action(&WorkspaceAction::SendDiffComment, ctx)
        });
        workspace.read(&app, |view, ctx| {
            assert!(view.project_sidebar_view.as_ref(ctx).diff_comment.is_none(), "the card closed");
            let notice = view.project_sidebar_model.as_ref(ctx).document_notice.clone();
            assert!(notice.is_some_and(|(good, _)| good), "it says where the comment went");
            let quotes = chat(view).unwrap().as_ref(ctx).quotes_for_test(ctx);
            assert_eq!(quotes.len(), 1);
            let expected = LineComment {
                path: "src/a.rs".into(),
                lines: Some((2, 3)),
                removed: false,
                code: "two\nthree".into(),
                text: "Say it in French".into(),
            };
            assert_eq!(LineComment::read(&quotes[0]), Some(expected));
        });
    });
}

#[test]
#[ignore = "launched in a private DRAGENT_HOME"]
fn isolated_a_comment_opens_a_new_chat() {
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        let mut settings = (*crate::settings::AppSettings::global()).clone();
        settings.agent.workspace_trust_enabled = false;
        settings.save();
        let root: PathBuf = dragent_paths::home().canonicalize().unwrap().join("work/a");
        std::fs::create_dir_all(&root).unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        let workspace = open(&mut app, &root);
        workspace.update(&mut app, |view, ctx| {
            view.reconcile_workspace_ownership();
            show(view, &root, ctx);
            ctx.update_view(&view.project_sidebar_view, |view, ctx| view.begin_file_comment(2, 3, ctx));
        });
        // Offered beside the session of each agent that can chat, and no other.
        let session = |id: &str| DiffCommentAgent {
            key: format!("new:{id}"),
            name: id.into(),
            title: id.into(),
            detail: String::new(),
            agent: id.into(),
            existing: false,
            image: None,
        };
        let offered = super::line_comments::new_chats(&[session("claude"), session("dragent")]);
        let keys: Vec<_> = offered.iter().map(|agent| agent.key.as_str()).collect();
        assert_eq!(keys, ["new-chat:claude"]);

        workspace.update(&mut app, |view, ctx| {
            assert!(chat(view).is_none());
            let mut comment = view.project_sidebar_view.as_ref(ctx).diff_comment.clone().unwrap();
            comment.text = "Say it in French".into();
            view.comment_to_new_chat("claude", root.clone(), &comment, ctx).unwrap();
            let chat = chat(view).expect("the chat opened");
            let chat = chat.as_ref(ctx);
            assert_eq!((chat.agent(), chat.folder()), ("claude", root.as_path()));
            let quotes = chat.quotes_for_test(ctx);
            let comment = LineComment::read(&quotes[0]).unwrap();
            assert_eq!((comment.path.as_str(), comment.lines), ("src/a.rs", Some((2, 3))));
            // The next comment can go to it.
            assert_eq!(view.chat_targets(&root, ctx).len(), 1);
        });
    });
}

#[test]
#[ignore = "launched in a private DRAGENT_HOME"]
fn isolated_a_chat_behind_the_start_screen_is_drawn_again_beside_the_editor() {
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        let mut settings = (*crate::settings::AppSettings::global()).clone();
        settings.agent.workspace_trust_enabled = false;
        settings.save();
        let root: PathBuf = dragent_paths::home().canonicalize().unwrap().join("work/a");
        std::fs::create_dir_all(&root).unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        let workspace = open(&mut app, &root);
        workspace.update(&mut app, |view, ctx| {
            view.reconcile_workspace_ownership();
            let new = Address { chat: None, agent: "claude".into(), reading: None, seen: 0 };
            view.open_new_chat(new, Some(root.clone()), ctx).expect("the chat opened");
            let shown = |view: &WorkspaceView, ctx: &warpui::ViewContext<WorkspaceView>| {
                chat(view).unwrap().as_ref(ctx).is_shown_for_test()
            };
            view.project_start_visible = true;
            view.sync_pane_activity(ctx);
            assert!(!shown(view, ctx));
            view.handle_action(&WorkspaceAction::OpenCreationEditorView { root: root.clone() }, ctx);
            assert!(shown(view, ctx), "asleep, it keeps the width it had before");
            assert!(view.no_file_picked(ctx), "nothing is loading");
            show(view, &root, ctx);
            assert!(!view.no_file_picked(ctx));
        });
    });
}
