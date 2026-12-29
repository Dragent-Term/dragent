//! The search window over the whole app (header magnifier, ⌘K): one field,
//! then workspaces, actions, settings pages, projects and themes in ranked
//! sections (see `search_palette.rs`). ↑/↓ or the pointer move the
//! highlight, Enter or a click runs it, Escape or a click outside closes.
//! A query that looks like a path browses folders to add as a project.
//!
//! The data is what the window already holds (workspace records, sidebar
//! projects, the Settings navigation, the theme catalog); only earlier
//! agent conversations and folder listings are read, off the UI thread.
use crate::workspace::ErrorNotice;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

use warpui::color::ColorU;
use warpui::elements::{
    Align, ChildView, ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox, Container,
    CrossAxisAlignment, DispatchEventResult, Element, Empty, EventHandler, Expanded, Flex,
    ParentElement, ScrollbarWidth, Text,
};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::vec2f;
use warpui::{EntityId, TypedActionView, UpdateView, ViewContext, ViewHandle};
use warpui_core::elements::{Highlight, Hoverable, MouseStateHandle};
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, DropShadow, Radius};
use warpui_core::text_layout::{ClipConfig, TextStyle};

use super::search_palette::{self as logic, ThemeMode, ThreadRef};
use super::view::WorkspaceView;
use super::{InputEditor, PromptAgent, WorkspaceAction};
use crate::icons::{render_icon, AppIcon};
use crate::settings::SettingsSection;
use crate::theme::{text_size, Theme};

pub(crate) const PLACEHOLDER: &str = "Search workspaces or run a command";
/// `list:` keys let ↑/↓ reach the window (see the input editor).
pub(crate) const EDITOR_KEY: &str = "list:search_palette";

/// The window's width follows the app window: half of it, within limits.
const MIN_WIDTH: f32 = 560.0;
const MAX_WIDTH: f32 = 780.0;
const RADIUS: f32 = 16.0;
const INPUT_HEIGHT: f32 = 54.0;
const FOOTER_HEIGHT: f32 = 38.0;
/// The list's height follows the app window too, within these limits.
const MIN_LIST_HEIGHT: f32 = 240.0;
const MAX_LIST_HEIGHT: f32 = 520.0;
const ROW_HEIGHT: f32 = 40.0;
const ROW_TWO_LINE_HEIGHT: f32 = 54.0;
const HEADING_HEIGHT: f32 = 30.0;
const ICON: f32 = 15.0;
/// The tile each row's icon sits in.
const TILE: f32 = 28.0;

fn with_alpha(color: ColorU, alpha: f32) -> ColorU {
    ColorU::new(
        color.r,
        color.g,
        color.b,
        (color.a as f32 * alpha).round() as u8,
    )
}

/// The window's width and list height for an app window of `window` size.
fn palette_size(window: Option<warpui::geometry::vector::Vector2F>) -> (f32, f32, f32) {
    let (w, h) = window.map_or((1280.0, 820.0), |s| (s.x(), s.y()));
    let width = (w * 0.5)
        .clamp(MIN_WIDTH, MAX_WIDTH)
        .min((w - 32.0).max(320.0));
    let top = (h * 0.13).clamp(48.0, 140.0);
    let list =
        (h - top - INPUT_HEIGHT - FOOTER_HEIGHT - 64.0).clamp(MIN_LIST_HEIGHT, MAX_LIST_HEIGHT);
    (width, list, top)
}

#[derive(Clone, Debug)]
pub enum SearchPaletteAction {
    Close,
    Move {
        down: bool,
    },
    Hover(usize),
    Choose(usize),
    /// Enter; `modifier` is ⌘/Ctrl (add the folder path when browsing).
    ChooseHighlighted {
        modifier: bool,
    },
}

