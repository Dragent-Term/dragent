//! The left sidebar with its Chats section, on made-up conversations beside
//! ordinary workspace rows.

use std::path::PathBuf;
use std::rc::Rc;

use dragent_host::conversations::{Conversation, ConversationKey, Mark};
use uuid::Uuid;
use warpui::elements::{
    resizable_state_handle, Align, ChildView, ConstrainedBox, Element, Empty, Flex, ParentElement,
    Stack,
};
use warpui::{AppContext, UpdateView, ViewContext};

use super::Preview;
use crate::theme::Theme;
use crate::workspace::agent_now::{sample_ask, sample_step};
use crate::workspace::chat_list::{about_preview, menu_overlay, ChatRow, OpenMenu, Part, SectionAction, Shown};
use crate::workspace::left_panel::{LeftPanelAction, LeftPanelView, ProjectData, TabData};
use crate::workspace::worktree_status::{now_ms, SidebarAgent, WorktreeAgentStatus};
use warpui::TypedActionView;

const HOUR: i64 = 3_600_000;

fn width_of(state: &str) -> f32 {
    if state == "narrow" {
        190.0
    } else {
        270.0
    }
}

fn row(agent: &str, title: &str, place: &str, hours_ago: i64, mark: Mark) -> ChatRow {
    ChatRow {
        conversation: Conversation {
            key: ConversationKey::Chat(Uuid::new_v4()),
            agent: agent.into(),
            account: "system".into(),
            session: None,
            title: title.into(),
            folder: PathBuf::from("/work").join(place),
            updated_at_ms: now_ms() - hours_ago * HOUR - 5 * 60_000,
            mark,
            done: false,
            snoozed_until_ms: None,
            now: Default::default(),
        },
        place: place.into(),
        machine: None,
        offline: false,
        active: false,
    }
}

fn rows(state: &str) -> Vec<ChatRow> {
    let quiet = Mark::Quiet;
    if matches!(state, "narrow" | "about") {
        let mut there = row(
            "codex",
            "Move the invoice importer to the new queue without losing retries",
            "customer-facing-storefront",
            30,
            Mark::NeedsYou,
        );
        there.machine = Some("Development server in Frankfurt".into());
        there.conversation.now = sample_ask("npm run import -- --queue invoices --keep-retries", true);
        return vec![
            row(
                "claude",
                "Why does the checkout total differ from the cart total?",
                "customer-facing-storefront",
                0,
                Mark::Working,
            ),
            there,
            row("opencode", "", "No project", 50, quiet),
        ];
    }
    let mut list = vec![
        row("claude", "Fix the login redirect", "shop", 0, Mark::Working),
        row(
            "codex",
            "Upgrade the payment library",
            "shop",
            1,
            Mark::NeedsYou,
        ),
        row(
            "opencode",
            "Plan the spring release",
            "No project",
            2,
            Mark::Unread,
        ),
        row(
            "gemini",
            "Compress the product pictures",
            "site",
            5,
            Mark::Failed,
        ),
        row("claude", "What changed since Monday?", "site", 26, quiet),
        row("codex", "", "shop", 50, quiet),
    ];
    list[4].active = true;
    list[0].conversation.now = sample_step("Edit", "/work/shop/session.ts");
    list[1].conversation.now = sample_ask("npm install stripe", true);
    for at in [3, 4] {
        list[at].conversation.key = ConversationKey::Terminal(Uuid::new_v4());
    }
    let mut snoozed = row("claude", "Ask again after the launch", "No project", 60, quiet);
    snoozed.conversation.snoozed_until_ms = Some(now_ms() + 20 * HOUR);
    list.push(snoozed);
    let mut offline = row("codex", "Clean up the nightly jobs", "jobs", 80, quiet);
    offline.machine = Some("Build server".into());
    offline.offline = true;
    list.push(offline);
    if state == "marks" {
        let mut there = row("claude", "Restore the backup", "jobs", 90, Mark::Unread);
        there.machine = Some("Development server".into());
        list.push(there);
        list.push(row(
            "custom:reviewer",
            "Review the plan",
            "shop",
            200,
            quiet,
        ));
    } else {
        for index in 0..30 {
            list.push(row(
                "claude",
                &format!("Older chat {index}"),
                "shop",
                100,
                quiet,
            ));
        }
    }
    list
}

fn project(label: &str) -> ProjectData {
    ProjectData {
        key: format!("/work/{label}"),
        label: label.into(),
        groups: Vec::new(),
        group_colors: Default::default(),
        hidden_groups: Vec::new(),
        icon: None,
        pinned: false,
        dev_running: false,
    }
}

