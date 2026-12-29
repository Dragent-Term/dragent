//! Settings → Appearance, colours and themes: the colour-scheme tiles
//! (System / Light / Dark, each a sketch of the app in its colours), the
//! theme library (one card per light/dark family), the theme editor side
//! panel, and the Add-a-theme and remove-theme dialogs.

use warpui::color::ColorU;
use warpui::elements::{
    Align, ChildAnchor, ClippedScrollable, ConstrainedBox, Container, CrossAxisAlignment, Element,
    Empty, Expanded, Flex, MainAxisAlignment, MainAxisSize, OffsetPositioning, ParentAnchor,
    ParentElement, ParentOffsetBounds, ScrollbarWidth, Shrinkable, Stack, Text, Wrap,
};
use warpui::geometry::vector::vec2f;
use warpui_core::elements::Hoverable;
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::super::action::SettingsAction;
use super::super::settings_view::SettingsView;
use super::super::theme_editor::{
    ansi_name_label, ThemeEditor, ACCENT_KEY, ANSI_KEY_PREFIX, ANSI_NAMES, BACKGROUND_KEY,
    FOREGROUND_KEY,
};
use super::super::theme_library::{self as library, Appearance, ColorScheme, ThemeFamily};
use crate::icons::{render_icon, AppIcon};
use crate::machine_ui::{self as mui, Size, Variant};
use crate::shared_input::{shared_input, SharedInputOpts, SharedInputWidth};
use crate::theme::Theme;

/// The room between library cards, which wrap.
const CARD_GAP: f32 = 12.0;
/// Width of a library card: three fill a page.
const CARD_WIDTH: f32 = (crate::settings::widgets::CONTENT_MAX_WIDTH - 2.0 * CARD_GAP) / 3.0 - 0.1;
const CIRCLE: f32 = 52.0;
const EDITOR_WIDTH: f32 = 360.0;

fn alpha(color: ColorU, a: u8) -> ColorU {
    ColorU::new(color.r, color.g, color.b, a)
}

fn rounded(child: Box<dyn Element>, color: ColorU, radius: f32) -> Box<dyn Element> {
    Container::new(child)
        .with_background_color(color)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(radius)))
        .finish()
}

fn block(color: ColorU, width: Option<f32>, height: f32, radius: f32) -> Box<dyn Element> {
    let fill = rounded(Empty::new().finish(), color, radius);
    let mut boxed = ConstrainedBox::new(fill).with_height(height);
    if let Some(width) = width {
        boxed = boxed.with_width(width);
    }
    boxed.finish()
}

/// A bar `width` wide at the start of a row.
fn bar(color: ColorU, width: f32, height: f32) -> Box<dyn Element> {
    Flex::row()
        .with_child(block(color, Some(width), height, height / 2.0))
        .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
        .finish()
}

/// A sketch of the app drawn in `theme`: sidebar with an active row, tabs,
/// terminal lines, a reply and the prompt with its accent cursor.
fn wireframe(theme: &Theme, height: f32) -> Box<dyn Element> {
    let ink = theme.foreground;
    let sidebar = Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(4.0)
            .with_child(block(theme.surface_2(), None, 7.0, 3.0))
            .with_child(block(alpha(theme.accent, 70), None, 7.0, 3.0))
            .with_child(block(alpha(ink, 38), None, 5.0, 2.5))
            .with_child(block(alpha(ink, 28), None, 5.0, 2.5))
            .finish(),
    )
    .with_background_color(theme.sidebar_background())
    .with_border(Border::right(1.0).with_border_color(theme.border()))
    .with_uniform_padding(6.0)
    .finish();
    let tabs = Flex::row()
        .with_spacing(4.0)
        .with_child(block(theme.surface_2(), Some(30.0), 7.0, 3.0))
        .with_child(block(alpha(ink, 22), Some(22.0), 7.0, 3.0))
        .finish();
    let reply = Flex::row()
        .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
        .with_child(block(theme.surface_2(), Some(44.0), 10.0, 4.0))
        .finish();
    let prompt = Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(Expanded::new(1.0, bar(alpha(ink, 45), 34.0, 3.0)).finish())
            .with_child(block(theme.accent, Some(8.0), 8.0, 4.0))
            .finish(),
    )
    .with_background_color(theme.surface_1())
    .with_border(Border::all(1.0).with_border_color(theme.border()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
    .with_padding_left(5.0)
    .with_padding_right(4.0)
    .with_padding_top(4.0)
    .with_padding_bottom(4.0)
    .finish();
    let main = Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Max)
            .with_spacing(5.0)
            .with_child(tabs)
            .with_child(bar(alpha(ink, 70), 58.0, 4.0))
            .with_child(bar(alpha(ink, 40), 40.0, 4.0))
            .with_child(reply)
            .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
            .with_child(prompt)
            .finish(),
    )
    .with_background_color(theme.window_background())
    .with_uniform_padding(7.0)
    .finish();
    ConstrainedBox::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(Expanded::new(1.0, sidebar).finish())
            .with_child(Expanded::new(3.0, main).finish())
            .finish(),
    )
    .with_height(height)
    .finish()
}