/// What a row does when chosen.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Target {
    Workspace(usize),
    Past(usize),
    Project(PathBuf),
    Action(ActionId),
    Settings(SettingsSection),
    Mode(ThemeMode),
    Theme(String),
    /// Browse into this folder (the query becomes it).
    Folder(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ActionId {
    NewWorkspace,
    NewTab,
    NewAgentTab,
    AddProject,
    CloneRepository,
    PastSessions,
    /// A fresh agent in the chat in front.
    RestartAgentSession,
    NewWindow,
    Screen(Screen),
    NewAutomation,
    NewOrganisation,
    SwitchOrganisation(String),
    Feedback,
    Settings,
    UsageSettings,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Screen {
    Home,
    Tasks,
    CodeReviews,
    Automations,
    Coordination,
}

#[derive(Clone, Debug)]
pub(crate) enum RowIcon {
    App(AppIcon),
    Agent(PromptAgent),
    /// A round "Aa" badge in the theme's own colours.
    Theme(String),
    Blank,
}

#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub target: Target,
    pub icon: RowIcon,
    pub title: String,
    pub mark_title: bool,
    pub meta: String,
    /// The second line (a matching tab's name) and its label on the right.
    pub detail: Option<(String, String)>,
    pub shortcut: Option<String>,
    pub check: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Section {
    /// Empty for the folder list.
    pub heading: String,
    pub rows: Vec<Row>,
}

/// Folder listing for path queries.
#[derive(Clone, Debug)]
pub(crate) struct Browse {
    /// The folder listed, as typed (`~/src/`).
    pub dir: String,
    pub leaf: String,
    /// `None` while it is being read.
    pub names: Option<Result<Vec<String>, String>>,
}

pub(crate) struct SearchPaletteState {
    pub query: String,
    pub sections: Vec<Section>,
    pub highlight: Option<usize>,
    pub scroll: ClippedScrollStateHandle,
    pub mouse: RefCell<HashMap<String, MouseStateHandle>>,
    /// Earlier agent conversations: `None` until asked for (two letters typed).
    #[cfg(not(target_family = "wasm"))]
    pub past: Option<Vec<dragent_host::agent_history::PastSession>>,
    pub browse: Option<Browse>,
    /// The last add-project error, shown under the folders.
    pub error: Option<String>,
    pub adding: bool,
    pub sync_os: bool,
    /// The list's height as last drawn, for keeping the highlight in view.
    pub list_height: std::cell::Cell<f32>,
}

impl SearchPaletteState {
    fn rows(&self) -> impl Iterator<Item = &Row> {
        self.sections.iter().flat_map(|s| s.rows.iter())
    }

    fn row(&self, index: usize) -> Option<&Row> {
        self.rows().nth(index)
    }

    pub(crate) fn row_count(&self) -> usize {
        self.sections.iter().map(|s| s.rows.len()).sum()
    }

    /// The typed path's folder does not exist yet (Enter creates it).
    fn missing_leaf(&self) -> bool {
        self.browse.as_ref().is_some_and(|b| {
            !b.leaf.is_empty()
                && matches!(&b.names, Some(Ok(names)) if !names.iter().any(|n| *n == b.leaf))
        })
    }
}

fn tilde(path: &std::path::Path) -> String {
    let text = path.to_string_lossy().into_owned();
    match dirs::home_dir() {
        Some(home) => {
            let home = home.to_string_lossy().into_owned();
            match text.strip_prefix(&home) {
                Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("~{rest}"),
                _ => text,
            }
        }
        None => text,
    }
}

impl WorkspaceView {
    /// The header magnifier and ⌘K: open the window, or close it when open.
    pub(crate) fn toggle_search_palette(&mut self, ctx: &mut ViewContext<Self>) {
        if self.search_palette.is_some() {
            self.close_search_palette(true, ctx);
            return;
        }
        self.past_sessions_open = false;
        self.new_tab_picker_open = false;
        self.search_palette = Some(SearchPaletteState {
            query: String::new(),
            sections: Vec::new(),
            highlight: None,
            scroll: ClippedScrollStateHandle::new(),
            mouse: RefCell::default(),
            #[cfg(not(target_family = "wasm"))]
            past: None,
            browse: None,
            error: None,
            adding: false,
            sync_os: crate::setup::UiSettings::load().sync_os,
            list_height: std::cell::Cell::new(MAX_LIST_HEIGHT),
        });
        // Every opening starts empty.
        let editor = self.search_palette_editor.clone();
        ctx.update_view(&editor, |editor, editor_ctx| {
            editor.set_text("", editor_ctx);
            editor_ctx.focus_self();
        });
        self.refresh_search_palette(ctx);
        ctx.notify();
    }

    /// Close; `refocus` gives the keyboard back to the pane underneath.
    pub(crate) fn close_search_palette(&mut self, refocus: bool, ctx: &mut ViewContext<Self>) {
        if self.search_palette.take().is_none() {
            return;
        }
        if refocus {
            if !self.full_window_screen() {
                if let Some(tab) = self.tabs.iter().find(|tab| tab.id == self.active_tab_id) {
                    tab.pane.focus(ctx);
                }
            } else {
                ctx.focus_self();
            }
        }
        ctx.notify();
    }

    pub(crate) fn search_palette_query_changed(
        &mut self,
        text: String,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(state) = self.search_palette.as_mut() else {
            return;
        };
        if state.query == text {
            return;
        }
        state.query = text;
        state.error = None;
        state.scroll.scroll_to(warpui_core::units::Pixels::zero());
        self.refresh_search_palette(ctx);
    }

    /// Rebuild the sections for the current query, fetching what it needs.
    fn refresh_search_palette(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(query) = self.search_palette.as_ref().map(|s| s.query.clone()) else {
            return;
        };
        if logic::is_path_query(&query) {
            self.refresh_search_browse(&query, ctx);
        } else {
            #[cfg(not(target_family = "wasm"))]
            if logic::normalize(&query).chars().count() >= logic::PAST_SESSION_MIN_QUERY {
                self.load_search_past_sessions(ctx);
            }
            let sections = self.search_sections(&query, ctx);
            if let Some(state) = self.search_palette.as_mut() {
                state.browse = None;
                state.sections = sections;
                // The first row is highlighted as soon as results change.
                state.highlight = (state.row_count() > 0).then_some(0);
            }
        }
        ctx.notify();
    }

    /// Earlier conversations in every workspace's and project's folder,
    /// read once per opening, off the UI thread.
    #[cfg(not(target_family = "wasm"))]
    fn load_search_past_sessions(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(state) = self.search_palette.as_mut() else {
            return;
        };
        if state.past.is_some() {
            return;
        }
        state.past = Some(Vec::new());
        let mut folders: Vec<PathBuf> = self.workspaces.iter().map(|w| w.root.clone()).collect();
        folders.extend(self.sidebar_project_roots());
        folders.sort();
        folders.dedup();
        ctx.spawn(
            async move {
                folders.retain(|folder| folder.is_dir());
                let sessions = dragent_host::agent_history::list(&folders, 200);
                super::past_chats::with_past_chats(sessions, &folders, 200)
            },
            |view, sessions, ctx| {
                if let Some(state) = view.search_palette.as_mut() {
                    state.past = Some(sessions);
                    if !logic::is_path_query(&state.query) {
                        let highlight = state.highlight;
                        let query = state.query.clone();
                        let sections = view.search_sections(&query, ctx);
                        if let Some(state) = view.search_palette.as_mut() {
                            state.sections = sections;
                            let count = state.row_count();
                            state.highlight = highlight
                                .filter(|i| *i < count)
                                .or((count > 0).then_some(0));
                        }
                        ctx.notify();
                    }
                }
            },
        );
    }

    /// Folder rows for a path query; the folder is read off the UI thread
    /// whenever the part before the last `/` changes.
    fn refresh_search_browse(&mut self, query: &str, ctx: &mut ViewContext<Self>) {
        let (dir, leaf) = logic::split_browse(query);
        let Some(state) = self.search_palette.as_mut() else {
            return;
        };
        let same_dir = state.browse.as_ref().is_some_and(|b| b.dir == dir);
        if same_dir {
            if let Some(browse) = state.browse.as_mut() {
                browse.leaf = leaf;
            }
        } else {
            state.browse = Some(Browse {
                dir: dir.clone(),
                leaf,
                names: None,
            });
            let home = dirs::home_dir().unwrap_or_default();
            let path = logic::expand_home(&dir, &home);
            let wanted = dir.clone();
            ctx.spawn(
                async move {
                    std::fs::read_dir(&path)
                        .map_err(|error| crate::i18n::translate_fmt("workspace.search_palette.cant-open-path", "Can't open {path}: {error}", &[("path", &path.display().to_string()), ("error", &error.to_string())]))
                        .map(|entries| {
                            entries
                                .flatten()
                                .filter(|entry| entry.path().is_dir())
                                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                                .collect::<Vec<_>>()
                        })
                },
                move |view, names, ctx| {
                    if let Some(state) = view.search_palette.as_mut() {
                        if let Some(browse) = state.browse.as_mut().filter(|b| b.dir == wanted) {
                            browse.names = Some(names);
                            state.sections = browse_sections(browse);
                            ctx.notify();
                        }
                    }
                },
            );
        }
        if let Some(browse) = state.browse.as_ref() {
            state.sections = browse_sections(browse);
        }
        // Nothing is highlighted while browsing: Enter adds the typed path.
        state.highlight = None;
    }

    pub(crate) fn handle_search_palette_action(
        &mut self,
        action: &SearchPaletteAction,
        ctx: &mut ViewContext<Self>,
    ) {
        match action {
            SearchPaletteAction::Close => self.close_search_palette(true, ctx),
            SearchPaletteAction::Move { down } => {
                let Some(state) = self.search_palette.as_mut() else {
                    return;
                };
                state.highlight = logic::step_highlight(state.highlight, state.row_count(), *down);
                if let Some(index) = state.highlight {
                    keep_in_view(state, index);
                }
                ctx.notify();
            }
            SearchPaletteAction::Hover(index) => {
                let Some(state) = self.search_palette.as_mut() else {
                    return;
                };
                if state.highlight != Some(*index) {
                    state.highlight = Some(*index);
                    ctx.notify();
                }
            }
            SearchPaletteAction::Choose(index) => self.choose_search_row(*index, false, ctx),
            SearchPaletteAction::ChooseHighlighted { modifier } => {
                let Some(state) = self.search_palette.as_ref() else {
                    return;
                };
                if state.browse.is_some() {
                    match (state.highlight, *modifier) {
                        (Some(index), false) => self.choose_search_row(index, false, ctx),
                        (Some(index), true) => self.choose_search_row(index, true, ctx),
                        (None, _) => self.add_search_path(None, ctx),
                    }
                } else if let Some(index) = state.highlight {
                    self.choose_search_row(index, false, ctx);
                }
            }
        }
    }

    /// Run a row. `add` (⌘Enter on a folder) adds that folder as a project
    /// instead of browsing into it.
    fn choose_search_row(&mut self, index: usize, add: bool, ctx: &mut ViewContext<Self>) {
        let Some(row) = self
            .search_palette
            .as_ref()
            .and_then(|s| s.row(index))
            .cloned()
        else {
            return;
        };
        if let Target::Folder(path) = &row.target {
            if add {
                self.add_search_path(Some(path.clone()), ctx);
            } else {
                // Browse into it: the field shows the folder's path.
                let editor = self.search_palette_editor.clone();
                let path = path.clone();
                ctx.update_view(&editor, |editor, editor_ctx| {
                    editor.set_text(&path, editor_ctx)
                });
                self.search_palette_query_changed(path, ctx);
            }
            return;
        }
        if let Target::Mode(mode) = &row.target {
            // Choosing the mode already on does nothing.
            if row.check {
                let _ = mode;
                return;
            }
        }
        #[cfg(not(target_family = "wasm"))]
        let past = match &row.target {
            Target::Past(i) => self
                .search_palette
                .as_ref()
                .and_then(|s| s.past.as_ref())
                .and_then(|p| p.get(*i))
                .cloned(),
            _ => None,
        };
        // Close first, giving the keyboard back; the action may take it.
        self.close_search_palette(true, ctx);
        match row.target {
            Target::Workspace(workspace_id) => self.handle_action(
                &WorkspaceAction::SelectProjectWorkspace { workspace_id },
                ctx,
            ),
            Target::Past(_) =>
            {
                #[cfg(not(target_family = "wasm"))]
                if let Some(session) = past {
                    if let Err(error) = self.resume_session(session, ctx) {
                        self.show_error_notice(ErrorNotice::PastSession, error, ctx);
                    }
                }
            }
            Target::Project(root) => {
                self.handle_action(&WorkspaceAction::OpenProjectWorkspacePrompt { root }, ctx)
            }
            Target::Action(action) => self.run_search_action(action, ctx),
            Target::Settings(section) => {
                self.handle_action(&WorkspaceAction::OpenSettingsSection(section), ctx)
            }
            Target::Mode(mode) => self.apply_theme_mode(mode, ctx),
            Target::Theme(id) => self.select_theme_from_search(id, ctx),
            Target::Folder(_) => {}
        }
    }

    fn run_search_action(&mut self, action: ActionId, ctx: &mut ViewContext<Self>) {
        let dispatch = match action {
            ActionId::NewWorkspace => WorkspaceAction::ToggleNewTabPickerFromSidebar,
            ActionId::NewTab => WorkspaceAction::NewTab,
            ActionId::NewAgentTab => WorkspaceAction::NewAgentTab,
            ActionId::AddProject => {
                WorkspaceAction::AddProject(super::add_project::AddProjectAction::Open {
                    machine: None,
                })
            }
            ActionId::CloneRepository => WorkspaceAction::ShowProjectClone,
            ActionId::PastSessions => WorkspaceAction::OpenPastSessions,
            ActionId::RestartAgentSession => return self.restart_agent_session(ctx),
            ActionId::NewWindow => WorkspaceAction::NewWindow,
            ActionId::Screen(Screen::Home) => WorkspaceAction::GoHome,
            ActionId::Screen(Screen::Tasks) => WorkspaceAction::OpenTasks,
            ActionId::Screen(Screen::CodeReviews) => WorkspaceAction::OpenPullRequests,
            ActionId::Screen(Screen::Automations) => WorkspaceAction::OpenAutomations,
            ActionId::Screen(Screen::Coordination) => WorkspaceAction::OpenTeams { team: None },
            ActionId::NewAutomation => {
                self.handle_action(&WorkspaceAction::OpenAutomations, ctx);
                #[cfg(not(target_family = "wasm"))]
                {
                    let page = self.automations_view.clone();
                    ctx.update_view(&page, |page, page_ctx| {
                        page.handle_action(
                            &crate::automations::view::AutomationsAction::NewAutomation,
                            page_ctx,
                        )
                    });
                }
                return;
            }
            ActionId::NewOrganisation => WorkspaceAction::CreateOrganisation,
            ActionId::SwitchOrganisation(id) => WorkspaceAction::SwitchOrganisation { id },
            ActionId::Feedback => WorkspaceAction::OpenFeedback,
            ActionId::Settings => WorkspaceAction::OpenSettings,
            ActionId::UsageSettings => WorkspaceAction::OpenSettingsSection(SettingsSection::Usage),
        };
        self.handle_action(&dispatch, ctx);
    }

    fn apply_theme_mode(&mut self, mode: ThemeMode, ctx: &mut ViewContext<Self>) {
        let settings = self.settings_view.clone();
        let ui = crate::setup::UiSettings::load();
        ctx.update_view(&settings, |settings, settings_ctx| match mode {
            ThemeMode::System => {
                if !ui.sync_os {
                    settings.handle_theme(
                        &crate::settings::SettingsAction::ToggleThemeSyncOs,
                        settings_ctx,
                    );
                }
            }
            ThemeMode::Light => settings.handle_theme(
                &crate::settings::SettingsAction::SelectTheme(ui.sync_light_id.clone()),
                settings_ctx,
            ),
            ThemeMode::Dark => settings.handle_theme(
                &crate::settings::SettingsAction::SelectTheme(ui.sync_dark_id.clone()),
                settings_ctx,
            ),
        });
    }

    fn select_theme_from_search(&mut self, id: String, ctx: &mut ViewContext<Self>) {
        let settings = self.settings_view.clone();
        ctx.update_view(&settings, |settings, settings_ctx| {
            settings.handle_theme(
                &crate::settings::SettingsAction::SelectTheme(id),
                settings_ctx,
            )
        });
    }

    /// Add the typed path (or `path`) as a project; a folder that isn't
    /// there yet is created first. Closes only once it worked.
    fn add_search_path(&mut self, path: Option<String>, ctx: &mut ViewContext<Self>) {
        let Some(state) = self.search_palette.as_mut() else {
            return;
        };
        if state.adding {
            return;
        }
        let typed = path.unwrap_or_else(|| state.query.trim().to_string());
        if typed.is_empty() {
            return;
        }
        let home = dirs::home_dir().unwrap_or_default();
        let target = logic::expand_home(typed.trim_end_matches('/'), &home);
        let target = if target.as_os_str().is_empty() {
            PathBuf::from("/")
        } else {
            target
        };
        state.adding = true;
        state.error = None;
        ctx.notify();
        ctx.spawn(
            async move {
                if target.is_file() {
                    return Err(crate::i18n::translate_fmt("workspace.search_palette.is-a-file", "{path} is a file, not a folder.", &[("path", &target.display().to_string())]));
                }
                if !target.exists() {
                    std::fs::create_dir_all(&target).map_err(|error| {
                        crate::i18n::translate_fmt("workspace.search_palette.could-not-create-path", "Could not create {path}: {error}", &[("path", &target.display().to_string()), ("error", &error.to_string())])
                    })?;
                }
                Ok(target)
            },
            |view, result, ctx| {
                if view.search_palette.is_none() {
                    return;
                }
                match result {
                    Ok(root) => {
                        view.close_search_palette(false, ctx);
                        view.receive_project_folder(
                            root,
                            super::ProjectFolderIntent::OpenFolder,
                            ctx,
                        );
                    }
                    Err(error) => {
                        if let Some(state) = view.search_palette.as_mut() {
                            state.adding = false;
                            state.error = Some(error);
                        }
                    }
                }
                ctx.notify();
            },
        );
    }

    // ── Sources ────────────────────────────────────────────────────────────

    fn search_workspace_items(&self, ctx: &ViewContext<Self>) -> Vec<logic::WorkspaceItem> {
        let _ = ctx;
        self.workspaces
            .iter()
            .filter(|w| {
                !self
                    .workspace_trust
                    .is_hidden(&self.project_root_of(&w.root))
            })
            .map(|workspace| {
                let mut tabs = Vec::new();
                for surface in &workspace.tab_ids {
                    let panes = if *surface == self.active_workspace_tab_id {
                        Some(&self.tabs)
                    } else {
                        self.parked_workspace_tabs
                            .iter()
                            .find(|p| p.id == *surface)
                            .map(|p| &p.panes)
                    };
                    for pane in panes.into_iter().flatten() {
                        let label = pane.display_label().to_string();
                        if !label.is_empty() && !tabs.contains(&label) {
                            tabs.push(label);
                        }
                    }
                }
                let visited_ms = if workspace.tab_ids.contains(&self.active_workspace_tab_id) {
                    u64::MAX
                } else {
                    workspace
                        .tab_ids
                        .iter()
                        .filter_map(|id| self.workspace_visits.get(id).copied())
                        .max()
                        .unwrap_or(0)
                };
                logic::WorkspaceItem {
                    id: workspace.id,
                    title: workspace.title.clone(),
                    project: super::project_naming::sidebar_project_label(
                        &self.project_root_of(&workspace.root),
                    ),
                    tabs,
                    visited_ms,
                }
            })
            .collect()
    }

    fn search_actions(
        &self,
        app: &warpui::AppContext,
    ) -> Vec<(ActionId, logic::ActionItem, AppIcon, Option<String>)> {
        let orgs = super::org_menu::OrgSummary::read(app);
        let others: Vec<(String, String)> = orgs
            .organisations
            .iter()
            .filter(|(id, _)| orgs.active_id.as_deref() != Some(id.as_str()))
            .cloned()
            .collect();
        let mut actions = action_list(
            !self.sidebar_project_roots().is_empty(),
            orgs.signed_in,
            &others,
        );
        actions.extend(self.agent_session_action(app));
        actions
    }

    fn search_sections(&self, query: &str, ctx: &ViewContext<Self>) -> Vec<Section> {
        let workspaces = self.search_workspace_items(ctx);
        #[cfg(not(target_family = "wasm"))]
        let past: Vec<(logic::PastItem, Option<PromptAgent>)> = self
            .search_palette
            .as_ref()
            .and_then(|s| s.past.as_deref())
            .unwrap_or(&[])
            .iter()
            .map(|s| {
                (
                    logic::PastItem {
                        title: s.title.clone(),
                        project: super::project_naming::sidebar_project_label(
                            &self.project_root_of(&s.cwd),
                        ),
                        updated_ms: (s.updated_at.max(0) as u64).saturating_mul(1000),
                    },
                    super::past_sessions::agent_of(&s.provider),
                )
            })
            .collect();
        #[cfg(target_family = "wasm")]
        let past = Vec::new();
        let roots = self.sidebar_project_roots();
        let projects: Vec<logic::ProjectItem> = roots
            .iter()
            .filter(|root| !self.workspace_trust.is_hidden(root))
            .map(|root| logic::ProjectItem {
                root: root.clone(),
                name: super::project_naming::sidebar_project_label(root),
                path_label: tilde(root),
                visited_ms: workspaces
                    .iter()
                    .zip(self.workspaces.iter())
                    .filter(|(_, w)| self.project_root_of(&w.root) == *root)
                    .map(|(item, _)| item.visited_ms)
                    .max()
                    .unwrap_or(0),
            })
            .collect();
        let active = self.settings_view.as_ref(ctx).theme_id.clone();
        let inputs = SearchInputs {
            workspaces,
            past,
            actions: self.search_actions(ctx),
            projects,
            themes: theme_items(&active),
            dark_now: self.theme.is_dark,
            sync_os: self.search_palette.as_ref().is_some_and(|s| s.sync_os),
        };
        build_sections(&inputs, query)
    }
}

/// The actions, in list order. `others` are the organisations the person
/// can switch to.
pub(crate) fn action_list(
    has_projects: bool,
    signed_in: bool,
    others: &[(String, String)],
) -> Vec<(ActionId, logic::ActionItem, AppIcon, Option<String>)> {
    let shortcut = |id: &str| {
        let label = super::bindings::shortcut_label(id);
        (!label.is_empty()).then_some(label)
    };
    let item = |label: &str, keywords: &[&str]| logic::ActionItem {
        label: label.to_string(),
        keywords: keywords.iter().map(|k| k.to_string()).collect(),
        description: String::new(),
        requires_query: false,
    };
    let mut out = vec![
        (
            ActionId::NewWorkspace,
            item(
                &crate::i18n::translate("workspace.search_palette.new-workspace", "New workspace"),
                &["chat", "thread", "worktree", "start", "prompt", "create"],
            ),
            AppIcon::Plus,
            None,
        ),
        (
            ActionId::NewTab,
            item(&crate::i18n::translate("workspace.search_palette.new-tab", "New tab"), &["terminal", "shell"]),
            AppIcon::Terminal,
            shortcut("new-tab"),
        ),
        (
            ActionId::NewAgentTab,
            item(&crate::i18n::translate("workspace.search_palette.new-agent-tab", "New agent tab"), &["agent", "chat", "claude", "codex"]),
            AppIcon::Agent,
            shortcut("new-agent-tab"),
        ),
        (
            ActionId::AddProject,
            item(&crate::i18n::translate("workspace.search_palette.add-project", "Add project…"), &["folder", &crate::i18n::translate("tasks.link.state-open", "open"), "repository", "import"]),
            AppIcon::FolderPlus,
            None,
        ),
        (
            ActionId::CloneRepository,
            item(
                &crate::i18n::translate("workspace.search_palette.clone-repository", "Clone repository…"),
                &["git", "clone", "url", "github", "import"],
            ),
            AppIcon::GitBranch,
            None,
        ),
        (
            ActionId::PastSessions,
            item(
                &crate::i18n::translate("workspace.search_palette.past-sessions", "Past sessions…"),
                &["history", "resume", "conversation", "import"],
            ),
            AppIcon::History,
            None,
        ),
        (
            ActionId::NewWindow,
            item(&crate::i18n::translate("workspace.search_palette.new-window", "New window"), &["window"]),
            AppIcon::Maximize2,
            shortcut("new-window"),
        ),
        (
            ActionId::Screen(Screen::Home),
            item(&crate::i18n::translate("workspace.search_palette.go-to-home", "Go to Home"), &["home", "workspace"]),
            AppIcon::Home,
            None,
        ),
        (
            ActionId::Screen(Screen::Tasks),
            item(&crate::i18n::translate("workspace.search_palette.go-to-tasks", "Go to Tasks"), &["tasks", "issues", "board"]),
            AppIcon::TaskList,
            None,
        ),
        (
            ActionId::Screen(Screen::CodeReviews),
            item(&crate::i18n::translate("workspace.search_palette.go-to-code-reviews", "Go to Code reviews"), &["pull requests", "prs", "review"]),
            AppIcon::PullRequest,
            None,
        ),
        (
            ActionId::Screen(Screen::Automations),
            item(&crate::i18n::translate("workspace.search_palette.go-to-automations", "Go to Automations"), &["automations", "schedule", "cron"]),
            AppIcon::Clock,
            None,
        ),
        (
            ActionId::Screen(Screen::Coordination),
            item(
                &crate::i18n::translate("workspace.search_palette.go-to-coordination", "Go to Agent Coordination"),
                &["teams", "coordination", "lead", "workers"],
            ),
            AppIcon::Layers,
            None,
        ),
    ];
    if has_projects {
        out.push((
            ActionId::NewAutomation,
            item(&crate::i18n::translate("automations.page.new", &crate::i18n::translate("workspace.automation_runs.new-automation", "New automation")), &["automation", "schedule", "cron"]),
            AppIcon::Clock,
            None,
        ));
    }
    if signed_in {
        out.push((
            ActionId::NewOrganisation,
            item(&crate::i18n::translate("workspace.search_palette.new-organisation", "New organisation"), &["organization", "space", "team"]),
            AppIcon::Plus,
            None,
        ));
        for (id, name) in others {
            let mut switch = item(
                &crate::i18n::translate_fmt("workspace.search_palette.switch-to-name", "Switch to {name}", &[("name", name.as_str())]),
                &["organisation", "organization", "space"],
            );
            switch.requires_query = true;
            out.push((
                ActionId::SwitchOrganisation(id.clone()),
                switch,
                AppIcon::Layers,
                None,
            ));
        }
    }
    out.push((
        ActionId::Feedback,
        item(&crate::i18n::translate("workspace.search_palette.feedback", "Feedback"), &["bug", "report", "idea", "help"]),
        AppIcon::MessageSquare,
        None,
    ));
    out.push((
        ActionId::Settings,
        item(&crate::i18n::translate("workspace.panel_tabs.settings", "Settings"), &["preferences", "options", "config"]),
        AppIcon::Settings,
        shortcut("open-settings"),
    ));
    out.push((
        ActionId::UsageSettings,
        item(&crate::i18n::translate("workspace.search_palette.usage-settings", "Usage settings"), &["usage", "limits", "tokens", "cost"]),
        AppIcon::Activity,
        None,
    ));
    out
}

/// Everything the sections are built from.
pub(crate) struct SearchInputs {
    pub workspaces: Vec<logic::WorkspaceItem>,
    pub past: Vec<(logic::PastItem, Option<PromptAgent>)>,
    pub actions: Vec<(ActionId, logic::ActionItem, AppIcon, Option<String>)>,
    pub projects: Vec<logic::ProjectItem>,
    pub themes: Vec<logic::ThemeItem>,
    pub dark_now: bool,
    pub sync_os: bool,
}

fn theme_items(active: &str) -> Vec<logic::ThemeItem> {
    Theme::all_infos()
        .iter()
        .map(|info| logic::ThemeItem {
            id: info.id.to_string(),
            name: info.name.clone(),
            dark: info.theme.is_dark,
            active: info.id == active,
        })
        .collect()
}

fn plain_row(target: Target, icon: RowIcon, title: String, meta: String) -> Row {
    Row {
        target,
        icon,
        title,
        mark_title: false,
        meta,
        detail: None,
        shortcut: None,
        check: false,
    }
}

/// The sections for `query`, in the order they show.
pub(crate) fn build_sections(inputs: &SearchInputs, query: &str) -> Vec<Section> {
    let typing = !logic::normalize(query).is_empty();
    let mut sections = Vec::new();

    // Workspaces and earlier conversations.
    let past: Vec<logic::PastItem> = inputs.past.iter().map(|p| p.0.clone()).collect();
    let mut rows = Vec::new();
    for hit in logic::match_threads(&inputs.workspaces, &past, query) {
        match hit.target {
            ThreadRef::Workspace(id) => {
                let Some(item) = inputs.workspaces.iter().find(|w| w.id == id) else {
                    continue;
                };
                let detail = hit.note.as_ref().map(|note| match note {
                    logic::MatchNote::Tab { name, .. } => (name.clone(), note.label()),
                    logic::MatchNote::Project => (String::new(), note.label()),
                });
                rows.push(Row {
                    mark_title: true,
                    detail,
                    ..plain_row(
                        Target::Workspace(id),
                        RowIcon::App(AppIcon::GitBranch),
                        item.title.clone(),
                        item.project.clone(),
                    )
                });
            }
            ThreadRef::Past(i) => {
                let (item, agent) = &inputs.past[i];
                rows.push(Row {
                    mark_title: true,
                    detail: Some((String::new(), crate::i18n::translate("workspace.error_notices.past-session", "Past session").into())),
                    ..plain_row(
                        Target::Past(i),
                        agent.map_or(RowIcon::App(AppIcon::Agent), RowIcon::Agent),
                        item.title.clone(),
                        item.project.clone(),
                    )
                });
            }
        }
    }
    if !rows.is_empty() {
        sections.push(Section {
            heading: if typing {
                crate::i18n::translate("workspace.search_palette.workspaces", "Workspaces")
            } else {
                crate::i18n::translate("workspace.search_palette.recent-workspaces", "Recent workspaces")
            },
            rows,
        });
    }

    // Actions; while idle, the settings ones form their own group.
    let items: Vec<logic::ActionItem> = inputs.actions.iter().map(|a| a.1.clone()).collect();
    let settings_ids = [
        ActionId::Settings,
        ActionId::UsageSettings,
        ActionId::Feedback,
    ];
    let mut quick = Vec::new();
    let mut settings_group = Vec::new();
    for i in logic::match_actions(&items, query) {
        let (id, item, icon, shortcut) = &inputs.actions[i];
        let row = Row {
            shortcut: shortcut.clone(),
            ..plain_row(
                Target::Action(id.clone()),
                RowIcon::App(*icon),
                item.label.clone(),
                String::new(),
            )
        };
        if !typing && settings_ids.contains(id) {
            settings_group.push(row);
        } else {
            quick.push(row);
        }
    }
    if !quick.is_empty() {
        sections.push(Section {
            heading: if typing { crate::i18n::translate("workspace.search_palette.actions", "Actions") } else { crate::i18n::translate("workspace.search_palette.quick-actions", "Quick actions") },
            rows: quick,
        });
    }
    if !settings_group.is_empty() {
        sections.push(Section {
            heading: crate::i18n::translate("workspace.panel_tabs.settings", "Settings"),
            rows: settings_group,
        });
    }

    // Settings pages.
    let entries = crate::settings::settings_search_entries();
    let items: Vec<logic::SettingsItem> = entries
        .iter()
        .map(|e| logic::SettingsItem {
            title: e.title.into(),
            keywords: e.keywords.into(),
            group: e.group.into(),
        })
        .collect();
    let rows: Vec<Row> = logic::match_settings(&items, query)
        .into_iter()
        .map(|i| {
            plain_row(
                Target::Settings(entries[i].section),
                RowIcon::App(AppIcon::Settings),
                entries[i].title.into(),
                entries[i].group.into(),
            )
        })
        .collect();
    if !rows.is_empty() {
        sections.push(Section {
            heading: crate::i18n::translate("workspace.panel_tabs.settings", "Settings"),
            rows,
        });
    }

    // Projects.
    let rows: Vec<Row> = logic::match_projects(&inputs.projects, query)
        .into_iter()
        .map(|i| {
            let p = &inputs.projects[i];
            plain_row(
                Target::Project(p.root.clone()),
                RowIcon::App(AppIcon::Folder),
                p.name.clone(),
                p.path_label.clone(),
            )
        })
        .collect();
    if !rows.is_empty() {
        sections.push(Section {
            heading: crate::i18n::translate("workspace.search_palette.projects", "Projects"),
            rows,
        });
    }

    // Appearance: modes when asked for, then themes of the showing kind.
    let (dark_now, sync_os) = (inputs.dark_now, inputs.sync_os);
    let rows: Vec<Row> = logic::match_theme_modes(query, dark_now)
        .into_iter()
        .map(|mode| Row {
            check: match mode {
                ThemeMode::System => sync_os,
                ThemeMode::Light => !sync_os && !dark_now,
                ThemeMode::Dark => !sync_os && dark_now,
            },
            ..plain_row(
                Target::Mode(mode),
                RowIcon::App(match mode {
                    ThemeMode::System => AppIcon::Monitor,
                    ThemeMode::Light => AppIcon::AwakeSun,
                    ThemeMode::Dark => AppIcon::SleepMoon,
                }),
                mode.label().into(),
                String::new(),
            )
        })
        .collect();
    if !rows.is_empty() {
        sections.push(Section {
            heading: crate::i18n::translate("workspace.search_palette.configure", "Configure"),
            rows,
        });
    }
    let kind = if dark_now {
        crate::i18n::translate("workspace.search_palette.dark-color-theme", "Dark color theme")
    } else {
        crate::i18n::translate("workspace.search_palette.light-color-theme", "Light color theme")
    };
    let rows: Vec<Row> = logic::match_themes(&inputs.themes, query, dark_now)
        .into_iter()
        .map(|i| {
            let t = &inputs.themes[i];
            Row {
                check: t.active,
                ..plain_row(
                    Target::Theme(t.id.clone()),
                    RowIcon::Theme(t.id.clone()),
                    t.name.clone(),
                    kind.clone(),
                )
            }
        })
        .collect();
    if !rows.is_empty() {
        sections.push(Section {
            heading: if dark_now {
                crate::i18n::translate("workspace.search_palette.dark-themes", "Dark themes")
            } else {
                crate::i18n::translate("workspace.search_palette.light-themes", "Light themes")
            },
            rows,
        });
    }
    sections
}

/// The folder list for a path query: "..", then the matching sub-folders.
fn browse_sections(browse: &Browse) -> Vec<Section> {
    let mut rows = Vec::new();
    if let Some(parent) = logic::parent_browse_path(&browse.dir) {
        rows.push(Row {
            target: Target::Folder(parent),
            icon: RowIcon::App(AppIcon::ArrowUp),
            title: "..".into(),
            mark_title: false,
            meta: String::new(),
            detail: None,
            shortcut: None,
            check: false,
        });
    }
    if let Some(Ok(names)) = &browse.names {
        for name in logic::filter_folders(names, &browse.leaf) {
            rows.push(Row {
                target: Target::Folder(format!("{}{name}/", browse.dir)),
                icon: RowIcon::App(AppIcon::Folder),
                title: name,
                mark_title: false,
                meta: String::new(),
                detail: None,
                shortcut: None,
                check: false,
            });
        }
    }
    vec![Section {
        heading: String::new(),
        rows,
    }]
}

/// A row shows a second line only when it has a snippet to show.
fn has_snippet(row: &Row) -> bool {
    row.detail
        .as_ref()
        .is_some_and(|(snippet, _)| !snippet.trim().is_empty())
}

fn row_height(row: &Row) -> f32 {
    if has_snippet(row) {
        ROW_TWO_LINE_HEIGHT
    } else {
        ROW_HEIGHT
    }
}

/// Scroll so the highlighted row is fully visible.
fn keep_in_view(state: &SearchPaletteState, index: usize) {
    let mut y = 0.0;
    let mut seen = 0;
    for section in &state.sections {
        if !section.heading.is_empty() {
            y += HEADING_HEIGHT;
        }
        for row in &section.rows {
            if seen == index {
                let top = y;
                let bottom = y + row_height(row);
                let start = state.scroll.scroll_start().as_f32();
                let view = state.list_height.get() - 16.0;
                if top < start {
                    state.scroll.scroll_to(warpui_core::units::Pixels::new(top));
                } else if bottom > start + view {
                    state
                        .scroll
                        .scroll_to(warpui_core::units::Pixels::new(bottom - view));
                }
                return;
            }
            y += row_height(row);
            seen += 1;
        }
    }
}

// ── Drawing ────────────────────────────────────────────────────────────────

fn mouse(states: &RefCell<HashMap<String, MouseStateHandle>>, key: String) -> MouseStateHandle {
    states.borrow_mut().entry(key).or_default().clone()
}

/// `text` with the query's words marked.
fn marked_text(
    text: &str,
    query: &str,
    mark: bool,
    ui: FamilyId,
    size: f32,
    color: ColorU,
    theme: &Theme,
) -> Box<dyn Element> {
    let mut element = Text::new(text.to_string(), ui, size)
        .with_color(color)
        .soft_wrap(false)
        .with_clip(ClipConfig::ellipsis());
    if mark {
        let indices = logic::mark_indices(text, query);
        if !indices.is_empty() {
            let style = TextStyle::new().with_background_color(theme.search_match_fill());
            element =
                element.with_single_highlight(Highlight::new().with_text_style(style), indices);
        }
    }
    element.finish()
}

fn row_icon(icon: &RowIcon, highlighted: bool, theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
    let slot = |child: Box<dyn Element>, size: f32| {
        ConstrainedBox::new(Align::new(child).finish())
            .with_width(size)
            .with_height(size)
            .finish()
    };
    // App icons and agents sit in a small rounded tile, tinted with the
    // accent on the highlighted row.
    let tile = |child: Box<dyn Element>| {
        ConstrainedBox::new(
            Container::new(Align::new(child).finish())
                .with_background_color(if highlighted {
                    with_alpha(theme.accent, 0.16)
                } else {
                    with_alpha(theme.main_text(), 0.06)
                })
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
                .finish(),
        )
        .with_width(TILE)
        .with_height(TILE)
        .finish()
    };
    match icon {
        RowIcon::App(icon) => tile(render_icon(
            *icon,
            if highlighted {
                theme.accent
            } else {
                theme.sub_text()
            },
            ICON,
        )),
        RowIcon::Agent(agent) => tile(super::project_prompt::agent_image(*agent, theme, ICON, 1.0)),
        RowIcon::Blank => slot(Empty::new().finish(), TILE),
        RowIcon::Theme(id) => {
            let option = Theme::from_id(id);
            slot(
                Container::new(
                    Align::new(
                        Text::new("Aa", ui, crate::theme::type_scale::tiny())
                            .with_color(option.main_text())
                            .finish(),
                    )
                    .finish(),
                )
                .with_background_color(option.content_background())
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(TILE / 2.0)))
                .finish(),
                TILE,
            )
        }
    }
}

