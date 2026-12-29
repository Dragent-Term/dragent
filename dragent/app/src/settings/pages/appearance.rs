//! Appearance — theme gallery, text typography, and cursor style.
//!
//! Follows the standard platform conventions (theme, fonts,
//! cursor blink/shape) for everything that changes how the app looks
//! lives here. Terminal *behavior* (shell, keybindings, autodetection) stays
//! on the Terminal page. All controls dispatch the shared [`SettingsAction`]
//! set, so state stays in one place no matter which page renders them.

use warpui::elements::{
    Border, ChildView, ConstrainedBox, Container, CrossAxisAlignment, Element, Flex, MainAxisSize,
    ParentElement, Scrollable, ScrollableElement, ScrollbarWidth, Text, UniformList,
};
use warpui_core::scene::{CornerRadius, Radius};

use crate::console::editor_settings::{
    CursorStyle, CURSOR_BLINK_RATE_MAX_MS, CURSOR_BLINK_RATE_MIN_MS, LINE_HEIGHT_PCT_MAX,
    LINE_HEIGHT_PCT_MIN,
};
use crate::theme::Theme;
use warpui::fonts::Weight;

use super::super::action::SettingsAction;
use super::super::settings_view::SettingsView;
use super::super::widgets::{
    card_rows, group_label, next_card, link_button, page_header, segmented_control,
    select_control_with_scroll, setting_group, setting_row, slider_control, theme_row, toggle_row,
    SegmentOption, SelectItem,
};
use warpui_core::elements::Hoverable;

/// The platform default first (the system font on macOS, bundled Inter
/// elsewhere), then bundled Inter on macOS, then every installed family
/// (discovered when the Appearance page opens).
pub(super) fn interface_font_options(view: &SettingsView) -> Vec<(Option<String>, String)> {
    let mut opts: Vec<(Option<String>, String)> = vec![(
        None,
        format!("{} (default)", crate::fonts::DEFAULT_UI_FONT_LABEL),
    )];
    #[cfg(target_os = "macos")]
    opts.push((Some(crate::i18n::translate("settings.appearance.inter", "Inter").to_string()), crate::i18n::translate("settings.appearance.inter", "Inter").to_string()));
    for family in &view.available_ui_fonts {
        let listed = opts.iter().any(|(value, _)| {
            value
                .as_deref()
                .unwrap_or(crate::fonts::DEFAULT_UI_FONT_LABEL)
                .eq_ignore_ascii_case(family)
        });
        if !listed {
            opts.push((Some(family.clone()), family.clone()));
        }
    }
    opts
}

/// Bundled families are always available; installed monospace families are
/// discovered when the Appearance page opens.
fn font_options(view: &SettingsView) -> Vec<(Option<String>, String)> {
    let mut opts: Vec<(Option<String>, String)> = vec![
        (
            None,
            format!("{} (default)", crate::fonts::DEFAULT_TERMINAL_FONT_LABEL),
        ),
        (Some(crate::i18n::translate("settings.appearance.fira-code", "Fira Code").to_string()), crate::i18n::translate("settings.appearance.fira-code", "Fira Code").to_string()),
        (
            Some("JetBrains Mono".to_string()),
            "JetBrains Mono".to_string(),
        ),
    ];
    for family in &view.available_mono_fonts {
        if family != crate::fonts::DEFAULT_TERMINAL_FONT_LABEL {
            opts.push((Some(family.clone()), family.clone()));
        }
    }
    opts
}

