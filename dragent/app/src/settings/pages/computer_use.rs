//! Settings → Computer use: master switch, confirmation policy, and the
//! per-app allowlist gating every computer-use/automation execution path.
//! When disabled, the gated executor refuses all computer
//! actions with an explanatory error.

use warpui::elements::{
    Container, CrossAxisAlignment, Element, Expanded, Flex, MainAxisAlignment, MainAxisSize,
    ParentElement, Shrinkable, Text,
};

use crate::theme::Theme;

use super::super::action::SettingsAction;
use super::super::settings_view::SettingsView;
use super::super::widgets::{
    card_rows, group_label, next_card, link_button, page_header, secondary_button, setting_row, status_badge,
    toggle_row,
};

pub fn render_computer_use(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    use crate::theme::text_size;
    let ui_font = view.ui_font;
    let id = view.view_id;
    let settings = &view.app_settings.computer_use;

    let master_card = card_rows(
        theme,
        vec![
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("computer_use_enabled"),
                &crate::i18n::translate("settings.computer-use.enable", "Enable computer use"),
                Some(&crate::i18n::translate("settings.computer-use.enable-desc", "Allow agents to read and control desktop apps.")),
                settings.enabled,
                SettingsAction::ToggleComputerUse,
            ),
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("computer_use_confirm"),
                &crate::i18n::translate("settings.computer-use.confirm", "Require confirmation"),
                Some(&crate::i18n::translate("settings.computer-use.confirm-desc", "Approve actions before an agent changes anything in another app.")),
                settings.require_confirmation,
                SettingsAction::ToggleComputerUseConfirm,
            ),
        ],
    );

    let pictures_card = card_rows(
        theme,
        vec![
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("chat_window_shortcut"),
                &crate::i18n::translate("settings.computer-use.window-shortcut", "Picture a window with a shortcut"),
                Some(&crate::i18n::translate_fmt(
                    "settings.computer-use.window-shortcut-desc",
                    "Press {shortcut} in any app: a picture of the window in front goes into the message box of your last chat.",
                    &[("shortcut", crate::workspace::shortcut_label("snap-window").as_str())],
                )),
                settings.window_shortcut,
                SettingsAction::ToggleWindowShortcut,
            ),
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("chat_page_with_message"),
                &crate::i18n::translate("settings.computer-use.page-with-message", "Send the open page along"),
                Some(&crate::i18n::translate("settings.computer-use.page-with-message-desc", "When a message is about the page in the browser beside the chat, a picture of the page goes with it.")),
                settings.page_with_message,
                SettingsAction::TogglePageWithMessage,
            ),
        ],
    );

    // Allowlist rows.
    let mut app_rows: Vec<Box<dyn Element>> = Vec::new();
    if settings.allowed_apps.is_empty() {
        app_rows.push(
            Container::new(
                crate::settings::widgets::note_text(crate::i18n::translate("settings.computer-use.empty", "All apps are allowed, except protected apps. Add app names to limit where agents can work.")
                        .to_string(), ui_font)
                .with_color(theme.sub_text())
                .finish(),
            )
            .with_padding_left(crate::settings::widgets::ROW_INSET_X)
            .with_padding_right(crate::settings::widgets::ROW_INSET_X)
            .with_padding_top(12.0)
            .with_padding_bottom(12.0)
            .finish(),
        );
    }
    for app in &settings.allowed_apps {
        let app_name = app.clone();
        let remove_name = app.clone();
        app_rows.push(
            Container::new(
                Flex::row()
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_child(
                        Shrinkable::new(
                            1.0,
                            crate::settings::widgets::title_text(app_name, ui_font)
                                .with_color(theme.main_text())
                                .finish(),
                        )
                        .finish(),
                    )
                    .with_child(link_button(
                        theme,
                        ui_font,
                        id,
                        view.hover(&format!("computer_app_remove_{app}")),
                        &crate::i18n::translate("settings.computer-use.remove", "Remove"),
                        SettingsAction::RemoveComputerApp(remove_name),
                    ))
                    .finish(),
            )
            .with_padding_left(crate::settings::widgets::ROW_INSET_X)
            .with_padding_right(crate::settings::widgets::ROW_INSET_X)
            .with_padding_top(10.0)
            .with_padding_bottom(10.0)
            .finish(),
        );
    }
    // Adder row: editor + Add button.
    let adder = Container::new(
        Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(
                Expanded::new(
                    1.0,
                    crate::shared_input::shared_input(
                        theme,
                        &view.computer_app_editor,
                        crate::shared_input::SharedInputOpts {
                            width: crate::shared_input::SharedInputWidth::Fill,
                            radius: 8.0,
                            background: Some(theme.surface_1()),
                            border: Some(theme.outline()),
                            pad_left: 10.0,
                            pad_right: 10.0,
                            pad_top: 6.0,
                            pad_bottom: 6.0,
                            ..Default::default()
                        },
                    ),
                )
                .finish(),
            )
            .with_child(secondary_button(
                theme,
                ui_font,
                id,
                view.hover("computer_app_add"),
                &crate::i18n::translate("settings.computer-use.add", "Add"),
                SettingsAction::AllowComputerApp(String::new()),
            ))
            .finish(),
    )
    .with_padding_left(crate::settings::widgets::ROW_INSET_X)
    .with_padding_right(crate::settings::widgets::ROW_INSET_X)
    .with_padding_top(10.0)
    .with_padding_bottom(12.0)
    .finish();
    app_rows.push(adder);
    let allowlist_card = card_rows(theme, app_rows);

    let safety_note = Container::new(
        crate::settings::widgets::note_text(crate::i18n::translate("settings.computer-use.safety-note", "Computer use follows these controls for the Dragent agent, CLI and MCP tools. Password managers remain blocked.")
                .to_string(), ui_font)
        .with_color(theme.sub_text())
        .finish(),
    )
    .finish();

    #[cfg(not(target_family = "wasm"))]
    let permissions_card = permission_controls(view, theme);
    #[cfg(target_family = "wasm")]
    let permissions_card = warpui::elements::Empty::new().finish();

    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_child(page_header(
            theme,
            ui_font,
            &crate::i18n::translate("settings.nav.computer-use", "Computer use"),
            &crate::i18n::translate("settings.computer-use.subtitle", "Choose when agents can use your desktop and which apps they may control."),
        ))
        .with_child(master_card)
        .with_child(next_card(permissions_card))
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.computer-use.chat-pictures", "Pictures in chats")))
        .with_child(pictures_card)
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.computer-use.allowed-apps", "Allowed apps")))
        .with_child(allowlist_card)
        .with_child(Container::new(safety_note).with_padding_top(16.0).finish())
        .finish()
}

