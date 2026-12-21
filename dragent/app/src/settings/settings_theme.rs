use super::action::SettingsAction;
use super::settings_view::SettingsView;
use crate::settings::SettingsEvent;
use crate::setup::UiSettings;
use warpui::UpdateView;
use warpui::ViewContext;

impl SettingsView {
    /// Re-theme every cached editor (editors cache their colours at
    /// construction; missing one keeps the old theme's colours).
    /// Another window (or this one) changed the theme: show it here too.
    /// The theme editor's live draft is not a theme to follow.
    pub(crate) fn follow_theme(&mut self, theme_id: &str, ctx: &mut ViewContext<Self>) {
        if theme_id != crate::theme::PREVIEW_THEME_ID && self.theme_id != theme_id {
            self.theme_id = theme_id.to_string();
        }
        self.retheme_settings_editors(ctx);
        ctx.notify();
    }

    pub(crate) fn retheme_settings_editors(&mut self, ctx: &mut ViewContext<Self>) {
        let new_theme = self.theme();
        for editor in [
            &self.search_editor,
            &self.projects_search_editor,
            &self.mcp_search_editor,
            &self.skill_search_editor,
            &self.shortcut_search_editor,
            &self.theme_search_editor,
            &self.index_search_editor,
            &self.agent_command_editor,
            &self.agent_base_editor,
            &self.agent_suffix_editor,
            &self.command_agent_search_editor,
            &self.shortcut_binding_editor,
            &self.computer_app_editor,
            &self.agent_menu_search_editor,
        ] {
            ctx.update_view(editor, |e, ectx| e.set_theme(new_theme, ectx));
        }
        // Editors made on demand (they still keep the theme they were made in).
        for editor in [
            &self.ignore_patterns_editor,
            &self.git_prefix_custom_editor,
            &self.workspace_dir_editor,
            &self.commit_ai_agent_editor,
            &self.pr_bot_draft_editor,
            &self.open_in_draft_editor,
            &self.repo_hook_draft_editor,
            &self.repo_symlink_draft_editor,
            &self.quick_label_editor,
        ]
        .into_iter()
        .flatten()
        .chain(self.repo_editors.values())
        {
            ctx.update_view(editor, |e, ectx| e.set_theme(new_theme, ectx));
        }
        for editor in self.provider_key_editors.values() {
            ctx.update_view(editor, |e, ectx| e.set_theme(new_theme, ectx));
        }
        for editor in self.agent_accounts.editors.all() {
            ctx.update_view(editor, |e, ectx| e.set_theme(new_theme, ectx));
        }
    }

