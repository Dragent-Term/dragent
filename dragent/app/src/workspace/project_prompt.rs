//! Prompt-first project screen for a selected project.
//!
//! When a project is selected, dragent shows this instead of the old
//! action-card launcher: title, context selectors, and a prompt composer.
//! Submitting creates a worktree-backed workspace, then opens a tab
//! running the chosen agent with the prompt.
//! Dropdown menus render as anchored popovers (see render_overlays).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use warpui::color::ColorU;
use warpui::elements::{
    Align, ChildView, ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox, Container,
    CrossAxisAlignment, DispatchEventResult, Element, Empty, EventHandler, Expanded, Flex, Image,
    MainAxisSize, ParentElement, SavePosition, ScrollbarWidth, Shrinkable, Text, Wrap,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::{EntityId, EventContext};
use warpui_core::assets::asset_cache::AssetSource;
use warpui_core::elements::{Hoverable, MouseStateHandle};
use warpui_core::image_cache::CacheOption;
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use crate::icons::{render_icon, AppIcon};
use crate::theme::Theme;

use super::action::{PromptAgent, PromptMenu, WorkspaceAction};
use super::project_links::{LinkKind, PromptLink};

#[cfg(not(target_family = "wasm"))]
mod agent_set_up;
mod agent_switches;
mod prompt_agents;
mod prompt_box;
mod prompt_env;
mod prompt_menus;
mod prompt_parts;
mod prompt_tail;
pub(crate) use prompt_agents::*;
pub(crate) use prompt_box::*;
pub(crate) use prompt_env::*;
pub(crate) use prompt_menus::*;
pub(crate) use prompt_parts::*;
pub(crate) use prompt_tail::*;

/// Device chip label for the context bar: the selected local execution
/// backend (WSL distro when chosen, else `this_computer_label`).
pub(crate) fn device_label() -> String {
    // A configured WSL backend wins everywhere so the chip names where local
    // agent runs actually execute.
    if let Some(distro) = crate::settings::AppSettings::global()
        .hosts
        .effective_wsl_distro()
    {
        return format!("WSL: {distro}");
    }
    this_computer_label().to_string()
}

/// What this computer is called in pickers: "This Mac" on macOS, "This PC" on
/// Windows, "This computer" elsewhere.
pub(crate) fn this_computer_label() -> &'static str {
    if cfg!(target_os = "macos") {
        crate::i18n::intern_label(crate::i18n::translate("workspace.add_project.this-mac", "This Mac"))
    } else if cfg!(target_os = "windows") {
        crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.this-windows", "This PC"))
    } else {
        crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.this-computer", "This computer"))
    }
}

