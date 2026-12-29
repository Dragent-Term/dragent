//! Comment on diff lines and hand the comment to an agent.
//!
//! Hovering a diff line shows a + in its gutter; clicking it (or dragging
//! across lines) opens a composer card under the selection. The card sends
//! the comment, with the file and line range, to an agent already running in
//! this workspace, or starts a new agent session in this workspace: beside
//! the diff or in a new tab. An open chat takes the comment into its message
//! box instead. Lines of a plain open file are in `sidebar_line_comments`.

use super::view::{ProjectSidebarView, SidebarAction};
use crate::git_status::diff_head::GitDiffTarget;
use crate::workspace::{InputEditor, WorkspaceAction};
use crate::{
    icons::{render_icon, AppIcon},
    theme::Theme,
};
use std::path::{Path, PathBuf};
use warpui::elements::{
    ChildAnchor, ChildView, ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox, Container,
    CrossAxisAlignment, DispatchEventResult, Element, Empty, EventHandler, Expanded, Fill, Flex,
    Image, MainAxisSize, OffsetPositioning, ParentAnchor, ParentElement, ParentOffsetBounds,
    ScrollbarWidth, Stack, Text,
};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::vec2f;
use warpui::{Entity, EntityId, ReadModel, TypedActionView, UpdateView, ViewContext, ViewHandle};
use warpui_core::elements::{Hoverable, MouseStateHandle};
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, DropShadow, Radius};
use warpui_core::{
    assets::asset_cache::AssetSource, image_cache::CacheOption, text_layout::ClipConfig,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DiffCommentAnchor {
    pub path: PathBuf,
    /// The diff the lines are in; `None` for the file itself, open in the
    /// editor.
    pub target: Option<GitDiffTarget>,
    pub start: usize,
    pub end: usize,
    pub start_deleted: bool,
    pub end_deleted: bool,
}

/// Something a comment can be sent to: an agent already running in this
/// workspace, or an installed agent to start. Shared with browser design
/// notes, which pick from the same menu.
pub(crate) type DiffCommentAgent = crate::workspace::AgentTarget;

/// Where a new agent session opens. Always in this workspace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
    /// Beside what you're looking at.
    Split,
    /// A new tab.
    Tab,
}

impl Placement {
    pub const ALL: [Placement; 2] = [Placement::Split, Placement::Tab];

    pub fn from_settings(settings: &crate::setup::UiSettings) -> Self {
        match settings.diff_comment_placement.as_deref() {
            Some("tab") => Placement::Tab,
            Some("split") => Placement::Split,
            _ if settings.diff_comment_new_tab => Placement::Tab,
            _ => Placement::Split,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Placement::Split => "split",
            Placement::Tab => "tab",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Placement::Split => crate::i18n::intern_label(crate::i18n::translate("workspace.project_sidebar.sidebar_diff_comments.split-pane", "Split pane")),
            Placement::Tab => crate::i18n::intern_label(crate::i18n::translate("workspace.project_sidebar.sidebar_diff_comments.new-tab", "New tab")),
        }
    }

