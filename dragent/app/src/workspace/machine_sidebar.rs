//! Machine state in the Projects sidebar: the machine name and connection
//! state on a remote project's heading, the dimmed rows while it is offline,
//! the project menu's machine section, and the machine filter.
//!
//! Everything here renders from cached store state ([`MachinesStore`] and the
//! remote stand-in registry in [`crate::remote_fs`]): no network, host RPC,
//! disk or process work ever runs on the UI thread from this module.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

use warpui::color::ColorU;
use warpui::elements::{
    Align, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded, Flex,
    MainAxisSize, ParentElement, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::{AppContext, EntityId, SingletonEntity};
use warpui_core::elements::{Hoverable, MouseStateHandle};
use warpui_core::platform::Cursor;
use warpui_core::scene::{CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use super::left_panel::{sidebar_mouse, LeftPanelAction, ProjectData, TabData};
use crate::icons::{render_icon, AppIcon};
use crate::settings::machines_store::{MachineStatus, MachinesStore};
use crate::theme::Theme;

/// Which projects the Projects sidebar lists, by machine.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MachineFilter {
    #[default]
    All,
    /// Projects rooted on this computer.
    Local,
    Machine(String),
}

/// One row of the machine filter: a filter and what it is called.
#[derive(Clone, Debug)]
pub(crate) struct MachineChoice {
    pub filter: MachineFilter,
    pub label: String,
}

/// What the project context menu needs to know about a project's machine.
#[derive(Clone, Debug)]
pub(crate) struct MachineMenuInfo {
    pub machine_id: String,
    pub name: String,
    pub status: MachineStatus,
}

/// The short state shown after a machine's name, when it isn't connected.
pub(crate) fn state_label(status: MachineStatus) -> Option<&'static str> {
    match status {
        MachineStatus::Connected => None,
        MachineStatus::Connecting => Some(crate::i18n::intern_label(crate::i18n::translate("workspace.add_project.connecting", "Connecting…"))),
        MachineStatus::Reconnecting => Some(crate::i18n::intern_label(crate::i18n::translate("workspace.machine_sidebar.reconnecting-state", "Reconnecting…"))),
        MachineStatus::Error => Some(crate::i18n::intern_label(crate::i18n::translate("workspace.add_project.status-unreachable", "Unreachable"))),
        MachineStatus::Idle => Some(crate::i18n::intern_label(crate::i18n::translate("workspace.add_project.status-not-connected", crate::i18n::intern_label(crate::i18n::translate("machines.status.not-connected", "Not connected"))))),
    }
}

/// The machine behind `project_key`, if it is a remote project's root.
fn machine_id_of(project_key: &str) -> Option<String> {
    crate::remote_fs::resolve(Path::new(project_key)).map(|remote| remote.machine_id)
}

/// The project's machine is not connected: its rows dim (they stay
/// clickable, and the machine keeps reconnecting in the background).
pub(crate) fn project_offline(app: &AppContext, project_key: &str) -> bool {
    let Some(machine_id) = machine_id_of(project_key) else {
        return false;
    };
    let store = MachinesStore::handle(app);
    store.as_ref(app).status(&machine_id) != MachineStatus::Connected
}

/// A theme with its ink and accent faded toward the background: dims a whole
/// project's rows without changing layout, hit areas or actions.
pub(crate) fn dimmed_theme(theme: &Theme) -> Theme {
    let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * 0.55).round() as u8;
    let fade = |color: ColorU| {
        ColorU::new(
            mix(color.r, theme.background.r),
            mix(color.g, theme.background.g),
            mix(color.b, theme.background.b),
            color.a,
        )
    };
    Theme {
        foreground: fade(theme.foreground),
        accent: fade(theme.accent),
        ..*theme
    }
}

/// The machine badge on a project heading: a monitor glyph and the machine's
/// name in muted text, then the status dot (connected) or the short state,
/// with the full tooltip. Fixed widths: a long project name truncates
/// first, so the machine always stays in view.
pub(crate) fn header_badge(
    theme: &Theme,
    ui: FamilyId,
    machine: Option<&(String, MachineStatus)>,
    dot_hover: MouseStateHandle,
) -> Box<dyn Element> {
    let Some((name, status)) = machine else {
        return Empty::new().finish();
    };
    let status = *status;
    let tip = crate::machine_ui::status_tooltip(name, status);
    let name = name.clone();
    Hoverable::new(dot_hover, move |state| {
        let label = Text::new(name.clone(), ui, crate::theme::type_scale::caption())
            .with_color(theme.sub_text())
            .soft_wrap(false)
            .with_clip(ClipConfig::ellipsis())
            .finish();
        let mark: Box<dyn Element> = match state_label(status) {
            Some(text) => ConstrainedBox::new(
                Text::new(text.to_string(), ui, crate::theme::type_scale::caption())
                    .with_color(crate::machine_ui::status_color(theme, status))
                    .soft_wrap(false)
                    .with_clip(ClipConfig::ellipsis())
                    .finish(),
            )
            .with_max_width(90.0)
            .finish(),
            None => crate::machine_ui::sized(
                crate::machine_ui::status_dot(theme, status, 7.0),
                12.0,
                12.0,
            ),
        };
        crate::machine_ui::with_tooltip(
            theme,
            ui,
            // The heading row gives no width bound here, so the name gets a
            // fixed cap instead of a flexible (shrinking) slot.
            Flex::row()
                .with_main_axis_size(MainAxisSize::Min)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(5.0)
                .with_child(render_icon(AppIcon::Monitor, theme.sub_text(), 11.0))
                .with_child(ConstrainedBox::new(label).with_max_width(84.0).finish())
                .with_child(mark)
                .finish(),
            state.is_hovered(),
            &tip,
        )
    })
    .finish()
}

