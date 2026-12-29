//! Settings → Appearance → Agent chat: the conversation's font, text size
//! and width.

use warpui::elements::{CrossAxisAlignment, Element, Flex, ParentElement};

use super::appearance::{interface_font_options, size_stepper};
use crate::chat::work_shown::WorkShown;
use crate::console::editor_settings::ChatWidth;
use crate::i18n::translate;
use crate::settings::action::SettingsAction;
use crate::settings::settings_view::SettingsView;
use crate::settings::widgets::{
    card_rows, segmented_control, select_control_with_scroll, setting_row, SegmentOption,
    SelectItem,
};
use crate::theme::Theme;

fn width_label(width: ChatWidth) -> String {
    match width {
        ChatWidth::Narrow => translate("settings.appearance.chat-narrow", "Narrow"),
        ChatWidth::Standard => translate("settings.appearance.chat-standard", "Standard"),
        ChatWidth::Wide => translate("settings.appearance.chat-wide", "Wide"),
        ChatWidth::Full => translate("settings.appearance.chat-full", "Full"),
    }
    .to_string()
}

pub(super) fn card(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    let (ui_font, id) = (view.ui_font, view.view_id);
    let prefs = &view.editor_settings.typography;
    let same = translate("settings.appearance.same-as-interface", "Same as interface").to_string();

    let mut fonts = vec![(None, same.clone())];
    fonts.extend(interface_font_options(view).into_iter().skip(1));
    let font = select_control_with_scroll(
        theme,
        ui_font,
        id,
        view.hover("chat_font_btn"),
        prefs.chat_family.as_deref().unwrap_or(&same),
        200.0,
        view.picker_open("chat_font"),
        SettingsAction::TogglePicker("chat_font".to_string()),
        fonts
            .into_iter()
            .map(|(family, label)| SelectItem {
                selected: prefs.chat_family == family,
                enabled: true,
                hover: view.hover(&format!("chat_font_{label}")),
                action: SettingsAction::SelectChatFont(family),
                label,
            })
            .collect(),
        Some(view.chat_font_picker_scroll.clone()),
    );
    let text = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(font)
        .with_child(size_stepper(
            view,
            theme,
            "chat_size",
            crate::theme::chat_font_size(),
            SettingsAction::SetChatFontSize,
        ))
        .finish();
    let widths = ChatWidth::ALL
        .into_iter()
        .map(|width| SegmentOption {
            label: width_label(width),
            selected: prefs.chat_width == width,
            hover: view.hover(&format!("chat_width_{width:?}")),
            action: SettingsAction::SelectChatWidth(width),
        })
        .collect();

    let shown = view.app_settings.chat_work_shown;
    let work = select_control_with_scroll(
        theme,
        ui_font,
        id,
        view.hover("chat_work_btn"),
        &shown.label(),
        240.0,
        view.picker_open("chat_work"),
        SettingsAction::TogglePicker("chat_work".to_string()),
        WorkShown::ALL
            .into_iter()
            .map(|each| SelectItem {
                selected: each == shown,
                enabled: true,
                hover: view.hover(&format!("chat_work_{each:?}")),
                action: SettingsAction::SelectWorkShown(each),
                label: each.label(),
            })
            .collect(),
        None,
    );

    card_rows(
        theme,
        vec![
            setting_row(
                theme,
                ui_font,
                &translate("settings.appearance.chat-font", "Chat font"),
                Some(&translate(
                    "settings.appearance.chat-font-desc",
                    "The font and size of the messages in an agent chat.",
                )),
                text,
            ),
            setting_row(
                theme,
                ui_font,
                &translate("settings.appearance.chat-width", "Chat width"),
                Some(&translate(
                    "settings.appearance.chat-width-desc",
                    "How wide the conversation gets in a wide window.",
                )),
                segmented_control(theme, ui_font, id, widths),
            ),
            setting_row(
                theme,
                ui_font,
                &translate("settings.appearance.chat-work", "The agent’s work"),
                Some(&translate(
                    "settings.appearance.chat-work-desc",
                    "How many of its steps a chat lists. Questions and errors always show.",
                )),
                work,
            ),
        ],
    )
}