    fn detail(self) -> &'static str {
        match self {
            Placement::Split => crate::i18n::intern_label(crate::i18n::translate("workspace.project_sidebar.sidebar_diff_comments.opens-beside-diff", "Opens beside this diff")),
            Placement::Tab => crate::i18n::intern_label(crate::i18n::translate("workspace.project_sidebar.sidebar_diff_comments.opens-as-tab", "Opens as another tab in this workspace")),
        }
    }

    fn icon(self) -> AppIcon {
        match self {
            Placement::Split => AppIcon::SplitVertical,
            Placement::Tab => AppIcon::Plus,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComposerMenu {
    Agents,
    Placement,
}

#[derive(Clone)]
pub(crate) struct DiffComment {
    pub anchor: DiffCommentAnchor,
    pub workspace: Option<(String, usize)>,
    pub context_hunk: Option<dragent_document::DiffHunk>,
    /// The lines as they were when the comment began.
    pub code: String,
    pub root: PathBuf,
    pub text: String,
    /// The lines `text` has room for in the card.
    pub lines: usize,
    pub agents: Vec<DiffCommentAgent>,
    pub selected: Option<String>,
    pub selection_override: bool,
    pub menu: Option<ComposerMenu>,
    pub menu_active: usize,
    pub search: String,
    pub placement: Placement,
    pub sending: bool,
    pub error: Option<String>,
    pub generation: uuid::Uuid,
    pub scroll: ClippedScrollStateHandle,
}

/// Card metrics: the diff lists reserve exactly this much room.
pub(super) const CARD_WIDTH: f32 = 440.0;
const CARD_MARGIN: f32 = 4.0;
const CARD_PADDING: f32 = 8.0;
const HEADER_HEIGHT: f32 = 18.0;
const ROW_HEIGHT: f32 = 28.0;
const GAP: f32 = 6.0;
/// One written line, and how many show before the field scrolls.
const TEXT_LINE: f32 = 20.0;
const TEXT_LINES: usize = 4;

/// The lines `text` is given room for in a field `width` wide: one to begin
/// with, more as it grows. A guess from the size of the letters; a wrong one
/// costs a line of room, or a scroll, never text.
pub(super) fn text_lines(text: &str, width: f32) -> usize {
    let widest = crate::theme::scaled(CARD_WIDTH - CARD_PADDING * 2.0 - 16.0);
    let letter = crate::theme::type_scale::body() * 0.48;
    let columns = ((width.min(widest) / letter) as usize).max(1);
    text.split('\n')
        .map(|line| line.chars().count().div_ceil(columns).max(1))
        .sum::<usize>()
        .clamp(1, TEXT_LINES)
}

impl DiffComment {
    pub fn matches(&self, path: &Path, target: GitDiffTarget) -> bool {
        self.anchor.path == path && self.anchor.target == Some(target)
    }

    fn field_height(&self) -> f32 {
        TEXT_LINE * self.lines as f32
    }

    /// The height the card takes in the diff, margins included.
    pub fn height(&self) -> f32 {
        crate::theme::scaled(
            CARD_MARGIN * 2.0
                + CARD_PADDING * 2.0
                + HEADER_HEIGHT
                + self.field_height()
                + ROW_HEIGHT
                + GAP * 2.0,
        )
    }

    pub fn chosen(&self) -> Option<&DiffCommentAgent> {
        let key = self.selected.as_ref()?;
        self.agents.iter().find(|agent| agent.key == *key)
    }

    /// "a.rs:3–7".
    fn place(&self) -> String {
        self.for_chat(self.anchor.path.display().to_string()).place()
    }

    /// The comment as a chat's message box takes it, about the file `path`.
    pub fn for_chat(&self, path: String) -> crate::chat::line_comment::LineComment {
        let a = &self.anchor;
        crate::chat::line_comment::LineComment {
            path,
            lines: Some((a.start.min(a.end), a.start.max(a.end))),
            removed: a.start_deleted && a.end_deleted,
            code: self.code.clone(),
            text: self.text.trim().to_string(),
        }
    }

    /// The text the agent receives: where the lines are, then the comment.
    pub fn prompt(&self) -> String {
        let a = &self.anchor;
        let range = if a.start == a.end {
            format!("L{}", a.start)
        } else {
            format!("L{}-L{}", a.start.min(a.end), a.start.max(a.end))
        };
        let side = if a.start_deleted && a.end_deleted {
            " (deleted lines)"
        } else if a.start_deleted != a.end_deleted {
            " (across deletions and additions)"
        } else {
            ""
        };
        format!(
            "In {}:{range}{side}: {}",
            a.path.display(),
            self.text.trim()
        )
        .chars()
        .filter(|ch| !ch.is_control() || *ch == '\n' || *ch == '\t')
        .collect()
    }

    fn send_label(&self) -> String {
        if self.sending {
            return crate::i18n::translate("workspace.project_sidebar.sidebar_diff_comments.sending", "Sending");
        }
        match self.chosen() {
            Some(agent) if crate::workspace::line_comments::goes_to_chat(&agent.key) => {
                crate::i18n::translate("workspace.project_sidebar.sidebar_diff_comments.add-to-chat", "Add to chat")
            }
            _ => crate::i18n::translate("workspace.project_sidebar.sidebar_diff_comments.send", "Send"),
        }
    }

    fn can_send(&self) -> bool {
        !self.sending && !self.text.trim().is_empty() && self.chosen().is_some()
    }
}

impl ProjectSidebarView {
    /// Repaint the card wherever it is drawn. The code editor's diff is
    /// drawn by the workspace, which only redraws when this view emits.
    pub(crate) fn diff_comment_changed(ctx: &mut ViewContext<Self>) {
        ctx.notify();
        ctx.emit(());
    }

    /// A hover handle that survives redraws.
    fn comment_mouse(&self, key: &str) -> MouseStateHandle {
        let mut handles = self.diff_comment_mouse.borrow_mut();
        if handles.len() > 4096 {
            handles.clear();
        }
        handles.entry(key.to_string()).or_default().clone()
    }

    pub(crate) fn begin_diff_comment(
        &mut self,
        path: PathBuf,
        target: Option<GitDiffTarget>,
        start: usize,
        end: usize,
        start_deleted: bool,
        end_deleted: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        let (start, end, start_deleted, end_deleted) = if start <= end {
            (start, end, start_deleted, end_deleted)
        } else {
            (end, start, end_deleted, start_deleted)
        };
        let root = ctx.read_model(&self.model, |m, _| {
            m.git_review_root()
                .unwrap_or(m.workspace_root())
                .to_path_buf()
        });
        let context_hunk = ctx.read_model(&self.model, |model, _| {
            let file = model
                .git_file_diff
                .as_ref()
                .filter(|f| f.relative_path == path && Some(f.target) == target)?;
            let regions = file.diff.unchanged_regions(
                file.old_text.lines().count(),
                file.new_text.lines().count(),
                1,
            );
            for region in &regions {
                let first = if end_deleted {
                    region.old_start
                } else {
                    region.new_start
                };
                if end >= first && end < first + region.line_count {
                    self.git_diff_expanded_regions.insert(region.id);
                }
            }
            if end_deleted
                || file
                    .diff
                    .hunks
                    .iter()
                    .any(|h| h.lines.iter().any(|line| line.new_line == Some(end)))
            {
                return None;
            }
            let region = regions.iter().find(|region| {
                end >= region.new_start && end < region.new_start + region.line_count
            })?;
            let first = start.max(region.new_start).max(end.saturating_sub(80));
            let lines: Vec<_> = file
                .new_text
                .lines()
                .enumerate()
                .skip(first.saturating_sub(1))
                .take(end.saturating_sub(first) + 1)
                .map(|(index, text)| dragent_document::DiffLine {
                    kind: dragent_document::DiffLineKind::Context,
                    old_line: Some(region.old_start + index + 1 - region.new_start),
                    new_line: Some(index + 1),
                    text: text.to_string(),
                })
                .collect();
            Some(dragent_document::DiffHunk {
                lines,
                ..Default::default()
            })
        });
        let settings = crate::setup::UiSettings::load();
        if let Some(target) = target {
            self.git_multi_collapsed.remove(&(path.clone(), target));
            self.git_multi_hunks_collapsed
                .retain(|(p, t, _)| *p != path || *t != target);
        }
        let code = self.commented_code(&path, target, (start, start_deleted), (end, end_deleted), ctx);
        self.diff_comment = Some(DiffComment {
            anchor: DiffCommentAnchor {
                path,
                target,
                start,
                end,
                start_deleted,
                end_deleted,
            },
            workspace: None,
            context_hunk,
            code,
            root,
            text: String::new(),
            agents: vec![],
            selected: None,
            selection_override: false,
            menu: None,
            menu_active: 0,
            search: String::new(),
            placement: Placement::from_settings(&settings),
            sending: false,
            error: None,
            lines: 1,
            generation: uuid::Uuid::new_v4(),
            scroll: ClippedScrollStateHandle::default(),
        });
        ctx.update_view(&self.diff_comment_editor, |editor, ec| {
            editor.set_text("", ec);
            ec.focus_self();
        });
        ctx.update_view(&self.diff_comment_search, |editor, ec| {
            editor.set_text("", ec)
        });
        ctx.dispatch_typed_action_deferred(WorkspaceAction::RefreshDiffCommentAgents);
        self.sync_commented_lines(ctx);
        let generation = self.diff_comment.as_ref().unwrap().generation;
        self.refresh_diff_comment_while_open(generation, ctx);
        Self::diff_comment_changed(ctx);
    }

    /// Keep the agent list current while the card is open: sessions start
    /// and end around it.
    fn refresh_diff_comment_while_open(&self, generation: uuid::Uuid, ctx: &mut ViewContext<Self>) {
        ctx.spawn(
            warpui::r#async::Timer::after(std::time::Duration::from_secs(2)),
            move |view, _, ctx| {
                if view
                    .diff_comment
                    .as_ref()
                    .is_some_and(|c| c.generation == generation)
                {
                    if view.diff_comment.as_ref().is_some_and(|c| !c.sending) {
                        ctx.dispatch_typed_action_deferred(
                            WorkspaceAction::RefreshDiffCommentAgents,
                        );
                    }
                    view.refresh_diff_comment_while_open(generation, ctx);
                }
            },
        );
    }

    /// Agents matching the menu's search, in menu order (running first).
    fn visible_agents(c: &DiffComment) -> Vec<&DiffCommentAgent> {
        crate::workspace::visible_agent_targets(&c.agents, &c.search)
    }

    pub(crate) fn handle_diff_comment_sidebar_action(
        &mut self,
        action: &SidebarAction,
        ctx: &mut ViewContext<Self>,
    ) -> bool {
        match action {
            SidebarAction::DiffCommentStart {
                path,
                target,
                line,
                deleted,
            } => {
                self.diff_comment_drag = Some(DiffCommentAnchor {
                    path: path.clone(),
                    target: Some(*target),
                    start: *line,
                    end: *line,
                    start_deleted: *deleted,
                    end_deleted: *deleted,
                });
            }
            SidebarAction::DiffCommentExtend {
                path,
                target,
                line,
                deleted,
            } => {
                if let Some(a) = &mut self.diff_comment_drag {
                    if a.path == *path && a.target == Some(*target) {
                        a.end = *line;
                        a.end_deleted = *deleted;
                    }
                } else {
                    return true;
                }
            }
            SidebarAction::DiffCommentFinish => {
                let Some(a) = self.diff_comment_drag.take() else {
                    return true;
                };
                self.begin_diff_comment(
                    a.path,
                    a.target,
                    a.start,
                    a.end,
                    a.start_deleted,
                    a.end_deleted,
                    ctx,
                );
            }
            SidebarAction::DiffCommentCancel => {
                if let Some(c) = &mut self.diff_comment {
                    if c.sending {
                        return true;
                    }
                    // Esc closes an open menu before the card.
                    if c.menu.take().is_some() {
                        ctx.update_view(&self.diff_comment_editor, |_, ec| ec.focus_self());
                        Self::diff_comment_changed(ctx);
                        return true;
                    }
                }
                self.diff_comment = None;
                self.diff_comment_drag = None;
                self.sync_commented_lines(ctx);
            }
            SidebarAction::DiffCommentMenu(menu) => {
                if let Some(c) = &mut self.diff_comment {
                    c.menu = (c.menu != Some(*menu)).then_some(*menu);
                    c.menu_active = 0;
                }
                if *menu == ComposerMenu::Agents {
                    ctx.dispatch_typed_action_deferred(WorkspaceAction::RefreshDiffCommentAgents);
                }
                if self
                    .diff_comment
                    .as_ref()
                    .is_some_and(|c| c.menu == Some(ComposerMenu::Agents))
                {
                    ctx.update_view(&self.diff_comment_search, |editor, ec| {
                        editor.set_text("", ec);
                        ec.focus_self();
                    });
                } else {
                    ctx.update_view(&self.diff_comment_editor, |_, ec| ec.focus_self());
                }
            }
            SidebarAction::DiffCommentPickerMove(direction) => {
                if let Some(c) = &mut self.diff_comment {
                    let count = match c.menu {
                        Some(ComposerMenu::Agents) => Self::visible_agents(c).len(),
                        Some(ComposerMenu::Placement) => Placement::ALL.len(),
                        None => 0,
                    };
                    if count > 0 {
                        c.menu_active =
                            (c.menu_active as i32 + direction).rem_euclid(count as i32) as usize;
                    }
                }
            }
            SidebarAction::DiffCommentPickerAccept => {
                let choice = self.diff_comment.as_ref().and_then(|c| match c.menu {
                    Some(ComposerMenu::Agents) => Self::visible_agents(c)
                        .get(c.menu_active)
                        .map(|agent| SidebarAction::DiffCommentChoose(agent.key.clone())),
                    Some(ComposerMenu::Placement) => Placement::ALL
                        .get(c.menu_active)
                        .map(|placement| SidebarAction::DiffCommentPlacement(*placement)),
                    None => None,
                });
                if let Some(choice) = choice {
                    self.handle_diff_comment_sidebar_action(&choice, ctx);
                }
            }
            SidebarAction::DiffCommentClearSearch => {
                ctx.update_view(&self.diff_comment_search, |editor, ec| {
                    editor.set_text("", ec);
                    ec.focus_self();
                });
            }
            SidebarAction::DiffCommentPickerDismiss => {
                if let Some(c) = &mut self.diff_comment {
                    c.menu = None;
                }
                ctx.update_view(&self.diff_comment_editor, |_, ec| ec.focus_self());
            }
            SidebarAction::DiffCommentChoose(key) => {
                if let Some(c) = &mut self.diff_comment {
                    if c.agents.iter().any(|a| a.key == *key) {
                        c.selected = Some(key.clone());
                        c.selection_override = true;
                        c.menu = None;
                    }
                }
                crate::workspace::remember_agent_target(key);
                ctx.update_view(&self.diff_comment_editor, |_, ec| ec.focus_self());
            }
            SidebarAction::DiffCommentPlacement(placement) => {
                if let Some(c) = &mut self.diff_comment {
                    c.placement = *placement;
                    c.menu = None;
                }
                let mut settings = crate::setup::UiSettings::load();
                settings.diff_comment_placement = Some(placement.key().into());
                settings.diff_comment_new_tab = *placement == Placement::Tab;
                settings.save();
                ctx.update_view(&self.diff_comment_editor, |_, ec| ec.focus_self());
            }
            SidebarAction::DiffCommentSend => {
                if self
                    .diff_comment
                    .as_ref()
                    .is_some_and(DiffComment::can_send)
                {
                    ctx.dispatch_typed_action_deferred(WorkspaceAction::SendDiffComment);
                }
            }
            _ => return false,
        }
        Self::diff_comment_changed(ctx);
        true
    }
}

impl ProjectSidebarView {
    /// The E2E automation bridge's handle on the comment card: `start:<path>:<line>`
    /// opens a card on a working-tree line, `text:<comment>`, `agents` (menu),
    /// `choose:<key>`, `send`; anything else only reads the card's state.
    pub(crate) fn diff_comment_automation(
        &mut self,
        action: &str,
        ctx: &mut ViewContext<Self>,
    ) -> serde_json::Value {
        let (verb, rest) = action.split_once(':').unwrap_or((action, ""));
        match verb {
            "start" => {
                let Some((path, line)) = rest.rsplit_once(':') else {
                    return serde_json::json!({"ok": false, "error": "start:<path>:<line>"});
                };
                self.diff_comment_drag = Some(DiffCommentAnchor {
                    path: path.into(),
                    target: Some(GitDiffTarget::Unstaged),
                    start: line.parse().unwrap_or(1),
                    end: line.parse().unwrap_or(1),
                    start_deleted: false,
                    end_deleted: false,
                });
                self.handle_action(&SidebarAction::DiffCommentFinish, ctx);
            }
            // A line of the file itself, open in the editor.
            "line" => {
                let line = rest.parse().unwrap_or(1);
                self.begin_file_comment(line, line, ctx);
            }
            "text" => {
                let text = rest.to_string();
                ctx.update_view(&self.diff_comment_editor, |editor, ec| {
                    editor.set_text("", ec);
                    editor.insert_text_at_cursor(&text, ec);
                });
            }
            "agents" => {
                self.handle_action(&SidebarAction::DiffCommentMenu(ComposerMenu::Agents), ctx)
            }
            "choose" => {
                self.handle_action(&SidebarAction::DiffCommentChoose(rest.to_string()), ctx)
            }
            "send" => self.handle_action(&SidebarAction::DiffCommentSend, ctx),
            _ => {}
        }
        let comment = self.diff_comment.as_ref();
        serde_json::json!({
            "ok": true,
            "open": comment.is_some(),
            "text": comment.map(|c| c.text.clone()),
            "selected": comment.and_then(|c| c.selected.clone()),
            "menu": comment.is_some_and(|c| c.menu.is_some()),
            "sending": comment.is_some_and(|c| c.sending),
            "error": comment.and_then(|c| c.error.clone()),
            "agents": comment.map_or_else(Vec::new, |c| {
                c.agents
                    .iter()
                    .map(|a| serde_json::json!({"key": a.key, "title": a.title, "existing": a.existing}))
                    .collect()
            }),
        })
    }
}

fn agent_icon(agent: &DiffCommentAgent, theme: &Theme, size: f32) -> Box<dyn Element> {
    crate::workspace::agent_target_image(Some(agent), theme, size)
}

fn one_line(
    text: String,
    ui: FamilyId,
    size: f32,
    color: warpui::color::ColorU,
) -> Box<dyn Element> {
    Text::new(text, ui, crate::theme::text_size(size))
        .with_color(color)
        .soft_wrap(false)
        .with_clip(ClipConfig::ellipsis())
        .finish()
}

impl ProjectSidebarView {
    /// A compact control in the card's footer: icon, label, chevron. It is
    /// never wider than `max_width`; a long label ends in an ellipsis.
    fn composer_chip(
        &self,
        key: &str,
        icon: Box<dyn Element>,
        label: String,
        open: bool,
        max_width: f32,
        action: SidebarAction,
    ) -> Box<dyn Element> {
        let (theme, ui, id) = (self.theme, self.ui_font, self.view_id);
        let chip = Hoverable::new(self.comment_mouse(key), move |state| {
            Container::new(
                Flex::row()
                    .with_main_axis_size(MainAxisSize::Min)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(6.0)
                    .with_child(icon)
                    .with_child(
                        warpui::elements::Shrinkable::new(
                            1.0,
                            one_line(label, ui, 12.0, theme.main_text()),
                        )
                        .finish(),
                    )
                    .with_child(render_icon(AppIcon::ChevronDown, theme.sub_text(), 10.0))
                    .finish(),
            )
            .with_padding_left(8.0)
            .with_padding_right(7.0)
            .with_padding_top(5.0)
            .with_padding_bottom(5.0)
            .with_background_color(if open || state.is_hovered() {
                theme.surface_2()
            } else {
                theme.surface_1()
            })
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(id, action.clone()))
        .finish();
        // The label shrinks, so the chip needs a bounded width to shrink in.
        ConstrainedBox::new(chip)
            .with_max_width(crate::theme::scaled(max_width))
            .finish()
    }

    fn composer_button(
        &self,
        key: &str,
        label: &str,
        primary: bool,
        enabled: bool,
        action: SidebarAction,
    ) -> Box<dyn Element> {
        let (theme, ui, id) = (self.theme, self.ui_font, self.view_id);
        let label = label.to_string();
        let shortcut = if cfg!(target_os = "macos") {
            "⌘↵"
        } else {
            "Ctrl↵"
        };
        let button = Hoverable::new(self.comment_mouse(key), move |state| {
            let (background, foreground) = match (primary, enabled) {
                (true, true) => (
                    if state.is_hovered() {
                        crate::workspace::panel_nav::with_alpha(theme.accent, 0.85)
                    } else {
                        theme.accent
                    },
                    theme.background,
                ),
                (true, false) => (theme.surface_2(), theme.disabled_text()),
                (false, _) => (
                    if state.is_hovered() {
                        theme.surface_2()
                    } else {
                        warpui::color::ColorU::transparent_black()
                    },
                    theme.sub_text(),
                ),
            };
            let mut row = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.0)
                .with_child(
                    Text::new(label.clone(), ui, crate::theme::type_scale::body())
                        .with_color(foreground)
                        .finish(),
                );
            if primary {
                row = row.with_child(
                    Text::new(
                        shortcut.to_string(),
                        ui,
                        crate::theme::type_scale::caption(),
                    )
                    .with_color(crate::workspace::panel_nav::with_alpha(foreground, 0.7))
                    .finish(),
                );
            }
            Container::new(row.finish())
                .with_padding_left(10.0)
                .with_padding_right(10.0)
                .with_padding_top(5.0)
                .with_padding_bottom(5.0)
                .with_background_color(background)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
                .finish()
        });
        if enabled {
            button
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(id, action.clone()))
                .finish()
        } else {
            button.finish()
        }
    }

    /// One row in a composer menu: icon, title, detail, and a check when chosen.
    fn menu_row(
        &self,
        key: &str,
        icon: Box<dyn Element>,
        title: String,
        detail: String,
        chosen: bool,
        active: bool,
        action: SidebarAction,
    ) -> Box<dyn Element> {
        let (theme, ui, id) = (self.theme, self.ui_font, self.view_id);
        Hoverable::new(self.comment_mouse(key), move |state| {
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(9.0)
                    .with_child(icon)
                    .with_child(
                        Expanded::new(
                            1.0,
                            Flex::column()
                                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                                .with_spacing(1.0)
                                .with_child(one_line(title, ui, 12.5, theme.main_text()))
                                .with_child(one_line(detail, ui, 11.0, theme.sub_text()))
                                .finish(),
                        )
                        .finish(),
                    )
                    .with_child(if chosen {
                        render_icon(AppIcon::Check, theme.accent, 12.0)
                    } else {
                        Empty::new().finish()
                    })
                    .finish(),
            )
            .with_padding_left(8.0)
            .with_padding_right(8.0)
            .with_padding_top(6.0)
            .with_padding_bottom(6.0)
            .with_background_color(if active || state.is_hovered() {
                theme.surface_2()
            } else {
                warpui::color::ColorU::transparent_black()
            })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(id, action.clone()))
        .finish()
    }

    fn menu_heading(&self, text: &str) -> Box<dyn Element> {
        Container::new(one_line(
            text.to_string(),
            self.ui_font,
            10.5,
            self.theme.disabled_text(),
        ))
        .with_padding_left(8.0)
        .with_padding_top(6.0)
        .with_padding_bottom(3.0)
        .finish()
    }

    /// A floating menu under a chip; arrow keys, Enter and Esc work in it.
    fn menu_panel(&self, content: Box<dyn Element>, width: f32) -> Box<dyn Element> {
        let id = self.view_id;
        let panel = ConstrainedBox::new(
            Container::new(content)
                .with_uniform_padding(6.0)
                .with_background_color(self.theme.float_surface())
                .with_border(Border::all(1.0).with_border_color(self.theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                .with_drop_shadow(DropShadow::new_with_standard_offset_and_spread(
                    self.theme.shadow(90),
                ))
                .finish(),
        )
        .with_width(crate::theme::scaled(width))
        .finish();
        EventHandler::new(panel)
            .with_always_handle()
            .on_keydown(move |ctx, _, key| {
                let action = match key.key.as_str() {
                    "up" => SidebarAction::DiffCommentPickerMove(-1),
                    "down" => SidebarAction::DiffCommentPickerMove(1),
                    "enter" if !key.cmd && !key.ctrl => SidebarAction::DiffCommentPickerAccept,
                    "escape" => SidebarAction::DiffCommentPickerDismiss,
                    _ => return DispatchEventResult::PropagateToParent,
                };
                ctx.dispatch_typed_action_for(id, action);
                DispatchEventResult::StopPropagation
            })
            .finish()
    }

    /// The shared agent menu (running sessions, then new agents), with this
    /// card's arrow keys, Enter and Esc.
    fn agent_menu(&self, c: &DiffComment) -> Box<dyn Element> {
        let id = self.view_id;
        let menu =
            crate::workspace::render_agent_target_menu(crate::workspace::AgentTargetMenuProps {
                theme: &self.theme,
                ui: self.ui_font,
                states: &self.diff_comment_mouse,
                scroll: &c.scroll,
                search_editor: &self.diff_comment_search,
                search: &c.search,
                targets: &c.agents,
                selected: c.selected.as_deref(),
                active: Some(c.menu_active),
                pick: std::rc::Rc::new(move |ctx, key| {
                    ctx.dispatch_typed_action_for(id, SidebarAction::DiffCommentChoose(key))
                }),
                clear_search: std::rc::Rc::new(move |ctx| {
                    ctx.dispatch_typed_action_for(id, SidebarAction::DiffCommentClearSearch)
                }),
            });
        EventHandler::new(menu)
            .with_always_handle()
            .on_keydown(move |ctx, _, key| {
                let action = match key.key.as_str() {
                    "up" => SidebarAction::DiffCommentPickerMove(-1),
                    "down" => SidebarAction::DiffCommentPickerMove(1),
                    "enter" if !key.cmd && !key.ctrl => SidebarAction::DiffCommentPickerAccept,
                    "escape" => SidebarAction::DiffCommentPickerDismiss,
                    _ => return DispatchEventResult::PropagateToParent,
                };
                ctx.dispatch_typed_action_for(id, action);
                DispatchEventResult::StopPropagation
            })
            .finish()
    }

    fn placement_menu(&self, c: &DiffComment) -> Box<dyn Element> {
        let theme = self.theme;
        let mut list = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Min)
            .with_child(self.menu_heading(&crate::i18n::translate("workspace.project_sidebar.sidebar_diff_comments.open-new-session-in", "Open the new session in")));
        for (index, placement) in Placement::ALL.into_iter().enumerate() {
            list = list.with_child(self.menu_row(
                &format!("diff_comment_place_{}", placement.key()),
                render_icon(
                    placement.icon(),
                    theme.sub_text(),
                    crate::theme::scaled(15.0),
                ),
                placement.label().into(),
                placement.detail().into(),
                c.placement == placement,
                index == c.menu_active,
                SidebarAction::DiffCommentPlacement(placement),
            ));
        }
        self.menu_panel(list.finish(), 290.0)
    }

    fn with_menu(&self, anchor: Box<dyn Element>, menu: Box<dyn Element>) -> Box<dyn Element> {
        Stack::new()
            .with_child(anchor)
            .with_positioned_overlay_child(
                menu,
                OffsetPositioning::offset_from_parent(
                    vec2f(0.0, 4.0),
                    ParentOffsetBounds::WindowByPosition,
                    ParentAnchor::BottomLeft,
                    ChildAnchor::TopLeft,
                ),
            )
            .finish()
    }

    pub(super) fn render_composer(&self, c: &DiffComment) -> Box<dyn Element> {
        let (theme, ui, id) = (self.theme, self.ui_font, self.view_id);
        let close = Hoverable::new(self.comment_mouse("diff_comment_close"), move |state| {
            Container::new(render_icon(
                AppIcon::XClose,
                if state.is_hovered() {
                    theme.main_text()
                } else {
                    theme.sub_text()
                },
                11.0,
            ))
            .with_uniform_padding(3.0)
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action_for(id, SidebarAction::DiffCommentCancel)
        })
        .finish();
        let header = ConstrainedBox::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.0)
                .with_child(render_icon(AppIcon::MessageSquare, theme.accent, 12.0))
                .with_child(
                    Expanded::new(
                        1.0,
                        one_line(c.place(), self.mono_font, 11.5, theme.sub_text()),
                    )
                    .finish(),
                )
                .with_child(close)
                .finish(),
        )
        .with_height(crate::theme::scaled(HEADER_HEIGHT))
        .finish();

        let editor = ConstrainedBox::new(ChildView::new(&self.diff_comment_editor).finish())
            .with_height(crate::theme::scaled(c.field_height()))
            .finish();

        // Who gets it, and (for a new agent) where it opens.
        let chosen = c.chosen();
        let agent_label = chosen
            .map(DiffCommentAgent::chip_label)
            .unwrap_or_else(|| crate::i18n::translate("workspace.project_sidebar.sidebar_diff_comments.pick-an-agent", "Pick an agent").into());
        let agent_chip_icon = match chosen {
            Some(agent) => agent_icon(agent, &theme, crate::theme::scaled(14.0)),
            None => render_icon(AppIcon::Agent, theme.sub_text(), crate::theme::scaled(14.0)),
        };
        let agent_open = c.menu == Some(ComposerMenu::Agents);
        let mut agent_chip = self.composer_chip(
            "diff_comment_agent_chip",
            agent_chip_icon,
            agent_label,
            agent_open,
            220.0,
            SidebarAction::DiffCommentMenu(ComposerMenu::Agents),
        );
        if agent_open {
            agent_chip = self.with_menu(agent_chip, self.agent_menu(c));
        }
        let mut choices = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(warpui::elements::Shrinkable::new(1.0, agent_chip).finish());
        if chosen.is_some_and(|agent| !agent.existing) {
            let placement_open = c.menu == Some(ComposerMenu::Placement);
            let mut placement_chip = self.composer_chip(
                "diff_comment_place_chip",
                render_icon(
                    c.placement.icon(),
                    theme.sub_text(),
                    crate::theme::scaled(13.0),
                ),
                c.placement.label().into(),
                placement_open,
                140.0,
                SidebarAction::DiffCommentMenu(ComposerMenu::Placement),
            );
            if placement_open {
                placement_chip = self.with_menu(placement_chip, self.placement_menu(c));
            }
            choices = choices.with_child(placement_chip);
        }
        let send = c.send_label();
        let footer = ConstrainedBox::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.0)
                .with_child(Expanded::new(1.0, choices.finish()).finish())
                .with_child(self.composer_button(
                    "diff_comment_send",
                    &send,
                    true,
                    c.can_send(),
                    SidebarAction::DiffCommentSend,
                ))
                .finish(),
        )
        .with_height(crate::theme::scaled(ROW_HEIGHT))
        .finish();

        let body = Flex::column()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(crate::theme::scaled(GAP))
            .with_child(header)
            .with_child(editor)
            .with_child(footer);
        let card = Container::new(body.finish())
            .with_uniform_padding(crate::theme::scaled(CARD_PADDING))
            .with_background_color(theme.float_surface())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
            .with_drop_shadow(DropShadow::new_with_standard_offset_and_spread(
                theme.shadow(70),
            ))
            .finish();
        let card = ConstrainedBox::new(
            Container::new(card)
                .with_padding_left(8.0)
                .with_padding_right(8.0)
                .with_padding_top(crate::theme::scaled(CARD_MARGIN))
                .with_padding_bottom(crate::theme::scaled(CARD_MARGIN))
                .finish(),
        )
        .with_max_width(crate::theme::scaled(CARD_WIDTH))
        .with_height(c.height())
        .finish();
        EventHandler::new(card)
            .on_keydown(move |ctx, _, key| {
                if key.key == "escape" {
                    ctx.dispatch_typed_action_for(id, SidebarAction::DiffCommentCancel);
                    return DispatchEventResult::StopPropagation;
                }
                if key.key == "enter" && (key.cmd || key.ctrl) {
                    ctx.dispatch_typed_action_for(id, SidebarAction::DiffCommentSend);
                    return DispatchEventResult::StopPropagation;
                }
                DispatchEventResult::PropagateToParent
            })
            .finish()
    }
}

