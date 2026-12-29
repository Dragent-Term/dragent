//! The Changes column of a workspace holding several git repositories: one
//! foldable section per repository in a single scrolling list, plus what the
//! panel remembers for each of them (folding, hover states, unsent commit
//! messages).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use warpui::color::ColorU;
use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, DispatchEventResult, Element, Empty,
    EventHandler, Expanded, Flex, MainAxisAlignment, MainAxisSize, ParentElement, Point,
    Shrinkable, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::geometry::vector::Vector2F;
use warpui::UpdateView as _;
use warpui::{
    AfterLayoutContext, AppContext, EntityId, EventContext, LayoutContext, PaintContext,
    SizeConstraint, ViewContext,
};
use warpui_core::elements::{ui_line_height_ratio, Hoverable, MouseStateHandle};
use warpui_core::event::DispatchedEvent;
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;
use warpui_core::units::Pixels;

use super::sidebar_explorer::buffer_search_tooltip;
use super::sidebar_githistory::{GIT_FILE_ROW_HEIGHT, GIT_GROUP_HEADER_HEIGHT};
use super::sidebar_gitstatus::{render_git_file_row, render_git_group_header};
use super::view::{GitHistoryState, GitPanelMode, ProjectSidebarView, SidebarAction, META_SIZE};
use super::{GitPanelRepository, GitPanelState};
use crate::console::git_status::{GitDiffFileStat, GitStatus, GitStatusEntry};
use crate::icons::{render_icon, AppIcon};
use crate::theme::Theme;
use crate::workspace::WorkspaceAction;

type MouseStates = RefCell<HashMap<String, MouseStateHandle>>;

/// What decides a section's height, so a height measured for another shape
/// is never used.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SectionShape {
    open: bool,
    group_headers: usize,
    rows: usize,
}

type MeasuredSection = Rc<Cell<Option<(SectionShape, f32)>>>;

/// What the panel remembers for each repository of the stacked list.
#[derive(Default)]
pub(crate) struct RepositorySections {
    /// Sections the person folded or unfolded; the others are open.
    open: HashMap<PathBuf, bool>,
    /// Folded Staged (`true`) and Unstaged (`false`) groups.
    folded_groups: HashSet<(PathBuf, bool)>,
    /// Unsent commit messages of the repositories the box isn't showing.
    drafts: HashMap<PathBuf, String>,
    /// Two repositories can hold the same relative path, so each has its own.
    mouse: RefCell<HashMap<PathBuf, Rc<MouseStates>>>,
    measured: RefCell<HashMap<PathBuf, MeasuredSection>>,
    /// Where each section started in the list when it was last drawn.
    tops: RefCell<Vec<(PathBuf, f32)>>,
}

impl RepositorySections {
    pub(crate) fn is_open(&self, root: &Path) -> bool {
        self.open.get(root).copied().unwrap_or(true)
    }

    pub(crate) fn set_open(&mut self, root: &Path, open: bool) {
        self.open.insert(root.to_path_buf(), open);
    }

    pub(crate) fn group_folded(&self, root: &Path, staged: bool) -> bool {
        self.folded_groups.contains(&(root.to_path_buf(), staged))
    }

    pub(crate) fn toggle_group(&mut self, root: &Path, staged: bool) {
        let key = (root.to_path_buf(), staged);
        if !self.folded_groups.remove(&key) {
            self.folded_groups.insert(key);
        }
    }

    pub(crate) fn set_draft(&mut self, root: &Path, text: &str) {
        if text.is_empty() {
            self.drafts.remove(root);
        } else {
            self.drafts.insert(root.to_path_buf(), text.to_string());
        }
    }

    /// The commit box moves from `previous` to `picked` while it holds
    /// `current`. Returns the text it shows next, `None` to leave it alone.
    pub(crate) fn swap_draft(
        &mut self,
        previous: Option<&Path>,
        picked: Option<&Path>,
        current: &str,
    ) -> Option<String> {
        if previous == picked {
            return None;
        }
        match previous {
            Some(previous) => self.set_draft(previous, current),
            // Text that belongs to no repository yet goes along.
            None if !current.is_empty() => return None,
            None => {}
        }
        Some(
            picked
                .and_then(|picked| self.drafts.remove(picked))
                .unwrap_or_default(),
        )
    }