pub(crate) struct ProjectPromptProps<'a> {
    pub workspace_view_id: EntityId,
    pub theme: &'a Theme,
    pub ui_font: FamilyId,
    pub mono_font: FamilyId,
    pub editor: &'a warpui::ViewHandle<super::InputEditor>,
    pub project_root: &'a PathBuf,
    pub project_name: String,
    pub agent: PromptAgent,
    /// The request goes to a team the agent leads; the chip's label.
    pub team_on: bool,
    pub lead_model: Option<String>,
    /// The effort picked for the new workspace, when it differs from the
    /// agent's own default; the chip shows it beside the model.
    pub prompt_effort: Option<String>,
    pub access: Option<crate::terminal::view::agent_launch_choices::Access>,
    pub team_agents: Vec<PromptAgent>,
    pub prompt_empty: bool,
    pub busy: bool,
    pub attachment_names: Vec<String>,
    pub attachment_images: Vec<Option<PathBuf>>,
    pub linked_items: Vec<PromptLink>,
    /// The task being started, as its key and title.
    pub task: Option<(String, String)>,
    pub attachment_scroll: &'a ClippedScrollStateHandle,
    pub voice_ui: crate::voice::VoiceUiState,
    pub voice_spin: usize,
    pub notice: Option<&'a str>,
    pub current_branch: Option<String>,
    pub worktree_name: String,
    /// Environment overlay card visibility on this screen.
    pub environment_open: bool,
    /// The development servers running on this computer.
    pub local_servers: Vec<super::local_servers::ServerRow>,
    /// Their list is folded away.
    pub servers_collapsed: bool,
    /// Scroll state of the Environment card, which that list makes tall.
    pub servers_scroll: &'a ClippedScrollStateHandle,
    /// `host/owner/repo` of the project's git remote, when it has one.
    pub repository_label: Option<String>,
    /// Browser URL for that remote, when one can be formed.
    pub repository_url: Option<String>,
    /// Commit message box in the overlay's Commit section.
    pub commit_editor: &'a warpui::ViewHandle<super::InputEditor>,
    /// Working-tree line counts (`added`, `deleted`) of the project folder,
    /// once its git status has been read; the Changes row shows them.
    pub changes: Option<(usize, usize)>,
    /// The branch those counts are shown beside, named in the row.
    pub changes_base: Option<String>,
    /// Commits ahead / behind that branch.
    pub ahead_behind: Option<(usize, usize)>,
    /// The repository (its root path) whose actions are unfolded in the
    /// overlay's repository section; `None` when all are folded.
    pub expanded_repository: Option<&'a str>,
    /// Repositories kept visible beyond the first few, pinned from
    /// "Other repositories…".
    pub pinned_repositories: &'a [String],
    /// Each listed repository's git state, keyed by root path.
    pub repo_status: &'a HashMap<String, super::creation_repos::RepoStatus>,
    /// The repository whose git operation is running, and which.
    pub repo_busy: Option<(&'a str, super::creation_repos::RepoGitOp)>,
    /// "Show N more" is open.
    pub repos_show_all: bool,
    /// Base branches chosen per repository for this workspace (member
    /// source path -> branch).
    pub member_bases: &'a HashMap<String, String>,
    pub device_label: String,
    /// The project's machine while it isn't connected (remote projects).
    pub machine: Option<PromptMachine>,
    pub error: Option<&'a str>,
    pub available_width: f32,
    pub mouse_states: &'a RefCell<HashMap<String, MouseStateHandle>>,
}

/// A remote project's machine, as the project screen reports it.
pub(crate) struct PromptMachine {
    pub id: String,
    pub name: String,
    pub status: crate::settings::machines_store::MachineStatus,
    pub error: Option<String>,
    /// SSH works but Dragent's runtime there stopped or died.
    pub runtime_down: bool,
}

