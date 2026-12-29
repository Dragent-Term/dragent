//! Terminal and Input — shell and input behavior.
//! Typography and cursor live on the Appearance page (editor standard); every
//! control here is wired to `EditorSettings.terminal` and applies live via
//! `SettingsEvent::EditorSettingsChanged` → `sync_editor_settings`.

use warpui::elements::{Element, Flex, MainAxisSize, ParentElement};

use crate::console::editor_settings::{
    BlockSpacing, MacOptionAsAlt, Osc52ClipboardAccess, RightClickBehavior, TerminalInputPosition,
    SCROLL_MULTIPLIER_MAX, SCROLL_MULTIPLIER_MIN,
};
use crate::theme::Theme;

use super::super::action::SettingsAction;
use super::super::settings_view::SettingsView;
use super::super::widgets::{
    card_rows, first_group_label, group_label, page_header, secondary_button, select_control, setting_row, toggle_row,
    SelectItem,
};

pub fn render_terminal_input(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    let ui_font = view.ui_font;
    let id = view.view_id;
    let prefs = &view.editor_settings.terminal;

    // ── Shell ─────────────────────────────────────────────────────────────────
    let current_shell_label = prefs
        .default_shell
        .as_deref()
        .map(|path| {
            dragent_pty::available_shells()
                .iter()
                .find(|s| s.path == path)
                .map(|s| s.label.clone())
                .unwrap_or_else(|| path.to_string())
        })
        .unwrap_or_else(|| crate::i18n::translate("settings.terminal.system-default", "System default").to_string());

    let mut shell_items = vec![SelectItem {
        label: crate::i18n::translate("settings.terminal.system-default-option", "System default").to_string(),
        selected: prefs.default_shell.is_none(),
        enabled: true,
        hover: view.hover("shell_default"),
        action: SettingsAction::SelectDefaultShell(None),
    }];
    for shell in dragent_pty::available_shells() {
        shell_items.push(SelectItem {
            label: shell.label.clone(),
            selected: prefs.default_shell.as_deref() == Some(shell.path.as_str()),
            enabled: true,
            hover: view.hover(&format!("shell_{}", shell.path)),
            action: SettingsAction::SelectDefaultShell(Some(shell.path.clone())),
        });
    }
    let shell_select = select_control(
        theme,
        ui_font,
        id,
        view.hover("shell_btn"),
        &current_shell_label,
        190.0,
        view.picker_open("shell"),
        SettingsAction::TogglePicker("shell".to_string()),
        shell_items,
    );

    let shell_card = card_rows(
        theme,
        vec![setting_row(
            theme,
            ui_font,
            &crate::i18n::translate("settings.terminal.default-shell", "Default shell"),
            Some(&crate::i18n::translate("settings.terminal.default-shell-desc", "The shell launched in new terminal sessions.")),
            shell_select,
        )],
    );

    // ── Local runtime (Windows/WSL) ───────────────────────────────────────────
    // How local agent runs execute on this computer; WSL exists only on
    // Windows, so the group shows nowhere else.
    let local_runtime_card: Box<dyn Element> = if cfg!(windows) {
        Flex::column()
            .with_cross_axis_alignment(warpui::elements::CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Min)
            .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.terminal.local-runtime", "Local runtime")))
            .with_child(
                crate::settings::settings_tasks_hosts::render_local_runtime_card(view, theme),
            )
            .finish()
    } else {
        warpui::elements::Empty::new().finish()
    };

    // ── Input ─────────────────────────────────────────────────────────────────
    // Typography, cursor, and keybinding mode moved to Appearance and Editor
    // (editor standard); agent-input behavior stays here.
    // ── Input position ────────────────────────────────────────────────────────
    let current_position = prefs.input_position;
    let position_select = select_control(
        theme,
        ui_font,
        id,
        view.hover("input_position_btn"),
        &current_position.label(),
        190.0,
        view.picker_open("input_position"),
        SettingsAction::TogglePicker("input_position".to_string()),
        TerminalInputPosition::ALL
            .into_iter()
            .map(|position| SelectItem {
                label: position.label().to_string(),
                selected: current_position == position,
                enabled: true,
                hover: view.hover(&format!("input_position_{}", position.as_str())),
                action: SettingsAction::SetTerminalInputPosition(position),
            })
            .collect(),
    );
    let input_position_card = card_rows(
        theme,
        vec![setting_row(
            theme,
            ui_font,
            &crate::i18n::translate("settings.terminal.input-position", "Input position"),
            Some(&crate::i18n::translate("settings.terminal.pin-to-bottom-keeps-the-input-under-the-latest-o", "Pin to bottom keeps the input under the latest output. Start at top begins with the input at the top of the pane and moves it down as output grows, until it reaches the bottom and stays there. Pin to top lists blocks newest-first below the input.")),
            position_select,
        )],
    );
    // ── Terminal behaviour ─────────────────────────────────────────────────
    let spacing_select = select_control(
        theme,
        ui_font,
        id,
        view.hover("block_spacing_btn"),
        prefs.block_spacing.label(),
        190.0,
        view.picker_open("block_spacing"),
        SettingsAction::TogglePicker("block_spacing".to_string()),
        BlockSpacing::ALL
            .into_iter()
            .map(|spacing| SelectItem {
                label: spacing.label().to_string(),
                selected: prefs.block_spacing == spacing,
                enabled: true,
                hover: view.hover(&format!("block_spacing_{}", spacing.as_str())),
                action: SettingsAction::SetBlockSpacing(spacing),
            })
            .collect(),
    );
    // Wheel multipliers offered in the menu; the stored value clamps into
    // the same 0.5–3 bounds the pref enforces.
    const SCROLL_PRESETS: [f32; 7] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0];
    let scroll_current = prefs.clamped_scroll_multiplier();
    let scroll_label = |m: f32| {
        if m == 1.0 {
            "1× (Default)".to_string()
        } else {
            format!("{m}×")
        }
    };
    let scroll_select = select_control(
        theme,
        ui_font,
        id,
        view.hover("scroll_multiplier_btn"),
        &scroll_label(scroll_current),
        190.0,
        view.picker_open("scroll_multiplier"),
        SettingsAction::TogglePicker("scroll_multiplier".to_string()),
        SCROLL_PRESETS
            .into_iter()
            .map(|multiplier| SelectItem {
                label: scroll_label(multiplier),
                selected: (scroll_current - multiplier).abs() < f32::EPSILON,
                enabled: true,
                hover: view.hover(&format!("scroll_multiplier_{multiplier}")),
                action: SettingsAction::SetScrollMultiplier(multiplier),
            })
            .collect(),
    );
    let right_click_select = select_control(
        theme,
        ui_font,
        id,
        view.hover("right_click_btn"),
        prefs.right_click_behavior.label(),
        190.0,
        view.picker_open("right_click"),
        SettingsAction::TogglePicker("right_click".to_string()),
        RightClickBehavior::ALL
            .into_iter()
            .map(|behavior| SelectItem {
                label: behavior.label().to_string(),
                selected: prefs.right_click_behavior == behavior,
                enabled: true,
                hover: view.hover(&format!("right_click_{}", behavior.as_str())),
                action: SettingsAction::SelectRightClickBehavior(behavior),
            })
            .collect(),
    );
    let behavior_card = card_rows(
        theme,
        vec![
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("audible_bell"),
                &crate::i18n::translate("settings.terminal.audible-bell", "Audible bell"),
                Some(&crate::i18n::translate("settings.terminal.ring-the-system-bell-when-a-program-sends-bel-of", "Ring the system bell when a program sends BEL. Off by default.")),
                prefs.audible_bell,
                SettingsAction::ToggleAudibleBell,
            ),
            setting_row(
                theme,
                ui_font,
                &crate::i18n::translate("settings.terminal.block-spacing", "Block spacing"),
                Some(&crate::i18n::translate("settings.terminal.padding-inside-each-block-below-its-output-compa", "Padding inside each block, below its output. Compact fits more commands in the pane.")),
                spacing_select,
            ),
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("block_divider"),
                &crate::i18n::translate("settings.terminal.block-divider", "Block divider"),
                Some(&crate::i18n::translate("settings.terminal.hairline-at-the-bottom-edge-of-each-block", "Hairline at the bottom edge of each block.")),
                prefs.block_divider,
                SettingsAction::ToggleBlockDivider,
            ),
            setting_row(
                theme,
                ui_font,
                &crate::i18n::translate("settings.terminal.scroll-speed", "Scroll speed"),
                Some(&crate::i18n::translate_fmt("settings.terminal.mouse-wheel-scroll-distance-scroll-multiplier-mi", "Mouse-wheel scroll distance, {SCROLL_MULTIPLIER_MIN}×–{SCROLL_MULTIPLIER_MAX}×.", &[("SCROLL_MULTIPLIER_MIN", SCROLL_MULTIPLIER_MIN.to_string().as_str()), ("SCROLL_MULTIPLIER_MAX", SCROLL_MULTIPLIER_MAX.to_string().as_str())])),
                scroll_select,
            ),
            setting_row(
                theme,
                ui_font,
                "Right-click",
                Some(&crate::i18n::translate("settings.terminal.what-a-bare-right-click-does-in-the-terminal-out", "What a bare right-click does in the terminal output. Shift+right-click always opens the menu.")),
                right_click_select,
            ),
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("link_tooltip"),
                &crate::i18n::translate("settings.terminal.link-tooltip", "Link tooltip"),
                Some(&crate::i18n::translate("settings.terminal.show-the-click-hint-when-hovering-a-link", "Show the click hint when hovering a link.")),
                prefs.link_tooltip,
                SettingsAction::ToggleLinkTooltip,
            ),
        ],
    );

    // ── Mouse reporting ────────────────────────────────────────────────────
    // Apps can only receive pointer events the person forwards: each toggle
    // narrows what a full-screen program may see, whatever it requests.
    let mouse_reporting_card = card_rows(
        theme,
        vec![
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("mouse_reporting"),
                &crate::i18n::translate("settings.terminal.mouse-reporting", "Mouse reporting"),
                Some(&crate::i18n::translate("settings.terminal.let-full-screen-apps-receive-clicks-drags-and-ho", "Let full-screen apps receive clicks, drags and hovers. Off selects text locally instead.")),
                prefs.mouse_reporting_enabled,
                SettingsAction::ToggleMouseReporting,
            ),
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("scroll_reporting"),
                &crate::i18n::translate("settings.terminal.scroll-reporting", "Scroll reporting"),
                Some(&crate::i18n::translate("settings.terminal.let-full-screen-apps-receive-the-mouse-wheel-off", "Let full-screen apps receive the mouse wheel. Off scrolls the terminal instead.")),
                prefs.scroll_reporting_enabled,
                SettingsAction::ToggleScrollReporting,
            ),
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("focus_reporting"),
                &crate::i18n::translate("settings.terminal.focus-reporting", "Focus reporting"),
                Some(&crate::i18n::translate("settings.terminal.tell-full-screen-apps-when-the-pane-gains-or-los", "Tell full-screen apps when the pane gains or loses focus.")),
                prefs.focus_reporting_enabled,
                SettingsAction::ToggleFocusReporting,
            ),
        ],
    );

    // ── macOS option key ────────────────────────────────────────────────────
    let mac_modes = [
        MacOptionAsAlt::Auto,
        MacOptionAsAlt::True,
        MacOptionAsAlt::False,
        MacOptionAsAlt::Left,
        MacOptionAsAlt::Right,
    ];
    let current_mac = prefs.mac_option_as_alt;
    let current_mac_label = current_mac.label().to_string();
    let mac_select = select_control(
        theme,
        ui_font,
        id,
        view.hover("mac_option_btn"),
        &current_mac_label,
        190.0,
        view.picker_open("mac_option"),
        SettingsAction::TogglePicker("mac_option".to_string()),
        mac_modes
            .into_iter()
            .map(|mode| SelectItem {
                label: mode.label().to_string(),
                selected: current_mac == mode,
                enabled: true,
                hover: view.hover(&format!("mac_option_{:?}", mode)),
                action: SettingsAction::SelectMacOptionAsAlt(mode),
            })
            .collect(),
    );
    let mac_card = card_rows(
        theme,
        vec![setting_row(
            theme,
            ui_font,
            &crate::i18n::translate("settings.terminal.macos-option", "macOS Option key"),
            Some(&crate::i18n::translate("settings.terminal.macos-option-desc", "How Option acts in the terminal. Auto is Alt on macOS only.")),
            mac_select,
        )],
    );

    // ── Clipboard ───────────────────────────────────────────────────────────
    let osc52_select = select_control(
        theme,
        ui_font,
        id,
        view.hover("osc52_btn"),
        &prefs.osc52_clipboard_access.label(),
        190.0,
        view.picker_open("osc52_clipboard_access"),
        SettingsAction::TogglePicker("osc52_clipboard_access".to_string()),
        Osc52ClipboardAccess::ALL
            .into_iter()
            .map(|access| SelectItem {
                label: access.label().to_string(),
                selected: prefs.osc52_clipboard_access == access,
                enabled: true,
                hover: view.hover(&format!("osc52_{}", access.as_str())),
                action: SettingsAction::SetOsc52ClipboardAccess(access),
            })
            .collect(),
    );
    let clipboard_card = card_rows(
        theme,
        vec![
            setting_row(
                theme,
                ui_font,
                &crate::i18n::translate("settings.terminal.allow-apps-to-access-the-clipboard-osc-52", "Allow apps to access the clipboard (OSC 52)"),
                Some(&crate::i18n::translate("settings.terminal.apps-in-the-terminal-tmux-vim-can-copy-via-osc-5", "Apps in the terminal (tmux, vim) can copy via OSC 52. Write only keeps that working; reads need Read and write.")),
                osc52_select,
            ),
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("clipboard_on_select"),
                &crate::i18n::translate("settings.terminal.copy-on-select", "Copy on select"),
                Some(&crate::i18n::translate("settings.terminal.copy-on-select-desc", "Copy terminal selection to the clipboard automatically.")),
                prefs.clipboard_on_select,
                SettingsAction::ToggleClipboardOnSelect,
            ),
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("copy_trims_gutter"),
                &crate::i18n::translate("settings.terminal.copy-trims-gutter", "Copy trims gutter"),
                Some(&crate::i18n::translate("settings.terminal.copy-trims-gutter-desc", "Strip gutter whitespace when copying terminal output.")),
                prefs.copy_trims_gutter,
                SettingsAction::ToggleCopyTrimsGutter,
            ),
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("middle_click_paste"),
                &crate::i18n::translate("settings.terminal.middle-click-paste", "Middle-click paste"),
                Some(&crate::i18n::translate("settings.terminal.middle-click-paste-desc", "Middle-click pastes the clipboard. Default is Linux-only.")),
                prefs.middle_click_paste_enabled(),
                SettingsAction::ToggleMiddleClickPaste,
            ),
        ],
    );

    // ── Selection ───────────────────────────────────────────────────────────
    let sep_label = prefs
        .word_separator
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| crate::i18n::translate("settings.terminal.word-sep-default", "Default"));
    let sep_items = vec![
        SelectItem {
            label: crate::i18n::translate("settings.terminal.word-sep-default-option", "Default").to_string(),
            selected: prefs.word_separator.is_none(),
            enabled: true,
            hover: view.hover("word_sep_default"),
            action: SettingsAction::SetWordSeparator(None),
        },
        SelectItem {
            label: ": / , ;".to_string(),
            selected: prefs.word_separator.as_deref() == Some(":/,;"),
            enabled: true,
            hover: view.hover("word_sep_code"),
            action: SettingsAction::SetWordSeparator(Some(":/,;".to_string())),
        },
        SelectItem {
            label: crate::i18n::translate("settings.terminal.word-sep-whitespace", "Whitespace only").to_string(),
            selected: prefs.word_separator.as_deref() == Some(" \t"),
            enabled: true,
            hover: view.hover("word_sep_ws"),
            action: SettingsAction::SetWordSeparator(Some(" \t".to_string())),
        },
    ];
    let sep_select = select_control(
        theme,
        ui_font,
        id,
        view.hover("word_sep_btn"),
        &sep_label,
        190.0,
        view.picker_open("word_sep"),
        SettingsAction::TogglePicker("word_sep".to_string()),
        sep_items,
    );
    let selection_card = card_rows(
        theme,
        vec![
            setting_row(
                theme,
                ui_font,
                &crate::i18n::translate("settings.terminal.word-separator", "Word separator"),
                Some(&crate::i18n::translate("settings.terminal.word-separator-desc", "Extra characters that break words on double-click select.")),
                sep_select,
            ),
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("jis_yen"),
                &crate::i18n::translate("settings.terminal.jis-yen", "JIS ¥ as backslash"),
                Some(&crate::i18n::translate("settings.terminal.jis-yen-desc", "Map the Japanese JIS Yen key to backslash in the terminal.")),
                prefs.jis_yen_to_backslash,
                SettingsAction::ToggleJisYen,
            ),
        ],
    );

    let mut page = Flex::column()
        .with_cross_axis_alignment(warpui::elements::CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_child(page_header(
            theme,
            ui_font,
            &crate::i18n::translate("settings.terminal.title", "Terminal and Input"),
            &crate::i18n::translate("settings.terminal.subtitle", "Configure the shell and input behavior. Typography and cursor live under Appearance."),
        ))
        .with_child(first_group_label(theme, ui_font, &crate::i18n::translate("settings.terminal.shell-group", "Shell")))
        .with_child(shell_card)
        .with_child(local_runtime_card)
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.terminal.history-group", "History")))
        .with_child(scrollback_card(view, theme))
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.terminal.input-group", "Input")))
        .with_child(input_position_card)
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("machines.detail.terminal", "Terminal")))
        .with_child(behavior_card)
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.terminal.mouse-reporting", "Mouse reporting")))
        .with_child(mouse_reporting_card)
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.terminal.macos-option-group", "macOS option key")))
        .with_child(mac_card)
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.terminal.clipboard-group", "Clipboard")))
        .with_child(clipboard_card)
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.terminal.selection-group", "Selection")))
        .with_child(selection_card);
    #[cfg(not(target_family = "wasm"))]
    {
        page = page
            .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.terminal.command-line-group", "Command line")))
            .with_child(command_line_card(view, theme));
    }
    page.finish()
}

