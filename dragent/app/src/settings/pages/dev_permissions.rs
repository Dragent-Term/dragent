//! Settings → Developer permissions: macOS permission state, keep-awake
//! behaviour, and computer-use safety.

use warpui::elements::{
    Container, CrossAxisAlignment, Element, Expanded, Flex, MainAxisSize, ParentElement, Text,
};

use crate::theme::Theme;

use super::super::action::SettingsAction;
use super::super::settings_view::SettingsView;
use super::super::shortcut_settings::{self, AwakeMode, PermissionState};
use super::super::widgets::{
    card_rows, first_group_label, group_label, page_header, secondary_button, segmented_control, setting_row,
    status_badge, toggle_row, SegmentOption,
};

fn permission_row(
    view: &SettingsView,
    theme: &Theme,
    label: &str,
    description: &str,
    state: PermissionState,
) -> Box<dyn Element> {
    use crate::theme::text_size;
    let ui_font = view.ui_font;
    Container::new(
        Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(16.0)
            .with_child(
                Expanded::new(
                    1.0,
                    Flex::column()
                        .with_cross_axis_alignment(CrossAxisAlignment::Start)
                        .with_main_axis_size(MainAxisSize::Min)
                        .with_child(
                            crate::settings::widgets::title_text(label.to_string(), ui_font)
                            .with_color(theme.main_text()).with_style(warpui::fonts::Properties::default().weight(warpui::fonts::Weight::Medium))
                            .finish(),
                        )
                        .with_child(
                            Container::new(
                                crate::settings::widgets::note_text(description.to_string(), ui_font)
                                .with_color(theme.sub_text())
                                .finish(),
                            )
                            .with_padding_top(3.0)
                            .finish(),
                        )
                        .finish(),
                )
                .finish(),
            )
            .with_child(status_badge(
                theme,
                ui_font,
                &state.label(),
                state.granted(),
            ))
            .finish(),
    )
    .with_padding_left(crate::settings::widgets::ROW_INSET_X)
    .with_padding_right(crate::settings::widgets::ROW_INSET_X)
    .with_padding_top(13.0)
    .with_padding_bottom(13.0)
    .finish()
}

pub fn render_developer_permissions(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    use crate::theme::text_size;
    let ui_font = view.ui_font;
    let id = view.view_id;
    let dev = &view.app_settings.dev_permissions;
    let report = shortcut_settings::query_permission_report();

    let accessibility_label =
        crate::i18n::translate("settings.dev-permissions.accessibility", "Accessibility");
    let accessibility_desc = crate::i18n::translate(
        "settings.dev-permissions.accessibility-desc",
        "Required for computer use and global shortcuts. Grant in System Settings → Privacy & Security → Accessibility.",
    );
    let disk_label = crate::i18n::translate(
        "settings.dev-permissions.full-disk-access",
        "Full Disk Access",
    );
    let disk_desc = crate::i18n::translate(
        "settings.dev-permissions.full-disk-access-desc",
        "Required to read files anywhere on disk. Grant in System Settings → Privacy & Security → Full Disk Access.",
    );
    let status_label = crate::i18n::translate(
        "settings.dev-permissions.permission-status",
        "Permission status",
    );
    let status_desc = crate::i18n::translate(
        "settings.dev-permissions.permission-status-desc",
        "Re-query the OS state (no prompts — pure queries).",
    );
    let recheck_label = crate::i18n::translate("settings.dev-permissions.recheck", "Recheck");
    let permissions_card = card_rows(
        theme,
        vec![
            permission_row(
                view,
                theme,
                &accessibility_label,
                accessibility_desc.as_str(),
                report.accessibility,
            ),
            permission_row(
                view,
                theme,
                &disk_label,
                disk_desc.as_str(),
                report.full_disk_access,
            ),
            setting_row(
                theme,
                ui_font,
                &status_label,
                Some(status_desc.as_str()),
                secondary_button(
                    theme,
                    ui_font,
                    id,
                    view.hover("dev_perm_recheck"),
                    &recheck_label,
                    SettingsAction::RecheckDeveloperPermissions,
                ),
            ),
        ],
    );

    let awake_control = segmented_control(
        theme,
        ui_font,
        id,
        [AwakeMode::On, AwakeMode::Off, AwakeMode::Auto]
            .into_iter()
            .map(|mode| SegmentOption {
                label: mode.label().to_string(),
                selected: dev.awake_mode == mode,
                hover: view.hover(&format!("awake_mode_{:?}", mode)),
                action: SettingsAction::SelectAwakeMode(mode),
            })
            .collect(),
    );
    let held = shortcut_settings::wake_lock_held();
    let keep_awake_label = crate::i18n::translate(
        "settings.dev-permissions.keep-awake",
        "Keep computer awake while agents run",
    );
    let keep_awake_desc = crate::i18n::translate(
        "settings.dev-permissions.keep-awake-desc",
        "Holds an OS wake lock during automation runs (Auto mode).",
    );
    let awake_mode_label =
        crate::i18n::translate("settings.dev-permissions.awake-mode", "Computer awake mode");
    let awake_desc = if held {
        crate::i18n::translate(
            "settings.dev-permissions.awake-held",
            "Wake lock is currently held.",
        )
    } else {
        crate::i18n::translate(
            "settings.dev-permissions.awake-idle",
            "No wake lock held right now.",
        )
    };
    let awake_card = card_rows(
        theme,
        vec![
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("keep_awake"),
                &keep_awake_label,
                Some(keep_awake_desc.as_str()),
                dev.keep_awake_while_agents_run,
                SettingsAction::ToggleKeepAwake,
            ),
            setting_row(
                theme,
                ui_font,
                &awake_mode_label,
                Some(awake_desc.as_str()),
                awake_control,
            ),
        ],
    );

    let page_title =
        crate::i18n::translate("settings.dev-permissions.title", "Developer permissions");
    let page_subtitle = crate::i18n::translate(
        "settings.dev-permissions.subtitle",
        "OS permissions and keep-awake behaviour for long agent runs.",
    );
    let macos_title = crate::i18n::translate("settings.dev-permissions.macos", "macOS permissions");
    let keep_awake_title =
        crate::i18n::translate("settings.dev-permissions.keep-awake-group", "Keep awake");
    let mut page = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_child(page_header(
            theme,
            ui_font,
            &page_title,
            page_subtitle.as_str(),
        ))
        .with_child(first_group_label(theme, ui_font, &macos_title))
        .with_child(permissions_card)
        .with_child(group_label(theme, ui_font, &keep_awake_title))
        .with_child(awake_card);

    if let Some(note) = &view.dev_perm_note {
        page = page.with_child(
            Container::new(
                Text::new(note.clone(), ui_font, crate::theme::type_scale::body())
                    .with_color(theme.accent_ink())
                    .finish(),
            )
            .finish(),
        );
    }

    page.finish()
}