/// A wireframe in a rounded frame; two of them side by side for System.
fn framed_wireframe(themes: &[Theme], height: f32, frame: ColorU) -> Box<dyn Element> {
    let mut row = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    for (i, theme) in themes.iter().enumerate() {
        let mut pane = Container::new(wireframe(theme, height));
        if i > 0 {
            pane = pane.with_border(Border::left(1.0).with_border_color(frame));
        }
        row = row.with_child(Expanded::new(1.0, pane.finish()).finish());
    }
    Container::new(row.finish())
        .with_border(Border::all(1.0).with_border_color(frame))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
        .finish()
}

/// A theme as a round swatch: its surface running into its accent.
fn theme_circle(theme: &Theme, size: f32) -> Box<dyn Element> {
    let surface = ColorU::new(
        theme.background.r,
        theme.background.g,
        theme.background.b,
        255,
    );
    let edge = theme.outline();
    ConstrainedBox::new(
        Container::new(Empty::new().finish())
            .with_background_gradient(
                vec2f(0.15, 0.1),
                vec2f(0.95, 1.0),
                warpui::Gradient {
                    start: surface,
                    end: library::mix(surface, theme.accent, 0.78),
                },
            )
            .with_border(Border::all(1.0).with_border_color(edge))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(size / 2.0)))
            .finish(),
    )
    .with_width(size)
    .with_height(size)
    .finish()
}

/// A swatch with a ring and a sun or moon when it serves its half.
fn picked_circle(chrome: &Theme, theme: &Theme, picked: bool, hovered: bool) -> Box<dyn Element> {
    let ring = if picked {
        chrome.accent
    } else if hovered {
        chrome.outline()
    } else {
        ColorU::transparent_black()
    };
    let circle = Container::new(theme_circle(theme, CIRCLE))
        .with_border(Border::all(2.0).with_border_color(ring))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(CIRCLE / 2.0 + 4.0)))
        .with_uniform_padding(2.0)
        .finish();
    if !picked {
        return circle;
    }
    let badge = ConstrainedBox::new(
        Container::new(
            Align::new(render_icon(
                if theme.is_dark {
                    AppIcon::SleepMoon
                } else {
                    AppIcon::AwakeSun
                },
                chrome.main_text(),
                10.0,
            ))
            .finish(),
        )
        .with_background_color(chrome.solid_background())
        .with_border(Border::all(1.0).with_border_color(chrome.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(9.0)))
        .finish(),
    )
    .with_width(18.0)
    .with_height(18.0)
    .finish();
    Stack::new()
        .with_child(circle)
        .with_positioned_child(
            badge,
            OffsetPositioning::offset_from_parent(
                vec2f(0.0, 0.0),
                ParentOffsetBounds::Unbounded,
                ParentAnchor::BottomRight,
                ChildAnchor::BottomRight,
            ),
        )
        .finish()
}

fn heading(view: &SettingsView, theme: &Theme, label: &str) -> Box<dyn Element> {
    mui::eyebrow(view.ui_font, theme, label)
}

// ── Colour scheme ───────────────────────────────────────────────────────────

