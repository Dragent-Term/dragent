//! The "Move to…" dialog: destination picker (this computer plus each
//! saved machine with its connection state), the same-repository
//! folder picker when no matching checkout exists there, the confirm
//! step with the delete-the-source checkbox, and progress / failure /
//! done states. Rendering only reads in-memory state (the machine
//! store's registry snapshot and live statuses); all checks and the
//! transfer itself run in [`super::transfer`] off the UI thread.

use super::*;
use crate::icons::{render_icon, AppIcon};
use crate::machine_ui::{self as mui, Size, Tone, Variant};
use crate::settings::machines_store::{endpoint_label, MachineStatus};
use crate::theme::Theme;
use warpui::color::ColorU;
use warpui::elements::{
    ClippedScrollable, ConstrainedBox, Container, CrossAxisAlignment, Element, Flex, MainAxisSize,
    ParentElement, ScrollbarWidth,
};
use warpui_core::elements::Hoverable;
use warpui_core::platform::Cursor;

fn act(action: WorkspaceMoveAction) -> WorkspaceAction {
    WorkspaceAction::WorkspaceMove(action)
}

/// A destination row's leading visual, rebuilt per render.
#[derive(Clone, Copy)]
enum DestinationLeading {
    ThisComputer,
    Machine(MachineStatus),
}

impl WorkspaceView {
    fn move_button(
        &self,
        theme: &Theme,
        key: &str,
        label: &str,
        variant: Variant,
        enabled: bool,
        action: WorkspaceMoveAction,
    ) -> Box<dyn Element> {
        mui::button(
            theme,
            self.ui_font,
            self.workspace_view_id,
            self.mouse(&format!("workspace_move:{key}")),
            None,
            label,
            variant,
            Size::Md,
            enabled,
            act(action),
        )
    }