    fn mouse_states(&self, root: &Path) -> Rc<MouseStates> {
        self.mouse
            .borrow_mut()
            .entry(root.to_path_buf())
            .or_default()
            .clone()
    }

    fn measured(&self, root: &Path) -> MeasuredSection {
        self.measured
            .borrow_mut()
            .entry(root.to_path_buf())
            .or_default()
            .clone()
    }

    fn top_of(&self, root: &Path) -> Option<f32> {
        self.tops
            .borrow()
            .iter()
            .find(|(section, _)| section == root)
            .map(|(_, top)| *top)
    }
}

impl ProjectSidebarView {
    /// The Changes column moved to another repository of the workspace: its
    /// history starts over, and the commit box shows its own unsent message.
    pub(crate) fn changes_repository_picked(
        &mut self,
        previous: Option<&Path>,
        picked: Option<&Path>,
        ctx: &mut ViewContext<Self>,
    ) {
        self.git_history = GitHistoryState::Loading;
        self.git_history_scroll.scroll_to(Pixels::zero());
        if self.git_panel_mode == GitPanelMode::History {
            self.load_git_history(ctx);
        }
        if previous != picked {
            // An armed discard names only a relative path: it must not
            // confirm the same path in the other repository. The caller may
            // still hold the state it read `previous` from.
            if let Ok(mut state) = self.git_panel.try_borrow_mut() {
                state.armed_discard = None;
            }
            let current = self
                .git_commit_editor
                .read(ctx, |editor, _| editor.get_text().to_string());
            if let Some(text) = self.git_repositories.swap_draft(previous, picked, &current) {
                let editor = self.git_commit_editor.clone();
                ctx.update_view(&editor, |editor, editor_ctx| {
                    editor.set_text(&text, editor_ctx);
                });
            }
        }
        ctx.notify();
    }

    /// A commit in `root` succeeded: its message is spent.
    pub(crate) fn clear_commit_message_of(&mut self, root: &Path, ctx: &mut ViewContext<Self>) {
        if self.git_repository_is_active(root) {
            self.git_operation_completed(true, ctx);
        } else {
            self.git_repositories.set_draft(root, "");
            ctx.notify();
        }
    }

    pub(crate) fn git_repository_is_active(&self, root: &Path) -> bool {
        self.git_panel.borrow().cwd.as_deref() == Some(root)
    }

    pub(crate) fn set_git_repository_open(
        &mut self,
        root: &Path,
        open: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        self.git_repositories.set_open(root, open);
        if open {
            ctx.dispatch_typed_action_deferred(WorkspaceAction::FocusChangesRepository {
                repo: root.to_path_buf(),
            });
        } else if let Some(top) = self.git_repositories.top_of(root) {
            // Folded from its pinned header: stay at the section instead of
            // landing somewhere in the ones below it.
            if self.git_changes_scroll.scroll_start().as_f32() > top {
                self.git_changes_scroll.scroll_to(Pixels::new(top));
            }
        }
        ctx.notify();
    }
}

/// `action`, run in `repo` when it is known.
pub(crate) fn in_repository(repo: Option<&Path>, action: WorkspaceAction) -> WorkspaceAction {
    match repo {
        Some(repo) => WorkspaceAction::InGitRepository {
            repo: repo.to_path_buf(),
            action: Box::new(action),
        },
        None => action,
    }
}

/// Whether the "click again to confirm" of `key` is still fresh (6s).
pub(crate) fn discard_armed(state: &GitPanelState, key: &str) -> bool {
    state
        .armed_discard
        .as_ref()
        .is_some_and(|(armed_key, armed_at)| {
            armed_key == key && armed_at.elapsed() < std::time::Duration::from_secs(6)
        })
}

/// `filter` is already trimmed and lowercased; empty matches everything.
fn matches_filter(entry: &GitStatusEntry, filter: &str) -> bool {
    filter.is_empty() || entry.rel_path.to_lowercase().contains(filter)
}