pub(crate) fn render_color_scheme(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    let ui = view.ui_font;
    let id = view.view_id;
    let (light_id, dark_id) = view.theme_slots();
    let light = Theme::from_id(&light_id);
    let dark = Theme::from_id(&dark_id);
    let current = view.color_scheme();
    let mut tiles = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(12.0);
    for scheme in [ColorScheme::System, ColorScheme::Light, ColorScheme::Dark] {
        let selected = scheme == current;
        let (label, themes) = match scheme {
            ColorScheme::System => (crate::i18n::translate("settings.appearance_themes.system", "System").to_string(), vec![light, dark]),
            ColorScheme::Light => (crate::i18n::translate("settings.appearance.weight-light", "Light"), vec![light]),
            ColorScheme::Dark => (crate::i18n::translate("settings.appearance_themes.dark", "Dark").to_string(), vec![dark]),
        };
        let chrome = *theme;
        let tile = Hoverable::new(view.hover(&format!("color_scheme_{label}")), move |state| {
            let background = if selected || state.is_hovered() {
                chrome.surface_1()
            } else {
                chrome.settings_card()
            };
            let (border_width, border) = if selected {
                (2.0, chrome.accent)
            } else {
                (1.0, chrome.outline())
            };
            Container::new(
                Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_spacing(8.0)
                    .with_child(framed_wireframe(&themes, 104.0, chrome.outline()))
                    .with_child(
                        Align::new(
                            Text::new(label.to_string(), ui, crate::theme::type_scale::body())
                                .with_color(if selected {
                                    chrome.main_text()
                                } else {
                                    chrome.sub_text()
                                })
                                .finish(),
                        )
                        .finish(),
                    )
                    .finish(),
            )
            .with_background_color(background)
            .with_border(Border::all(border_width).with_border_color(border))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
            .with_uniform_padding(8.0)
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action_for(id, SettingsAction::SetColorScheme(scheme));
        })
        .finish();
        tiles = tiles.with_child(Expanded::new(1.0, tile).finish());
    }
    let name_of = |theme_id: &str| {
        Theme::all_infos()
            .iter()
            .find(|info| info.id == theme_id)
            .map(|info| info.name.clone())
            .unwrap_or_else(|| theme_id.to_string())
    };
    let summary = match current {
        ColorScheme::System => crate::i18n::translate_fmt("settings.appearance_themes.follows-your-system-when-it-s-light-when-it-s-da", "Follows your system: {value1} when it’s light, {value2} when it’s dark.", &[("value1", &(name_of(&light_id)).to_string()), ("value2", &(name_of(&dark_id)).to_string())]),
        ColorScheme::Light => crate::i18n::translate_fmt("settings.appearance_themes.always-light-with-dark-uses", "Always light, with {value1}. Dark uses {value2}.", &[("value1", &(name_of(&light_id)).to_string()), ("value2", &(name_of(&dark_id)).to_string())]),
        ColorScheme::Dark => crate::i18n::translate_fmt("settings.appearance_themes.always-dark-with-light-uses", "Always dark, with {value1}. Light uses {value2}.", &[("value1", &(name_of(&dark_id)).to_string()), ("value2", &(name_of(&light_id)).to_string())]),
    };
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(10.0)
        .with_child(heading(view, theme, &crate::i18n::translate("settings.appearance_themes.colour-scheme", "Colour scheme")))
        .with_child(tiles.finish())
        .with_child(
            crate::settings::widgets::note_text(summary, ui).with_color(theme.sub_text()).finish(),
        )
        .finish()
}

// ── Theme library ───────────────────────────────────────────────────────────

pub(crate) fn render_theme_library(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    let ui = view.ui_font;
    let id = view.view_id;
    let search = shared_input(
        theme,
        &view.theme_search_editor,
        SharedInputOpts {
            width: SharedInputWidth::Fixed(180.0),
            height: Some(mui::CONTROL_HEIGHT_SM),
            radius: 7.0,
            background: Some(theme.surface_1()),
            border: Some(theme.outline()),
            pad_left: 8.0,
            pad_right: 8.0,
            ..Default::default()
        },
    );
    let header = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(Expanded::new(1.0, heading(view, theme, &crate::i18n::translate("settings.appearance.themes", "Themes"))).finish())
        .with_child(search)
        .with_child(mui::button(
            theme,
            ui,
            id,
            view.hover("theme_create"),
            Some(AppIcon::Palette),
            &crate::i18n::translate("settings.appearance_themes.create-theme", "Create theme"),
            Variant::Secondary,
            Size::Xs,
            true,
            SettingsAction::OpenThemeEditor {
                family: None,
                duplicate: false,
            },
        ))
        .with_child(mui::button(
            theme,
            ui,
            id,
            view.hover("theme_add"),
            Some(AppIcon::Plus),
            &crate::i18n::translate("settings.appearance_themes.add-theme", "Add theme"),
            Variant::Secondary,
            Size::Xs,
            true,
            SettingsAction::ImportTheme,
        ))
        .finish();

    let (light_id, dark_id) = view.theme_slots();
    let families = library::families(Theme::all_infos(), &view.theme_search_query);
    let mut body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(10.0)
        .with_child(header);
    if let Some(status) = &view.theme_status_message {
        body = body.with_child(mui::text(ui, status.clone(), 11.5, theme.sub_text()));
    }
    if families.is_empty() {
        body = body.with_child(mui::text(
            ui,
            crate::i18n::translate_fmt("settings.appearance_themes.no-themes-match", "No themes match “{value}”.", &[("value", &(view.theme_search_query.trim()).to_string())]),
            11.5,
            theme.sub_text(),
        ));
    } else {
        let mut grid = Wrap::row().with_spacing(CARD_GAP).with_run_spacing(CARD_GAP);
        for family in &families {
            grid = grid.with_child(theme_card(view, theme, family, &light_id, &dark_id));
        }
        body = body.with_child(grid.finish());
    }
    body.finish()
}