/// Does the filter keep this project root?
pub(crate) fn keeps_project(filter: &MachineFilter, project_key: &str) -> bool {
    match filter {
        MachineFilter::All => true,
        MachineFilter::Local => machine_id_of(project_key).is_none(),
        MachineFilter::Machine(id) => machine_id_of(project_key).is_some_and(|found| found == *id),
    }
}

/// Does the filter keep this workspace row? A row belongs to its project;
/// rows with no project only show when nothing is filtered.
pub(crate) fn keeps_tab(filter: &MachineFilter, tab: &TabData) -> bool {
    match &tab.project_key {
        Some(key) => keeps_project(filter, key),
        None => *filter == MachineFilter::All,
    }
}

/// The filter's choices: everything, this computer, then every saved machine
/// that has projects. `None` when no remote machine has any (the control is
/// then hidden).
pub(crate) fn machine_choices(
    projects: &[ProjectData],
    store: &MachinesStore,
) -> Option<Vec<MachineChoice>> {
    let mut machines: Vec<(String, String)> = Vec::new();
    for project in projects {
        let Some(machine_id) = machine_id_of(&project.key) else {
            continue;
        };
        if machines.iter().any(|(id, _)| *id == machine_id) {
            continue;
        }
        let name = store
            .machine(&machine_id)
            .map(|machine| machine.name())
            .unwrap_or_else(|| machine_id.clone());
        machines.push((machine_id, name));
    }
    if machines.is_empty() {
        return None;
    }
    let mut choices = vec![
        MachineChoice {
            filter: MachineFilter::All,
            label: crate::i18n::translate("workspace.machine_sidebar.all-machines", "All machines"),
        },
        MachineChoice {
            filter: MachineFilter::Local,
            label: super::project_prompt::this_computer_label().to_string(),
        },
    ];
    for (id, name) in machines {
        choices.push(MachineChoice {
            filter: MachineFilter::Machine(id),
            label: name,
        });
    }
    Some(choices)
}

fn choice_key(filter: &MachineFilter) -> String {
    match filter {
        MachineFilter::All => "all".to_string(),
        MachineFilter::Local => "local".to_string(),
        MachineFilter::Machine(id) => format!("machine-{id}"),
    }
}

/// The machine filter's rows (a heading and one row per choice), for the
/// Projects header's sort menu.
pub(crate) fn filter_menu_rows(
    ui: FamilyId,
    theme: &Theme,
    panel_id: EntityId,
    mouse_states: &RefCell<HashMap<String, MouseStateHandle>>,
    filter: &MachineFilter,
    choices: &[MachineChoice],
) -> Box<dyn Element> {
    let theme = *theme;
    // A saved filter whose machine is gone marks nothing: show "All".
    let known = choices.iter().any(|choice| choice.filter == *filter);
    let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    column = column.with_child(
        Container::new(
            Text::new(
                crate::i18n::translate("workspace.machine_sidebar.machines", "Machines"),
                ui,
                crate::theme::type_scale::small(),
            )
            .with_color(theme.sub_text())
            .with_style(Properties::default().weight(Weight::Medium))
            .finish(),
        )
        .with_padding_left(9.0)
        .with_padding_right(9.0)
        .with_padding_top(10.0)
        .with_padding_bottom(4.0)
        .finish(),
    );
    for choice in choices {
        let selected = if known {
            choice.filter == *filter
        } else {
            choice.filter == MachineFilter::All
        };
        let icon = match &choice.filter {
            MachineFilter::All => AppIcon::Layers,
            MachineFilter::Local => AppIcon::Monitor,
            MachineFilter::Machine(_) => AppIcon::Monitor,
        };
        let label = choice.label.clone();
        let chosen = choice.filter.clone();
        column = column.with_child(
            Hoverable::new(
                sidebar_mouse(
                    mouse_states,
                    format!("machine-filter-{}", choice_key(&choice.filter)),
                ),
                move |state| {
                    Container::new(
                        Flex::row()
                            .with_cross_axis_alignment(CrossAxisAlignment::Center)
                            .with_main_axis_size(MainAxisSize::Max)
                            .with_spacing(9.0)
                            .with_child(render_icon(icon, theme.sub_text(), 13.0))
                            .with_child(
                                Expanded::new(
                                    1.0,
                                    Text::new(label.clone(), ui, crate::theme::type_scale::body())
                                        .with_color(theme.main_text())
                                        .soft_wrap(false)
                                        .with_clip(ClipConfig::ellipsis())
                                        .finish(),
                                )
                                .finish(),
                            )
                            .with_child(
                                ConstrainedBox::new(
                                    Align::new(if selected {
                                        render_icon(AppIcon::Check, theme.accent, 13.0)
                                    } else {
                                        Empty::new().finish()
                                    })
                                    .finish(),
                                )
                                .with_width(14.0)
                                .with_height(14.0)
                                .finish(),
                            )
                            .finish(),
                    )
                    .with_background_color(if state.is_hovered() {
                        theme.surface_2()
                    } else {
                        ColorU::transparent_black()
                    })
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
                    .with_padding_left(9.0)
                    .with_padding_right(9.0)
                    .with_padding_top(6.0)
                    .with_padding_bottom(6.0)
                    .finish()
                },
            )
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action_for(
                    panel_id,
                    LeftPanelAction::SetMachineFilter(chosen.clone()),
                );
            })
            .finish(),
        );
    }
    column.finish()
}