/// Changed files that match the filter, each counted once.
pub(crate) fn matching_files(status: &GitStatus, filter: &str) -> usize {
    status
        .entries
        .iter()
        .filter(|entry| matches_filter(entry, filter))
        .count()
}

/// A repository's changes as the panel groups them. The two flags ignore
/// the filter; the lists hold only the files that match it, unsorted.
pub(crate) struct ChangeGroups<'a> {
    pub(crate) has_staged: bool,
    pub(crate) has_changes: bool,
    pub(crate) staged: Vec<&'a GitStatusEntry>,
    pub(crate) changes: Vec<&'a GitStatusEntry>,
}

impl<'a> ChangeGroups<'a> {
    pub(crate) fn new(status: &'a GitStatus, filter: &str) -> Self {
        let is_staged = |entry: &GitStatusEntry| entry.index != ' ' && entry.index != '?';
        let is_changed = |entry: &GitStatusEntry| entry.work != ' ';
        Self {
            has_staged: status.entries.iter().any(is_staged),
            has_changes: status.entries.iter().any(is_changed),
            staged: status
                .entries
                .iter()
                .filter(|entry| is_staged(entry) && matches_filter(entry, filter))
                .collect(),
            changes: status
                .entries
                .iter()
                .filter(|entry| is_changed(entry) && matches_filter(entry, filter))
                .collect(),
        }
    }
}

/// Source-control view mode + group order from Version Control.
/// List keeps status grouping; Tree sorts by path. Group order selects the sort key.
fn sorted_entries<'a>(entries: &[&'a GitStatusEntry]) -> Vec<&'a GitStatusEntry> {
    let mut list = entries.to_vec();
    match crate::settings::git_consumers::sc_group_order() {
        crate::settings::ScGroupOrder::Path => {
            list.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
        }
        crate::settings::ScGroupOrder::FileType => {
            list.sort_by(|a, b| {
                let ext = |p: &str| p.rsplit('.').next().unwrap_or("").to_lowercase();
                ext(&a.rel_path)
                    .cmp(&ext(&b.rel_path))
                    .then_with(|| a.rel_path.cmp(&b.rel_path))
            });
        }
        crate::settings::ScGroupOrder::Status => {
            if matches!(
                crate::settings::git_consumers::sc_view_mode(),
                crate::settings::ScViewMode::Tree
            ) {
                list.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
            } else {
                list.sort_by(|a, b| {
                    (a.index, a.work, &a.rel_path).cmp(&(b.index, b.work, &b.rel_path))
                });
            }
        }
    }
    list
}

/// The Staged and Unstaged groups with their file rows, for the
/// single-repository list and for each section of the stacked one.
pub(crate) struct ChangeGroupRows<'a> {
    pub(crate) groups: &'a ChangeGroups<'a>,
    pub(crate) diff_files: &'a [GitDiffFileStat],
    pub(crate) git_root: Option<&'a Path>,
    pub(crate) stacked: bool,
    pub(crate) staged_folded: bool,
    pub(crate) changes_folded: bool,
    pub(crate) armed: &'a dyn Fn(&str) -> bool,
    pub(crate) mouse_states: &'a MouseStates,
    pub(crate) show_diff_stats: bool,
    pub(crate) terminal_id: Option<EntityId>,
    pub(crate) view_id: EntityId,
    pub(crate) workspace_view_id: EntityId,
    pub(crate) ui: FamilyId,
    pub(crate) mono: FamilyId,
    pub(crate) theme: &'a Theme,
}