fn kbd(label: &str, theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
    ConstrainedBox::new(
        Container::new(
            Align::new(
                Text::new(label.to_string(), ui, crate::theme::type_scale::caption())
                    .with_color(theme.sub_text())
                    .finish(),
            )
            .finish(),
        )
        .with_background_color(with_alpha(theme.main_text(), 0.05))
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
        .with_padding_left(6.0)
        .with_padding_right(6.0)
        .finish(),
    )
    .with_height(19.0)
    .with_min_width(19.0)
    .finish()
}

/// A small rounded tag, e.g. what kind of match a row is.
fn tag(label: &str, theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
    Container::new(
        Text::new(label.to_string(), ui, crate::theme::type_scale::caption())
            .with_color(theme.sub_text())
            .soft_wrap(false)
            .finish(),
    )
    .with_background_color(with_alpha(theme.main_text(), 0.07))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(9.0)))
    .with_padding_left(7.0)
    .with_padding_right(7.0)
    .with_padding_top(2.0)
    .with_padding_bottom(2.0)
    .finish()
}

#[allow(clippy::too_many_arguments)]
fn render_row(
    index: usize,
    row: &Row,
    highlighted: bool,
    query: &str,
    theme: &Theme,
    ui: FamilyId,
    view_id: EntityId,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
) -> Box<dyn Element> {
    let theme = *theme;
    let row = row.clone();
    let query = query.to_string();
    Hoverable::new(mouse(states, format!("search-row-{index}")), move |_| {
        let mut first = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(
                Expanded::new(
                    1.0,
                    marked_text(
                        &row.title,
                        &query,
                        row.mark_title,
                        ui,
                        crate::theme::type_scale::large(),
                        theme.main_text(),
                        &theme,
                    ),
                )
                .finish(),
            );
        // What kind of match (a tab, a past session) as a tag.
        if let Some((_, label)) = &row.detail {
            first = first.with_child(tag(label, &theme, ui));
        }
        if !row.meta.is_empty() {
            first = first.with_child(
                ConstrainedBox::new(
                    Text::new(row.meta.clone(), ui, crate::theme::type_scale::body())
                        .with_color(theme.disabled_text())
                        .soft_wrap(false)
                        .with_clip(ClipConfig::ellipsis())
                        .finish(),
                )
                .with_max_width(220.0)
                .finish(),
            );
        }
        if let Some(shortcut) = &row.shortcut {
            first = first.with_child(kbd(shortcut, &theme, ui));
        } else if highlighted && !matches!(row.target, Target::Mode(_) | Target::Theme(_)) {
            first = first.with_child(kbd("↵", &theme, ui));
        }
        if row.check || matches!(row.target, Target::Mode(_) | Target::Theme(_)) {
            first = first.with_child(
                ConstrainedBox::new(if row.check {
                    render_icon(AppIcon::Check, theme.accent, ICON)
                } else {
                    Empty::new().finish()
                })
                .with_width(ICON)
                .finish(),
            );
        }
        let words: Box<dyn Element> = match row.detail.as_ref().filter(|_| has_snippet(&row)) {
            Some((snippet, _)) => Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(3.0)
                .with_child(first.finish())
                .with_child(marked_text(
                    snippet,
                    &query,
                    true,
                    ui,
                    crate::theme::type_scale::body(),
                    theme.disabled_text(),
                    &theme,
                ))
                .finish(),
            None => first.finish(),
        };
        let line = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(12.0)
            .with_child(row_icon(&row.icon, highlighted, &theme, ui))
            .with_child(Expanded::new(1.0, words).finish())
            .finish();
        ConstrainedBox::new(
            Container::new(Align::new(line).left().finish())
                .with_background_color(if highlighted {
                    theme.sidebar_menu_hover()
                } else {
                    ColorU::transparent_black()
                })
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
                .with_padding_left(8.0)
                .with_padding_right(10.0)
                .finish(),
        )
        .with_height(row_height(&row))
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_hover(move |hovered, ctx, _, _| {
        if hovered {
            ctx.dispatch_typed_action_for(
                view_id,
                WorkspaceAction::SearchPalette(SearchPaletteAction::Hover(index)),
            );
        }
    })
    .on_click(move |ctx, _, _| {
        ctx.dispatch_typed_action_for(
            view_id,
            WorkspaceAction::SearchPalette(SearchPaletteAction::Choose(index)),
        );
    })
    .finish()
}

fn heading(text: &str, theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
    ConstrainedBox::new(
        Container::new(
            Align::new(
                Text::new(text.to_uppercase(), ui, crate::theme::type_scale::caption())
                    .with_color(theme.disabled_text())
                    .finish(),
            )
            .bottom_left()
            .finish(),
        )
        .with_padding_left(10.0)
        .with_padding_bottom(6.0)
        .finish(),
    )
    .with_height(HEADING_HEIGHT)
    .finish()
}

fn status_line(left: &str, right: &str, theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
    Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(
                Expanded::new(
                    1.0,
                    Text::new(left.to_string(), ui, crate::theme::type_scale::body())
                        .with_color(theme.disabled_text())
                        .finish(),
                )
                .finish(),
            )
            .with_child(
                Text::new(right.to_string(), ui, crate::theme::type_scale::body())
                    .with_color(theme.disabled_text())
                    .finish(),
            )
            .finish(),
    )
    .with_padding_left(16.0)
    .with_padding_right(16.0)
    .with_padding_top(8.0)
    .with_padding_bottom(10.0)
    .finish()
}

fn boxed_note(
    text: &str,
    color: ColorU,
    border: ColorU,
    theme: &Theme,
    ui: FamilyId,
) -> Box<dyn Element> {
    let _ = theme;
    Container::new(
        Container::new(
            Text::new(text.to_string(), ui, crate::theme::type_scale::body())
                .with_color(color)
                .finish(),
        )
        .with_border(Border::all(1.0).with_border_color(border))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
        .with_padding_left(10.0)
        .with_padding_right(10.0)
        .with_padding_top(7.0)
        .with_padding_bottom(7.0)
        .finish(),
    )
    .with_padding_left(8.0)
    .with_padding_right(8.0)
    .with_padding_bottom(8.0)
    .finish()
}

/// Everything the search window draws.
pub(crate) struct SearchPaletteProps<'a> {
    pub state: &'a SearchPaletteState,
    pub editor: &'a ViewHandle<InputEditor>,
    pub theme: &'a Theme,
    pub ui: FamilyId,
    pub view_id: EntityId,
    /// The app window's size (the search window sizes itself to it).
    pub window: Option<warpui::geometry::vector::Vector2F>,
}