pub(crate) fn comment_gutter(
    content: Box<dyn Element>,
    path: &Path,
    target: GitDiffTarget,
    line: usize,
    deleted: bool,
    id: EntityId,
) -> Box<dyn Element> {
    let start_path = path.to_path_buf();
    EventHandler::new(content)
        .on_left_mouse_down(move |ctx, _, _| {
            ctx.dispatch_typed_action_for(
                id,
                SidebarAction::DiffCommentStart {
                    path: start_path.clone(),
                    target,
                    line,
                    deleted,
                },
            );
            DispatchEventResult::StopPropagation
        })
        .finish()
}

pub(crate) fn comment_row(
    content: Box<dyn Element>,
    path: &Path,
    target: GitDiffTarget,
    line: usize,
    deleted: bool,
    id: EntityId,
) -> Box<dyn Element> {
    let drag_path = path.to_path_buf();
    let path = path.to_path_buf();
    EventHandler::new(content)
        .on_mouse_dragged(move |ctx, _, _| {
            ctx.dispatch_typed_action_for(
                id,
                SidebarAction::DiffCommentExtend {
                    path: drag_path.clone(),
                    target,
                    line,
                    deleted,
                },
            );
            DispatchEventResult::PropagateToParent
        })
        .on_mouse_in(
            move |ctx, _, _| {
                ctx.dispatch_typed_action_for(
                    id,
                    SidebarAction::DiffCommentExtend {
                        path: path.clone(),
                        target,
                        line,
                        deleted,
                    },
                );
                DispatchEventResult::PropagateToParent
            },
            None,
        )
        .on_left_mouse_up(move |ctx, _, _| {
            ctx.dispatch_typed_action_for(id, SidebarAction::DiffCommentFinish);
            DispatchEventResult::PropagateToParent
        })
        .finish()
}