impl ChangeGroupRows<'_> {
    pub(crate) fn add_to(&self, mut list: Flex) -> Flex {
        if self.groups.has_staged {
            list = self.add_group(list, true);
        }
        if self.groups.has_changes {
            list = self.add_group(list, false);
        }
        list
    }

    fn add_group(&self, mut list: Flex, staged: bool) -> Flex {
        let (title, entries, folded, armed_key) = if staged {
            (
                crate::i18n::translate("workspace.project_sidebar.staged", "Staged"),
                &self.groups.staged,
                self.staged_folded,
                "all:staged",
            )
        } else {
            (
                crate::i18n::translate("workspace.project_sidebar.unstaged", "Unstaged"),
                &self.groups.changes,
                self.changes_folded,
                "all:unstaged",
            )
        };
        if self.stacked && entries.is_empty() {
            return list;
        }
        list = list.with_child(render_git_group_header(
            &title,
            entries.len(),
            self.theme,
            self.ui,
            self.mouse_states,
            self.terminal_id,
            self.view_id,
            self.workspace_view_id,
            staged,
            folded,
            (self.armed)(armed_key),
            self.git_root,
            self.stacked,
        ));
        if folded {
            return list;
        }
        for entry in sorted_entries(entries) {
            let arm_key = format!("file:{}", entry.rel_path);
            list = list.with_child(render_git_file_row(
                entry,
                staged,
                self.diff_files,
                self.git_root,
                self.terminal_id,
                self.workspace_view_id,
                self.mouse_states,
                self.show_diff_stats,
                (self.armed)(&arm_key),
                self.ui,
                self.mono,
                self.theme,
            ));
        }
        list
    }
}

/// One muted line in the list ("Working tree clean", "No files match").
pub(crate) fn render_git_list_note(text: String, ui: FamilyId, theme: &Theme) -> Box<dyn Element> {
    Container::new(
        Text::new(text, ui, crate::theme::text_size(META_SIZE))
            .with_color(theme.sub_text())
            .finish(),
    )
    .with_padding_left(12.0)
    .with_padding_top(10.0)
    .with_padding_bottom(10.0)
    .finish()
}

pub(crate) fn render_no_files_match(filter: &str, ui: FamilyId, theme: &Theme) -> Box<dyn Element> {
    render_git_list_note(
        crate::i18n::translate_fmt(
            "workspace.sidebar_githistory.no-files-match",
            "No files match “{filter}”",
            &[("filter", filter)],
        ),
        ui,
        theme,
    )
}

pub(crate) fn render_working_tree_clean(ui: FamilyId, theme: &Theme) -> Box<dyn Element> {
    render_git_list_note(
        crate::i18n::translate(
            "workspace.project_sidebar.sidebar_githistory.working-tree-clean",
            "Working tree clean",
        ),
        ui,
        theme,
    )
}

/// The section scrolled through at `scroll_top`, whose header stays at the
/// top of the list. `None` where its own header shows anyway: at a
/// section's first pixel, over a folded one, and once there is no room left
/// above the next header (covering that one would take its clicks).
pub(crate) fn pinned_section(
    scroll_top: f32,
    header_height: f32,
    sections: &[(f32, bool)],
) -> Option<usize> {
    let mut top = 0.0;
    for (index, (height, open)) in sections.iter().enumerate() {
        let bottom = top + height;
        if scroll_top < bottom {
            return (*open && scroll_top > top + 0.5 && scroll_top + header_height <= bottom)
                .then_some(index);
        }
        top = bottom;
    }
    None
}

/// Height of a section that hasn't been laid out in this shape yet.
fn estimated_height(shape: SectionShape, header_height: f32) -> f32 {
    header_height
        + shape.group_headers as f32 * crate::theme::scaled(GIT_GROUP_HEADER_HEIGHT)
        + shape.rows as f32 * crate::theme::scaled(GIT_FILE_ROW_HEIGHT)
}

/// Two text lines with 5 above and below; the pinned copy needs a fixed
/// height, and both are drawn at the same one.
fn repository_header_height() -> f32 {
    (crate::theme::type_scale::body() + crate::theme::type_scale::small()) * ui_line_height_ratio()
        + crate::theme::scaled(13.0)
}

/// Notes the height its child was laid out at. Row heights follow the
/// person's text sizes, so where a section starts is measured, not assumed.
struct Measured {
    child: Box<dyn Element>,
    shape: SectionShape,
    height: MeasuredSection,
}