/// A hairline across the window.
fn divider(theme: &Theme) -> Box<dyn Element> {
    ConstrainedBox::new(
        Container::new(Empty::new().finish())
            .with_background_color(theme.outline())
            .finish(),
    )
    .with_height(1.0)
    .finish()
}

/// The keys along the bottom: move, open, close.
fn footer(theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
    let hint = |keys: &[&str], label: &str| {
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(4.0);
        for key in keys {
            row = row.with_child(kbd(key, theme, ui));
        }
        row.with_child(
            Container::new(
                Text::new(label.to_string(), ui, crate::theme::type_scale::small())
                    .with_color(theme.disabled_text())
                    .finish(),
            )
            .with_padding_left(2.0)
            .finish(),
        )
        .finish()
    };
    ConstrainedBox::new(
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(16.0)
                .with_child(hint(&["↑", "↓"], &crate::i18n::translate("workspace.search_palette.navigate-hint", "Navigate")))
                .with_child(hint(&["↵"], &crate::i18n::translate("workspace.search_palette.open-hint", "Open")))
                .with_child(hint(&["esc"], &crate::i18n::translate("workspace.search_palette.close-hint", "Close")))
                .finish(),
        )
        .with_padding_left(16.0)
        .with_padding_right(16.0)
        .finish(),
    )
    .with_height(FOOTER_HEIGHT)
    .finish()
}