fn line_key(path: &Path, target: GitDiffTarget, line: usize, deleted: bool) -> String {
    format!("diff_line:{}:{target:?}:{line}:{deleted}", path.display())
}

impl ProjectSidebarView {
    pub(crate) fn comment_for_file(
        &self,
        path: &Path,
        target: GitDiffTarget,
    ) -> Option<&DiffComment> {
        self.diff_comment
            .as_ref()
            .filter(|c| c.matches(path, target))
    }

    pub(crate) fn render_comment_after(
        &self,
        path: &Path,
        target: GitDiffTarget,
        line: usize,
        deleted: bool,
    ) -> Option<Box<dyn Element>> {
        let c = self.comment_for_file(path, target)?;
        if c.anchor.end != line || c.anchor.end_deleted != deleted {
            return None;
        }
        Some(self.render_composer(c))
    }

    pub(crate) fn diff_comment_row(
        &self,
        row: Box<dyn Element>,
        path: &Path,
        target: GitDiffTarget,
        line: usize,
        deleted: bool,
    ) -> Box<dyn Element> {
        let anchor = self
            .diff_comment_drag
            .as_ref()
            .or_else(|| self.diff_comment.as_ref().map(|c| &c.anchor));
        let selected = anchor.is_some_and(|a| {
            a.path == path
                && a.target == Some(target)
                && line >= a.start.min(a.end)
                && line <= a.start.max(a.end)
                && (a.start_deleted != a.end_deleted || deleted == a.start_deleted)
        });
        let row = if selected {
            Container::new(row)
                .with_background_color(crate::workspace::panel_nav::with_alpha(
                    self.theme.accent,
                    0.16,
                ))
                .finish()
        } else {
            row
        };
        // Hovering anywhere on the line reveals its gutter +.
        let row = Hoverable::new(
            self.comment_mouse(&line_key(path, target, line, deleted)),
            move |_| row,
        )
        .finish();
        comment_row(row, path, target, line, deleted, self.view_id)
    }