    pub(crate) fn render_workspace_move(
        &self,
        theme: &Theme,
        app: &warpui::AppContext,
    ) -> Option<Box<dyn Element>> {
        let dialog = self.workspace_move.as_ref()?;
        let ui = self.ui_font;
        let subtitle = match &dialog.source {
            Some(source) => format!("Branch {} · from {}", source.branch, dialog.source_label),
            None => dialog.source_label.clone(),
        };
        let (body, footer): (Box<dyn Element>, Option<Box<dyn Element>>) =
            match &dialog.stage {
                MoveStage::PickDestination => self.move_pick_body(theme, app, dialog),
                MoveStage::Locating { dest } => (
                    Flex::column()
                        .with_cross_axis_alignment(CrossAxisAlignment::Start)
                        .with_spacing(10.0)
                        .with_child(
                            Flex::row()
                                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                                .with_spacing(10.0)
                                .with_child(Container::new(render_icon(
                                    AppIcon::RefreshCw,
                                    theme.accent,
                                    16.0,
                                )).finish())
                                .with_child(mui::text(
                                    ui,
                                    format!(
                                        "Looking for a checkout of this repository on {}…",
                                        dest.label()
                                    ),
                                    13.0,
                                    theme.main_text(),
                                ))
                                .finish(),
                        )
                        .with_child(mui::text(
                            ui,
                            "Matching by git remote URL among the projects saved there.",
                            12.0,
                            theme.sub_text(),
                        ))
                        .finish(),
                    Some(self.move_footer(
                        theme,
                        None,
                        vec![("cancel", "Cancel", Variant::Secondary, true, WorkspaceMoveAction::Close)],
                    )),
                ),
                MoveStage::ChooseFolder { dest, browser } => {
                    self.move_choose_body(theme, dialog, dest, browser.as_ref())
                }
                MoveStage::Confirm { dest, dest_project } => {
                    self.move_confirm_body(theme, dialog, dest, dest_project)
                }
                MoveStage::Moving { progress, .. } => (
                    Flex::column()
                        .with_cross_axis_alignment(CrossAxisAlignment::Start)
                        .with_spacing(10.0)
                        .with_child(
                            Flex::row()
                                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                                .with_spacing(10.0)
                                .with_child(Container::new(render_icon(
                                    AppIcon::RefreshCw,
                                    theme.accent,
                                    16.0,
                                )).finish())
                                .with_child(mui::text(
                                    ui,
                                    progress.clone(),
                                    13.0,
                                    theme.main_text(),
                                ))
                                .finish(),
                        )
                        .with_child(mui::text(
                            ui,
                            "The work is being copied directly between the machines over their existing connections. \
                             The source is not changed by a failed move.",
                            12.0,
                            theme.sub_text(),
                        ))
                        .finish(),
                    None,
                ),
                MoveStage::Failed { error, .. } => (
                    Flex::column()
                        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                        .with_spacing(12.0)
                        .with_child(mui::notice(
                            theme,
                            ui,
                            Tone::Error,
                            "Move didn't finish",
                            Some(error.clone()),
                            None,
                        ))
                        .with_child(mui::text(
                            ui,
                            "Nothing at the source was changed: its branch, files and \
                             uncommitted work are exactly as they were.",
                            12.5,
                            theme.sub_text(),
                        ))
                        .finish(),
                    Some(self.move_footer(
                        theme,
                        None,
                        vec![
                            ("close", "Close", Variant::Secondary, true, WorkspaceMoveAction::Close),
                            ("retry", "Try again", Variant::Primary, true, WorkspaceMoveAction::RetryMove),
                        ],
                    )),
                ),
                MoveStage::Done { dest, .. } => {
                    let mut body = Flex::column()
                        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                        .with_spacing(12.0)
                        .with_child(mui::notice(
                            theme,
                            ui,
                            Tone::Success,
                            &format!("Moved to {}", dest.label()),
                            Some(
                                "The workspace is open from the destination now. Its \
                                 terminal sessions still live on the source machine."
                                    .into(),
                            ),
                            None,
                        ))
                        .with_child(self.delete_source_checkbox(theme, dialog));
                    if dialog.delete_source && dialog.source.as_ref().is_some_and(|s| s.dirty) {
                        body = body.with_child(mui::notice(
                            theme,
                            ui,
                            Tone::Warning,
                            "Uncommitted work on the source",
                            Some(format!(
                                "Deleting the source workspace also removes its uncommitted \
                                 changes from {}. The copies now on {} are unaffected.",
                                dialog.source_label,
                                dest.label()
                            )),
                            None,
                        ));
                    }
                    (
                        body.finish(),
                        Some(self.move_footer(
                            theme,
                            None,
                            vec![("done", "Done", Variant::Primary, true, WorkspaceMoveAction::FinishMove)],
                        )),
                    )
                }
            };

        Some(mui::dialog(
            theme,
            ui,
            self.workspace_view_id,
            self.mouse("workspace_move:close"),
            &dialog.scroll,
            mui::dialog_title(
                theme,
                ui,
                AppIcon::ArrowRight,
                "Move workspace",
                Some(&subtitle),
            ),
            body,
            footer,
            540.0,
            Some(act(WorkspaceMoveAction::Close)),
        ))
    }