/// Why the project can't work right now, and the fix, above the composer.
fn machine_banner(
    props: &ProjectPromptProps<'_>,
    machine: &PromptMachine,
) -> Option<Box<dyn Element>> {
    use crate::machine_ui::{self as mui, Size, Tone, Variant};
    use crate::settings::machines_store::MachineStatus;
    let theme = props.theme;
    let ui = props.ui_font;
    let connect = |label: &str| {
        mui::button(
            theme,
            ui,
            props.workspace_view_id,
            mouse_state(props.mouse_states, "prompt_machine_connect"),
            Some(AppIcon::Plug),
            label,
            Variant::Secondary,
            Size::Xs,
            true,
            WorkspaceAction::Remote(super::remote_project::RemoteAction::Connect(
                machine.id.clone(),
            )),
        )
    };
    Some(match machine.status {
        MachineStatus::Connected => return None,
        MachineStatus::Connecting => mui::notice(
            theme,
            ui,
            Tone::Info,
            &crate::i18n::translate_fmt("workspace.project_prompt.connecting-to-machine", "Connecting to {machine}…", &[("machine", machine.name.as_str())]),
            Some(crate::i18n::translate("workspace.project_prompt.this-project-s-files-git-and-terminals-are-on-th", "This project's files, Git and terminals are on the machine.").into()),
            None,
        ),
        MachineStatus::Reconnecting => mui::notice(
            theme,
            ui,
            Tone::Info,
            &crate::i18n::translate_fmt("workspace.add_project.reconnecting-to", "Reconnecting to {name}…", &[("name", machine.name.as_str())]),
            Some(crate::i18n::translate("workspace.add_project.machine-dropped", "This machine dropped its connection; Dragent is retrying on its own.")),
            None,
        ),
        MachineStatus::Error if machine.runtime_down => mui::notice(
            theme,
            ui,
            Tone::Error,
            &crate::i18n::translate_fmt("workspace.project_prompt.dragent-stopped-on-machine", "Dragent stopped running on {machine}", &[("machine", machine.name.as_str())]),
            machine.error.clone(),
            Some(connect(crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.restart", "Restart")))),
        ),
        MachineStatus::Error => mui::notice(
            theme,
            ui,
            Tone::Error,
            &crate::i18n::translate_fmt("workspace.project_prompt.couldnt-reach-machine", "Couldn't reach {machine}", &[("machine", machine.name.as_str())]),
            machine.error.clone(),
            Some(connect(&crate::i18n::translate("reviews.empty.retry", "Try again"))),
        ),
        MachineStatus::Idle => mui::notice(
            theme,
            ui,
            Tone::Neutral,
            &crate::i18n::translate_fmt("workspace.project_prompt.machine-not-connected", "{name} isn't connected", &[("name", machine.name.as_str())]),
            Some(crate::i18n::translate("workspace.project_prompt.connect-to-work-in-this-project-its-files-stay-o", "Connect to work in this project. Its files stay on the machine.").into()),
            Some(connect(crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.connect", "Connect")))),
        ),
    })
}

pub(crate) fn render(props: ProjectPromptProps<'_>) -> Box<dyn Element> {
    let theme = props.theme;
    let ui = props.ui_font;
    let id = props.workspace_view_id;

    let mut body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(18.0)
        .with_child(title_block(theme, ui));
    if let Some(banner) = props
        .machine
        .as_ref()
        .and_then(|m| machine_banner(&props, m))
    {
        body = body.with_child(banner);
    }

    let mut composer = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(4.0);
    if !props.attachment_names.is_empty() || !props.linked_items.is_empty() || props.task.is_some()
    {
        composer = composer.with_child(attachment_strip(
            theme,
            props.mono_font,
            id,
            &props.attachment_names,
            &props.attachment_images,
            &props.linked_items,
            props.task.as_ref(),
            props.attachment_scroll,
            props.mouse_states,
        ));
    }
    body = body.with_child(
        composer
            .with_child(prompt_box(
                theme,
                props.mono_font,
                id,
                props.editor,
                props.agent,
                (props.team_on, &props.team_agents),
                props.lead_model.as_deref(),
                props.prompt_effort.as_deref(),
                props.prompt_empty,
                props.busy,
                props.voice_ui,
                props.voice_spin,
                props.mouse_states,
                vec![
                    context_chip(
                        theme,
                        ui,
                        id,
                        props.mouse_states,
                        "prompt_device",
                        AppIcon::Monitor,
                        &props.device_label,
                        PromptMenu::Device,
                    ),
                    context_chip(
                        theme,
                        ui,
                        id,
                        props.mouse_states,
                        "prompt_project",
                        AppIcon::FolderOpen,
                        &props.project_name,
                        PromptMenu::Project,
                    ),
                    context_chip(
                        theme,
                        ui,
                        id,
                        props.mouse_states,
                        "prompt_branch",
                        AppIcon::GitBranch,
                        props.current_branch.as_deref().unwrap_or("no branch"),
                        PromptMenu::Branch,
                    ),
                ],
                vec![context_chip(
                    theme,
                    ui,
                    id,
                    props.mouse_states,
                    "prompt_worktree",
                    AppIcon::GitBranch,
                    &props.worktree_name,
                    PromptMenu::Worktree,
                )],
                props.access,
            ))
            .finish(),
    );
    if let Some(notice) = props.notice {
        body = body.with_child(
            Text::new(notice.to_string(), ui, crate::theme::type_scale::small())
                .with_color(theme.ui_red())
                .finish(),
        );
    }
    if crate::community::state().offers_star() {
        body = body.with_child(community_line(theme, ui, id, props.mouse_states));
    }

    // The creation surface's own minimum width (the window beside the
    // sidebar): the input and the Environment card are laid out against
    // at least this much, so a squeezed window shrinks the gutters, never
    // the controls into each other.
    const MIN_SCREEN_WIDTH: f32 = 500.0;
    let screen_width = props.available_width.max(MIN_SCREEN_WIDTH);
    // Side gutters: the composer never runs into the window edges, and
    // it keeps a readable minimum on very narrow windows.
    let prompt_width = (screen_width - 32.0).clamp(280.0, 680.0);
    let centered = Align::new(
        super::ambient_background::QuietZone::new(
            ConstrainedBox::new(body.finish())
                .with_width(prompt_width)
                .finish(),
        )
        .finish(),
    );

    if !props.environment_open {
        // Hidden: the navbar's panel toggle (beside the attention bell)
        // is the one control that opens it again.
        return centered.finish();
    }

    let card = Container::new(creation_environment_card(&props))
        .with_padding_right(20.0)
        .with_padding_top(12.0)
        .with_padding_bottom(12.0)
        .finish();
    // One measure at every width (272pt widened by 10%, so folder names
    // and branches in the repository rows get more room): the overlay
    // never GROWS when the window narrows, and the screen's minimum width
    // keeps its rows readable.
    let overlay_width = (screen_width - 40.0).clamp(242.0, 299.0);
    let card = ConstrainedBox::new(card).with_width(overlay_width).finish();
    if props.available_width >= 980.0 {
        // The prompt stays centred on the whole width; the card floats
        // at the top-right instead of taking a column of its own, no
        // taller than the screen.
        use warpui::elements::{
            ChildAnchor, OffsetPositioning, ParentAnchor, ParentOffsetBounds, Stack,
        };
        use warpui::geometry::vector::vec2f;
        Stack::new()
            .with_child(centered.finish())
            .with_positioned_overlay_child(
                card,
                OffsetPositioning::offset_from_parent(
                    vec2f(0.0, 0.0),
                    ParentOffsetBounds::ParentBySize,
                    ParentAnchor::TopRight,
                    ChildAnchor::TopRight,
                ),
            )
            .finish()
    } else {
        // Narrow: the card keeps its place at the top of the screen while
        // the prompt settles to the bottom, as the width tightens. The
        // card gets the height the prompt leaves.
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(Expanded::new(1.0, Align::new(card).top_right().finish()).finish())
            .with_child(
                Container::new(centered.finish())
                    .with_padding_bottom(24.0)
                    .finish(),
            )
            .finish()
    }
}

/// Star on GitHub, centred under the composer.
fn community_line(
    theme: &Theme,
    ui: FamilyId,
    id: EntityId,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
) -> Box<dyn Element> {
    Container::new(
        Align::new(crate::community::render_star_button(
            theme,
            ui,
            crate::community::state(),
            false,
            mouse_state(states, "prompt-community-star"),
            move |ectx| ectx.dispatch_typed_action_for(id, super::WorkspaceAction::StarOnGitHub),
        ))
        .finish(),
    )
    .with_padding_top(10.0)
    .finish()
}

fn title_block(theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
    let logo = ConstrainedBox::new(
        Image::new(
            AssetSource::Bundled {
                path: if theme.is_dark {
                    "icons/dragent-icon.png"
                } else {
                    "icons/dragent-icon-light.png"
                },
            },
            CacheOption::BySize,
        )
        .contain()
        .finish(),
    )
    .with_width(44.0)
    .with_height(44.0)
    .finish();
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(14.0)
        .with_child(Align::new(logo).finish())
        .with_child(
            Text::new(
                crate::i18n::translate("workspace.project_prompt.what-are-we-working-on", "What are we working on?").to_string(),
                ui,
                crate::theme::type_scale::display(),
            )
            .with_color(theme.main_text())
            .finish(),
        )
        .finish()
}
