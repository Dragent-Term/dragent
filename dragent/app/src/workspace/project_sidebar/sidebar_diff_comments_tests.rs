use super::*;

fn agent(key: &str, title: &str, existing: bool) -> DiffCommentAgent {
    DiffCommentAgent {
        key: key.into(),
        name: "Claude Code".into(),
        title: title.into(),
        detail: if existing {
            "Claude Code · running".into()
        } else {
            "New session".into()
        },
        agent: "claude".into(),
        existing,
        image: None,
    }
}

fn file_comment(text: &str) -> DiffComment {
    DiffComment {
        anchor: DiffCommentAnchor {
            path: "src/a.rs".into(),
            target: Some(GitDiffTarget::Unstaged),
            start: 3,
            end: 7,
            start_deleted: false,
            end_deleted: false,
        },
        workspace: None,
        context_hunk: None,
        code: "let a = 1;".into(),
        root: "/repo".into(),
        text: text.into(),
        agents: vec![],
        selected: None,
        selection_override: false,
        menu: None,
        menu_active: 0,
        search: String::new(),
        placement: Placement::Tab,
        sending: false,
        error: None,
        lines: 1,
        generation: uuid::Uuid::new_v4(),
        scroll: ClippedScrollStateHandle::default(),
    }
}

#[test]
fn placement_follows_saved_choice_and_old_setting() {
    let mut settings = crate::setup::UiSettings::default();
    assert_eq!(Placement::from_settings(&settings), Placement::Split);
    settings.diff_comment_new_tab = true;
    assert_eq!(Placement::from_settings(&settings), Placement::Tab);
    settings.diff_comment_placement = Some("split".into());
    assert_eq!(Placement::from_settings(&settings), Placement::Split);
}

#[test]
fn running_sessions_list_before_new_agents_and_search_narrows() {
    let mut comment = file_comment("Rename this");
    comment.agents = vec![
        agent("new:claude", "Claude Code", false),
        agent("existing:1", "fix-login", true),
    ];
    comment.selected = Some("new:claude".into());
    let order: Vec<_> = ProjectSidebarView::visible_agents(&comment)
        .iter()
        .map(|a| a.key.as_str())
        .collect();
    assert_eq!(order, ["existing:1", "new:claude"]);
    assert_eq!(comment.prompt(), "In src/a.rs:L3-L7: Rename this");
    assert_eq!(comment.place(), "a.rs:3–7");
    assert_eq!(comment.send_label(), "Send");
    assert!(comment.can_send());

    let narrowed = DiffComment {
        search: "login".into(),
        ..comment
    };
    assert_eq!(ProjectSidebarView::visible_agents(&narrowed).len(), 1);
}

#[test]
fn a_chat_gets_the_lines_with_the_comment() {
    let mut comment = file_comment("  Rename this ");
    comment.agents = vec![agent("chat:1", "Fix the login", true)];
    comment.selected = Some("chat:1".into());
    // Not a pane's id, so not a chat's.
    assert_eq!(comment.send_label(), "Send");
    let key = format!("chat:{}", uuid::Uuid::new_v4());
    comment.agents[0].key = key.clone();
    comment.selected = Some(key);
    assert_eq!(comment.send_label(), "Add to chat");

    let sent = comment.for_chat("src/a.rs".into());
    assert_eq!(sent.lines, Some((3, 7)));
    assert_eq!((sent.code.as_str(), sent.text.as_str()), ("let a = 1;", "Rename this"));
    assert!(!sent.removed);
}