    pub(crate) fn diff_comment_gutter(
        &self,
        path: &Path,
        target: GitDiffTarget,
        line: usize,
        deleted: bool,
    ) -> Box<dyn Element> {
        let theme = self.theme;
        let font = self.ui_font;
        let line_hovered = self
            .comment_mouse(&line_key(path, target, line, deleted))
            .lock()
            .map(|state| state.is_hovered())
            .unwrap_or(false);
        let plus_key = format!("{}:plus", line_key(path, target, line, deleted));
        let button = Hoverable::new(self.comment_mouse(&plus_key), move |state| {
            let shown = line_hovered || state.is_hovered();
            let mark = if shown {
                Container::new(render_icon(
                    AppIcon::Plus,
                    if state.is_hovered() {
                        theme.background
                    } else {
                        theme.accent
                    },
                    crate::theme::scaled(10.0),
                ))
                .with_uniform_padding(2.0)
                .with_background_color(if state.is_hovered() {
                    theme.accent
                } else {
                    crate::workspace::panel_nav::with_alpha(theme.accent, 0.18)
                })
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
                .finish()
            } else {
                Empty::new().finish()
            };
            let button = ConstrainedBox::new(warpui::elements::Align::new(mark).finish())
                .with_width(crate::theme::scaled(18.0))
                .with_height(crate::theme::scaled(18.0))
                .finish();
            super::sidebar_explorer::buffer_search_tooltip(
                button,
                state.is_hovered(),
                &crate::i18n::translate("workspace.project_sidebar.sidebar_diff_comments.comment-tooltip", "Comment for an agent · drag to cover more lines"),
                &theme,
                font,
            )
        })
        .with_cursor(Cursor::PointingHand)
        .finish();
        comment_gutter(button, path, target, line, deleted, self.view_id)
    }

    pub(crate) fn diff_comment_context_row(
        &self,
        row: Box<dyn Element>,
        file: &crate::git_status::diff_head::GitFileDiff,
        line: usize,
    ) -> Box<dyn Element> {
        let row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(self.diff_comment_gutter(&file.relative_path, file.target, line, false))
            .with_child(Expanded::new(1.0, row).finish())
            .finish();
        let row = self.diff_comment_row(row, &file.relative_path, file.target, line, false);
        if let Some(composer) =
            self.render_comment_after(&file.relative_path, file.target, line, false)
        {
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(row)
                .with_child(composer)
                .finish()
        } else {
            row
        }
    }
}

#[cfg(test)]
#[path = "sidebar_diff_comments_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "sidebar_diff_comments_layout_tests.rs"]
mod layout_tests;