impl Element for Measured {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let size = self.child.layout(constraint, ctx, app);
        self.height.set(Some((self.shape, size.y())));
        size
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.child.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.child.paint(origin, ctx, app);
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        self.child.dispatch_event(event, ctx, app)
    }

    fn size(&self) -> Option<Vector2F> {
        self.child.size()
    }

    fn origin(&self) -> Option<Point> {
        self.child.origin()
    }
}

/// What the stacked list is drawn from.
pub(crate) struct RepositoryListProps<'a> {
    pub(crate) state: &'a GitPanelState,
    pub(crate) sections: &'a RepositorySections,
    /// Trimmed and lowercased.
    pub(crate) filter: &'a str,
    pub(crate) scroll_top: f32,
    pub(crate) show_diff_stats: bool,
    pub(crate) view_id: EntityId,
    pub(crate) workspace_view_id: EntityId,
    pub(crate) ui: FamilyId,
    pub(crate) mono: FamilyId,
    pub(crate) theme: &'a Theme,
}

/// One section's header.
struct RepositoryHeader<'a> {
    repository: &'a GitPanelRepository,
    status: &'a GitStatus,
    count: usize,
    open: bool,
    active: bool,
}

/// The stacked list and, while a section is scrolled through, the header to
/// keep above it. A repository without changes isn't listed.
pub(crate) fn render_repository_list(
    props: &RepositoryListProps,
    app: &AppContext,
) -> (Box<dyn Element>, Option<Box<dyn Element>>) {
    let theme = props.theme;
    let filtering = !props.filter.is_empty();
    let header_height = repository_header_height();
    let mut list = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min);
    let mut headers: Vec<RepositoryHeader> = Vec::with_capacity(props.state.repositories.len());
    let mut extents: Vec<(f32, bool)> = Vec::with_capacity(props.state.repositories.len());
    let mut tops: Vec<(PathBuf, f32)> = Vec::with_capacity(props.state.repositories.len());
    let mut next_top = 0.0;
    let mut all_read = true;

    for repository in &props.state.repositories {
        let root = repository.root.as_path();
        let Some(status) = repository.model.as_ref(app).status.as_ref() else {
            all_read = false;
            continue;
        };
        let count = matching_files(status, props.filter);
        if count == 0 {
            continue;
        }
        let open = filtering || props.sections.is_open(root);
        let active = props.state.cwd.as_deref() == Some(root);
        let header = RepositoryHeader {
            repository,
            status,
            count,
            open,
            active,
        };
        let mouse_states = props.sections.mouse_states(root);
        let mut section = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Min)
            .with_child(render_repository_header(
                props,
                &header,
                &mouse_states,
                header_height,
            ));
        let mut shape = SectionShape {
            open,
            ..SectionShape::default()
        };
        if open {
            let groups = ChangeGroups::new(status, props.filter);
            let staged_folded = props.sections.group_folded(root, true);
            let changes_folded = props.sections.group_folded(root, false);
            for (entries, folded) in [
                (&groups.staged, staged_folded),
                (&groups.changes, changes_folded),
            ] {
                if !entries.is_empty() {
                    shape.group_headers += 1;
                    shape.rows += if folded { 0 } else { entries.len() };
                }
            }
            let rows = ChangeGroupRows {
                groups: &groups,
                diff_files: &status.diff_files,
                git_root: Some(root),
                stacked: true,
                staged_folded,
                changes_folded,
                armed: &|key: &str| active && discard_armed(props.state, key),
                mouse_states: &mouse_states,
                show_diff_stats: props.show_diff_stats,
                terminal_id: props.state.terminal_view_id,
                view_id: props.view_id,
                workspace_view_id: props.workspace_view_id,
                ui: props.ui,
                mono: props.mono,
                theme,
            }
            .add_to(
                Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_main_axis_size(MainAxisSize::Min),
            );
            section = section.with_child(
                Container::new(rows.finish())
                    .with_padding_left(crate::theme::scaled(6.0))
                    .with_padding_bottom(crate::theme::scaled(4.0))
                    .finish(),
            );
        }
        let mut section = Container::new(section.finish());
        if !headers.is_empty() {
            section = section.with_border(Border::top(1.0).with_border_color(theme.outline()));
        }
        let measured = props.sections.measured(root);
        let height = match measured.get() {
            Some((seen, height)) if seen == shape => height,
            _ => estimated_height(shape, header_height),
        };
        list = list.with_child(
            Measured {
                child: section.finish(),
                shape,
                height: measured,
            }
            .finish(),
        );
        extents.push((height, open));
        tops.push((repository.root.clone(), next_top));
        next_top += height;
        headers.push(header);
    }
    *props.sections.tops.borrow_mut() = tops;
    if headers.is_empty() && filtering {
        list = list.with_child(render_no_files_match(props.filter, props.ui, theme));
    } else if headers.is_empty() && all_read {
        list = list.with_child(render_working_tree_clean(props.ui, theme));
    }

    let pinned = pinned_section(props.scroll_top, header_height, &extents)
        .map(|index| render_pinned_repository_header(props, &headers[index], header_height));
    (list.finish(), pinned)
}

