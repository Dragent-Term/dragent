//! Settings → Projects: every project in the organisation, grouped by the
//! machine it's on, beside the one picked — where it lives, how new
//! workspaces start in it, and the ways to open, hide or delete it.
//! Backed by the workspace catalogue.
use super::widgets::{card_rows, danger_button, page_header, setting_row};
use super::{SettingsAction, SettingsView};
use crate::icons::{render_icon, AppIcon};
use crate::machine_ui::{self as mui, Size, Tone, Variant};
use crate::theme::Theme;
use std::path::PathBuf;
use warpui::color::ColorU;
use warpui::elements::{
    ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox, Container, CrossAxisAlignment,
    Element, Expanded, Flex, MainAxisSize, ParentElement, ScrollbarWidth, Text, Wrap,
};
use warpui_core::elements::Hoverable;
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};

#[derive(Clone, Debug)]
pub enum ProjectSettingsAction {
    Refresh,
    Add,
    Open(PathBuf),
    ToggleVisibility(PathBuf),
    Remove(PathBuf),
    /// A setting was saved: the sidebar and this list pick it up.
    Changed,
    /// Archive every workspace of the project (asks first).
    Archive(PathBuf),
    OpenUrl(String),
}

/// The sections of a project's page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProjectSection {
    #[default]
    General,
    Workspaces,
    Repositories,
    Commands,
    Files,
    Defaults,
    Danger,
}

impl ProjectSection {
    pub const ALL: [ProjectSection; 7] = [
        Self::General,
        Self::Workspaces,
        Self::Repositories,
        Self::Commands,
        Self::Files,
        Self::Defaults,
        Self::Danger,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::General => crate::i18n::intern_label(crate::i18n::translate("settings.projects.general", "General")),
            Self::Workspaces => crate::i18n::intern_label(crate::i18n::translate("settings.projects.workspaces", "Workspaces")),
            Self::Repositories => crate::i18n::intern_label(crate::i18n::translate("settings.projects.repositories-folders", "Repositories & folders")),
            Self::Commands => crate::i18n::intern_label(crate::i18n::translate("settings.projects.commands", "Commands")),
            Self::Files => crate::i18n::intern_label(crate::i18n::translate("settings.projects.files-env", "Files & env")),
            Self::Defaults => crate::i18n::intern_label(crate::i18n::translate("settings.projects.defaults", "Defaults")),
            Self::Danger => crate::i18n::intern_label(crate::i18n::translate("settings.projects.danger-zone", "Danger zone")),
        }
    }

    pub fn icon(self) -> AppIcon {
        match self {
            Self::General => AppIcon::Sliders,
            Self::Workspaces => AppIcon::GitBranch,
            Self::Repositories => AppIcon::FolderGit,
            Self::Commands => AppIcon::Terminal,
            Self::Files => AppIcon::FilePlus,
            Self::Defaults => AppIcon::Agent,
            Self::Danger => AppIcon::TriangleAlert,
        }
    }
}