pub fn render_appearance(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    let ui_font = view.ui_font;
    let id = view.view_id;
    let prefs = &view.editor_settings.terminal;

    // ── Text ────────────────────────────────────────────────────────────────
    let current_ui_font_label = prefs
        .ui_font_family
        .as_deref()
        .unwrap_or(crate::fonts::DEFAULT_UI_FONT_LABEL)
        .to_string();
    let ui_font_select = select_control_with_scroll(
        theme,
        ui_font,
        id,
        view.hover("ui_font_btn"),
        &current_ui_font_label,
        200.0,
        view.picker_open("ui_font"),
        SettingsAction::TogglePicker("ui_font".to_string()),
        interface_font_options(view)
            .into_iter()
            .map(|(family, label)| SelectItem {
                // Choosing the default family by name is the same as the default.
                selected: prefs.ui_font_family == family
                    || (family.is_none()
                        && prefs.ui_font_family.as_deref()
                            == Some(crate::fonts::DEFAULT_UI_FONT_LABEL)),
                enabled: true,
                hover: view.hover(&format!("ui_font_{label}")),
                action: SettingsAction::SelectInterfaceFont(family),
                label,
            })
            .collect(),
        Some(view.ui_font_picker_scroll.clone()),
    );

    let weight_segmented = segmented_control(
        theme,
        ui_font,
        id,
        [
            (Weight::Light, crate::i18n::translate("settings.appearance.weight-light", "Light")),
            (Weight::Normal, crate::i18n::translate("settings.appearance.weight-regular", "Regular")),
            (Weight::Medium, crate::i18n::translate("settings.appearance.weight-medium", "Medium")),
            (Weight::Semibold, crate::i18n::translate("settings.appearance.weight-semibold", "Semibold")),
            (Weight::Bold, crate::i18n::translate("settings.appearance.weight-bold", "Bold")),
        ]
        .into_iter()
        .map(|(weight, label)| SegmentOption {
            label: label.to_string(),
            selected: view.editor_settings.editor.font_weight == weight,
            hover: view.hover(&format!("font_weight_{weight:?}")),
            action: SettingsAction::SelectEditorFontWeight(weight),
        })
        .collect(),
    );

    let settings = &view.editor_settings;
    let separate = settings.typography.separate;
    let mono_select = |key: &str,
                       current: Option<&str>,
                       scroll: &warpui::elements::ClippedScrollStateHandle,
                       pick: fn(Option<String>) -> SettingsAction|
     -> Box<dyn Element> {
        let label = current
            .unwrap_or(crate::fonts::DEFAULT_TERMINAL_FONT_LABEL)
            .to_string();
        select_control_with_scroll(
            theme,
            ui_font,
            id,
            view.hover(&format!("{key}_btn")),
            &label,
            200.0,
            view.picker_open(key),
            SettingsAction::TogglePicker(key.to_string()),
            font_options(view)
                .into_iter()
                .map(|(family, label)| SelectItem {
                    selected: current.map(str::to_string) == family
                        || (family.is_none()
                            && current == Some(crate::fonts::DEFAULT_TERMINAL_FONT_LABEL)),
                    enabled: true,
                    hover: view.hover(&format!("{key}_{label}")),
                    action: pick(family),
                    label,
                })
                .collect(),
            Some(scroll.clone()),
        )
    };
    let terminal_select = mono_select(
        "font",
        settings.terminal_family(),
        &view.font_picker_scroll,
        SettingsAction::SelectTerminalFont,
    );

    // A family picker and a size stepper side by side.
    let font_control = |select: Box<dyn Element>, stepper: Box<dyn Element>| -> Box<dyn Element> {
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(select)
            .with_child(stepper)
            .finish()
    };
    let stepper = |key: &str, size: f32, set: fn(f32) -> SettingsAction| -> Box<dyn Element> {
        size_stepper(view, theme, key, size, set)
    };

    let interface_row = setting_row(
        theme,
        ui_font,
        &crate::i18n::translate("settings.appearance.interface-font", "Interface font"),
        Some(
            &crate::i18n::translate("settings.appearance.menus-sidebars-settings-and-every-other-piece-of", "Menus, sidebars, settings and every other piece of text that isn't code or a prompt."),
        ),
        font_control(
            ui_font_select,
            stepper(
                "interface_size",
                settings.interface_size(),
                SettingsAction::SetInterfaceFontSize,
            ),
        ),
    );
    let mut rows = vec![interface_row];
    if separate {
        let prompt_label = settings
            .typography
            .prompt_family
            .clone()
            .unwrap_or_else(|| crate::i18n::translate("settings.appearance.same-as-interface", "Same as interface").to_string());
        let mut prompt_items = vec![SelectItem {
            label: crate::i18n::translate("settings.appearance.same-as-interface", "Same as interface").to_string(),
            selected: settings.typography.prompt_family.is_none(),
            enabled: true,
            hover: view.hover("prompt_font_same"),
            action: SettingsAction::SelectPromptFont(None),
        }];
        for (family, label) in interface_font_options(view)
            .into_iter()
            .skip(1)
            .chain(font_options(view).into_iter().skip(1))
        {
            if prompt_items.iter().any(|item| item.label == label) {
                continue;
            }
            prompt_items.push(SelectItem {
                selected: settings.typography.prompt_family == family,
                enabled: true,
                hover: view.hover(&format!("prompt_font_{label}")),
                action: SettingsAction::SelectPromptFont(family),
                label,
            });
        }
        let prompt_select = select_control_with_scroll(
            theme,
            ui_font,
            id,
            view.hover("prompt_font_btn"),
            &prompt_label,
            200.0,
            view.picker_open("prompt_font"),
            SettingsAction::TogglePicker("prompt_font".to_string()),
            prompt_items,
            Some(view.prompt_font_picker_scroll.clone()),
        );
        let code_select = mono_select(
            "code_font",
            settings.code_family(),
            &view.code_font_picker_scroll,
            SettingsAction::SelectEditorFontFamily,
        );
        rows.push(setting_row(
            theme,
            ui_font,
            &crate::i18n::translate("settings.appearance.prompt-font", "Prompt font"),
            Some(&crate::i18n::translate("settings.appearance.only-the-boxes-you-write-prompts-in-a-monospace", "Only the boxes you write prompts in. A monospace font works well here too.")),
            font_control(
                prompt_select,
                stepper(
                    "prompt_size",
                    settings.prompt_size(),
                    SettingsAction::SetPromptFontSize,
                ),
            ),
        ));
        rows.push(setting_row(
            theme,
            ui_font,
            &crate::i18n::translate("settings.appearance.code-font", "Code font"),
            Some(&crate::i18n::translate("settings.appearance.editors-diffs-code-blocks-paths-and-commands", "Editors, diffs, code blocks, paths and commands.")),
            font_control(
                code_select,
                stepper(
                    "code_size",
                    settings.code_size(),
                    SettingsAction::SetCodeFontSize,
                ),
            ),
        ));
        rows.push(setting_row(
            theme,
            ui_font,
            &crate::i18n::translate("settings.appearance.terminal-font", "Terminal font"),
            Some(&crate::i18n::translate("settings.appearance.terminal-output-and-the-command-line-missing-fon", "Terminal output and the command line. Missing fonts fall back to the platform default.")),
            font_control(
                terminal_select,
                stepper("terminal_size", settings.terminal_size(), SettingsAction::SetTerminalFontSize),
            ),
        ));
    } else {
        rows.push(setting_row(
            theme,
            ui_font,
            &crate::i18n::translate("settings.appearance.monospace-font", "Monospace font"),
            Some(&crate::i18n::translate("settings.appearance.code-diffs-file-previews-and-the-terminal-missin", "Code, diffs, file previews and the terminal. Missing fonts fall back to the platform default.")),
            font_control(
                terminal_select,
                stepper("terminal_size", settings.terminal_size(), SettingsAction::SetTerminalFontSize),
            ),
        ));
    }
    rows.push(toggle_row(
        theme,
        ui_font,
        id,
        view.hover("separate_fonts"),
        &crate::i18n::translate("settings.appearance.separate-fonts", "Separate fonts"),
        Some(&crate::i18n::translate("settings.appearance.set-the-prompt-code-and-terminal-fonts-on-their", "Set the prompt, code and terminal fonts on their own instead of one interface and one monospace font.")),
        separate,
        SettingsAction::SetSeparateFonts(!separate),
    ));
    let text_card = card_rows(theme, rows);

    let line_height_slider = slider_control(
        theme,
        ui_font,
        id,
        view.slider("line_height"),
        prefs
            .line_height_pct
            .clamp(LINE_HEIGHT_PCT_MIN, LINE_HEIGHT_PCT_MAX) as f32,
        (LINE_HEIGHT_PCT_MIN as f32)..(LINE_HEIGHT_PCT_MAX as f32),
        5.0,
        format!("{}%", prefs.line_height_pct),
        170.0,
        |v| SettingsAction::SetTerminalLineHeight(v.round() as u32),
    );
    let mono_card = card_rows(
        theme,
        vec![
            setting_row(
                theme,
                ui_font,
                &crate::i18n::translate("settings.appearance.monospace-weight", "Monospace weight"),
                Some(
                    &crate::i18n::translate("settings.appearance.how-heavy-code-and-terminal-text-draws-interface", "How heavy code and terminal text draws. Interface text keeps its own weights."),
                ),
                weight_segmented,
            ),
            setting_row(
                theme,
                ui_font,
                &crate::i18n::translate("settings.appearance.terminal-line-height", "Terminal line height"),
                Some(&crate::i18n::translate("settings.appearance.space-between-terminal-lines", "Space between terminal lines.")),
                line_height_slider,
            ),
        ],
    );
    let preview_card = typography_preview(view, theme);

    // ── Cursor ──────────────────────────────────────────────────────────────
    let cursor_segmented = segmented_control(
        theme,
        ui_font,
        id,
        [CursorStyle::Block, CursorStyle::Bar, CursorStyle::Underline]
            .into_iter()
            .map(|style| SegmentOption {
                label: style.label().to_string(),
                selected: prefs.terminal_cursor() == style,
                hover: view.hover(&format!("cursor_{style:?}")),
                action: SettingsAction::SelectCursorStyle(style),
            })
            .collect(),
    );

    let cursor_card = card_rows(
        theme,
        vec![
            setting_row(theme, ui_font, &crate::i18n::translate("settings.appearance.cursor-style", "Cursor style"), None, cursor_segmented),
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("cursor_blink"),
                &crate::i18n::translate("settings.appearance.cursor-blink", "Cursor blink"),
                Some(&crate::i18n::translate("settings.appearance.cursor-blink-desc", "Blink the cursor when the terminal is focused.")),
                prefs.cursor_blink,
                SettingsAction::ToggleCursorBlink,
            ),
            setting_row(
                theme,
                ui_font,
                &crate::i18n::translate("settings.appearance.blink-rate", "Blink rate"),
                Some(&crate::i18n::translate("settings.appearance.blink-rate-desc", "Caret and grid blink interval.")),
                slider_control(
                    theme,
                    ui_font,
                    id,
                    view.slider("cursor_blink_rate"),
                    prefs
                        .cursor_blink_rate_ms
                        .clamp(CURSOR_BLINK_RATE_MIN_MS, CURSOR_BLINK_RATE_MAX_MS)
                        as f32,
                    (CURSOR_BLINK_RATE_MIN_MS as f32)..(CURSOR_BLINK_RATE_MAX_MS as f32),
                    50.0,
                    format!(
                        "{}ms",
                        prefs
                            .cursor_blink_rate_ms
                            .clamp(CURSOR_BLINK_RATE_MIN_MS, CURSOR_BLINK_RATE_MAX_MS)
                    ),
                    170.0,
                    |v| SettingsAction::SetCursorBlinkRate(v.round() as u32),
                ),
            ),
        ],
    );

    // ── Window material, for the variant on show ───────────────────────────
    let material = if theme.is_dark {
        view.translucency_dark
    } else {
        view.translucency_light
    };
    let mut window_rows = vec![setting_row(
        theme,
        ui_font,
        &crate::i18n::translate("settings.appearance.window", "Window"),
        Some(
            &crate::i18n::translate("settings.appearance.solid-is-fully-opaque-translucent-lets-the-backg", "Solid is fully opaque. Translucent lets the background image show through the shell."),
        ),
        segmented_control(
            theme,
            ui_font,
            id,
            vec![
                SegmentOption {
                    label: crate::i18n::translate("settings.appearance.solid", "Solid").to_string(),
                    selected: material.opaque,
                    hover: view.hover("theme_material_solid"),
                    action: SettingsAction::ThemeMaterialOpaque(true),
                },
                SegmentOption {
                    label: crate::i18n::translate("settings.appearance.translucent", "Translucent").to_string(),
                    selected: !material.opaque,
                    hover: view.hover("theme_material_translucent"),
                    action: SettingsAction::ThemeMaterialOpaque(false),
                },
            ],
        ),
    )];
    if !material.opaque {
        window_rows.push(setting_row(
            theme,
            ui_font,
            &crate::i18n::translate("settings.appearance.opacity", "Opacity"),
            Some(&crate::i18n::translate("settings.appearance.how-see-through-the-glass-fill-is", "How see-through the glass fill is.")),
            slider_control(
                theme,
                ui_font,
                id,
                view.slider("translucency_opacity"),
                material.opacity as f32,
                15.0..100.0,
                1.0,
                format!("{}%", material.opacity),
                170.0,
                |v| SettingsAction::ThemeTranslucencyOpacity(v.round() as u32),
            ),
        ));
        window_rows.push(toggle_row(
            theme,
            ui_font,
            id,
            view.hover("theme_sidebar_only_glass"),
            &crate::i18n::translate("settings.appearance.sidebar-only", "Sidebar only"),
            Some(&crate::i18n::translate("settings.appearance.glass-only-on-the-sidebar-and-rail-content-stays", "Glass only on the sidebar and rail; content stays opaque.")),
            material.sidebar_only,
            SettingsAction::ToggleThemeSidebarOnlyGlass,
        ));
    }
    let window_card = card_rows(theme, window_rows);
    let app_icon_card = app_icon_picker(view, theme);

    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_child(page_header(
            theme,
            ui_font,
            &crate::i18n::translate("settings.appearance.title", "Appearance"),
            &crate::i18n::translate("settings.appearance.colour-scheme-themes-text-and-cursor-everything", "Colour scheme, themes, text and cursor — everything that changes how the app looks."),
        ))
        .with_child(super::appearance_themes::render_color_scheme(view, theme))
        .with_child(
            Container::new(super::appearance_themes::render_theme_library(view, theme))
                .with_padding_top(crate::settings::widgets::SECTION_GAP)
                .finish(),
        )
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.appearance.window", "Window")))
        .with_child(window_card)
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.appearance.app-icon", "App icon")))
        .with_child(app_icon_card)
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.editor.typography", "Typography")))
        .with_child(preview_card)
        .with_child(next_card(text_card))
        .with_child(next_card(mono_card))
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.appearance.agent-chat", "Agent chat")))
        .with_child(super::appearance_chat::card(view, theme))
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.appearance.cursor", "Cursor")))
        .with_child(cursor_card)
        .finish()
}