fn theme_card(
    view: &SettingsView,
    theme: &Theme,
    family: &ThemeFamily,
    light_id: &str,
    dark_id: &str,
) -> Box<dyn Element> {
    let ui = view.ui_font;
    let id = view.view_id;
    let chrome = *theme;

    let mut circles = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(10.0);
    for info in family.members() {
        let picked = if info.theme.is_dark {
            info.id == dark_id
        } else {
            info.id == light_id
        };
        let member = info.theme;
        let theme_id = info.id.to_string();
        let dark = info.theme.is_dark;
        circles = circles.with_child(
            Hoverable::new(
                view.hover(&format!("theme_circle_{}", info.id)),
                move |state| picked_circle(&chrome, &member, picked, state.is_hovered()),
            )
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action_for(
                    id,
                    SettingsAction::UseThemeFor {
                        id: theme_id.clone(),
                        dark,
                    },
                );
            })
            .finish(),
        );
    }
    let circles = Container::new(
        Flex::row()
            .with_main_axis_alignment(MainAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Max)
            .with_child(circles.finish())
            .finish(),
    )
    .with_padding_top(16.0)
    .with_padding_bottom(6.0)
    .finish();

    let caption = match (family.light, family.dark) {
        (Some(_), Some(_)) => crate::i18n::translate("settings.appearance_themes.light-and-dark", "Light and dark"),
        (Some(_), None) => crate::i18n::translate("settings.appearance_themes.light-only", "Light only"),
        _ => crate::i18n::translate("settings.appearance_themes.dark-only", "Dark only"),
    };
    let mut actions = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(2.0);
    let icon_button = |key: String, icon: AppIcon, action: SettingsAction| {
        mui::button(
            theme,
            ui,
            id,
            view.hover(&key),
            Some(icon),
            "",
            Variant::Ghost,
            Size::Xs,
            true,
            action,
        )
    };
    actions = actions.with_child(icon_button(
        format!("theme_copy_{}", family.key),
        AppIcon::Copy,
        SettingsAction::OpenThemeEditor {
            family: Some(family.key.clone()),
            duplicate: true,
        },
    ));
    if family.custom {
        actions = actions
            .with_child(icon_button(
                format!("theme_edit_{}", family.key),
                AppIcon::Edit,
                SettingsAction::OpenThemeEditor {
                    family: Some(family.key.clone()),
                    duplicate: false,
                },
            ))
            .with_child(icon_button(
                format!("theme_export_{}", family.key),
                AppIcon::Share,
                SettingsAction::ExportTheme(
                    family
                        .members()
                        .next()
                        .map(|info| info.id.to_string())
                        .unwrap_or_default(),
                ),
            ))
            .with_child(icon_button(
                format!("theme_remove_{}", family.key),
                AppIcon::Trash,
                SettingsAction::AskRemoveTheme(family.key.clone()),
            ));
    }
    let footer = Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(
                Expanded::new(
                    1.0,
                    Flex::column()
                        .with_cross_axis_alignment(CrossAxisAlignment::Start)
                        .with_spacing(2.0)
                        .with_child(mui::line(
                            ui,
                            family.label.clone(),
                            13.0,
                            chrome.main_text(),
                        ))
                        .with_child(mui::text(ui, caption, 11.5, chrome.sub_text()))
                        .finish(),
                )
                .finish(),
            )
            .with_child(actions.finish())
            .finish(),
    )
    .with_padding_left(12.0)
    .with_padding_right(8.0)
    .with_padding_top(6.0)
    .with_padding_bottom(10.0)
    .finish();

    let content = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(circles)
        .with_child(footer)
        .finish();
    let key = family.key.clone();
    let card = Hoverable::new(
        view.hover(&format!("theme_card_{}", family.key)),
        move |state| {
            Container::new(content)
                .with_background_color(if state.is_hovered() {
                    chrome.surface_1()
                } else {
                    chrome.settings_card()
                })
                .with_border(Border::all(1.0).with_border_color(chrome.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
                .finish()
        },
    )
    .with_defer_events_to_children()
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| {
        ctx.dispatch_typed_action_for(id, SettingsAction::UseThemeFamily(key.clone()));
    })
    .finish();
    ConstrainedBox::new(card).with_width(CARD_WIDTH).finish()
}

// ── Theme editor ────────────────────────────────────────────────────────────

fn color_field(
    view: &SettingsView,
    theme: &Theme,
    editor: &ThemeEditor,
    key: &str,
    color: ColorU,
    width: f32,
) -> Box<dyn Element> {
    let invalid = editor.invalid.iter().any(|k| k == key);
    let swatch = ConstrainedBox::new(
        Container::new(Empty::new().finish())
            .with_background_color(color)
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
            .finish(),
    )
    .with_width(18.0)
    .with_height(18.0)
    .finish();
    let input = match editor.editor(key) {
        Some(field) => shared_input(
            theme,
            field,
            SharedInputOpts {
                width: SharedInputWidth::Fixed(width),
                height: Some(mui::CONTROL_HEIGHT_SM),
                radius: 6.0,
                background: Some(theme.surface_1()),
                border: Some(if invalid {
                    theme.ui_red()
                } else {
                    theme.outline()
                }),
                pad_left: 7.0,
                pad_right: 7.0,
                ..Default::default()
            },
        ),
        None => Empty::new().finish(),
    };
    let _ = view;
    Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.0)
        .with_child(swatch)
        .with_child(input)
        .finish()
}