fn mouse_for(states: &MouseStates, key: &str) -> MouseStateHandle {
    states
        .borrow_mut()
        .entry(key.to_string())
        .or_default()
        .clone()
}

/// A click on a header: folds or unfolds the section. While filtering every
/// section is unfolded, so the click only picks the repository.
fn header_click(
    props: &RepositoryListProps,
    header: &RepositoryHeader,
) -> impl Fn(&mut EventContext) + 'static {
    let root = header.repository.root.clone();
    let open = !header.open;
    let filtering = !props.filter.is_empty();
    let (view_id, workspace_view_id) = (props.view_id, props.workspace_view_id);
    move |ctx| {
        if filtering {
            ctx.dispatch_typed_action_for(
                workspace_view_id,
                WorkspaceAction::FocusChangesRepository { repo: root.clone() },
            );
        } else {
            ctx.dispatch_typed_action_for(
                view_id,
                SidebarAction::SetGitRepositoryOpen {
                    root: root.clone(),
                    open,
                },
            );
        }
    }
}

fn render_repository_header(
    props: &RepositoryListProps,
    header: &RepositoryHeader,
    mouse_states: &MouseStates,
    height: f32,
) -> Box<dyn Element> {
    let click = header_click(props, header);
    let view_mouse = mouse_for(mouse_states, "git_repository_view");
    Hoverable::new(mouse_for(mouse_states, "git_repository"), |state| {
        repository_header_content(props, header, view_mouse, state.is_hovered(), height)
    })
    .with_cursor(Cursor::PointingHand)
    .with_defer_events_to_children()
    .on_click(move |ctx, _app, _pos| click(ctx))
    .finish()
}

/// The same header above the scroll surface. Not a `Hoverable`, for the
/// reason given at `render_git_sticky_group_header`; its View button has a
/// hover state of its own.
fn render_pinned_repository_header(
    props: &RepositoryListProps,
    header: &RepositoryHeader,
    height: f32,
) -> Box<dyn Element> {
    let click = header_click(props, header);
    let mouse_states = props.sections.mouse_states(&header.repository.root);
    let view_mouse = mouse_for(&mouse_states, "git_repository_view_pinned");
    let content = ConstrainedBox::new(
        Container::new(repository_header_content(
            props, header, view_mouse, false, height,
        ))
        .with_background_color(props.theme.surface_1())
        .with_border(Border::bottom(1.0).with_border_color(props.theme.outline()))
        .finish(),
    )
    .with_height(height)
    .finish();
    EventHandler::new(content)
        .on_left_mouse_down(move |ctx, _app, _pos| {
            click(ctx);
            DispatchEventResult::StopPropagation
        })
        .finish()
}