/// The window over a dimmed app, a little above the middle.
pub(crate) fn search_palette_overlay(props: SearchPaletteProps<'_>) -> Box<dyn Element> {
    let SearchPaletteProps {
        state,
        editor,
        theme,
        ui,
        view_id,
        window,
    } = props;
    let (width, list_height, top) = palette_size(window);
    state.list_height.set(list_height);
    let query = state.query.as_str();
    let mut list = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    let mut index = 0;
    for section in &state.sections {
        if section.rows.is_empty() {
            continue;
        }
        if !section.heading.is_empty() {
            list = list.with_child(heading(&section.heading, theme, ui));
        }
        for row in &section.rows {
            list = list.with_child(render_row(
                index,
                row,
                state.highlight == Some(index),
                query,
                theme,
                ui,
                view_id,
                &state.mouse,
            ));
            index += 1;
        }
    }
    // The search field: a magnifier, the input, and the key that closes.
    let field = ConstrainedBox::new(
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(10.0)
                .with_child(render_icon(AppIcon::Search, theme.sub_text(), 17.0))
                .with_child(
                    Expanded::new(
                        1.0,
                        Align::new(ChildView::new(editor).finish()).left().finish(),
                    )
                    .finish(),
                )
                .with_child(kbd("esc", theme, ui))
                .finish(),
        )
        .with_padding_left(18.0)
        .with_padding_right(14.0)
        .finish(),
    )
    .with_height(INPUT_HEIGHT)
    .finish();
    let mut card = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(field)
        .with_child(divider(theme));
    if index > 0 {
        card = card.with_child(
            ConstrainedBox::new(
                ClippedScrollable::vertical(
                    state.scroll.clone(),
                    Container::new(list.finish())
                        .with_padding_left(8.0)
                        .with_padding_right(8.0)
                        .with_padding_bottom(8.0)
                        .finish(),
                    ScrollbarWidth::Auto,
                    theme.outline().into(),
                    theme.sub_text().into(),
                    ColorU::transparent_black().into(),
                )
                .with_overlayed_scrollbar()
                .finish(),
            )
            .with_max_height(list_height)
            .finish(),
        );
    }
    // What's under the list.
    if let Some(browse) = &state.browse {
        if let Some(error) = &state.error {
            card = card.with_child(boxed_note(error, theme.ui_red(), theme.ui_red(), theme, ui));
        } else if state.missing_leaf() {
            card = card.with_child(boxed_note(
                &crate::i18n::translate_fmt("workspace.search_palette.press-enter-to-create", "Press Enter to create {path} and add it as a project", &[("path", state.query.trim())]),
                theme.sub_text(),
                theme.outline(),
                theme,
                ui,
            ));
        } else if let Some(Err(error)) = &browse.names {
            card = card.with_child(boxed_note(error, theme.ui_red(), theme.ui_red(), theme, ui));
        } else if matches!(&browse.names, Some(Ok(_))) && index <= 1 && !browse.leaf.is_empty() {
            card = card.with_child(status_line(&crate::i18n::translate("workspace.search_palette.no-matching-folders", "No matching folders."), "", theme, ui));
        }
        let left = if state.adding {
            crate::i18n::translate("workspace.search_palette.adding-project", "Adding project…")
        } else {
            crate::i18n::translate("workspace.search_palette.type-a-path", "Type a path to navigate folders")
        };
        let right = match state.highlight.and_then(|i| state.row(i)) {
            None => crate::i18n::translate("workspace.search_palette.enter-to-add-project", "Enter to add project"),
            Some(row) if row.title == ".." => crate::i18n::translate("workspace.search_palette.enter-to-go-up", "Enter to go up"),
            Some(_) => crate::i18n::translate_fmt("workspace.search_palette.enter-to-add-open", "{key} Enter to add · Enter to open", &[("key", if cfg!(target_os = "macos") { "⌘" } else { "Ctrl+" })]),
        };
        card = card.with_child(status_line(&left, &right, theme, ui));
    } else {
        if index == 0 && !logic::normalize(query).is_empty() {
            card = card.with_child(empty_results(query, theme, ui));
        }
        card = card
            .with_child(divider(theme))
            .with_child(footer(theme, ui));
    }
    let card = ConstrainedBox::new(
        Container::new(card.finish())
            .with_background_color(theme.solid_background())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(RADIUS)))
            .with_drop_shadow(DropShadow {
                color: theme.popover_shadow(),
                offset: vec2f(0.0, 12.0),
                blur_radius: 40.0,
                spread_radius: 0.0,
            })
            .finish(),
    )
    .with_width(width)
    .finish();
    // Keys from the field: ↑/↓ move, Enter runs, Escape closes.
    let card = EventHandler::new(card)
        .on_keydown(move |ctx, _, keystroke| {
            let action = match keystroke.key.as_str() {
                "up" if !keystroke.shift => SearchPaletteAction::Move { down: false },
                "down" if !keystroke.shift => SearchPaletteAction::Move { down: true },
                "enter" => SearchPaletteAction::ChooseHighlighted {
                    modifier: keystroke.cmd || keystroke.ctrl,
                },
                "escape" => SearchPaletteAction::Close,
                _ => return DispatchEventResult::PropagateToParent,
            };
            ctx.dispatch_typed_action_for(view_id, WorkspaceAction::SearchPalette(action));
            DispatchEventResult::StopPropagation
        })
        .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
        .finish();
    EventHandler::new(
        Container::new(Align::new(card).top_center().finish())
            .with_background_color(theme.modal_scrim())
            .with_padding_top(top)
            .with_padding_left(16.0)
            .with_padding_right(16.0)
            .finish(),
    )
    .on_left_mouse_down(move |ctx, _, _| {
        ctx.dispatch_typed_action_for(
            view_id,
            WorkspaceAction::SearchPalette(SearchPaletteAction::Close),
        );
        DispatchEventResult::StopPropagation
    })
    .finish()
}

