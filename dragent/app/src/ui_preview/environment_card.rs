//! The workspace's Environment card on made-up workspaces: short, taller
//! than its column, scrolled, and in a low window.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

use warpui::elements::{
    ClippedScrollStateHandle, ConstrainedBox, Container, CrossAxisAlignment, Element, Flex,
    ParentElement,
};
use warpui_core::scene::Border;
use warpui_core::units::IntoPixels;

use super::Preview;
use crate::theme::Theme;
use crate::workspace::creation_repos::RepoStatus;
use crate::workspace::environment_card::preview_foot;
use crate::workspace::environment_panel::{
    render_environment_summary, render_repositories_block, EnvironmentSummary, ENVIRONMENT_WIDTH,
};
use crate::workspace::local_servers::{Place, ServerRow};
use crate::workspace::project_prompt::{this_computer_label, EnvRowCtx};
use crate::workspace::workspace_repos::WorkspaceRepo;

const REPOSITORIES: [&str; 9] = [
    "api",
    "web",
    "mobile",
    "billing",
    "design-system",
    "infrastructure",
    "docs",
    "analytics",
    "notifications",
];

thread_local! {
    /// Each scene's own scroll, so an open preview can be scrolled.
    static SCROLLS: RefCell<HashMap<&'static str, ClippedScrollStateHandle>> =
        RefCell::default();
}

fn server(pid: u32, port: u16, label: &str) -> ServerRow {
    ServerRow {
        pid,
        ports: vec![port],
        label: label.into(),
        folder: Some("web".into()),
        place: Place::Here,
    }
}

impl Preview {
    pub(super) fn environment_card_preview(&self, state: &'static str) -> Box<dyn Element> {
        let theme = Theme::dark();
        let short = state == "short";
        let cx = EnvRowCtx {
            theme: &theme,
            ui_font: self.ui,
            workspace_view_id: self.view_id,
            mouse_states: &self.hovers,
        };
        let scroll = SCROLLS.with(|scrolls| {
            scrolls
                .borrow_mut()
                .entry(state)
                .or_insert_with(|| {
                    let scroll = ClippedScrollStateHandle::default();
                    if state == "scrolled" {
                        scroll.scroll_to(180.0.into_pixels());
                    }
                    scroll
                })
                .clone()
        });
        let summary = EnvironmentSummary {
            device: this_computer_label().to_string(),
            root: Some(PathBuf::from("/work/task")),
            project_root: Some(PathBuf::from("/work/task")),
            branch: Some("team-invites".into()),
            is_worktree: true,
            changed_files: 7,
            added: 214,
            deleted: 38,
            servers: if short {
                Vec::new()
            } else {
                vec![
                    server(4242, 3000, "Acme app"),
                    server(4243, 5173, "Vite"),
                    server(4244, 6006, "Storybook"),
                ]
            },
            servers_collapsed: false,
            is_remote: false,
        };
        let repositories = (!short).then(|| {
            let repos: Vec<_> = REPOSITORIES
                .iter()
                .map(|name| WorkspaceRepo {
                    root: PathBuf::from("/work/task").join(name),
                    name: name.to_string(),
                    is_git: true,
                })
                .collect();
            let statuses: HashMap<_, _> = repos
                .iter()
                .enumerate()
                .map(|(index, repo)| {
                    let status = RepoStatus {
                        is_repo: true,
                        branch: Some("team-invites".into()),
                        has_commits: true,
                        has_remote: true,
                        has_upstream: true,
                        ahead: 1,
                        changed_files: index % 3,
                        added: index * 12,
                        deleted: index * 3,
                        ..Default::default()
                    };
                    (repo.key(), status)
                })
                .collect();
            let open = repos[1].key();
            render_repositories_block(
                &cx,
                &repos,
                &statuses,
                Some(open.as_str()),
                None,
                true,
                None,
                true,
            )
        });
        let card = render_environment_summary(
            &summary,
            &cx,
            &scroll,
            None,
            repositories,
            Some(preview_foot(&theme)),
        );
        let column = ConstrainedBox::new(
            Container::new(card)
                .with_background_color(theme.content_background())
                .with_border(Border::left(1.0).with_border_color(theme.border()))
                .finish(),
        )
        .with_width(ENVIRONMENT_WIDTH)
        .with_height(if state == "low_window" { 320.0 } else { 860.0 })
        .finish();
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_child(column)
            .finish()
    }
}
