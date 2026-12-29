use warpui::elements::{Element, Flex, MainAxisSize, ParentElement};

use warpui::AppContext;

use crate::theme::Theme;

use super::super::action::SettingsAction;
use super::super::settings_view::SettingsView;
use super::super::widgets::{button_beside_cards, link_button, page_header};

pub fn render_privacy(view: &SettingsView, theme: &Theme, _app: &AppContext) -> Box<dyn Element> {
    let ui_font = view.ui_font;

    let title = crate::i18n::translate("settings.privacy.title", "Privacy");
    let subtitle = crate::i18n::translate(
        "settings.privacy.subtitle",
        "Review how Dragent handles your data.",
    );
    let policy_label = crate::i18n::translate("settings.privacy.policy", "Privacy policy");

    Flex::column()
        .with_cross_axis_alignment(warpui::elements::CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_child(page_header(theme, ui_font, &title, &subtitle))
        .with_child(button_beside_cards(link_button(
            theme,
            ui_font,
            view.view_id,
            view.hover("privacy_link"),
            &policy_label,
            SettingsAction::OpenPrivacyPolicy,
        )))
        .finish()
}