fn presets(view: &SettingsView, theme: &Theme, key: &str, colors: [ColorU; 8]) -> Box<dyn Element> {
    let id = view.view_id;
    let mut row = Flex::row().with_spacing(6.0);
    for (i, color) in colors.into_iter().enumerate() {
        let key = key.to_string();
        let edge = theme.outline();
        let ring = theme.main_text();
        row = row.with_child(
            Hoverable::new(view.hover(&format!("{key}_preset_{i}")), move |state| {
                ConstrainedBox::new(
                    Container::new(Empty::new().finish())
                        .with_background_color(color)
                        .with_border(
                            Border::all(if state.is_hovered() { 2.0 } else { 1.0 })
                                .with_border_color(if state.is_hovered() { ring } else { edge }),
                        )
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                        .finish(),
                )
                .with_width(16.0)
                .with_height(16.0)
                .finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action_for(
                    id,
                    SettingsAction::ThemeEditorSwatch {
                        key: key.clone(),
                        color,
                    },
                );
            })
            .finish(),
        );
    }
    row.finish()
}

fn labelled(
    view: &SettingsView,
    theme: &Theme,
    label: &str,
    control: Box<dyn Element>,
) -> Box<dyn Element> {
    Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(10.0)
        .with_child(
            Expanded::new(1.0, mui::text(view.ui_font, label, 12.5, theme.main_text())).finish(),
        )
        .with_child(control)
        .finish()
}

