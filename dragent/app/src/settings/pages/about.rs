use warpui::elements::{Element, Flex, MainAxisSize, ParentElement};

use crate::theme::Theme;

use super::super::action::SettingsAction;
use super::super::settings_view::SettingsView;
use super::super::widgets::{
    link_button, page_header, secondary_button, setting_group, card_body, first_setting_group,
};

pub fn render_about(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    let ui_font = view.ui_font;
    let view_id = view.view_id;
    let version = env!("CARGO_PKG_VERSION");
    let app_name = dragent_paths::app_name();
    let page_title = crate::i18n::translate("settings.about.title", "About");
    let page_subtitle = crate::i18n::translate_fmt(
        "settings.about.subtitle",
        "{app} — terminal workspace with an integrated AI agent.",
        &[("app", app_name)],
    );
    let version_text = crate::i18n::translate_fmt(
        "settings.about.version",
        "Version {version}",
        &[("version", version)],
    );
    let copyright_text = crate::i18n::translate_fmt(
        "settings.about.copyright",
        "Copyright 2026 {app}",
        &[("app", app_name)],
    );
    let open_source_star = crate::i18n::translate_fmt(
        "settings.about.open-source-star",
        "{app} is open source (AGPL-3.0). A star helps other developers find it.",
        &[("app", app_name)],
    );
    let open_source = crate::i18n::translate_fmt(
        "settings.about.open-source",
        "{app} is open source (AGPL-3.0).",
        &[("app", app_name)],
    );
    let community_title = crate::i18n::translate("settings.about.community", "Community");
    let follow_on_x = crate::i18n::intern_label(crate::i18n::translate("settings.about.follow-on-x", "Follow @dragentai on X"));
    let links_title = crate::i18n::translate("settings.about.links", "Links");
    let docs_label = crate::i18n::translate("settings.about.documentation", "Documentation");
    let privacy_label = crate::i18n::translate("settings.about.privacy", "Privacy policy");
    let copy_version_label = crate::i18n::translate("settings.about.copy-version", "Copy version");
    // The Star button is nowhere once the person has starred it.
    let offers_star = crate::community::state().offers_star();
    let mut community_row = Flex::row()
        .with_cross_axis_alignment(warpui::elements::CrossAxisAlignment::Center)
        .with_spacing(8.0);
    if offers_star {
        community_row = community_row.with_child(crate::community::render_star_button(
            theme,
            ui_font,
            crate::community::state(),
            false,
            view.hover("about_star"),
            move |ectx| ectx.dispatch_typed_action_for(view_id, SettingsAction::StarOnGitHub),
        ));
    }

    Flex::column()
        .with_cross_axis_alignment(warpui::elements::CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_child(page_header(theme, ui_font, &page_title, &page_subtitle))
        .with_child(first_setting_group(
            theme,
            ui_font,
            dragent_paths::app_name(),
            vec![card_body(
                Flex::column()
                    .with_cross_axis_alignment(warpui::elements::CrossAxisAlignment::Start)
                    .with_child(
                        warpui::elements::Text::new(
                            dragent_paths::app_name().to_string(),
                            ui_font,
                            crate::theme::type_scale::display(),
                        )
                        .with_color(theme.main_text())
                        .finish(),
                    )
                    .with_child(
                        warpui::elements::Container::new(Box::new(
                            crate::settings::widgets::note_text(version_text, ui_font)
                            .with_color(theme.sub_text()),
                        ))
                        .with_padding_top(4.0)
                        .finish(),
                    )
                    .with_child(
                        warpui::elements::Container::new(Box::new(
                            crate::settings::widgets::note_text(copyright_text, ui_font)
                            .with_color(theme.sub_text()),
                        ))
                        .with_padding_top(8.0)
                        .finish(),
                    )
                    .finish(),
            )],
        ))
        .with_child(setting_group(
            theme,
            ui_font,
            &community_title,
            vec![card_body(
                Flex::column()
                    .with_cross_axis_alignment(warpui::elements::CrossAxisAlignment::Start)
                    .with_spacing(10.0)
                    .with_child(
                        crate::settings::widgets::note_text(if offers_star {
                                open_source_star
                            } else {
                                open_source
                            }, ui_font)
                        .with_color(theme.sub_text())
                        .finish(),
                    )
                    .with_child(
                        community_row
                            .with_child(crate::community::render_x_button(
                                theme,
                                ui_font,
                                Some(follow_on_x),
                                view.hover("about_x"),
                                move |ectx| {
                                    ectx.dispatch_typed_action_for(
                                        view_id,
                                        SettingsAction::FollowOnX,
                                    )
                                },
                            ))
                            .finish(),
                    )
                    .finish(),
            )],
        ))
        .with_child(setting_group(
            theme,
            ui_font,
            &links_title,
            vec![warpui::elements::Container::new(Flex::row()
                .with_spacing(8.0)
                .with_child(link_button(
                    theme,
                    ui_font,
                    view.view_id,
                    view.hover("about_docs"),
                    &docs_label,
                    SettingsAction::OpenDocumentation,
                ))
                .with_child(link_button(
                    theme,
                    ui_font,
                    view.view_id,
                    view.hover("about_privacy"),
                    &privacy_label,
                    SettingsAction::OpenPrivacyPolicy,
                ))
                .finish())
                // The buttons bring their own padding.
                .with_horizontal_padding(crate::settings::widgets::ROW_INSET_X - crate::settings::widgets::CONTROL_PADDING_X)
                .with_vertical_padding(8.0)
                .finish()],
        ))
        .with_child(
            warpui::elements::Container::new(Flex::row()
                .with_spacing(8.0)
                .with_child(secondary_button(
                    theme,
                    ui_font,
                    view.view_id,
                    view.hover("about_copy_version"),
                    &copy_version_label,
                    SettingsAction::CopyVersion,
                ))
                .finish(),
            )
            .with_padding_top(crate::settings::widgets::SECTION_GAP)
            .finish(),
        )
        .finish()
}