/// [`filter_menu_rows`] for the workspace's sort menu, when the machine
/// control applies (some remote machine has projects).
#[allow(clippy::too_many_arguments)]
pub(crate) fn sort_menu_machine_rows(
    app: &AppContext,
    ui: FamilyId,
    theme: &Theme,
    panel_id: EntityId,
    projects: &[ProjectData],
    filter: &MachineFilter,
    mouse_states: &RefCell<HashMap<String, MouseStateHandle>>,
) -> Option<Box<dyn Element>> {
    let store = MachinesStore::handle(app);
    let choices = machine_choices(projects, store.as_ref(app))?;
    Some(filter_menu_rows(
        ui,
        theme,
        panel_id,
        mouse_states,
        filter,
        &choices,
    ))
}

/// The machine behind a project root, for its context menu.
pub(crate) fn menu_machine(app: &AppContext, project: &Path) -> Option<MachineMenuInfo> {
    let remote = crate::remote_fs::resolve(project)?;
    let store = MachinesStore::handle(app);
    let store = store.as_ref(app);
    Some(MachineMenuInfo {
        name: store
            .machine(&remote.machine_id)
            .map(|machine| machine.name())
            .unwrap_or_else(|| remote.machine_id.clone()),
        status: store.status(&remote.machine_id),
        machine_id: remote.machine_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_labels_word_each_status_and_hide_the_connected_one() {
        assert_eq!(state_label(MachineStatus::Connected), None);
        assert_eq!(state_label(MachineStatus::Connecting), Some("Connecting…"));
        assert_eq!(
            state_label(MachineStatus::Reconnecting),
            Some("Reconnecting…")
        );
        assert_eq!(state_label(MachineStatus::Error), Some("Unreachable"));
        assert_eq!(state_label(MachineStatus::Idle), Some("Not connected"));
    }

    #[test]
    fn the_filter_keeps_only_the_chosen_machines_projects() {
        let remote = crate::remote_fs::alias("build-box", "/home/dev/app");
        let remote_key = remote.to_string_lossy().into_owned();
        let local = "/Users/dev/code/app";
        assert!(keeps_project(&MachineFilter::All, &remote_key));
        assert!(keeps_project(&MachineFilter::All, local));
        assert!(keeps_project(
            &MachineFilter::Machine("build-box".into()),
            &remote_key
        ));
        assert!(!keeps_project(
            &MachineFilter::Machine("other-box".into()),
            &remote_key
        ));
        assert!(!keeps_project(&MachineFilter::Local, &remote_key));
        assert!(keeps_project(&MachineFilter::Local, local));
        assert!(!keeps_project(
            &MachineFilter::Machine("build-box".into()),
            local
        ));
    }

    #[test]
    fn the_filter_round_trips_through_a_saved_window() {
        for filter in [
            MachineFilter::All,
            MachineFilter::Local,
            MachineFilter::Machine("build-box".into()),
        ] {
            let saved = serde_json::to_string(&filter).unwrap();
            assert_eq!(
                serde_json::from_str::<MachineFilter>(&saved).unwrap(),
                filter
            );
        }
        // An older window save has no filter: everything shows.
        assert_eq!(MachineFilter::default(), MachineFilter::All);
    }
}