/// Kept terminal history, in lines. Always bounded (1,000–200,000):
/// there is no unlimited option, so a runaway process can't grow terminal
/// memory without bound. Applies to new terminals.
fn scrollback_card(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    use crate::console::editor_settings::SCROLLBACK_LINES_DEFAULT;

    let ui_font = view.ui_font;
    let id = view.view_id;
    let current = view.editor_settings.terminal.clamped_scrollback_lines();
    // `0` can only arrive from a legacy settings file; the accessor already
    // maps it to the default, so the label never shows "0".
    let current_label = if current == SCROLLBACK_LINES_DEFAULT {
        format!("{} (Default)", format_lines(current))
    } else {
        format_lines(current)
    };
    const PRESETS: [usize; 6] = [1_000, 5_000, 10_000, 50_000, 100_000, 200_000];
    let items = PRESETS
        .into_iter()
        .map(|lines| {
            let label = if lines == SCROLLBACK_LINES_DEFAULT {
                format!("{} (Default)", format_lines(lines))
            } else {
                format_lines(lines)
            };
            SelectItem {
                label,
                selected: current == lines,
                enabled: true,
                hover: view.hover(&format!("scrollback_{lines}")),
                action: SettingsAction::SetScrollbackLines(lines),
            }
        })
        .collect();
    let select = select_control(
        theme,
        ui_font,
        id,
        view.hover("scrollback_btn"),
        &current_label,
        190.0,
        view.picker_open("scrollback"),
        SettingsAction::TogglePicker("scrollback".to_string()),
        items,
    );
    card_rows(
        theme,
        vec![setting_row(
            theme,
            ui_font,
            &crate::i18n::translate("settings.terminal.scrollback", "Scrollback"),
            Some(&crate::i18n::translate("settings.terminal.scrollback-desc", "Kept terminal history, in lines (1,000–200,000; always capped). Applies to new terminals.")),
            select,
        )],
    )
}