    pub(crate) fn handle_theme(&mut self, action: &SettingsAction, ctx: &mut ViewContext<Self>) {
        match action {
            SettingsAction::SelectTheme(id) => {
                self.theme_id = id.clone();
                let mut ui = UiSettings::load();
                ui.theme_id = id.clone();
                // The theme serves its half from now on.
                if crate::theme::Theme::from_id(id).is_dark {
                    ui.sync_dark_id = id.clone();
                } else {
                    ui.sync_light_id = id.clone();
                }
                // A manual pick takes over from OS sync.
                ui.sync_os = false;
                ui.save();
                self.theme_sync_os = false;
                ctx.emit(SettingsEvent::ThemeChanged(id.clone()));
                self.retheme_settings_editors(ctx);
            }
            SettingsAction::ThemeMaterialOpaque(opaque) => {
                let dark = self.theme().is_dark;
                let mut ui = UiSettings::load();
                if dark {
                    ui.translucency_dark.opaque = *opaque;
                    self.translucency_dark.opaque = *opaque;
                } else {
                    ui.translucency_light.opaque = *opaque;
                    self.translucency_light.opaque = *opaque;
                }
                ui.save();
                self.retheme_settings_editors(ctx);
                ctx.emit(SettingsEvent::ThemeChanged(self.theme_id.clone()));
                ctx.notify();
            }
            SettingsAction::ThemeTranslucencyOpacity(percent) => {
                let dark = self.theme().is_dark;
                let opacity = (*percent).clamp(15, 100) as u8;
                let mut ui = UiSettings::load();
                if dark {
                    ui.translucency_dark.opacity = opacity;
                    self.translucency_dark.opacity = opacity;
                } else {
                    ui.translucency_light.opacity = opacity;
                    self.translucency_light.opacity = opacity;
                }
                ui.save();
                self.retheme_settings_editors(ctx);
                ctx.emit(SettingsEvent::ThemeChanged(self.theme_id.clone()));
                ctx.notify();
            }
            SettingsAction::ToggleThemeSidebarOnlyGlass => {
                let dark = self.theme().is_dark;
                let mut ui = UiSettings::load();
                if dark {
                    ui.translucency_dark.sidebar_only = !ui.translucency_dark.sidebar_only;
                    self.translucency_dark.sidebar_only = ui.translucency_dark.sidebar_only;
                } else {
                    ui.translucency_light.sidebar_only = !ui.translucency_light.sidebar_only;
                    self.translucency_light.sidebar_only = ui.translucency_light.sidebar_only;
                }
                ui.save();
                self.retheme_settings_editors(ctx);
                ctx.emit(SettingsEvent::ThemeChanged(self.theme_id.clone()));
                ctx.notify();
            }
            SettingsAction::SelectAppIcon(style) => {
                let mut ui = UiSettings::load();
                ui.app_icon_style = *style;
                ui.save();
                self.app_icon_style = *style;
                // Applies at once (a no-op off macOS); the saved choice is
                // also applied at startup.
                crate::app_icon::apply_app_icon(*style);
                ctx.notify();
            }
            SettingsAction::ToggleThemeSyncOs => {
                let mut ui = UiSettings::load();
                ui.sync_os = !ui.sync_os;
                ui.save();
                self.theme_sync_os = ui.sync_os;
                if ui.sync_os {
                    // Apply the OS match immediately; the poll timer and
                    // settings-open keep it in sync afterwards.
                    Self::apply_os_theme(self, ctx);
                    Self::spawn_os_theme_poll(ctx);
                }
                ctx.notify();
            }
            SettingsAction::ToggleVimMode => {
                self.editor_settings.vim_mode_enabled = !self.editor_settings.vim_mode_enabled;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::ToggleInputAutodetect => {
                self.editor_settings.input_autodetection_enabled =
                    !self.editor_settings.input_autodetection_enabled;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::SelectTerminalFont(family) => {
                self.editor_settings.terminal.font_family = family.clone();
                self.open_picker = None;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::SelectInterfaceFont(family) => {
                self.editor_settings.terminal.ui_font_family = family.clone();
                self.open_picker = None;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::SetTerminalFontSize(size) => {
                use crate::console::editor_settings::{FONT_SIZE_MAX, FONT_SIZE_MIN};
                self.editor_settings.terminal.font_size =
                    size.round().clamp(FONT_SIZE_MIN, FONT_SIZE_MAX);
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::SetInterfaceFontSize(size) => {
                use crate::console::editor_settings::{
                    INTERFACE_FONT_SIZE_MAX, INTERFACE_FONT_SIZE_MIN,
                };
                self.editor_settings.typography.interface_size = size
                    .round()
                    .clamp(INTERFACE_FONT_SIZE_MIN, INTERFACE_FONT_SIZE_MAX);
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::SetPromptFontSize(size) => {
                use crate::console::editor_settings::{
                    INTERFACE_FONT_SIZE_MAX, INTERFACE_FONT_SIZE_MIN,
                };
                self.editor_settings.typography.prompt_size = size
                    .round()
                    .clamp(INTERFACE_FONT_SIZE_MIN, INTERFACE_FONT_SIZE_MAX + 2.0);
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::SetCodeFontSize(size) => {
                use crate::console::editor_settings::{FONT_SIZE_MAX, FONT_SIZE_MIN};
                self.editor_settings.typography.code_size =
                    size.round().clamp(FONT_SIZE_MIN, FONT_SIZE_MAX);
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::SelectPromptFont(family) => {
                self.editor_settings.typography.prompt_family = family.clone();
                self.open_picker = None;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::SetSeparateFonts(on) => {
                let settings = &mut self.editor_settings;
                if *on && !settings.typography.separate {
                    // Each font starts where the shared one was, so turning
                    // this on changes nothing until a font is changed.
                    settings.typography.prompt_size = settings.interface_size();
                    settings.typography.code_size = settings.terminal_size();
                    if settings.editor.font_family.is_none() {
                        settings.editor.font_family = settings.terminal.font_family.clone();
                    }
                }
                settings.typography.separate = *on;
                settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::SetTerminalLineHeight(pct) => {
                use crate::console::editor_settings::{LINE_HEIGHT_PCT_MAX, LINE_HEIGHT_PCT_MIN};
                self.editor_settings.terminal.line_height_pct =
                    (*pct).clamp(LINE_HEIGHT_PCT_MIN, LINE_HEIGHT_PCT_MAX);
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::SelectCursorStyle(style) => {
                self.editor_settings.terminal.cursor_style = *style;
                self.editor_settings.terminal.cursor_style_chosen = true;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::ToggleCursorBlink => {
                self.editor_settings.terminal.cursor_blink =
                    !self.editor_settings.terminal.cursor_blink;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::SetCursorBlinkRate(ms) => {
                use crate::console::editor_settings::{
                    CURSOR_BLINK_RATE_MAX_MS, CURSOR_BLINK_RATE_MIN_MS,
                };
                self.editor_settings.terminal.cursor_blink_rate_ms =
                    (*ms).clamp(CURSOR_BLINK_RATE_MIN_MS, CURSOR_BLINK_RATE_MAX_MS);
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::SelectEditorFontWeight(weight) => {
                self.editor_settings.editor.font_weight = *weight;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::SetTabSize(size) => {
                use crate::console::editor_settings::{TAB_SIZE_MAX, TAB_SIZE_MIN};
                self.editor_settings.editor.tab_size = (*size).clamp(TAB_SIZE_MIN, TAB_SIZE_MAX);
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::ToggleInsertSpaces => {
                self.editor_settings.editor.insert_spaces =
                    !self.editor_settings.editor.insert_spaces;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::ToggleLineNumbers => {
                self.editor_settings.editor.line_numbers =
                    !self.editor_settings.editor.line_numbers;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::ToggleShowWhitespace => {
                self.editor_settings.editor.show_whitespace =
                    !self.editor_settings.editor.show_whitespace;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::ToggleIndentGuides => {
                self.editor_settings.editor.indent_guides =
                    !self.editor_settings.editor.indent_guides;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::SetVimMode(enabled) => {
                self.editor_settings.vim_mode_enabled = *enabled;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::SelectMacOptionAsAlt(mode) => {
                self.editor_settings.terminal.mac_option_as_alt = *mode;
                self.open_picker = None;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::ToggleJisYen => {
                self.editor_settings.terminal.jis_yen_to_backslash =
                    !self.editor_settings.terminal.jis_yen_to_backslash;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::ToggleClipboardOnSelect => {
                self.editor_settings.terminal.clipboard_on_select =
                    !self.editor_settings.terminal.clipboard_on_select;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::ToggleCopyTrimsGutter => {
                self.editor_settings.terminal.copy_trims_gutter =
                    !self.editor_settings.terminal.copy_trims_gutter;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::SetWordSeparator(sep) => {
                let normalized = sep
                    .clone()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                self.editor_settings.terminal.word_separator = normalized;
                self.open_picker = None;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::ToggleMiddleClickPaste => {
                let currently = self.editor_settings.terminal.middle_click_paste_enabled();
                self.editor_settings.terminal.middle_click_paste = Some(!currently);
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::SetTerminalInputPosition(position) => {
                self.editor_settings.terminal.input_position = *position;
                self.open_picker = None;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::SetOsc52ClipboardAccess(access) => {
                self.editor_settings.terminal.osc52_clipboard_access = *access;
                self.open_picker = None;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::ToggleAudibleBell => {
                self.editor_settings.terminal.audible_bell =
                    !self.editor_settings.terminal.audible_bell;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::SetBlockSpacing(spacing) => {
                self.editor_settings.terminal.block_spacing = *spacing;
                self.open_picker = None;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::ToggleBlockDivider => {
                self.editor_settings.terminal.block_divider =
                    !self.editor_settings.terminal.block_divider;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::ToggleMouseReporting => {
                self.editor_settings.terminal.mouse_reporting_enabled =
                    !self.editor_settings.terminal.mouse_reporting_enabled;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::ToggleScrollReporting => {
                self.editor_settings.terminal.scroll_reporting_enabled =
                    !self.editor_settings.terminal.scroll_reporting_enabled;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::ToggleFocusReporting => {
                self.editor_settings.terminal.focus_reporting_enabled =
                    !self.editor_settings.terminal.focus_reporting_enabled;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::SetScrollMultiplier(multiplier) => {
                use crate::console::editor_settings::{
                    SCROLL_MULTIPLIER_MAX, SCROLL_MULTIPLIER_MIN,
                };
                self.editor_settings.terminal.scroll_multiplier =
                    multiplier.clamp(SCROLL_MULTIPLIER_MIN, SCROLL_MULTIPLIER_MAX);
                self.open_picker = None;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::SelectRightClickBehavior(behavior) => {
                self.editor_settings.terminal.right_click_behavior = *behavior;
                self.open_picker = None;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::ToggleLinkTooltip => {
                self.editor_settings.terminal.link_tooltip =
                    !self.editor_settings.terminal.link_tooltip;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::SetScrollbackLines(lines) => {
                use crate::console::editor_settings::{
                    SCROLLBACK_LINES_DEFAULT, SCROLLBACK_LINES_MAX, SCROLLBACK_LINES_MIN,
                };
                self.editor_settings.terminal.scrollback_lines = if *lines == 0 {
                    SCROLLBACK_LINES_DEFAULT
                } else {
                    (*lines).clamp(SCROLLBACK_LINES_MIN, SCROLLBACK_LINES_MAX)
                };
                self.open_picker = None;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::ToggleAutoSave => {
                self.editor_settings.editor.auto_save = !self.editor_settings.editor.auto_save;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::SetAutoSaveDelay(ms) => {
                use crate::console::editor_settings::{
                    AUTO_SAVE_DELAY_MAX_MS, AUTO_SAVE_DELAY_MIN_MS,
                };
                self.editor_settings.editor.auto_save_delay_ms =
                    (*ms).clamp(AUTO_SAVE_DELAY_MIN_MS, AUTO_SAVE_DELAY_MAX_MS);
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::ToggleMinimap => {
                self.editor_settings.editor.minimap_enabled =
                    !self.editor_settings.editor.minimap_enabled;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::SelectEditorFontFamily(family) => {
                self.editor_settings.editor.font_family = family.clone();
                self.open_picker = None;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::ToggleWordWrap => {
                self.editor_settings.editor.word_wrap = !self.editor_settings.editor.word_wrap;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::ToggleSpellcheck => {
                self.editor_settings.editor.spellcheck_enabled =
                    !self.editor_settings.editor.spellcheck_enabled;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::ToggleMarkdownReview => {
                self.editor_settings.editor.markdown_review_tools =
                    !self.editor_settings.editor.markdown_review_tools;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            SettingsAction::TogglePreviewTabs => {
                self.editor_settings.editor.preview_tabs =
                    !self.editor_settings.editor.preview_tabs;
                self.editor_settings.save();
                ctx.emit(SettingsEvent::EditorSettingsChanged);
            }
            _ => {}
        }
    }
}