/// Nothing matched: a calm note in the middle of the list's place.
fn empty_results(query: &str, theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
    Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(render_icon(AppIcon::Search, theme.disabled_text(), 22.0))
            .with_child(
                Text::new(
                    crate::i18n::translate_fmt("workspace.search_palette.no-results-for", "No results for “{query}”", &[("query", query.trim())]),
                    ui,
                    crate::theme::type_scale::body(),
                )
                .with_color(theme.main_text())
                .finish(),
            )
            .with_child(
                Text::new(
                    crate::i18n::translate("workspace.search_palette.try-a-workspace", "Try a workspace, project, setting or command."),
                    ui,
                    crate::theme::type_scale::small(),
                )
                .with_color(theme.disabled_text())
                .finish(),
            )
            .finish(),
    )
    .with_padding_top(28.0)
    .with_padding_bottom(28.0)
    .finish()
}

/// The window with sample data for `ui_preview`, as it looks with `query`
/// typed in a `dark` or light theme.
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) fn preview_state(query: &str, dark: bool) -> SearchPaletteState {
    let ws = |id: usize, title: &str, project: &str, tabs: &[&str], visited_ms: u64| {
        logic::WorkspaceItem {
            id,
            title: title.into(),
            project: project.into(),
            tabs: tabs.iter().map(|t| t.to_string()).collect(),
            visited_ms,
        }
    };
    let project = |root: &str, name: &str| logic::ProjectItem {
        root: root.into(),
        name: name.into(),
        path_label: root.replacen("/Users/ada", "~", 1),
        visited_ms: 0,
    };
    let inputs = SearchInputs {
        workspaces: vec![
            ws(
                1,
                "Search window",
                "Dragent",
                &["Claude Code", "Terminal"],
                50,
            ),
            ws(
                2,
                "Fix login redirect",
                "web-app",
                &["Codex", "Dev server"],
                40,
            ),
            ws(3, "Release notes", "Dragent", &["Terminal"], 30),
            ws(
                4,
                "Billing webhooks",
                "api",
                &["Claude Code: retry failed login webhooks"],
                20,
            ),
        ],
        past: vec![(
            logic::PastItem {
                title: "Make the login form remember the email".into(),
                project: "web-app".into(),
                updated_ms: 10,
            },
            Some(PromptAgent::Claude),
        )],
        actions: action_list(true, true, &[("org-2".into(), "Acme Labs".into())]),
        projects: vec![
            project("/Users/ada/src/dragent", "Dragent"),
            project("/Users/ada/src/web-app", "web-app"),
            project("/Users/ada/work/login-service", "login-service"),
        ],
        themes: theme_items(if dark { "dark" } else { "light" }),
        dark_now: dark,
        sync_os: false,
    };
    let sections = build_sections(&inputs, query);
    let highlight = sections.iter().any(|s| !s.rows.is_empty()).then_some(0);
    SearchPaletteState {
        query: query.into(),
        sections,
        highlight,
        scroll: ClippedScrollStateHandle::new(),
        mouse: RefCell::default(),
        #[cfg(not(target_family = "wasm"))]
        past: None,
        browse: None,
        error: None,
        adding: false,
        sync_os: false,
        list_height: std::cell::Cell::new(MAX_LIST_HEIGHT),
    }
}