pub(crate) fn render_theme_editor(
    view: &SettingsView,
    editor: &ThemeEditor,
    theme: &Theme,
) -> Box<dyn Element> {
    let ui = view.ui_font;
    let id = view.view_id;
    let draft = editor.draft();
    let palette = editor.palette();

    let header = Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(
                Expanded::new(
                    1.0,
                    mui::semibold(
                        ui,
                        if editor.editing {
                            crate::i18n::translate("settings.appearance_themes.edit-theme", "Edit theme")
                        } else {
                            crate::i18n::translate("settings.appearance_themes.create-theme", "Create theme")
                        },
                        15.0,
                        theme.main_text(),
                    ),
                )
                .finish(),
            )
            .with_child(mui::button(
                theme,
                ui,
                id,
                view.hover("theme_editor_close"),
                Some(AppIcon::XClose),
                "",
                Variant::Ghost,
                Size::Xs,
                true,
                SettingsAction::CancelThemeEditor,
            ))
            .finish(),
    )
    .with_padding_left(16.0)
    .with_padding_right(10.0)
    .with_padding_top(14.0)
    .with_padding_bottom(10.0)
    .finish();

    let name = shared_input(
        theme,
        &editor.name_editor,
        SharedInputOpts {
            width: SharedInputWidth::Fixed(200.0),
            height: Some(mui::CONTROL_HEIGHT_SM),
            radius: 6.0,
            background: Some(theme.surface_1()),
            border: Some(theme.outline()),
            pad_left: 8.0,
            pad_right: 8.0,
            ..Default::default()
        },
    );

    let segments = [Appearance::Light, Appearance::Dark]
        .into_iter()
        .map(|half| mui::Segment {
            hover: view.hover(&format!("theme_editor_half_{}", half.label())),
            icon: Some(if half.is_dark() {
                AppIcon::SleepMoon
            } else {
                AppIcon::AwakeSun
            }),
            label: half.label().to_string(),
            selected: editor.appearance == half,
            action: SettingsAction::ThemeEditorAppearance(half.is_dark()),
        })
        .collect();
    let other = if editor.appearance.is_dark() {
        "light"
    } else {
        "dark"
    };
    let pair_note = if editor.is_pair() {
        crate::i18n::translate("settings.appearance_themes.saved-as-a-light-and-dark-pair", "Saved as a light and dark pair.").to_string()
    } else {
        crate::i18n::translate_fmt("settings.appearance_themes.switch-to-other-to-give-it-a-other-palette-too", "Switch to {other} to give it a {other} palette too.", &[("other", other.to_string().as_str())])
    };

    let mut colors = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(10.0)
        .with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(
                    Expanded::new(
                        1.0,
                        Flex::column()
                            .with_spacing(2.0)
                            .with_child(mui::medium(ui, crate::i18n::translate("settings.appearance_themes.colours", "Colours"), 14.0, theme.main_text()))
                            .with_child(mui::text(
                                ui,
                                if editor.advanced {
                                    crate::i18n::translate("settings.appearance_themes.every-colour-terminal-included", "Every colour, terminal included")
                                } else {
                                    crate::i18n::translate("settings.appearance_themes.two-colours-the-rest-derived", "Two colours, the rest derived")
                                },
                                11.5,
                                theme.sub_text(),
                            ))
                            .finish(),
                    )
                    .finish(),
                )
                .with_child(mui::text(ui, crate::i18n::translate("machines.form.advanced", "Advanced"), 11.5, theme.sub_text()))
                .with_child(mui::switch(
                    theme,
                    id,
                    view.hover("theme_editor_advanced"),
                    editor.advanced,
                    SettingsAction::ThemeEditorToggleAdvanced,
                ))
                .finish(),
        )
        .with_child(labelled(
            view,
            theme,
            &crate::i18n::translate("settings.appearance_themes.background", "Background"),
            color_field(view, theme, editor, BACKGROUND_KEY, draft.background, 96.0),
        ))
        .with_child(presets(
            view,
            theme,
            BACKGROUND_KEY,
            library::background_presets(editor.appearance),
        ))
        .with_child(labelled(
            view,
            theme,
            &crate::i18n::translate("settings.appearance_themes.accent", "Accent"),
            color_field(view, theme, editor, ACCENT_KEY, draft.accent, 96.0),
        ))
        .with_child(presets(view, theme, ACCENT_KEY, library::accent_presets()));
    if editor.advanced {
        colors = colors
            .with_child(labelled(
                view,
                theme,
                &crate::i18n::translate("settings.appearance.text", "Text"),
                color_field(view, theme, editor, FOREGROUND_KEY, draft.foreground, 96.0),
            ))
            .with_child(labelled(
                view,
                theme,
                &crate::i18n::translate("settings.appearance_themes.contrast", "Contrast"),
                super::super::widgets::slider_control(
                    theme,
                    ui,
                    id,
                    view.slider("theme_editor_contrast"),
                    palette.contrast,
                    0.0..100.0,
                    1.0,
                    format!("{}", palette.contrast.round() as i32),
                    150.0,
                    SettingsAction::ThemeEditorContrast,
                ),
            ));
        let mut terminal = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(6.0)
            .with_child(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_child(
                        Expanded::new(
                            1.0,
                            mui::medium(ui, crate::i18n::translate("settings.appearance_themes.terminal-colours", "Terminal colours"), 12.5, theme.main_text()),
                        )
                        .finish(),
                    )
                    .with_child(mui::text(ui, crate::i18n::translate("settings.appearance_themes.normal", "Normal"), 11.0, theme.sub_text()))
                    .with_child(
                        ConstrainedBox::new(Empty::new().finish())
                            .with_width(46.0)
                            .finish(),
                    )
                    .with_child(mui::text(ui, crate::i18n::translate("settings.appearance_themes.bright", "Bright"), 11.0, theme.sub_text()))
                    .with_child(
                        ConstrainedBox::new(Empty::new().finish())
                            .with_width(40.0)
                            .finish(),
                    )
                    .finish(),
            );
        for (slot, name) in ANSI_NAMES.iter().enumerate() {
            terminal = terminal.with_child(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(8.0)
                    .with_child(
                        Expanded::new(1.0, mui::text(ui, &ansi_name_label(name), 12.0, theme.main_text())).finish(),
                    )
                    .with_child(color_field(
                        view,
                        theme,
                        editor,
                        &format!("{ANSI_KEY_PREFIX}{slot}"),
                        draft.ansi_normal[slot],
                        74.0,
                    ))
                    .with_child(color_field(
                        view,
                        theme,
                        editor,
                        &format!("{ANSI_KEY_PREFIX}{}", slot + 8),
                        draft.ansi_bright[slot],
                        74.0,
                    ))
                    .finish(),
            );
        }
        if palette.ansi_set {
            terminal = terminal.with_child(
                Flex::row()
                    .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
                    .with_child(mui::button(
                        theme,
                        ui,
                        id,
                        view.hover("theme_editor_reset_terminal"),
                        Some(AppIcon::RotateCcw),
                        &crate::i18n::translate("settings.appearance_themes.match-the-theme", "Match the theme"),
                        Variant::Ghost,
                        Size::Xs,
                        true,
                        SettingsAction::ThemeEditorResetTerminal,
                    ))
                    .finish(),
            );
        }
        colors = colors
            .with_child(mui::divider(theme))
            .with_child(terminal.finish());
    }

    let mut body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(16.0)
        .with_child(framed_wireframe(&[draft], 120.0, theme.outline()))
        .with_child(labelled(view, theme, &crate::i18n::translate("settings.appearance_themes.theme-name", "Theme name"), name))
        .with_child(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(6.0)
                .with_child(labelled(
                    view,
                    theme,
                    &crate::i18n::translate("settings.appearance.title", "Appearance"),
                    ConstrainedBox::new(mui::segmented(theme, ui, id, segments, true))
                        .with_width(200.0)
                        .finish(),
                ))
                .with_child(mui::text(ui, pair_note, 11.5, theme.sub_text()))
                .finish(),
        )
        .with_child(mui::divider(theme))
        .with_child(colors.finish());
    if let Some(error) = &editor.error {
        body = body.with_child(mui::text(ui, error.clone(), 12.0, theme.ui_red()));
    }
    let body = ClippedScrollable::vertical(
        view.theme_editor_scroll.clone(),
        Container::new(body.finish())
            .with_padding_left(16.0)
            .with_padding_right(16.0)
            .with_padding_bottom(16.0)
            .finish(),
        ScrollbarWidth::Auto,
        theme.disabled_text().into(),
        theme.sub_text().into(),
        ColorU::transparent_black().into(),
    )
    .with_overlayed_scrollbar()
    .finish();

    let footer = Container::new(mui::dialog_footer(
        None,
        vec![
            mui::button(
                theme,
                ui,
                id,
                view.hover("theme_editor_cancel"),
                None,
                &crate::i18n::translate("settings.computer-use.cancel", "Cancel"),
                Variant::Secondary,
                Size::Md,
                true,
                SettingsAction::CancelThemeEditor,
            ),
            mui::button(
                theme,
                ui,
                id,
                view.hover("theme_editor_save"),
                None,
                &if editor.editing {
                    crate::i18n::translate("settings.agent-commands.save", "Save changes")
                } else {
                    crate::i18n::translate("settings.appearance_themes.create-theme", "Create theme").to_string()
                },
                Variant::Primary,
                Size::Md,
                true,
                SettingsAction::SaveThemeEditor,
            ),
        ],
    ))
    .with_border(Border::top(1.0).with_border_color(theme.border()))
    .with_uniform_padding(12.0)
    .finish();

    let panel = Container::new(
        ConstrainedBox::new(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_main_axis_size(MainAxisSize::Max)
                .with_child(header)
                .with_child(Expanded::new(1.0, body).finish())
                .with_child(footer)
                .finish(),
        )
        .with_height(view.pane_height())
        .finish(),
    )
    .with_background_color(theme.sidebar_background())
    .with_border(Border::left(1.0).with_border_color(theme.border()))
    .finish();
    ConstrainedBox::new(panel).with_width(EDITOR_WIDTH).finish()
}