fn repository_header_content(
    props: &RepositoryListProps,
    header: &RepositoryHeader,
    view_mouse: MouseStateHandle,
    hovered: bool,
    height: f32,
) -> Box<dyn Element> {
    let theme = props.theme;
    let ui = props.ui;
    // Name over branch: the only part that shrinks, so the count and the
    // View button always stay in sight.
    let mut identity = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_alignment(MainAxisAlignment::Center)
        .align_within_min_size()
        .with_spacing(crate::theme::scaled(1.5))
        .with_child(
            Text::new(
                header.repository.name.clone(),
                ui,
                crate::theme::type_scale::body(),
            )
            .with_clip(ClipConfig::ellipsis())
            .with_color(theme.main_text())
            .with_style(Properties::default().weight(Weight::Semibold))
            .soft_wrap(false)
            .finish(),
        );
    if !header.status.branch.is_empty() {
        identity = identity.with_child(render_branch_line(header.status, ui, theme));
    }

    // Always there, coloured only for the repository the commit box commits
    // to, so picking one moves nothing.
    let mark = ConstrainedBox::new(
        Container::new(Empty::new().finish())
            .with_background_color(if header.active {
                theme.accent
            } else {
                ColorU::transparent_black()
            })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(1.0)))
            .finish(),
    )
    .with_width(crate::theme::scaled(2.0))
    .with_height(crate::theme::scaled(18.0))
    .finish();

    let mut row = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(crate::theme::scaled(6.0))
        .with_child(mark)
        .with_child(render_icon(
            if header.open {
                AppIcon::ChevronDown
            } else {
                AppIcon::ChevronRight
            },
            theme.sub_text(),
            crate::theme::scaled(10.0),
        ))
        .with_child(Expanded::new(1.0, identity.finish()).finish());
    let tint = theme.sub_text();
    row = row.with_child(
        Container::new(
            Text::new(header.count.to_string(), ui, crate::theme::type_scale::caption())
                .with_color(tint)
                .with_style(Properties::default().weight(Weight::Medium))
                .soft_wrap(false)
                .finish(),
        )
        .with_background_color(ColorU::new(tint.r, tint.g, tint.b, 28))
        .with_padding_left(crate::theme::scaled(6.0))
        .with_padding_right(crate::theme::scaled(6.0))
        .with_padding_top(crate::theme::scaled(1.0))
        .with_padding_bottom(crate::theme::scaled(1.0))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(
            crate::theme::scaled(5.0),
        )))
        .finish(),
    );
    row = row.with_child(render_view_button(
        props,
        &header.repository.root,
        view_mouse,
    ));

    ConstrainedBox::new(
        Container::new(row.finish())
            .with_background_color(if hovered {
                theme.surface_2()
            } else {
                ColorU::transparent_black()
            })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(
                crate::theme::scaled(7.0),
            )))
            .with_margin_left(crate::theme::scaled(6.0))
            .with_margin_right(crate::theme::scaled(6.0))
            .with_padding_left(crate::theme::scaled(3.0))
            .with_padding_right(crate::theme::scaled(6.0))
            .with_padding_top(crate::theme::scaled(5.0))
            .with_padding_bottom(crate::theme::scaled(5.0))
            .finish(),
    )
    .with_height(height)
    .finish()
}

/// Branch, then how far it is ahead of and behind its upstream.
fn render_branch_line(status: &GitStatus, ui: FamilyId, theme: &Theme) -> Box<dyn Element> {
    let muted = theme.sub_text();
    let mut line = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(crate::theme::scaled(4.0))
        .with_child(render_icon(
            AppIcon::GitBranch,
            muted,
            crate::theme::scaled(10.0),
        ))
        .with_child(
            Shrinkable::new(
                1.0,
                Text::new(status.branch.clone(), ui, crate::theme::type_scale::small())
                    .with_clip(ClipConfig::ellipsis())
                    .with_color(muted)
                    .soft_wrap(false)
                    .finish(),
            )
            .finish(),
        );
    for (icon, commits) in [
        (AppIcon::ArrowUp, status.ahead),
        (AppIcon::ArrowDown, status.behind),
    ] {
        if commits == 0 {
            continue;
        }
        line = line.with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(crate::theme::scaled(1.0))
                .with_child(render_icon(icon, muted, crate::theme::scaled(10.0)))
                .with_child(
                    Text::new(commits.to_string(), ui, crate::theme::type_scale::caption())
                        .with_color(muted)
                        .soft_wrap(false)
                        .finish(),
                )
                .finish(),
        );
    }
    line.finish()
}