    fn move_footer(
        &self,
        theme: &Theme,
        left: Option<(&str, &str, WorkspaceMoveAction)>,
        actions: Vec<(
            &'static str,
            &'static str,
            Variant,
            bool,
            WorkspaceMoveAction,
        )>,
    ) -> Box<dyn Element> {
        let left = left.map(|(key, label, action)| {
            self.move_button(theme, key, label, Variant::Secondary, true, action)
        });
        mui::dialog_footer(
            left,
            actions
                .into_iter()
                .map(|(key, label, variant, enabled, action)| {
                    self.move_button(theme, key, label, variant, enabled, action)
                })
                .collect(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn destination_row(
        &self,
        theme: &Theme,
        key: &str,
        leading: DestinationLeading,
        title: String,
        detail: String,
        enabled: bool,
        dest: MoveDestination,
    ) -> Box<dyn Element> {
        let ui = self.ui_font;
        let id = self.workspace_view_id;
        let theme_owned = *theme;
        let build = move |title: &str, detail: &str, leading: DestinationLeading| {
            let leading = match leading {
                DestinationLeading::ThisComputer => {
                    mui::icon_tile(&theme_owned, AppIcon::Monitor, 36.0, None)
                }
                DestinationLeading::Machine(status) => {
                    mui::machine_avatar(&theme_owned, status, 36.0)
                }
            };
            mui::list_row(
                ui,
                &theme_owned,
                Some(leading),
                mui::medium(
                    ui,
                    title.to_string(),
                    13.5,
                    if enabled {
                        theme_owned.main_text()
                    } else {
                        theme_owned.disabled_text()
                    },
                ),
                Some(detail.to_string()),
                Vec::new(),
            )
        };
        if !enabled {
            return build(&title, &detail, leading);
        }
        let title_hover = title.clone();
        let detail_hover = detail.clone();
        Hoverable::new(
            self.mouse(&format!("workspace_move:dest:{key}")),
            move |state| {
                let row = build(&title_hover, &detail_hover, leading);
                if state.is_hovered() {
                    Container::new(row)
                        .with_background_color(theme_owned.sidebar_row_hover())
                        .with_corner_radius(warpui_core::scene::CornerRadius::with_all(
                            warpui_core::scene::Radius::Pixels(8.0),
                        ))
                        .finish()
                } else {
                    row
                }
            },
        )
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action_for(
                id,
                act(WorkspaceMoveAction::PickDestination(dest.clone())),
            );
        })
        .finish()
    }

    fn move_pick_body(
        &self,
        theme: &Theme,
        app: &warpui::AppContext,
        dialog: &WorkspaceMoveDialog,
    ) -> (Box<dyn Element>, Option<Box<dyn Element>>) {
        let ui = self.ui_font;
        let footer = Some(self.move_footer(
            theme,
            None,
            vec![(
                "cancel",
                "Cancel",
                Variant::Secondary,
                true,
                WorkspaceMoveAction::Close,
            )],
        ));
        if let Some(error) = &dialog.source_error {
            return (
                mui::notice(
                    theme,
                    ui,
                    Tone::Error,
                    "This workspace can't move",
                    Some(error.clone()),
                    None,
                ),
                footer,
            );
        }
        let Some(source) = &dialog.source else {
            return (
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(10.0)
                    .with_child(
                        Container::new(render_icon(AppIcon::RefreshCw, theme.accent, 16.0))
                            .finish(),
                    )
                    .with_child(mui::text(
                        ui,
                        "Reading this workspace…",
                        13.0,
                        theme.main_text(),
                    ))
                    .finish(),
                footer,
            );
        };

        let store = MachinesStore::handle(app);
        let store = store.as_ref(app);
        let mut rows: Vec<Box<dyn Element>> = Vec::new();
        let local_current = MoveDestination::Local.is_current_location(&dialog.source_root);
        rows.push(self.destination_row(
            theme,
            "local",
            DestinationLeading::ThisComputer,
            this_computer_label().to_string(),
            if local_current {
                "Current location".into()
            } else {
                "On this computer".into()
            },
            !local_current,
            MoveDestination::Local,
        ));
        for machine in &store.registry.machines {
            let status = store.status(&machine.id);
            let dest = MoveDestination::Machine {
                id: machine.id.clone(),
                name: machine.name(),
            };
            let current = dest.is_current_location(&dialog.source_root);
            let detail = if current {
                "Current location".to_string()
            } else {
                match status {
                    MachineStatus::Connected => {
                        format!("Connected · {}", endpoint_label(machine))
                    }
                    MachineStatus::Idle | MachineStatus::Error => "Not connected".into(),
                    MachineStatus::Connecting | MachineStatus::Reconnecting => {
                        status.label().to_string()
                    }
                }
            };
            rows.push(self.destination_row(
                theme,
                &machine.id,
                DestinationLeading::Machine(status),
                machine.name(),
                detail,
                status == MachineStatus::Connected && !current,
                dest,
            ));
        }

        let intro = if source.dirty {
            format!(
                "Move “{}” (with its uncommitted changes) from {} to…",
                source.branch, dialog.source_label
            )
        } else {
            format!("Move “{}” from {} to…", source.branch, dialog.source_label)
        };
        (
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(12.0)
                .with_child(mui::text(ui, intro, 13.0, theme.main_text()))
                .with_child(mui::list_card(theme, rows))
                .finish(),
            footer,
        )
    }

    fn move_choose_body(
        &self,
        theme: &Theme,
        dialog: &WorkspaceMoveDialog,
        dest: &MoveDestination,
        browser: Option<&RemoteBrowser>,
    ) -> (Box<dyn Element>, Option<Box<dyn Element>>) {
        let ui = self.ui_font;
        let mut body = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(12.0)
            .with_child(mui::text(
                ui,
                format!(
                    "No checkout of this repository was found on {}.",
                    dest.label()
                ),
                13.0,
                theme.main_text(),
            ))
            .with_child(mui::text(
                ui,
                "Choose a folder there that is a checkout of the same repository \
                 (its git remote must match this workspace's), or cancel the move.",
                12.5,
                theme.sub_text(),
            ));
        if let Some(error) = &dialog.choose_error {
            body = body.with_child(mui::notice(
                theme,
                ui,
                Tone::Error,
                "That folder won't work",
                Some(error.clone()),
                None,
            ));
        }

        let footer = match browser {
            None => Some(self.move_footer(
                theme,
                None,
                vec![
                    (
                        "cancel",
                        "Cancel",
                        Variant::Secondary,
                        true,
                        WorkspaceMoveAction::Close,
                    ),
                    (
                        "choose-folder",
                        if matches!(dest, MoveDestination::Local) {
                            "Choose a folder…"
                        } else {
                            "Browse on the machine…"
                        },
                        Variant::Primary,
                        true,
                        WorkspaceMoveAction::ChooseFolder,
                    ),
                ],
            )),
            Some(browser) => {
                body = body.with_child(self.remote_browser_panel(theme, browser));
                Some(self.move_footer(
                    theme,
                    Some((
                        "browser-back",
                        "Back",
                        WorkspaceMoveAction::RemoteBrowserCancel,
                    )),
                    vec![
                        (
                            "cancel",
                            "Cancel",
                            Variant::Secondary,
                            true,
                            WorkspaceMoveAction::Close,
                        ),
                        (
                            "use-folder",
                            "Use this folder",
                            Variant::Primary,
                            !browser.loading && browser.error.is_none(),
                            WorkspaceMoveAction::RemoteUseFolder,
                        ),
                    ],
                ))
            }
        };
        (body.finish(), footer)
    }

    fn remote_browser_panel(&self, theme: &Theme, browser: &RemoteBrowser) -> Box<dyn Element> {
        let ui = self.ui_font;
        let id = self.workspace_view_id;
        let mut list = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(1.0);
        if browser.loading {
            list = list.with_child(mui::text(ui, "Loading…", 12.5, theme.sub_text()));
        } else if let Some(error) = &browser.error {
            list = list.with_child(mui::text(ui, error.clone(), 12.5, theme.ui_red()));
        } else {
            if browser.path != "/" {
                let up = parent_remote(&browser.path);
                list = list.with_child(self.browser_folder_row(theme, "..", up, true));
            }
            let mut folders: Vec<&FileEntry> = browser
                .entries
                .iter()
                .filter(|entry| entry.directory)
                .collect();
            folders.sort_by(|a, b| a.path.to_lowercase().cmp(&b.path.to_lowercase()));
            if folders.is_empty() {
                list = list.with_child(mui::text(
                    ui,
                    "This folder is empty",
                    12.5,
                    theme.sub_text(),
                ));
            }
            for entry in folders {
                let full = join_remote(&browser.path, &entry.path);
                list = list.with_child(self.browser_folder_row(theme, &entry.path, full, false));
            }
        }
        let _ = id;
        let list = ConstrainedBox::new(
            ClippedScrollable::vertical(
                browser.scroll.clone(),
                Container::new(list.finish())
                    .with_uniform_padding(6.0)
                    .finish(),
                ScrollbarWidth::Auto,
                theme.disabled_text().into(),
                theme.sub_text().into(),
                ColorU::transparent_black().into(),
            )
            .finish(),
        )
        .with_height(220.0)
        .finish();
        let panel = Container::new(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(8.0)
                        .with_child(
                            Container::new(render_icon(AppIcon::FolderOpen, theme.accent, 14.0))
                                .finish(),
                        )
                        .with_child(mui::text(ui, browser.path.clone(), 12.5, theme.main_text()))
                        .finish(),
                )
                .with_child(list)
                .finish(),
        )
        .with_border(warpui_core::scene::Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(warpui_core::scene::CornerRadius::with_all(
            warpui_core::scene::Radius::Pixels(10.0),
        ))
        .with_padding_left(10.0)
        .with_padding_right(10.0)
        .with_padding_top(8.0)
        .with_padding_bottom(8.0)
        .finish();
        panel
    }

    fn browser_folder_row(
        &self,
        theme: &Theme,
        name: &str,
        full: String,
        is_up: bool,
    ) -> Box<dyn Element> {
        let ui = self.ui_font;
        let id = self.workspace_view_id;
        let name = name.to_string();
        let theme_owned = *theme;
        Hoverable::new(
            self.mouse(&format!("workspace_move:browser:{full}")),
            move |state| {
                let bg = if state.is_hovered() {
                    theme_owned.sidebar_row_hover()
                } else {
                    ColorU::transparent_black()
                };
                Container::new(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(9.0)
                        .with_child(
                            Container::new(render_icon(
                                if is_up {
                                    AppIcon::ArrowUp
                                } else {
                                    AppIcon::Folder
                                },
                                theme_owned.accent,
                                14.0,
                            ))
                            .finish(),
                        )
                        .with_child(mui::text(ui, name.clone(), 12.5, theme_owned.main_text()))
                        .finish(),
                )
                .with_background_color(bg)
                .with_corner_radius(warpui_core::scene::CornerRadius::with_all(
                    warpui_core::scene::Radius::Pixels(6.0),
                ))
                .with_padding_left(8.0)
                .with_padding_right(8.0)
                .with_padding_top(5.0)
                .with_padding_bottom(5.0)
                .finish()
            },
        )
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action_for(
                id,
                act(WorkspaceMoveAction::RemoteNavigate(full.clone())),
            );
        })
        .finish()
    }

    fn move_confirm_body(
        &self,
        theme: &Theme,
        dialog: &WorkspaceMoveDialog,
        dest: &MoveDestination,
        dest_project: &std::path::Path,
    ) -> (Box<dyn Element>, Option<Box<dyn Element>>) {
        let ui = self.ui_font;
        let Some(source) = &dialog.source else {
            return (
                mui::text(ui, "Reading this workspace…", 13.0, theme.main_text()),
                Some(self.move_footer(
                    theme,
                    None,
                    vec![(
                        "cancel",
                        "Cancel",
                        Variant::Secondary,
                        true,
                        WorkspaceMoveAction::Close,
                    )],
                )),
            );
        };
        let project_display = crate::remote_fs::resolve(dest_project)
            .map(|remote| remote.path)
            .unwrap_or_else(|| dest_project.display().to_string());
        let mut body = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(12.0)
            .with_child(mui::text(
                ui,
                format!(
                    "Move “{}” from {} to {}.",
                    source.branch,
                    dialog.source_label,
                    dest.label()
                ),
                13.0,
                theme.main_text(),
            ))
            .with_child(mui::sunken(
                theme,
                Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_spacing(8.0)
                    .with_child(mui::detail_row(ui, theme, "Branch", source.branch.clone()))
                    .with_child(mui::detail_row(ui, theme, "Project there", project_display))
                    .with_child(mui::detail_row(
                        ui,
                        theme,
                        "Uncommitted changes",
                        if source.dirty {
                            "Will be carried over".into()
                        } else {
                            "None".into()
                        },
                    ))
                    .finish(),
            ))
            .with_child(self.delete_source_checkbox(theme, dialog));
        if source.dirty {
            let detail = if dialog.delete_source {
                format!(
                    "This workspace has uncommitted changes. They will be copied to {}, \
                     and deleting the source workspace removes them from {} too. \
                     Committed work stays in the repository on the source.",
                    dest.label(),
                    dialog.source_label
                )
            } else {
                format!(
                    "This workspace has uncommitted changes. They will be copied to {}; \
                     the source copy stays where it is.",
                    dest.label()
                )
            };
            body = body.with_child(mui::notice(
                theme,
                ui,
                Tone::Warning,
                "Uncommitted work",
                Some(detail),
                None,
            ));
        }
        (
            body.finish(),
            Some(self.move_footer(
                theme,
                None,
                vec![
                    (
                        "cancel",
                        "Cancel",
                        Variant::Secondary,
                        true,
                        WorkspaceMoveAction::Close,
                    ),
                    (
                        "move",
                        "Move workspace",
                        Variant::Primary,
                        true,
                        WorkspaceMoveAction::StartMove,
                    ),
                ],
            )),
        )
    }

    fn delete_source_checkbox(
        &self,
        theme: &Theme,
        dialog: &WorkspaceMoveDialog,
    ) -> Box<dyn Element> {
        let ui = self.ui_font;
        let id = self.workspace_view_id;
        let checked = dialog.delete_source;
        let label = format!("Delete the workspace on {}", dialog.source_label);
        let theme_owned = *theme;
        let checkbox = Hoverable::new(self.mouse("workspace_move:delete-source"), move |_| {
            let bx = Container::new(if checked {
                render_icon(AppIcon::Check, theme_owned.accent_text(), 11.0)
            } else {
                warpui::elements::Empty::new().finish()
            })
            .with_background_color(if checked {
                theme_owned.accent
            } else {
                ColorU::transparent_black()
            })
            .with_border(
                warpui_core::scene::Border::all(1.0).with_border_color(if checked {
                    theme_owned.accent
                } else {
                    theme_owned.outline()
                }),
            )
            .with_corner_radius(warpui_core::scene::CornerRadius::with_all(
                warpui_core::scene::Radius::Pixels(4.0),
            ))
            .with_uniform_padding(1.5)
            .finish();
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(
                    ConstrainedBox::new(bx)
                        .with_width(15.0)
                        .with_height(15.0)
                        .finish(),
                )
                .with_child(mui::text(ui, label.clone(), 13.0, theme_owned.main_text()))
                .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action_for(id, act(WorkspaceMoveAction::ToggleDeleteSource));
        })
        .finish();
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(4.0)
            .with_child(checkbox)
            .with_child(
                Container::new(mui::text(
                    ui,
                    format!(
                        "Only after the move succeeds: the {} workspace closes and its \
                         worktree checkout there is removed. The repository itself stays.",
                        dialog.source_label
                    ),
                    11.5,
                    theme.sub_text(),
                ))
                .with_padding_left(23.0)
                .finish(),
            )
            .finish()
    }
}