/// A size with − and + beside it, one pixel a step.
pub(super) fn size_stepper(
    view: &SettingsView,
    theme: &Theme,
    key: &str,
    size: f32,
    set: fn(f32) -> SettingsAction,
) -> Box<dyn Element> {
    use crate::machine_ui::{button, Size, Variant};
    let ui_font = view.ui_font;
    let id = view.view_id;
    let step = |label: &str, hover: &str, to: f32| {
        button(
            theme,
            ui_font,
            id,
            view.hover(&format!("{key}_{hover}")),
            None,
            label,
            Variant::Ghost,
            Size::Xs,
            true,
            set(to),
        )
    };
    Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(2.0)
        .with_child(step("−", "down", size - 1.0))
        .with_child(
            ConstrainedBox::new(
                warpui::elements::Align::new(
                    crate::settings::widgets::title_text(format!("{} px", size.round() as u32), ui_font)
                    .with_color(theme.main_text())
                    .finish(),
                )
                .finish(),
            )
            .with_width(crate::theme::scaled(44.0))
            .finish(),
        )
        .with_child(step("+", "up", size + 1.0))
        .finish()
}

/// The Dock icon choices: each style's real PNG at 64 px with its label
/// below, the chosen one ringed in the accent. Every tile is fixed-size, so
/// the row never needs an `Expanded` in an unbounded flex.
fn app_icon_picker(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    use warpui::elements::Image;
    use warpui_core::assets::asset_cache::AssetSource;
    use warpui_core::image_cache::CacheOption;
    use warpui_core::platform::Cursor;

    let ui_font = view.ui_font;
    let id = view.view_id;
    let current = view.app_icon_style;
    let chrome = *theme;

    let mut tiles = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(12.0);
    for style in crate::app_icon::AppIconStyle::ALL {
        let selected = style == current;
        let tile = Hoverable::new(
            view.hover(&format!("app_icon_{}", style.as_cli())),
            move |state| {
                let (border_width, border) = if selected {
                    (2.0, chrome.accent)
                } else {
                    (1.0, chrome.outline())
                };
                let background = if selected || state.is_hovered() {
                    chrome.surface_1()
                } else {
                    warpui::color::ColorU::transparent_black()
                };
                let image = ConstrainedBox::new(
                    Image::new(
                        AssetSource::Bundled {
                            path: style.asset_path(),
                        },
                        CacheOption::BySize,
                    )
                    .contain()
                    .finish(),
                )
                .with_width(64.0)
                .with_height(64.0)
                .finish();
                Container::new(
                    Flex::column()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_main_axis_size(MainAxisSize::Min)
                        .with_spacing(6.0)
                        .with_child(image)
                        .with_child(
                            Text::new(
                                style.label().to_string(),
                                ui_font,
                                crate::theme::type_scale::body(),
                            )
                            .with_color(if selected {
                                chrome.main_text()
                            } else {
                                chrome.sub_text()
                            })
                            .finish(),
                        )
                        .finish(),
                )
                .with_background_color(background)
                .with_border(Border::all(border_width).with_border_color(border))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(14.0)))
                .with_uniform_padding(6.0)
                .finish()
            },
        )
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action_for(id, SettingsAction::SelectAppIcon(style));
        })
        .finish();
        tiles = tiles.with_child(tile);
    }

    let content = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(10.0)
        .with_child(tiles.finish())
        .with_child(
            Text::new(
                crate::i18n::translate("settings.appearance.changes-the-icon-in-the-dock-while-dragent-is-ru", "Changes the icon in the Dock while Dragent is running.").to_string(),
                ui_font,
                crate::theme::type_scale::small(),
            )
            .with_color(theme.sub_text())
            .finish(),
        )
        .finish();
    card_rows(
        theme,
        vec![Container::new(content)
            .with_padding_left(16.0)
            .with_padding_right(16.0)
            .with_padding_top(14.0)
            .with_padding_bottom(14.0)
            .finish()],
    )
}