/// Opens every change of one repository.
fn render_view_button(
    props: &RepositoryListProps,
    root: &Path,
    mouse: MouseStateHandle,
) -> Box<dyn Element> {
    let theme = props.theme;
    let workspace_view_id = props.workspace_view_id;
    let action = in_repository(
        Some(root),
        WorkspaceAction::OpenGitWorktreeDiff {
            repo: Some(root.to_path_buf()),
        },
    );
    Hoverable::new(mouse, |state| {
        let button = Container::new(render_icon(
            AppIcon::Code,
            if state.is_hovered() {
                theme.main_text()
            } else {
                theme.sub_text()
            },
            crate::theme::scaled(12.0),
        ))
        .with_uniform_padding(crate::theme::scaled(4.0))
        .with_background_color(if state.is_hovered() {
            theme.surface_2()
        } else {
            ColorU::transparent_black()
        })
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(
            crate::theme::scaled(4.0),
        )))
        .finish();
        buffer_search_tooltip(
            button,
            state.is_hovered(),
            &crate::i18n::translate("workspace.project_sidebar.sidebar_githistory.view", "View"),
            theme,
            props.ui,
        )
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _app, _pos| {
        ctx.dispatch_typed_action_for(workspace_view_id, action.clone());
    })
    .finish()
}

/// The toolbar's text over several repositories: how many files changed in
/// how many repositories, and the lines added and removed.
pub(crate) fn render_changes_summary(
    state: &GitPanelState,
    show_diff_stats: bool,
    ui: FamilyId,
    mono: FamilyId,
    theme: &Theme,
    app: &AppContext,
) -> Box<dyn Element> {
    let (mut files, mut changed, mut added, mut deleted) = (0, 0, 0, 0);
    for repository in &state.repositories {
        if let Some(status) = repository.model.as_ref(app).status.as_ref() {
            files += status.entries.len();
            changed += usize::from(!status.entries.is_empty());
            added += status.added;
            deleted += status.deleted;
        }
    }
    // The ones listed, or all of them with nothing changed anywhere.
    let repositories = match if files == 0 { state.repositories.len() } else { changed } {
        1 => crate::i18n::translate("workspace.environment_panel.one-repository", "1 repository"),
        n => crate::i18n::translate_fmt(
            "workspace.environment_panel.repositories-count",
            "{count} repositories",
            &[("count", &n.to_string())],
        ),
    };
    let label = match files {
        0 => repositories,
        1 => format!(
            "{} · {repositories}",
            crate::i18n::translate("teams.summary.files-one", "1 file changed")
        ),
        n => format!(
            "{} · {repositories}",
            crate::i18n::translate_fmt(
                "workspace.environment_panel.files-changed-count",
                "{count} files changed",
                &[("count", &n.to_string())],
            )
        ),
    };
    let mut row = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(crate::theme::scaled(5.0))
        .with_child(
            Shrinkable::new(
                1.0,
                Text::new(label, ui, crate::theme::type_scale::small())
                    .with_clip(ClipConfig::ellipsis())
                    .with_color(theme.sub_text())
                    .with_style(Properties::default().weight(Weight::Medium))
                    .soft_wrap(false)
                    .finish(),
            )
            .finish(),
        );
    if show_diff_stats && (added > 0 || deleted > 0) {
        for (text, color) in [
            (format!("+{added}"), theme.ansi_green()),
            (format!("−{deleted}"), theme.ansi_red()),
        ] {
            row = row.with_child(
                Text::new(text, mono, crate::theme::type_scale::caption())
                    .with_color(color)
                    .soft_wrap(false)
                    .finish(),
            );
        }
    }
    Container::new(row.finish())
        .with_padding_left(crate::theme::scaled(7.0))
        .with_padding_right(crate::theme::scaled(7.0))
        .with_padding_top(crate::theme::scaled(4.0))
        .with_padding_bottom(crate::theme::scaled(4.0))
        .finish()
}

#[cfg(test)]
#[path = "sidebar_repositories_tests.rs"]
mod tests;