fn format_lines(lines: usize) -> String {
    if lines % 1_000 == 0 {
        format!("{}k lines", lines / 1_000)
    } else {
        format!("{lines} lines")
    }
}

/// The `dragent` command: always on PATH in Dragent's terminals; other
/// terminals need a line in the shell profile, added on request.
#[cfg(not(target_family = "wasm"))]
fn command_line_card(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    use warpui::elements::Text;

    let ui_font = view.ui_font;
    let bin = crate::cli::user_bin_dir();
    let setup = crate::cli::shell_setup::Setup::current();
    let installed = setup.as_ref().is_some_and(|setup| setup.installed(&bin));
    // A Dev build never edits shell profiles or the user PATH, and never
    // writes into shared skill folders, so both rows below explain that
    // instead of offering the setup.
    let dev = dragent_paths::is_dev();
    let description = if dev {
        crate::i18n::translate("settings.terminal.cli-dev-desc", "Available in Dragent's terminals. Dev builds don't change other apps' settings.")
            .to_string()
    } else {
        match (&view.cli_setup_error, &setup) {
            (Some(error), _) => error.clone(),
            (None, Some(setup)) if installed => crate::i18n::translate_fmt("settings.terminal.available-in-dragent-s-terminals-and-in-other-te", "Available in Dragent's terminals, and in other terminals through {value}. New terminal windows pick it up.", &[("value", &(setup.place()).to_string())]),
            (None, Some(setup)) => crate::i18n::translate_fmt("settings.terminal.available-in-dragent-s-terminals-add-it-to-to-us", "Available in Dragent's terminals. Add it to {value} to use it in other terminals too.", &[("value", &(setup.place()).to_string())]),
            (None, None) => crate::i18n::translate_fmt("settings.terminal.available-in-dragent-s-terminals-to-use-it-elsew", "Available in Dragent's terminals. To use it elsewhere, add {value} to your PATH.", &[("value", &(bin.display()).to_string())]),
        }
    };
    let label = if cfg!(windows) {
        crate::i18n::translate("settings.terminal.add-to-path", "Add to PATH")
    } else {
        crate::i18n::translate("settings.terminal.add-to-shell", "Add to shell")
    };
    let control: Box<dyn Element> = match &setup {
        Some(_) if !installed && !dev => secondary_button(
            theme,
            ui_font,
            view.view_id,
            view.hover("cli_install"),
            &label,
            SettingsAction::InstallCliInShell,
        ),
        Some(_) if installed => crate::settings::widgets::note_text(crate::i18n::translate("settings.terminal.added", "Added").to_string(), ui_font)
        .with_color(theme.sub_text())
        .finish(),
        _ => warpui::elements::Empty::new().finish(),
    };
    card_rows(
        theme,
        vec![setting_row(
            theme,
            ui_font,
            &crate::i18n::translate("settings.terminal.dragent-command", "dragent command"),
            Some(&description),
            control,
        )],
    )
}