#[cfg(not(target_family = "wasm"))]
fn permission_controls(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    use crate::theme::text_size;
    use dragent_computer::{Access, PermissionKind};
    let ui = view.ui_font;
    let id = view.view_id;
    let report = view.computer_permissions.as_ref();
    let label = |value| match value {
        Some(Access::Granted) => crate::i18n::translate("settings.computer-use.perm-granted", "Granted"),
        Some(Access::NotNeeded) => crate::i18n::translate("settings.computer-use.perm-not-required", "Not required"),
        Some(Access::Missing) => crate::i18n::translate("settings.computer-use.perm-not-enabled", "Not enabled"),
        Some(Access::Unavailable) => crate::i18n::translate("settings.computer-use.perm-unavailable", "Unavailable"),
        None => crate::i18n::translate("settings.computer-use.perm-checking", "Checking…"),
    };
    let mut rows = Vec::new();
    for (name, description, access, kind, key) in [
        (
            crate::i18n::translate("settings.computer-use.accessibility", "Accessibility"),
            crate::i18n::translate("settings.computer-use.accessibility-desc", "Read app controls and interact with them."),
            report.map(|p| p.accessibility),
            PermissionKind::Accessibility,
            "computer-accessibility",
        ),
        (
            crate::i18n::translate("settings.computer-use.screen-recording", "Screen recording"),
            crate::i18n::translate("settings.computer-use.screen-recording-desc", "Include a screenshot with the app’s state."),
            report.map(|p| p.screen_recording),
            PermissionKind::ScreenRecording,
            "computer-screenshots",
        ),
    ] {
        let ready = matches!(access, Some(Access::Granted | Access::NotNeeded));
        let controls = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(status_badge(theme, ui, &label(access), ready));
        #[cfg(target_os = "macos")]
        let controls = controls.with_child(secondary_button(
            theme,
            ui,
            id,
            view.hover(key),
            &crate::i18n::translate("settings.computer-use.open-settings", "Open Settings"),
            SettingsAction::OpenComputerPermission(kind),
        ));
        #[cfg(not(target_os = "macos"))]
        let _ = (kind, key);
        rows.push(setting_row(
            theme,
            ui,
            &name,
            Some(&description),
            controls.finish(),
        ));
    }
    rows.push(setting_row(
        theme,
        ui,
        &crate::i18n::translate("settings.computer-use.mouse", "Mouse & keyboard"),
        Some(&crate::i18n::translate("settings.computer-use.mouse-desc", "Send clicks, keys, scrolling and drag actions.")),
        status_badge(
            theme,
            ui,
            &label(report.map(|p| p.input)),
            matches!(
                report.map(|p| p.input),
                Some(Access::Granted | Access::NotNeeded)
            ),
        ),
    ));
    let mut body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(group_label(theme, ui, &crate::i18n::translate("settings.computer-use.system-permissions", "System permissions")))
        .with_child(card_rows(theme, rows));
    let mut footer = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_child(link_button(
            theme,
            ui,
            id,
            view.hover("computer-permissions-refresh"),
            &if view.computer_permissions_loading {
                crate::i18n::translate("settings.computer-use.refresh-checking", "Checking…").to_string()
            } else {
                crate::i18n::translate("settings.computer-use.refresh-status", "Refresh status")
            },
            SettingsAction::RefreshComputerPermissions,
        ));
    #[cfg(target_os = "macos")]
    {
        footer = footer.with_child(link_button(
            theme,
            ui,
            id,
            view.hover("computer-reset-request"),
            &crate::i18n::translate("settings.computer-use.reset-access", "Reset access…"),
            SettingsAction::RequestComputerPermissionReset,
        ));
    }
    body = body.with_child(
        Container::new(crate::settings::widgets::button_beside_cards(footer.finish()))
            .with_padding_top(8.0)
            .finish(),
    );
    #[cfg(target_os = "macos")]
    if view.computer_reset_confirm {
        body = body.with_child(Container::new(card_rows(
            theme,
            vec![setting_row(
                theme,
                ui,
                &crate::i18n::translate("settings.computer-use.reset-title", "Reset OS permissions?"),
                Some(&crate::i18n::translate("settings.computer-use.reset-desc", "You will need to grant Accessibility and Screen Recording again.")),
                Flex::row()
                    .with_spacing(8.0)
                    .with_child(secondary_button(
                        theme,
                        ui,
                        id,
                        view.hover("computer-reset-cancel"),
                        &crate::i18n::translate("settings.mobile.reset-cancel", "Cancel"),
                        SettingsAction::CancelComputerPermissionReset,
                    ))
                    .with_child(secondary_button(
                        theme,
                        ui,
                        id,
                        view.hover("computer-reset-confirm"),
                        &crate::i18n::translate("settings.computer-use.reset-confirm", "Reset access"),
                        SettingsAction::ConfirmComputerPermissionReset,
                    ))
                    .finish(),
            )],
        ))
        .with_padding_top(12.0)
        .finish());
    }
    #[cfg(not(target_os = "macos"))]
    if let Some(report) = report {
        if !report.notes.is_empty() {
            body = body.with_child(
                crate::settings::widgets::note_text(report.notes.join(" "), ui)
                    .with_color(theme.sub_text())
                    .finish(),
            );
        }
    }
    if let Some(note) = &view.computer_permission_note {
        body = body.with_child(
            Container::new(crate::settings::widgets::note_text(note.clone(), ui)
                    .with_color(theme.sub_text())
                    .finish())
            .with_padding_top(8.0)
            .finish(),
        );
    }
    let skill_enabled = crate::cli::agent_skill::computer_enabled();
    body.with_child(group_label(theme, ui, &crate::i18n::translate("settings.computer-use.agent-access", "Agent access")))
        .with_child(card_rows(
            theme,
            vec![
                setting_row(
                    theme,
                    ui,
                    &crate::i18n::translate("settings.computer-use.dragent-agent", "Dragent agent"),
                    Some(&crate::i18n::translate("settings.computer-use.dragent-agent-desc", "Desktop guidance is included. No installation needed.")),
                    status_badge(theme, ui, &crate::i18n::translate("settings.computer-use.built-in", "Built-in"), true),
                ),
                setting_row(
                    theme,
                    ui,
                    &crate::i18n::translate("settings.computer-use.other-agents", "Other local agents"),
                    Some(&crate::i18n::translate("settings.computer-use.other-agents-desc", "Add desktop-control instructions to their shared skills folder.")),
                    secondary_button(
                        theme,
                        ui,
                        id,
                        view.hover("computer-skill-install"),
                        &if skill_enabled {
                            crate::i18n::translate("settings.computer-use.remove-skill", "Remove skill")
                        } else {
                            crate::i18n::translate("settings.computer-use.install-skill", "Install skill")
                        },
                        SettingsAction::ToggleComputerSkill,
                    ),
                ),
            ],
        ))
        .finish()
}