/// What the page's own controls do.
#[derive(Clone, Debug)]
pub enum ProjectPageAction {
    Section(ProjectSection),
    /// `#rrggbb`, or none to clear.
    Color(Option<String>),
    /// The user-chosen project icon (a path inside the project), or
    /// none for automatic.
    SetIconPath(Option<String>),
    /// Open the system file picker for a project icon image.
    BrowseIcon,
    /// A file chosen in the picker (absolute path).
    IconPicked(String),
    DefaultAgent(Option<String>),
    CreateFile,
    Save,
    Revert,
    AddEnv,
    RemoveEnv(usize),
    AddCopy,
    RemoveCopy(usize),
    ToggleCopyExample,
    AddShared,
    RemoveShared(usize),
    /// Open the system folder picker to add a member folder.
    BrowseMember,
    /// A folder chosen in the picker (absolute path).
    MemberPicked(String),
    /// Add the typed member path from the draft editor.
    AddMemberTyped,
    RemoveMember(usize),
    /// Re-run the anchor scan, adding any newly found repositories.
    RescanMembers,
    /// Open the new-action editor form.
    OpenNewAction,
    /// Open the editor form for the action at this index.
    OpenEditAction(usize),
    /// Flip one editor toggle: run_on_create, wait_for_create,
    /// run_on_settle, stop_on_settle or auto_open_preview.
    ToggleActionFlag(&'static str),
    /// Pick the editor form's icon (one of the six names).
    SetActionIcon(String),
    /// Save the editor form into the local override file.
    SaveAction,
    /// Close the editor form without saving.
    CancelAction,
    /// Delete the action being edited (second click confirms).
    DeleteEditedAction,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProjectSettingsEntry {
    pub root: PathBuf,
    pub name: String,
    pub path: String,
    pub machine: String,
    pub remote: bool,
    pub workspaces: usize,
    pub groups: usize,
    pub hidden: bool,
    pub in_sidebar: bool,
    /// The `origin` remote, read from git.
    pub origin: Option<String>,
}

/// The project list's width beside the details.
const LIST_WIDTH: f32 = 272.0;
/// The narrowest page that still fits the list beside the details; narrower
/// pages stack them.
const SIDE_BY_SIDE_MIN: f32 = 760.0;

fn act(action: ProjectSettingsAction) -> SettingsAction {
    SettingsAction::Project(action)
}

pub fn render_projects(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    let ui = view.ui_font;
    let id = view.view_id;
    // Never paint a previous organisation's snapshot during an account switch.
    let entries: &[ProjectSettingsEntry] = if view.projects_org == dragent_paths::organisation_id()
    {
        &view.projects
    } else {
        &[]
    };
    let add = |key: &str| {
        mui::button(
            theme,
            ui,
            id,
            view.hover(key),
            Some(AppIcon::Plus),
            &crate::i18n::translate("settings.projects-page.add-project", "Add project"),
            Variant::Primary,
            Size::Md,
            true,
            act(ProjectSettingsAction::Add),
        )
    };
    let header = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(8.0)
        .with_child(
            Expanded::new(
                1.0,
                page_header(
                    theme,
                    ui,
                    &crate::i18n::translate("settings.projects-page.title", "Projects"),
                    &crate::i18n::translate("settings.projects-page.subtitle", "Every project in this organisation, on this computer and on your machines."),
                ),
            )
            .finish(),
        )
        .with_child(mui::button(
            theme,
            ui,
            id,
            view.hover("projects_refresh"),
            Some(AppIcon::RefreshCw),
            "",
            Variant::Ghost,
            Size::Md,
            true,
            act(ProjectSettingsAction::Refresh),
        ))
        .with_child(add("projects_add"))
        .finish();
    let page = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Max)
        .with_child(header);
    let Some(first) = entries.first() else {
        return page
            .with_child(mui::empty_state(
                theme,
                ui,
                AppIcon::FolderGit,
                &crate::i18n::translate("settings.projects-page.empty-title", "No projects yet"),
                &crate::i18n::translate("settings.projects-page.empty-body", "Add a folder on this computer, clone a repository, or open one on a connected machine."),
                Some(add("projects_add_empty")),
            ))
            .finish();
    };
    let selected = view
        .selected_repo_project
        .as_ref()
        .and_then(|root| entries.iter().find(|project| &project.root == root))
        .unwrap_or(first);
    let list = project_list(view, theme, entries, &selected.root);
    let detail = super::projects_detail::project_detail(view, theme, selected);
    let scroll = |handle: ClippedScrollStateHandle, content: Box<dyn Element>| {
        ClippedScrollable::vertical(
            handle,
            content,
            ScrollbarWidth::Auto,
            theme.disabled_text().into(),
            theme.sub_text().into(),
            theme.content_background().into(),
        )
        .finish()
    };
    let wide = super::settings_view::content_width(view.content_pane_width) >= SIDE_BY_SIDE_MIN;
    let body: Box<dyn Element> = if wide {
        // The project list is the sidebar: it stays put while only the
        // selected project's page scrolls.
        Expanded::new(
            1.0,
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_spacing(16.0)
                    .with_child(
                        ConstrainedBox::new(scroll(view.projects_list_scroll.clone(), list))
                            .with_width(LIST_WIDTH)
                            .finish(),
                    )
                    .with_child(
                        Expanded::new(1.0, scroll(view.content_scroll.clone(), detail)).finish(),
                    )
                    .finish(),
            )
            .with_padding_top(20.0)
            .finish(),
        )
        .finish()
    } else {
        Expanded::new(
            1.0,
            Container::new(scroll(
                view.content_scroll.clone(),
                Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_spacing(16.0)
                    .with_child(list)
                    .with_child(detail)
                    .finish(),
            ))
            .with_padding_top(20.0)
            .finish(),
        )
        .finish()
    };
    page.with_child(body).finish()
}

/// A project's initial on its colour.
pub(super) fn avatar(ui: warpui::fonts::FamilyId, name: &str, size: f32) -> Box<dyn Element> {
    let initial = name
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "·".into());
    let color = crate::settings::project_config::avatar_color(name);
    Container::new(mui::sized(
        warpui::elements::Align::new(mui::semibold(ui, initial, (size * 0.42).round(), color))
            .finish(),
        size,
        size,
    ))
    .with_background_color(mui::alpha(color, 0x24))
    .with_border(Border::all(1.0).with_border_color(mui::alpha(color, 0x40)))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(
        (size * 0.28).round(),
    )))
    .finish()
}

/// `/Users/ada/code/app` as `~/code/app`.
pub(super) fn short_path(path: &str) -> String {
    match dirs::home_dir().map(|home| home.to_string_lossy().into_owned()) {
        Some(home) if !home.is_empty() && path.starts_with(&home) => {
            format!("~{}", &path[home.len()..])
        }
        _ => path.to_string(),
    }
}