fn workspace(id: usize, label: &str, project: &str, status: WorktreeAgentStatus) -> TabData {
    use crate::console::ai_toolbar::AiTool;
    TabData {
        id,
        workspace_id: Some(id),
        label: label.into(),
        branch_subtitle: None,
        group: None,
        color: None,
        is_running: false,
        title: label.into(),
        cwd: format!("/work/trees/{id}"),
        project_key: Some(format!("/work/{project}")),
        project_label: Some(project.into()),
        purpose_label: String::new(),
        is_work_item: true,
        ai_tool: None,
        last_command: None,
        agents: vec![SidebarAgent {
            image: None,
            pane_id: Uuid::new_v4(),
            tool: Some(AiTool::Claude),
            status: status.clone(),
            base_status: status.clone(),
            cli: true,
            activity_known: true,
            now: Default::default(),
        }],
        agent_status: status,
        diff_files: 2,
        diff_added: 24,
        diff_deleted: 6,
        committed: false,
        pr: None,
        git_root: None,
        branch: Some(format!("feat/{}", label.to_lowercase().replace(' ', "-"))),
        is_shared: false,
    }
}

impl Preview {
    pub(super) fn prepare_chat_list(
        &mut self,
        state: &'static str,
        dark: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        let theme = if dark { Theme::dark() } else { Theme::light() };
        let (ui, id) = (self.ui, self.view_id);
        let view = ctx.add_typed_action_view(|ctx| {
            let width = resizable_state_handle(width_of(state));
            LeftPanelView::new(ctx, id, ui, theme, width)
        });
        ctx.update_view(&view, |panel, ctx| {
            panel.tabs = vec![
                workspace(1, "Checkout page", "shop", WorktreeAgentStatus::Review),
                workspace(2, "Faster search", "shop", WorktreeAgentStatus::Idle),
                workspace(
                    3,
                    "New landing page",
                    "site",
                    WorktreeAgentStatus::Working {
                        label: String::new(),
                    },
                ),
            ];
            panel.projects = ["shop", "site", "jobs"].map(project).to_vec();
            panel.pinned_workspace_roots = vec!["/work/trees/1".into()];
            let act = |panel: &mut LeftPanelView, action, ctx: &mut ViewContext<LeftPanelView>| {
                panel.handle_action(&LeftPanelAction::Chats(action), ctx)
            };
            if state == "empty" {
                return;
            }
            let rows = rows(state);
            let mut done = vec![
                row(
                    "claude",
                    "Rename the old tables",
                    "jobs",
                    24 * 9,
                    Mark::Quiet,
                ),
                row("codex", "Try the new colours", "site", 24 * 15, Mark::Quiet),
            ];
            done.iter_mut().for_each(|row| row.conversation.done = true);
            let second = rows[1].conversation.key;
            panel.chats = Rc::new(Shown { rows, done });
            match state {
                "folded" => act(panel, SectionAction::ToggleFold, ctx),
                "done" | "marks" => {
                    act(panel, SectionAction::ToggleDone, ctx);
                    if state == "done" {
                        Rc::make_mut(&mut panel.chats).rows.truncate(3);
                    } else {
                        act(panel, SectionAction::ShowMore(Part::Rows), ctx);
                    }
                }
                "menu" => act(panel, SectionAction::ToggleMenu(OpenMenu::Row(second)), ctx),
                "projects" => act(panel, SectionAction::ToggleMenu(OpenMenu::Projects), ctx),
                "rename" => {
                    act(panel, SectionAction::StartRename(second), ctx);
                    ctx.focus(&panel.sidebar_rename_editor);
                    act(panel, SectionAction::ShowMore(Part::Rows), ctx);
                    Rc::make_mut(&mut panel.chats).rows.truncate(10);
                }
                "search" => {
                    act(panel, SectionAction::ToggleFold, ctx);
                    panel.projects_search_expanded = true;
                    let editor = panel.sidebar_search_editor.clone();
                    ctx.update_view(&editor, |editor, ctx| editor.set_text("the", ctx));
                }
                _ => {}
            }
        });
        self.chat_list = Some(view);
        ctx.notify();
    }

    pub(super) fn chat_list_preview(&self, state: &str, app: &AppContext) -> Box<dyn Element> {
        let Some(view) = &self.chat_list else {
            return Empty::new().finish();
        };
        let panel = ConstrainedBox::new(ChildView::new(view).finish())
            .with_width(width_of(state))
            .with_height(880.0)
            .finish();
        if state == "about" {
            // What the pointer brings up beside a row.
            let theme = view.as_ref(app).theme;
            let mut cards = Flex::column().with_spacing(12.0);
            for row in rows(state).iter().take(2) {
                cards = cards.with_child(about_preview(row, self.ui, &theme));
            }
            return Flex::row()
                .with_child(panel)
                .with_child(cards.finish())
                .finish();
        }
        let panel = Align::new(panel).left().finish();
        match menu_overlay(view.as_ref(app), view.id()) {
            Some((menu, _, offset)) => Stack::new()
                .with_child(panel)
                .with_positioned_overlay_child(menu, offset)
                .finish(),
            None => panel,
        }
    }
}