// ── Dialogs ─────────────────────────────────────────────────────────────────

pub(crate) fn render_theme_dialog(view: &SettingsView, theme: &Theme) -> Option<Box<dyn Element>> {
    let ui = view.ui_font;
    let id = view.view_id;
    if let Some(removal) = &view.theme_removal {
        let pair = removal.ids.len() > 1;
        let body = mui::text(
            ui,
            if pair {
                crate::i18n::translate("settings.appearance_themes.both-its-light-and-dark-themes-go-you-can-bring", "Both its light and dark themes go. You can bring them back by importing their files again.")
            } else {
                crate::i18n::translate("settings.appearance_themes.you-can-bring-it-back-by-importing-its-file-agai", "You can bring it back by importing its file again.")
            },
            11.5,
            theme.sub_text(),
        );
        let footer = mui::dialog_footer(
            None,
            vec![
                mui::button(
                    theme,
                    ui,
                    id,
                    view.hover("theme_remove_cancel"),
                    None,
                    &crate::i18n::translate("settings.integrations.oauth-cancel", "Cancel"),
                    Variant::Secondary,
                    Size::Md,
                    true,
                    SettingsAction::CancelRemoveTheme,
                ),
                mui::button(
                    theme,
                    ui,
                    id,
                    view.hover("theme_remove_confirm"),
                    Some(AppIcon::Trash),
                    &crate::i18n::translate("settings.appearance_themes.remove-theme", "Remove theme"),
                    Variant::Destructive,
                    Size::Md,
                    true,
                    SettingsAction::ConfirmRemoveTheme,
                ),
            ],
        );
        return Some(mui::dialog(
            theme,
            ui,
            id,
            view.hover("theme_dialog_close"),
            &view.theme_dialog_scroll,
            mui::dialog_title(
                theme,
                ui,
                AppIcon::Trash,
                &crate::i18n::translate_fmt("settings.appearance_themes.remove", "Remove “{value}”?", &[("value", &(removal.label).to_string())]),
                None,
            ),
            body,
            Some(footer),
            440.0,
            Some(SettingsAction::CancelRemoveTheme),
        ));
    }

    let import = view.theme_import.as_ref()?;
    let file_row = Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(12.0)
            .with_child(
                Expanded::new(
                    1.0,
                    Flex::column()
                        .with_spacing(2.0)
                        .with_child(mui::medium(ui, crate::i18n::translate("settings.appearance_themes.theme-file", "Theme file"), 14.0, theme.main_text()))
                        .with_child(mui::line(
                            ui,
                            import.source.clone().unwrap_or_else(|| {
                                crate::i18n::translate("settings.appearance_themes.dragent-or-warp-yaml-or-a-vs-code-colour-theme-j", "Dragent or Warp .yaml, or a VS Code colour theme .json").to_string()
                            }),
                            11.5,
                            theme.sub_text(),
                        ))
                        .finish(),
                )
                .finish(),
            )
            .with_child(mui::button(
                theme,
                ui,
                id,
                view.hover("theme_import_choose"),
                Some(AppIcon::FolderOpen),
                &crate::i18n::translate("settings.appearance_themes.choose-file", "Choose file"),
                Variant::Secondary,
                Size::Xs,
                true,
                SettingsAction::ThemeImportChooseFile,
            ))
            .finish(),
    )
    .with_background_color(theme.surface_1())
    .with_border(Border::all(1.0).with_border_color(theme.outline()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
    .with_uniform_padding(12.0)
    .finish();
    let rule = || Expanded::new(1.0, block(theme.outline(), None, 1.0, 0.0)).finish();
    let or_row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(10.0)
        .with_child(rule())
        .with_child(mui::text(ui, "OR", 10.5, theme.sub_text()))
        .with_child(rule())
        .finish();
    let paste_row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(12.0)
        .with_child(
            Expanded::new(
                1.0,
                mui::text(
                    ui,
                    crate::i18n::translate("settings.appearance_themes.copied-a-theme-s-text-add-it-straight-from-the-c", "Copied a theme’s text? Add it straight from the clipboard."),
                    11.5,
                    theme.sub_text(),
                ),
            )
            .finish(),
        )
        .with_child(mui::button(
            theme,
            ui,
            id,
            view.hover("theme_import_paste"),
            Some(AppIcon::Copy),
            &crate::i18n::translate("settings.appearance_themes.paste", "Paste"),
            Variant::Secondary,
            Size::Xs,
            true,
            SettingsAction::ThemeImportPaste,
        ))
        .finish();
    let mut body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(14.0)
        .with_child(file_row)
        .with_child(or_row)
        .with_child(paste_row);
    if let Some(parsed) = &import.parsed {
        body = body.with_child(
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(12.0)
                    .with_child(theme_circle(&parsed.theme, 40.0))
                    .with_child(
                        Expanded::new(
                            1.0,
                            Flex::column()
                                .with_spacing(2.0)
                                .with_child(mui::line(
                                    ui,
                                    parsed.name.clone(),
                                    13.5,
                                    theme.main_text(),
                                ))
                                .with_child(mui::text(
                                    ui,
                                    if parsed.theme.is_dark {
                                        crate::i18n::translate("settings.appearance_themes.dark-theme", "Dark theme")
                                    } else {
                                        crate::i18n::translate("settings.appearance_themes.light-theme", "Light theme")
                                    },
                                    11.5,
                                    theme.sub_text(),
                                ))
                                .finish(),
                        )
                        .finish(),
                    )
                    .finish(),
            )
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
            .with_uniform_padding(12.0)
            .finish(),
        );
        if import.conflict.is_some() {
            body = body.with_child(mui::text(
                ui,
                crate::i18n::translate_fmt("settings.appearance_themes.you-already-have-a-theme-called-update-it-or-kee", "You already have a theme called “{value}”. Update it, or keep both.", &[("value", &(parsed.name).to_string())]),
                12.5,
                theme.ui_yellow(),
            ));
        }
    }
    if let Some(error) = &import.error {
        body = body.with_child(mui::text(ui, error.clone(), 12.5, theme.ui_red()));
    }
    let mut actions = vec![mui::button(
        theme,
        ui,
        id,
        view.hover("theme_import_cancel"),
        None,
        &crate::i18n::translate("settings.keyboard.cancel", "Cancel"),
        Variant::Secondary,
        Size::Md,
        true,
        SettingsAction::CloseThemeImport,
    )];
    if import.conflict.is_some() && import.parsed.is_some() {
        actions.push(mui::button(
            theme,
            ui,
            id,
            view.hover("theme_import_keep"),
            None,
            &crate::i18n::translate("settings.appearance_themes.keep-both", "Keep both"),
            Variant::Secondary,
            Size::Md,
            true,
            SettingsAction::ThemeImportSubmit { update: false },
        ));
        actions.push(mui::button(
            theme,
            ui,
            id,
            view.hover("theme_import_update"),
            None,
            &crate::i18n::translate("settings.appearance_themes.update-existing", "Update existing"),
            Variant::Primary,
            Size::Md,
            true,
            SettingsAction::ThemeImportSubmit { update: true },
        ));
    } else {
        actions.push(mui::button(
            theme,
            ui,
            id,
            view.hover("theme_import_add"),
            Some(AppIcon::Plus),
            &crate::i18n::translate("settings.appearance_themes.add-theme", "Add theme"),
            Variant::Primary,
            Size::Md,
            import.parsed.is_some(),
            SettingsAction::ThemeImportSubmit { update: false },
        ));
    }
    Some(mui::dialog(
        theme,
        ui,
        id,
        view.hover("theme_dialog_close"),
        &view.theme_dialog_scroll,
        mui::dialog_title(
            theme,
            ui,
            AppIcon::Palette,
            &crate::i18n::translate("settings.appearance_themes.add-a-theme", "Add a theme"),
            Some(&crate::i18n::translate("settings.appearance_themes.bring-in-a-theme-from-a-file-or-the-clipboard", "Bring in a theme from a file or the clipboard.")),
        ),
        body.finish(),
        Some(mui::dialog_footer(None, actions)),
        500.0,
        Some(SettingsAction::CloseThemeImport),
    ))
}