/// How each kind of text reads with the fonts and sizes chosen below: the
/// interface, a prompt, code and terminal output, each in its own font.
fn typography_preview(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    use crate::theme::type_scale;
    let ui_font = view.ui_font;
    let settings = &view.editor_settings;
    let separate = settings.typography.separate;
    let caption = |text: &str| -> Box<dyn Element> {
        Text::new(text.to_string(), ui_font, type_scale::caption())
            .with_color(theme.sub_text())
            .finish()
    };
    let sample = |label: &str, family, size: f32, text: &str| -> Box<dyn Element> {
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(
                ConstrainedBox::new(caption(label))
                    .with_width(crate::theme::scaled(86.0))
                    .finish(),
            )
            .with_child(
                warpui::elements::Shrinkable::new(
                    1.0,
                    Text::new(text.to_string(), family, size)
                        .with_color(theme.main_text())
                        .soft_wrap(false)
                        .with_clip(warpui::text_layout::ClipConfig::ellipsis())
                        .finish(),
                )
                .finish(),
            )
            .finish()
    };
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(10.0)
        .with_child(sample(
            &crate::i18n::translate("settings.appearance.interface", "Interface"),
            ui_font,
            type_scale::body(),
            &crate::i18n::translate("settings.appearance.sidebars-menus-and-settings-read-like-this", "Sidebars, menus and settings read like this."),
        ));
    if separate {
        column = column.with_child(sample(
            &crate::i18n::translate("settings.appearance.prompt", "Prompt"),
            crate::fonts::prompt_role(ui_font),
            crate::theme::prompt_font_size(),
            &crate::i18n::translate("settings.appearance.add-sign-in-with-github-and-keep-the-session-for", "Add sign-in with GitHub and keep the session for a week"),
        ));
        column = column.with_child(sample(
            &crate::i18n::translate("settings.appearance.code", "Code"),
            crate::fonts::code_role(ui_font),
            crate::theme::code_font_size(),
            "fn main() { println!(\"Hello, Dragent\"); }",
        ));
    }
    column = column.with_child(sample(
        &crate::i18n::translate("machines.detail.terminal", "Terminal"),
        crate::fonts::terminal_role(ui_font),
        crate::theme::mono_font_size(),
        "$ cargo test   test result: ok. 128 passed",
    ));
    Container::new(column.finish())
        .with_uniform_padding(16.0)
        .with_background_color(theme.surface_1())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
        .finish()
}