/// The searchable list, grouped by machine, this computer first.
fn project_list(
    view: &SettingsView,
    theme: &Theme,
    entries: &[ProjectSettingsEntry],
    selected: &PathBuf,
) -> Box<dyn Element> {
    let ui = view.ui_font;
    let search = crate::shared_input::shared_input(
        theme,
        &view.projects_search_editor,
        crate::shared_input::SharedInputOpts {
            leading_icon: Some(crate::shared_input::SharedInputIcon {
                icon: AppIcon::Search,
                size: 13.0,
            }),
            ..Default::default()
        },
    );
    let query = view.projects_search.trim().to_lowercase();
    let visible: Vec<&ProjectSettingsEntry> = entries
        .iter()
        .filter(|project| {
            format!("{} {} {}", project.name, project.path, project.machine)
                .to_lowercase()
                .contains(&query)
        })
        .collect();
    let mut machines: Vec<(&str, bool)> = Vec::new();
    for project in &visible {
        if !machines
            .iter()
            .any(|(machine, _)| *machine == project.machine)
        {
            machines.push((&project.machine, project.remote));
        }
    }
    machines.sort_by_key(|(_, remote)| *remote);

    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_child(Container::new(search).with_uniform_padding(10.0).finish());
    if visible.is_empty() {
        column = column.with_child(
            Container::new(mui::text(ui, crate::i18n::translate("settings.projects-page.no-project-matches", "No project matches."), 11.5, theme.sub_text()))
                .with_padding_left(16.0)
                .with_padding_top(6.0)
                .with_padding_bottom(14.0)
                .finish(),
        );
    }
    for (machine, remote) in machines {
        let label = if remote {
            machine.to_string()
        } else {
            crate::i18n::translate("settings.projects-page.this-computer", "This computer").to_string()
        };
        column = column.with_child(
            Container::new(crate::settings::widgets::note_text(label, ui).with_color(theme.sub_text()).finish())
                .with_padding_left(16.0)
                .with_padding_top(10.0)
                .with_padding_bottom(6.0)
                .finish(),
        );
        for project in visible.iter().filter(|project| project.machine == machine) {
            column =
                column.with_child(project_row(view, theme, project, &project.root == selected));
        }
    }
    Container::new(column.finish())
        .with_background_color(theme.surface_1())
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(crate::theme::CARD_RADIUS)))
        .with_padding_bottom(8.0)
        .finish()
}

fn project_row(
    view: &SettingsView,
    theme: &Theme,
    project: &ProjectSettingsEntry,
    selected: bool,
) -> Box<dyn Element> {
    let ui = view.ui_font;
    let theme = *theme;
    let name = project.name.clone();
    let path = short_path(&project.path);
    let hidden = project.hidden;
    let workspaces = project.workspaces;
    let root = project.root.clone();
    let view_id = view.view_id;
    let row = Hoverable::new(
        view.hover(&format!("project_row:{}", project.root.display())),
        move |state| {
            let mut labels = Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(2.0)
                .with_child(mui::line(
                    ui,
                    name.clone(),
                    13.0,
                    if hidden {
                        theme.sub_text()
                    } else {
                        theme.main_text()
                    },
                ))
                .with_child(mui::line(ui, path.clone(), 11.5, theme.sub_text()));
            if hidden {
                labels = labels.with_child(mui::line(
                    ui,
                    crate::i18n::translate("settings.projects-page.hidden-from-sidebar", "Hidden from the sidebar"),
                    11.0,
                    theme.sub_text(),
                ));
            }
            let mut row = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(10.0)
                .with_child(avatar(ui, &name, 28.0))
                .with_child(Expanded::new(1.0, labels.finish()).finish());
            if workspaces > 0 {
                row = row.with_child(crate::settings::widgets::trailing_control(
                    Container::new(mui::medium(
                        ui,
                        workspaces.to_string(),
                        11.0,
                        theme.sub_text(),
                    ))
                    .with_background_color(theme.surface_2())
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                    .with_padding_left(6.0)
                    .with_padding_right(6.0)
                    .with_padding_top(1.0)
                    .with_padding_bottom(1.0)
                    .finish(),
                    10.0,
                ));
            }
            Container::new(row.finish())
                .with_background_color(if selected {
                    theme.surface_2()
                } else if state.is_hovered() {
                    theme.surface_1()
                } else {
                    ColorU::transparent_black()
                })
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                .with_padding_left(10.0)
                .with_padding_right(10.0)
                .with_padding_top(8.0)
                .with_padding_bottom(8.0)
                .finish()
        },
    )
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| {
        ctx.dispatch_typed_action_for(view_id, SettingsAction::SelectRepoProject(root.clone()))
    })
    .finish();
    Container::new(row)
        .with_padding_left(6.0)
        .with_padding_right(6.0)
        .finish()
}
