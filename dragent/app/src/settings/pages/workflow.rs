//! Workflow settings: general behavior, editor, agent commands, version
//! control, and file search.
//!
//! The Editor page carries real controls today (vim mode is live state);
//! the rest render the standard header plus an intentional planned-state
//! until their backends land.

use warpui::elements::{
    ChildView, ClippedScrollable, ConstrainedBox, Container, CrossAxisAlignment, Element, Flex,
    MainAxisAlignment, MainAxisSize, ParentElement, ScrollbarWidth, Shrinkable, Text, Wrap,
};

use crate::console::editor_settings::{
    AUTO_SAVE_DELAY_MAX_MS, AUTO_SAVE_DELAY_MIN_MS, TAB_SIZE_MAX, TAB_SIZE_MIN,
};
use crate::shared_input::{shared_input, SharedInputOpts, SharedInputWidth};
use crate::theme::Theme;
use crate::workspace::PromptAgent;

use super::super::action::SettingsAction;
use super::super::settings_view::SettingsView;
use super::super::widgets::{
    card_rows, danger_button, first_group_label, group_label, page_header, primary_button, row_control, row_field,
    secondary_button, segmented_control, select_control, setting_row, slider_control, status_badge,
    toggle_row, SegmentOption, SelectItem,
};

/// Draw-time words for one setup-guide step, picked by its stable id.
fn guide_step_text(step_id: &str, english: &str, title: bool) -> String {
    let suffix = if title { "title" } else { "desc" };
    crate::i18n::translate(&format!("settings.git_settings.guide-{step_id}-{suffix}"), english)
}

pub fn render_general(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    use crate::settings::git_settings::setup_guide_steps;
    let ui = view.ui_font;
    let id = view.view_id;
    let general = &view.app_settings.general;
    // From the view, not a disk read: this runs every frame.
    let onboarding_completed = view.onboarding_completed;

    // ── Workspace ───────────────────────────────────────────────────────────
    let workspace_dir_control: Box<dyn warpui::elements::Element> = match &view.workspace_dir_editor
    {
        Some(editor) => row_field(theme, editor),
        None => secondary_button(
            theme,
            ui,
            id,
            view.hover("general_workspace_dir_edit"),
            &crate::i18n::translate("settings.general.set", "Set…"),
            SettingsAction::TogglePicker("general_workspace_dir".to_string()),
        ),
    };
    let workspace_card =
        card_rows(
            theme,
            vec![
            setting_row(
                theme, ui, &crate::i18n::translate("settings.general.workspace-directory", "Workspace directory"),
                Some(&crate::i18n::translate("settings.general.workspace-directory-desc", "Base folder for new worktrees. Empty = default (~/.dragent/worktrees).")),
                workspace_dir_control,
            ),
            toggle_row(
                theme, ui, id, view.hover("general_nest"),
                &crate::i18n::translate("settings.general.nest", "Nest workspaces"),
                Some(&crate::i18n::translate("settings.general.nest-desc", "Group worktrees under ~/.dragent/worktrees/{project}/. Off puts them flat.")),
                general.nest_workspaces,
                SettingsAction::ToggleNestWorkspaces,
            ),
            toggle_row(
                theme, ui, id, view.hover("general_refresh_base"),
                &crate::i18n::translate("settings.general.refresh-base", "Refresh base ref on create"),
                Some(&crate::i18n::translate("settings.general.refresh-base-desc", "Fetch the base branch before creating a worktree so it starts current.")),
                general.refresh_base_ref_on_create,
                SettingsAction::ToggleRefreshBaseRef,
            ),
            setting_row(
                theme, ui, &crate::i18n::translate("settings.general.reset-folder", "Reset workspace folder"),
                Some(&crate::i18n::translate("settings.general.reset-folder-desc", "Clear the override and use the default location.")),
                secondary_button(
                    theme, ui, id, view.hover("general_workspace_clear"),
                    &crate::i18n::translate("settings.general.use-default", "Use default"), SettingsAction::ClearWorkspaceDir,
                ),
            ),
        ],
        );

    // ── Sidebar ─────────────────────────────────────────────────────────────
    let mut sidebar_rows = vec![toggle_row(
        theme, ui, id, view.hover("general_status_lanes"),
        &crate::i18n::translate("settings.workflow.group-workspaces-by-status", "Group workspaces by status"),
        Some(&crate::i18n::translate("settings.workflow.inside-each-project-needs-you-waiting-for-permis", "Inside each project: Needs you (waiting for permission, finished and unread, or failed), Working, then Settled. Folders and coordinations keep their own place.")),
        general.sidebar_status_lanes,
        SettingsAction::ToggleSidebarStatusLanes,
    )];
    if general.sidebar_status_lanes {
        sidebar_rows.push(toggle_row(
            theme,
            ui,
            id,
            view.hover("general_done_lane"),
            &crate::i18n::translate("settings.workflow.done-lane", "Done lane"),
            Some(&crate::i18n::translate("settings.workflow.workspaces-whose-pull-request-merged-get-their-o", "Workspaces whose pull request merged get their own lane.")),
            general.sidebar_done_lane,
            SettingsAction::ToggleSidebarDoneLane,
        ));
        sidebar_rows.push(toggle_row(
            theme,
            ui,
            id,
            view.hover("general_fold_settled"),
            &crate::i18n::translate("settings.workflow.fold-settled", "Fold Settled"),
            Some(&crate::i18n::translate("settings.workflow.settled-workspaces-start-folded-under-a-count-cl", "Settled workspaces start folded under a count; click the lane to open it.")),
            general.sidebar_fold_settled,
            SettingsAction::ToggleSidebarFoldSettled,
        ));
    }
    let sidebar_card = card_rows(theme, sidebar_rows);

    // ── Confirmations ───────────────────────────────────────────────────────
    let confirm_card = card_rows(
        theme,
        vec![
            toggle_row(
                theme,
                ui,
                id,
                view.hover("general_confirm_close"),
                &crate::i18n::translate("settings.general.confirm-close", "Confirm closing terminals with processes"),
                Some(&crate::i18n::translate("settings.general.confirm-close-desc", "Ask before closing a terminal tab that still runs a process.")),
                general.confirm_close_terminal_with_process,
                SettingsAction::ToggleConfirmCloseTerminal,
            ),
            toggle_row(
                theme,
                ui,
                id,
                view.hover("general_confirm_idle"),
                &crate::i18n::translate("settings.general.confirm-idle", "Confirm closing idle tabs"),
                Some(&crate::i18n::translate("settings.general.confirm-idle-desc", "Ask before closing a tab with no running process.")),
                view.app_settings.agent.confirm_close_idle_tab,
                SettingsAction::ToggleConfirmCloseIdle,
            ),
            toggle_row(
                theme,
                ui,
                id,
                view.hover("general_confirm_delete"),
                &crate::i18n::translate("settings.general.confirm-delete", "Confirm deleting worktrees"),
                Some(&crate::i18n::translate("settings.general.confirm-delete-desc", "Ask before deleting a worktree checkout from disk.")),
                general.confirm_delete_worktree,
                SettingsAction::ToggleConfirmDeleteWorktree,
            ),
        ],
    );

    // ── Startup & links ─────────────────────────────────────────────────────
    let startup_card = card_rows(
        theme,
        vec![
            toggle_row(
                theme, ui, id, view.hover("general_open_links"),
                &crate::i18n::translate("settings.general.open-links", "Open links in Dragent"),
                Some(&crate::i18n::translate("settings.general.open-links-desc", "Web links open in Dragent's browser, where you can still send a page to your own browser. Off opens them in your system browser.")),
                general.open_links_in_app,
                SettingsAction::ToggleOpenLinksInApp,
            ),
            toggle_row(
                theme, ui, id, view.hover("general_restore"),
                &crate::i18n::translate("settings.general.restore-sessions", "Restore sessions on startup"),
                Some(&crate::i18n::translate("settings.general.restore-sessions-desc", "Reopen the previous session, tabs and workspaces on launch.")),
                general.restore_sessions_on_startup,
                SettingsAction::ToggleRestoreSessions,
            ),
            setting_row(
                theme, ui,
                &crate::i18n::translate("settings.workflow.guided-tour", "Guided tour"),
                Some(&crate::i18n::translate("settings.workflow.show-the-first-run-tour-over-the-workspace-again", "Show the first-run tour over the workspace again.")),
                secondary_button(
                    theme, ui, id, view.hover("general_replay_tour"),
                    &crate::i18n::translate("settings.workflow.replay-tour", "Replay tour"), SettingsAction::ReplayTour,
                ),
            ),
        ],
    );

    // ── Language ────────────────────────────────────────────────────────────
    // Persisted `ui_language` (canonical BCP-47 or `system` = follow OS).
    // Changing it updates the process-wide i18n main instance so every
    // window re-renders in the new language on the next frame; the native
    // menu/tray rebuild reads the same active locale. Options show in their
    // own language.
    let current_ui = general.ui_language_canonical();
    let current_ui_label = crate::i18n::UI_LANGUAGE_OPTIONS
        .iter()
        .find(|(_, tag)| *tag == current_ui)
        .map(|(label, _)| *label)
        .unwrap_or_else(|| crate::i18n::intern_label(crate::i18n::translate("settings.workflow.system", "System")));
    // Effective language shown in the trigger (never "Auto").
    let effective_ui = general.effective_ui_locale();
    let effective_label = crate::i18n::LOCALE_LABELS
        .iter()
        .find(|(_, tag)| *tag == effective_ui)
        .map(|(label, _)| *label)
        .unwrap_or_else(|| crate::i18n::intern_label(crate::i18n::translate("settings.workflow.english", "English")));
    let ui_trigger = if current_ui == crate::i18n::SYSTEM_LOCALE_VALUE {
        crate::i18n::translate_fmt(
            "settings.general.system-language",
            "System ({label})",
            &[("label", effective_label)],
        )
    } else {
        current_ui_label.to_string()
    };
    let language_title = crate::i18n::translate("settings.language.title", "Language");
    let language_help = crate::i18n::translate(
        "settings.language.help",
        "Interface language. Applies to all windows immediately.",
    );
    let language_card = card_rows(
        theme,
        vec![setting_row(
            theme,
            ui,
            &language_title,
            Some(language_help.as_str()),
            select_control(
                theme,
                ui,
                id,
                view.hover("general_lang_btn"),
                &ui_trigger,
                200.0,
                view.picker_open("general_lang"),
                SettingsAction::TogglePicker("general_lang".to_string()),
                crate::i18n::UI_LANGUAGE_OPTIONS
                    .iter()
                    .map(|(label, tag)| SelectItem {
                        label: label.to_string(),
                        selected: current_ui == *tag,
                        enabled: true,
                        hover: view.hover(&format!("general_lang_{tag}")),
                        action: SettingsAction::SelectUiLanguage(tag.to_string()),
                    })
                    .collect(),
            ),
        )],
    );

    // ── Setup guide (onboarding checklist) ──────────────────────────────────
    let steps = setup_guide_steps();
    let mut guide_rows: Vec<Box<dyn warpui::elements::Element>> = Vec::new();
    for (step_id, title, desc) in &steps {
        let done = general.setup_guide_completed
            || general.setup_item_dismissed(step_id)
            || (*step_id == "account" && onboarding_completed);
        let toggle = if done {
            secondary_button(
                theme,
                ui,
                id,
                view.hover(&format!("guide_undismiss_{step_id}")),
                &crate::i18n::translate("settings.general.guide-reopen", "Reopen"),
                SettingsAction::UndismissSetupGuideItem(step_id.to_string()),
            )
        } else {
            secondary_button(
                theme,
                ui,
                id,
                view.hover(&format!("guide_dismiss_{step_id}")),
                &crate::i18n::translate("settings.general.guide-dismiss", "Dismiss"),
                SettingsAction::DismissSetupGuideItem(step_id.to_string()),
            )
        };
        guide_rows.push(setting_row(
            theme,
            ui,
            &format!("{} {}", if done { "✓" } else { "○" }, guide_step_text(step_id, title, true)),
            Some(&guide_step_text(step_id, desc, false)),
            toggle,
        ));
    }
    guide_rows.push(setting_row(
        theme,
        ui,
        &crate::i18n::translate("settings.general.guide-title", "Setup guide"),
        Some(&if general.setup_guide_completed {
            crate::i18n::translate("settings.general.guide-done", "All steps done.")
        } else {
            crate::i18n::translate("settings.general.guide-todo", "Mark every step done, or reset to start over.")
        }),
        if general.setup_guide_completed {
            secondary_button(
                theme,
                ui,
                id,
                view.hover("guide_reset"),
                &crate::i18n::translate("settings.general.guide-reset", "Reset"),
                SettingsAction::ResetSetupGuide,
            )
        } else {
            primary_button(
                theme,
                ui,
                id,
                view.hover("guide_complete"),
                &crate::i18n::translate("settings.general.guide-complete", "Mark complete"),
                SettingsAction::CompleteSetupGuide,
            )
        },
    ));
    let guide_card = card_rows(theme, guide_rows);

    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_child(page_header(
            theme,
            ui,
            &crate::i18n::translate("settings.general.title", "General"),
            &crate::i18n::translate("settings.general.subtitle", "Startup behavior, session restore, confirmations, and link handling."),
        ))
        .with_child(first_group_label(theme, ui, &crate::i18n::translate("settings.general.workspace-group", "Workspace")))
        .with_child(workspace_card)
        .with_child(group_label(theme, ui, &crate::i18n::translate("settings.workflow.sidebar", "Sidebar")))
        .with_child(sidebar_card)
        .with_child(group_label(theme, ui, &crate::i18n::translate("settings.general.confirmations-group", "Confirmations")))
        .with_child(confirm_card)
        .with_child(group_label(theme, ui, &crate::i18n::translate("settings.general.startup-group", "Startup & links")))
        .with_child(startup_card)
        .with_child(group_label(theme, ui, &crate::i18n::translate("settings.general.language-group", "Language")))
        .with_child(language_card)
        .with_child(group_label(theme, ui, &crate::i18n::translate("settings.general.sharing-group", "Session sharing")))
        .with_child(card_rows(
            theme,
            vec![toggle_row(
                theme,
                ui,
                id,
                view.hover("general-session-sharing"),
                &crate::i18n::translate("settings.general.sharing-title", "Allow session sharing"),
                Some(&crate::i18n::translate("settings.general.sharing-desc", "Show sharing controls and allow sessions to be shared.")),
                view.app_settings.sharing.artifact_sharing_enabled,
                SettingsAction::ToggleArtifactSharing,
            )],
        ))
        .with_child(group_label(theme, ui, &crate::i18n::translate("settings.general.setup-group", "Setup guide")))
        .with_child(guide_card)
        .finish()
}

pub fn render_editor(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    let ui_font = view.ui_font;
    let id = view.view_id;
    let prefs = &view.editor_settings.editor;

    let editing_card = card_rows(
        theme,
        vec![setting_row(
            theme,
            ui_font,
            &crate::i18n::translate("settings.editor.vim-mode", "Vim mode"),
            Some(&crate::i18n::translate("settings.editor.vim-mode-desc", "Modal editing for the command line and editors.")),
            segmented_control(
                theme,
                ui_font,
                id,
                vec![
                    SegmentOption {
                        label: crate::i18n::translate("settings.editor.vim-default", "Default").to_string(),
                        selected: !view.editor_settings.vim_mode_enabled,
                        hover: view.hover("editor_vim_default"),
                        action: SettingsAction::SetVimMode(false),
                    },
                    SegmentOption {
                        label: crate::i18n::translate("settings.editor.vim", "Vim").to_string(),
                        selected: view.editor_settings.vim_mode_enabled,
                        hover: view.hover("editor_vim_mode"),
                        action: SettingsAction::SetVimMode(true),
                    },
                ],
            ),
        )],
    );

    let typography_card = card_rows(
        theme,
        vec![
            setting_row(
                theme,
                ui_font,
                &crate::i18n::translate("settings.editor.tab-size", "Tab size"),
                Some(&crate::i18n::translate("settings.editor.tab-size-desc", "Tab stop width in spaces.")),
                slider_control(
                    theme,
                    ui_font,
                    id,
                    view.slider("editor_tab_size"),
                    prefs.tab_size.clamp(TAB_SIZE_MIN, TAB_SIZE_MAX) as f32,
                    (TAB_SIZE_MIN as f32)..(TAB_SIZE_MAX as f32),
                    1.0,
                    format!(
                        "{} spaces",
                        prefs.tab_size.clamp(TAB_SIZE_MIN, TAB_SIZE_MAX)
                    ),
                    170.0,
                    |v| SettingsAction::SetTabSize(v.round() as u32),
                ),
            ),
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("editor_insert_spaces"),
                &crate::i18n::translate("settings.editor.insert-spaces", "Insert spaces"),
                Some(&crate::i18n::translate("settings.editor.insert-spaces-desc", "Tab key inserts spaces. Off inserts a tab character.")),
                prefs.insert_spaces,
                SettingsAction::ToggleInsertSpaces,
            ),
        ],
    );

    let display_card = card_rows(
        theme,
        vec![
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("editor_line_numbers"),
                &crate::i18n::translate("settings.editor.line-numbers", "Line numbers"),
                Some(&crate::i18n::translate("settings.editor.line-numbers-desc", "Gutter with line numbers on source editors.")),
                prefs.line_numbers,
                SettingsAction::ToggleLineNumbers,
            ),
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("editor_whitespace"),
                &crate::i18n::translate("settings.editor.whitespace", "Show whitespace"),
                Some(&crate::i18n::translate("settings.editor.whitespace-desc", "Render spaces as visible dots.")),
                prefs.show_whitespace,
                SettingsAction::ToggleShowWhitespace,
            ),
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("editor_indent_guides"),
                &crate::i18n::translate("settings.editor.indent-guides", "Indent guides"),
                Some(&crate::i18n::translate("settings.editor.indent-guides-desc", "Indent rails on source editors.")),
                prefs.indent_guides,
                SettingsAction::ToggleIndentGuides,
            ),
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("editor_minimap"),
                &crate::i18n::translate("settings.editor.minimap", "Minimap"),
                Some(&crate::i18n::translate("settings.editor.minimap-desc", "Miniature overview rail on source editors.")),
                prefs.minimap_enabled,
                SettingsAction::ToggleMinimap,
            ),
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("editor_word_wrap"),
                &crate::i18n::translate("settings.editor.word-wrap", "Word wrap"),
                Some(&crate::i18n::translate("settings.editor.word-wrap-desc", "Soft-wrap long lines in markdown and wrapped surfaces.")),
                prefs.word_wrap,
                SettingsAction::ToggleWordWrap,
            ),
        ],
    );

    // ── Autosave ────────────────────────────────────────────────────────────
    let autosave_card = card_rows(
        theme,
        vec![
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("editor_autosave"),
                &crate::i18n::translate("settings.editor.autosave", "Autosave"),
                Some(&crate::i18n::translate("settings.editor.autosave-desc", "Save dirty documents automatically after edits.")),
                prefs.auto_save,
                SettingsAction::ToggleAutoSave,
            ),
            setting_row(
                theme,
                ui_font,
                &crate::i18n::translate("settings.editor.autosave-delay", "Autosave delay"),
                Some(&crate::i18n::translate("settings.editor.autosave-delay-desc", "Debounce before an automatic save (100–10000 ms).")),
                slider_control(
                    theme,
                    ui_font,
                    id,
                    view.slider("editor_autosave_delay"),
                    prefs
                        .auto_save_delay_ms
                        .clamp(AUTO_SAVE_DELAY_MIN_MS, AUTO_SAVE_DELAY_MAX_MS)
                        as f32,
                    (AUTO_SAVE_DELAY_MIN_MS as f32)..(AUTO_SAVE_DELAY_MAX_MS as f32),
                    100.0,
                    format!(
                        "{}ms",
                        prefs
                            .auto_save_delay_ms
                            .clamp(AUTO_SAVE_DELAY_MIN_MS, AUTO_SAVE_DELAY_MAX_MS)
                    ),
                    170.0,
                    |v| SettingsAction::SetAutoSaveDelay(v.round() as u32),
                ),
            ),
        ],
    );

    // ── Markdown & tabs ─────────────────────────────────────────────────────
    let markdown_card = card_rows(
        theme,
        vec![
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("editor_spellcheck"),
                &crate::i18n::translate("settings.editor.spellcheck", "Spellcheck"),
                Some(&crate::i18n::translate("settings.editor.spellcheck-desc", "Squiggles in markdown preview and rich surfaces.")),
                prefs.spellcheck_enabled,
                SettingsAction::ToggleSpellcheck,
            ),
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("editor_review_tools"),
                &crate::i18n::translate("settings.editor.review-tools", "Review tools"),
                Some(&crate::i18n::translate("settings.editor.review-tools-desc", "Review affordances on markdown surfaces.")),
                prefs.markdown_review_tools,
                SettingsAction::ToggleMarkdownReview,
            ),
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("editor_preview_tabs"),
                &crate::i18n::translate("settings.editor.preview-tabs", "Preview tabs"),
                Some(&crate::i18n::translate("settings.editor.preview-tabs-desc", "Single-click opens a reusable preview tab.")),
                prefs.preview_tabs,
                SettingsAction::TogglePreviewTabs,
            ),
        ],
    );

    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_child(page_header(
            theme,
            ui_font,
            &crate::i18n::translate("settings.editor.title", "Editor"),
            &crate::i18n::translate("settings.workflow.editing-behavior-indentation-and-display-fonts-a", "Editing behavior, indentation, and display. Fonts are in Appearance → Typography."),
        ))
        .with_child(first_group_label(theme, ui_font, &crate::i18n::translate("settings.editor.editing", "Editing")))
        .with_child(editing_card)
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.editor.autosave-group", "Autosave")))
        .with_child(autosave_card)
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.workflow.indentation", "Indentation")))
        .with_child(typography_card)
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.editor.display", "Display")))
        .with_child(display_card)
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.editor.markdown-tabs", "Markdown & tabs")))
        .with_child(markdown_card)
        .finish()
}

fn agent_image(agent: PromptAgent, theme: &Theme) -> Box<dyn Element> {
    use crate::icons::{render_icon, AppIcon};
    use warpui::elements::Image;
    use warpui_core::assets::asset_cache::AssetSource;
    use warpui_core::image_cache::CacheOption;

    let Some(path) = agent.image_path(theme.is_dark) else {
        return render_icon(AppIcon::Agent, theme.sub_text(), 16.0);
    };
    ConstrainedBox::new(
        Image::new(AssetSource::Bundled { path }, CacheOption::BySize)
            .contain()
            .finish(),
    )
    .with_width(16.0)
    .with_height(16.0)
    .finish()
}

pub fn render_agent_commands(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    use crate::icons::{render_icon, AppIcon};
    use warpui::elements::{Container, Expanded, Image, MainAxisAlignment};
    use warpui_core::assets::asset_cache::AssetSource;
    use warpui_core::elements::Hoverable;
    use warpui_core::image_cache::CacheOption;
    use warpui_core::scene::{Border, CornerRadius, Radius};

    let ui = view.ui_font;
    let id = view.view_id;
    let selected = view.command_agent;
    let config = &view.agent_configs[selected.command_key()];
    let text = |value: &str, size: f32, color| {
        Text::new(value.to_string(), ui, crate::theme::text_size(size))
            .with_color(color)
            .finish()
    };
    let query = view.command_agent_search.trim().to_lowercase();
    let visible: Vec<PromptAgent> = PromptAgent::ALL
        .into_iter()
        .filter(|agent| {
            query.is_empty()
                || agent.label().to_lowercase().contains(&query)
                || agent
                    .cli()
                    .unwrap_or_default()
                    .to_lowercase()
                    .contains(&query)
        })
        .collect();
    let mut agents = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(3.0);
    if visible.is_empty() {
        agents = agents.with_child(text(&crate::i18n::translate("settings.agent-commands.no-match", "No matching agents"), 11.5, theme.sub_text()));
    }
    for agent in visible {
        let selected = agent == view.command_agent;
        agents = agents.with_child(Box::new(
            Hoverable::new(
                view.hover(&format!("command-agent-{}", agent.command_key())),
                move |state| {
                    Container::new(
                        Flex::row()
                            .with_cross_axis_alignment(CrossAxisAlignment::Center)
                            .with_spacing(8.0)
                            .with_child(agent_image(agent, theme))
                            .with_child(
                                Expanded::new(
                                    1.0,
                                    Flex::column()
                                        .with_main_axis_size(MainAxisSize::Min)
                                        .with_cross_axis_alignment(CrossAxisAlignment::Start)
                                        .with_spacing(3.0)
                                        .with_child(
                                            crate::settings::widgets::title_text(agent.label().to_string(), ui)
                                            .with_color(theme.main_text())
                                            .finish(),
                                        )
                                        .with_child(
                                            Text::new(
                                                agent.cli().map(str::to_string).unwrap_or_else(|| crate::i18n::translate("settings.agent-commands.builtin-agent", "Built-in agent")).to_string(),
                                                ui,
                                                crate::theme::type_scale::small(),
                                            )
                                            .with_color(theme.sub_text())
                                            .finish(),
                                        )
                                        .finish(),
                                )
                                .finish(),
                            )
                            .finish(),
                    )
                    .with_padding_left(12.0)
                    .with_padding_right(12.0)
                    .with_padding_top(9.0)
                    .with_padding_bottom(9.0)
                    .with_background_color(if selected {
                        theme.surface_3()
                    } else if state.is_hovered() {
                        theme.surface_2()
                    } else {
                        warpui::color::ColorU::transparent_black()
                    })
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
                    .finish()
                },
            )
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action_for(id, SettingsAction::SelectCommandAgent(agent));
            }),
        ));
    }
    let trailing: Option<Box<dyn Element>> = if !view.command_agent_search.is_empty() {
        Some(Box::new(
            Hoverable::new(view.hover("command_agent_search_clear"), move |state| {
                let icon_color = if state.is_hovered() {
                    theme.main_text()
                } else {
                    theme.disabled_text()
                };
                Container::new(render_icon(AppIcon::XClose, icon_color, 11.0))
                    .with_padding_left(4.0)
                    .with_padding_right(2.0)
                    .finish()
            })
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action_for(id, SettingsAction::ClearCommandAgentSearch);
            }),
        ))
    } else {
        None
    };
    // Settings-sidebar style header: search icon plus the editor in one
    // centered box. `shared_input` keeps the caret and the text on a single
    // vertical midpoint, so the cursor sits directly in the middle.
    let search = shared_input(
        theme,
        &view.command_agent_search_editor,
        SharedInputOpts {
            leading_icon: Some(crate::shared_input::SharedInputIcon {
                icon: AppIcon::Search,
                size: 12.0,
            }),
            trailing,
            width: SharedInputWidth::Fill,
            ..Default::default()
        },
    );
    let list = super::super::widgets::card_surface(
        theme,
        Container::new(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(10.0)
                .with_child(Container::new(search).with_horizontal_padding(4.0).finish())
                .with_child(
                    Expanded::new(
                        1.0,
                        ClippedScrollable::vertical(
                            view.command_agents_scroll.clone(),
                            agents.finish(),
                            ScrollbarWidth::Auto,
                            theme.disabled_text().into(),
                            theme.sub_text().into(),
                            theme.content_background().into(),
                        )
                        .finish(),
                    )
                    .finish(),
                )
                .finish(),
        )
        .with_uniform_padding(10.0)
        .finish(),
    );
    let field =
        |label: &str, hint: &str, editor: &warpui::ViewHandle<crate::workspace::InputEditor>| {
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_main_axis_size(MainAxisSize::Min)
                .with_spacing(7.0)
                .with_child(text(label, 13.0, theme.main_text()))
                .with_child(shared_input(
                    theme,
                    editor,
                    SharedInputOpts {
                        height: Some(32.0),
                        ..Default::default()
                    },
                ))
                .with_child(text(hint, 11.5, theme.sub_text()))
                .finish()
        };
    let divider = || {
        Container::new(
            ConstrainedBox::new(warpui::elements::Empty::new().finish())
                .with_height(1.0)
                .finish(),
        )
        .with_background_color(theme.border())
        .finish()
    };
    let header = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(agent_image(selected, theme))
        .with_child(text(selected.label(), 15.0, theme.main_text()))
        .finish();
    let mut form = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(20.0)
        .with_child(header)
        .with_child(divider());
    if selected == PromptAgent::Dragent {
        form = form.with_child(text(
            &crate::i18n::translate("settings.agent-commands.dragent-note", "Dragent runs in the app and does not use a terminal launch command."),
            11.5,
            theme.sub_text(),
        ));
    } else {
        form = form
            .with_child(field(
                &crate::i18n::translate("settings.agent-commands.launch-command", "Launch command"),
                &crate::i18n::translate("settings.agent-commands.launch-command-hint", "Used when opening the agent without an initial prompt."),
                &view.agent_base_editor,
            ))
            .with_child(field(
                &crate::i18n::translate("settings.agent-commands.prompt-command", "Command with prompt"),
                &crate::i18n::translate("settings.agent-commands.prompt-command-hint", "Receives your initial prompt. Leave empty to use the launch command."),
                &view.agent_command_editor,
            ))
            .with_child(field(
                &crate::i18n::translate("settings.agent-commands.prompt-suffix", "Prompt suffix · optional"),
                &crate::i18n::translate("settings.agent-commands.prompt-suffix-hint", "Flags or a follow-up shell command. Applied to prompt launches only."),
                &view.agent_suffix_editor,
            ))
            .with_child(
                Flex::row()
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
                    .with_spacing(crate::settings::widgets::ROW_CONTROL_GAP)
                    .with_child(
                        Shrinkable::new(
                            1.0,
                            Flex::column()
                                .with_main_axis_size(MainAxisSize::Min)
                                .with_cross_axis_alignment(CrossAxisAlignment::Start)
                                .with_spacing(4.0)
                                .with_child(text(&crate::i18n::translate("settings.agent-commands.prompt-delivery", "Prompt delivery"), 13.0, theme.main_text()))
                                .with_child(text(
                                    &crate::i18n::translate("settings.agent-commands.prompt-delivery-hint", "How the agent receives your prompt."),
                                    11.0,
                                    theme.sub_text(),
                                ))
                                .finish(),
                        )
                        .finish(),
                    )
                    .with_child(segmented_control(
                        theme,
                        ui,
                        id,
                        vec![
                            SegmentOption {
                                label: crate::i18n::translate("settings.agent-commands.argument", "Argument").into(),
                                selected: !config.prompt_stdin,
                                hover: view.hover("agent-argv"),
                                action: SettingsAction::SetAgentPromptStdin(false),
                            },
                            SegmentOption {
                                label: crate::i18n::translate("settings.agent-commands.stdin", "Standard input").into(),
                                selected: config.prompt_stdin,
                                hover: view.hover("agent-stdin"),
                                action: SettingsAction::SetAgentPromptStdin(true),
                            },
                        ],
                    ))
                    .finish(),
            )
            .with_child(divider())
            .with_child(
                Flex::row()
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
                    .with_spacing(12.0)
                    .with_child(secondary_button(
                        theme,
                        ui,
                        id,
                        view.hover("agent-reset"),
                        &crate::i18n::translate("settings.agent-commands.reset", "Reset to defaults"),
                        SettingsAction::ResetAgentCommand,
                    ))
                    .with_child(primary_button(
                        theme,
                        ui,
                        id,
                        view.hover("agent-save"),
                        &crate::i18n::translate("settings.workflow.save-changes", "Save changes"),
                        SettingsAction::SaveAgentCommand,
                    ))
                    .finish(),
            );
    }
    if let Some(status) = &view.agent_command_status {
        form = form.with_child(text(status, 11.0, theme.sub_text()));
    }
    // The list stays while the agent's commands are beside it, in the same
    // column as every other page.
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(page_header(
            theme,
            ui,
            &crate::i18n::translate("settings.nav.commands", "Commands"),
            &crate::i18n::translate("settings.agent-commands.hint", "Customize how this agent opens in your workspace."),
        ))
        .with_child(
            Expanded::new(
                1.0,
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_spacing(16.0)
                    .with_child(ConstrainedBox::new(list).with_width(AGENT_LIST_WIDTH).finish())
                    .with_child(
                        Expanded::new(
                            1.0,
                            Flex::column()
                                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                                .with_child(crate::settings::widgets_rows::settings_card(theme, form.finish()))
                                .finish(),
                        )
                        .finish(),
                    )
                    .finish(),
            )
            .finish(),
        )
        .finish()
}

/// The agent list beside an agent's commands.
const AGENT_LIST_WIDTH: f32 = 232.0;

pub fn render_version_control(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    use crate::settings::{BranchPrefix, DiffView, JiraCasing, ScGroupOrder, ScViewMode};
    let ui = view.ui_font;
    let id = view.view_id;
    let git = &view.app_settings.git;

    // ── Branches ────────────────────────────────────────────────────────────
    let prefix_control: Box<dyn warpui::elements::Element> =
        if git.branch_prefix == BranchPrefix::Custom {
            match &view.git_prefix_custom_editor {
                Some(editor) => row_field(theme, editor),
                None => secondary_button(
                    theme,
                    ui,
                    id,
                    view.hover("git_prefix_edit"),
                    &crate::i18n::translate("settings.version-control.set-prefix", "Set…"),
                    SettingsAction::TogglePicker("git_prefix_custom".to_string()),
                ),
            }
        } else {
            crate::settings::widgets::note_text(git.prefix_string(), ui)
                .with_color(theme.sub_text())
                .finish()
        };
    let branch_card = card_rows(
        theme,
        vec![
            toggle_row(
                theme,
                ui,
                id,
                view.hover("git_auto_rename"),
                &crate::i18n::translate("settings.version-control.auto-rename", "Auto-rename branch from work"),
                Some(&crate::i18n::translate("settings.version-control.auto-rename-desc", "Derive the worktree branch name from the task title.")),
                git.auto_rename_branch,
                SettingsAction::ToggleAutoRenameBranch,
            ),
            setting_row(
                theme,
                ui,
                &crate::i18n::translate("settings.version-control.branch-prefix", "Branch prefix"),
                Some(&crate::i18n::translate("settings.version-control.branch-prefix-desc", "Prefix for generated branches: your git username, a custom word, or none.")),
                segmented_control(
                    theme,
                    ui,
                    id,
                    vec![
                        SegmentOption {
                            label: crate::i18n::translate("settings.version-control.git-username", "Git username").into(),
                            selected: git.branch_prefix == BranchPrefix::GitUsername,
                            hover: view.hover("git_prefix_user"),
                            action: SettingsAction::SelectBranchPrefix(BranchPrefix::GitUsername),
                        },
                        SegmentOption {
                            label: crate::i18n::translate("settings.version-control.custom", "Custom").into(),
                            selected: git.branch_prefix == BranchPrefix::Custom,
                            hover: view.hover("git_prefix_custom"),
                            action: SettingsAction::SelectBranchPrefix(BranchPrefix::Custom),
                        },
                        SegmentOption {
                            label: crate::i18n::translate("settings.version-control.none", "None").into(),
                            selected: git.branch_prefix == BranchPrefix::None,
                            hover: view.hover("git_prefix_none"),
                            action: SettingsAction::SelectBranchPrefix(BranchPrefix::None),
                        },
                    ],
                ),
            ),
            setting_row(
                theme,
                ui,
                &crate::i18n::translate("settings.version-control.custom-prefix", "Custom prefix"),
                Some(&crate::i18n::translate("settings.version-control.custom-prefix-desc", "Used when Branch prefix is Custom (e.g. team → team/my-branch).")),
                prefix_control,
            ),
            setting_row(
                theme,
                ui,
                &crate::i18n::translate("settings.version-control.jira-casing", "Jira issue key casing"),
                Some(&crate::i18n::translate("settings.version-control.jira-casing-desc", "How issue keys render in branch names and titles.")),
                segmented_control(
                    theme,
                    ui,
                    id,
                    vec![
                        SegmentOption {
                            label: crate::i18n::translate("settings.version-control.upper", "UPPER").into(),
                            selected: git.jira_casing == JiraCasing::Upper,
                            hover: view.hover("git_jira_upper"),
                            action: SettingsAction::SelectJiraCasing(JiraCasing::Upper),
                        },
                        SegmentOption {
                            label: crate::i18n::translate("settings.version-control.lower", "lower").into(),
                            selected: git.jira_casing == JiraCasing::Lower,
                            hover: view.hover("git_jira_lower"),
                            action: SettingsAction::SelectJiraCasing(JiraCasing::Lower),
                        },
                        SegmentOption {
                            label: crate::i18n::translate("settings.version-control.as-is", "As-is").into(),
                            selected: git.jira_casing == JiraCasing::Preserve,
                            hover: view.hover("git_jira_keep"),
                            action: SettingsAction::SelectJiraCasing(JiraCasing::Preserve),
                        },
                    ],
                ),
            ),
        ],
    );

    // ── Diffs ───────────────────────────────────────────────────────────────
    let diff_card = card_rows(
        theme,
        vec![
            setting_row(
                theme,
                ui,
                &crate::i18n::translate("settings.version-control.diff-layout", "Diff layout"),
                Some(&crate::i18n::translate("settings.version-control.diff-layout-desc", "Default diff rendering: unified inline or side-by-side.")),
                segmented_control(
                    theme,
                    ui,
                    id,
                    vec![
                        SegmentOption {
                            label: crate::i18n::translate("settings.version-control.inline", "Inline").into(),
                            selected: git.diff_view == DiffView::Inline,
                            hover: view.hover("git_diff_inline"),
                            action: SettingsAction::SelectDiffView(DiffView::Inline),
                        },
                        SegmentOption {
                            label: crate::i18n::translate("settings.version-control.side-by-side", "Side-by-side").into(),
                            selected: git.diff_view == DiffView::SideBySide,
                            hover: view.hover("git_diff_side"),
                            action: SettingsAction::SelectDiffView(DiffView::SideBySide),
                        },
                    ],
                ),
            ),
            toggle_row(
                theme,
                ui,
                id,
                view.hover("git_diff_wrap"),
                &crate::i18n::translate("settings.version-control.wrap-diffs", "Word wrap diffs"),
                Some(&crate::i18n::translate("settings.version-control.wrap-diffs-desc", "Soft-wrap long diff lines instead of horizontal scrolling.")),
                git.diff_word_wrap,
                SettingsAction::ToggleDiffWordWrap,
            ),
            toggle_row(
                theme,
                ui,
                id,
                view.hover("git_diff_ws"),
                &crate::i18n::translate("settings.version-control.whitespace-diffs", "Show whitespace in diffs"),
                Some(&crate::i18n::translate("settings.version-control.whitespace-diffs-desc", "Render spaces/tabs visibly inside diff hunks.")),
                git.diff_show_whitespace,
                SettingsAction::ToggleDiffShowWhitespace,
            ),
            toggle_row(
                theme,
                ui,
                id,
                view.hover("git_diff_collapse"),
                &crate::i18n::translate("settings.version-control.collapse", "Collapse unchanged regions"),
                Some(&crate::i18n::translate("settings.version-control.collapse-desc", "Fold large unchanged gaps between hunks.")),
                git.diff_collapse_unchanged,
                SettingsAction::ToggleDiffCollapseUnchanged,
            ),
        ],
    );

    // ── Source-control view ─────────────────────────────────────────────────
    let group_items = [
        ScGroupOrder::Status,
        ScGroupOrder::Path,
        ScGroupOrder::FileType,
    ]
    .into_iter()
    .map(|order| {
        let label = order.label().to_string();
        let hover_key = format!("git_group_{label}");
        let selected = git.sc_group_order == order;
        crate::settings::widgets::SelectItem {
            label,
            selected,
            enabled: true,
            hover: view.hover(&hover_key),
            action: SettingsAction::SelectScGroupOrder(order),
        }
    })
    .collect::<Vec<_>>();
    let sc_card = card_rows(
        theme,
        vec![
            setting_row(
                theme,
                ui,
                &crate::i18n::translate("settings.version-control.sc-layout", "Source-control layout"),
                Some(&crate::i18n::translate("settings.version-control.sc-layout-desc", "How changed files list in the Source Control panel.")),
                segmented_control(
                    theme,
                    ui,
                    id,
                    vec![
                        SegmentOption {
                            label: crate::i18n::translate("settings.version-control.list", "List").into(),
                            selected: git.sc_view_mode == ScViewMode::List,
                            hover: view.hover("git_sc_list"),
                            action: SettingsAction::SelectScViewMode(ScViewMode::List),
                        },
                        SegmentOption {
                            label: crate::i18n::translate("settings.version-control.tree", "Tree").into(),
                            selected: git.sc_view_mode == ScViewMode::Tree,
                            hover: view.hover("git_sc_tree"),
                            action: SettingsAction::SelectScViewMode(ScViewMode::Tree),
                        },
                    ],
                ),
            ),
            setting_row(
                theme,
                ui,
                &crate::i18n::translate("settings.version-control.group-by", "Group changes by"),
                Some(&crate::i18n::translate("settings.version-control.group-by-desc", "Ordering of groups in the Source Control panel.")),
                select_control(
                    theme,
                    ui,
                    id,
                    view.hover("git_group_btn"),
                    git.sc_group_order.label(),
                    170.0,
                    view.picker_open("git_group"),
                    SettingsAction::TogglePicker("git_group".to_string()),
                    group_items,
                ),
            ),
            toggle_row(
                theme,
                ui,
                id,
                view.hover("git_compare_upstream"),
                &crate::i18n::translate("settings.version-control.compare-upstream", "Compare against upstream"),
                Some(&crate::i18n::translate("settings.version-control.compare-upstream-desc", "Show ahead/behind against the upstream branch in Source Control.")),
                git.sc_compare_upstream,
                SettingsAction::ToggleScCompareUpstream,
            ),
        ],
    );

    // ── Git behavior ────────────────────────────────────────────────────────
    let mut pr_rows: Vec<Box<dyn warpui::elements::Element>> = git
        .pr_bot_overrides
        .iter()
        .enumerate()
        .map(|(i, bot)| {
            setting_row(
                theme,
                ui,
                bot,
                Some(&crate::i18n::translate("settings.version-control.pr-bot-desc", "PR author treated as a bot (skips review requests).")),
                danger_button(
                    theme,
                    ui,
                    id,
                    view.hover(&format!("git_pr_remove_{i}")),
                    &crate::i18n::translate("settings.version-control.remove-pr-bot", "Remove"),
                    SettingsAction::RemovePrBotOverride(i),
                ),
            )
        })
        .collect();
    let pr_add: Box<dyn warpui::elements::Element> = match &view.pr_bot_draft_editor {
        Some(editor) => row_control(
            Flex::row()
                .with_spacing(8.0)
                .with_child(
                    Shrinkable::new(
                        1.0,
                        crate::shared_input::shared_input(
                            theme,
                            editor,
                            crate::shared_input::SharedInputOpts::default(),
                        ),
                    )
                    .finish(),
                )
                .with_child(secondary_button(
                    theme,
                    ui,
                    id,
                    view.hover("git_pr_add"),
                    &crate::i18n::translate("settings.version-control.add-app-short", "Add"),
                    SettingsAction::AddPrBotOverride,
                ))
                .finish(),
        ),
        None => secondary_button(
            theme,
            ui,
            id,
            view.hover("git_pr_add"),
            &crate::i18n::translate("settings.version-control.add-bot", "Add bot"),
            SettingsAction::AddPrBotOverride,
        ),
    };
    let mut open_rows: Vec<Box<dyn warpui::elements::Element>> = git
        .open_in_apps
        .iter()
        .enumerate()
        .map(|(i, app)| {
            setting_row(
                theme,
                ui,
                app,
                Some(&crate::i18n::translate("settings.version-control.open-in-desc", "External app in the Open-in menu.")),
                danger_button(
                    theme,
                    ui,
                    id,
                    view.hover(&format!("git_open_remove_{i}")),
                    &crate::i18n::translate("settings.version-control.remove-app", "Remove"),
                    SettingsAction::RemoveOpenInApp(i),
                ),
            )
        })
        .collect();
    let open_add: Box<dyn warpui::elements::Element> = match &view.open_in_draft_editor {
        Some(editor) => row_control(
            Flex::row()
                .with_spacing(8.0)
                .with_child(
                    Shrinkable::new(
                        1.0,
                        crate::shared_input::shared_input(
                            theme,
                            editor,
                            crate::shared_input::SharedInputOpts::default(),
                        ),
                    )
                    .finish(),
                )
                .with_child(secondary_button(
                    theme,
                    ui,
                    id,
                    view.hover("git_open_add"),
                    &crate::i18n::translate("settings.version-control.add-pr-bot-short", "Add"),
                    SettingsAction::AddOpenInApp,
                ))
                .finish(),
        ),
        None => secondary_button(
            theme,
            ui,
            id,
            view.hover("git_open_add"),
            &crate::i18n::translate("settings.version-control.add-app", "Add app"),
            SettingsAction::AddOpenInApp,
        ),
    };
    let mut behavior_rows = vec![
        toggle_row(
            theme,
            ui,
            id,
            view.hover("git_follow_symlinks"),
            &crate::i18n::translate("settings.version-control.follow-symlinks", "Follow symlinked directories"),
            Some(&crate::i18n::translate("settings.version-control.follow-symlinks-desc", "Follow symlinks when scanning the repo (like dragent_index walk).")),
            git.follow_symlinks,
            SettingsAction::ToggleFollowSymlinks,
        ),
        toggle_row(
            theme,
            ui,
            id,
            view.hover("git_show_ignored"),
            &crate::i18n::translate("settings.version-control.show-ignored", "Show git-ignored files"),
            Some(
                &crate::i18n::translate("settings.version-control.show-ignored-desc", "List ignored files in Source Control (dimmed). Backed by git ls-files --ignored."),
            ),
            git.show_ignored,
            SettingsAction::ToggleShowIgnored,
        ),
        toggle_row(
            theme,
            ui,
            id,
            view.hover("git_commit_ai"),
            &crate::i18n::translate("settings.version-control.commit-ai", "Commit-message AI"),
            Some(&crate::i18n::translate("settings.version-control.commit-ai-desc", "Enable the Generate button for AI commit messages in Source Control.")),
            git.commit_ai_enabled,
            SettingsAction::ToggleCommitAi,
        ),
        #[cfg(not(target_family = "wasm"))]
        super::commit_agent::render_row(view, theme),
    ];
    behavior_rows.push(setting_row(
        theme,
        ui,
        &crate::i18n::translate("settings.version-control.pr-bots", "PR bot authors"),
        Some(&crate::i18n::translate("settings.version-control.pr-bots-desc", "Authors treated as bots, e.g. renovate[bot], dependabot[bot].")),
        pr_add,
    ));
    behavior_rows.extend(pr_rows);
    behavior_rows.push(setting_row(
        theme,
        ui,
        &crate::i18n::translate("settings.version-control.open-in", "Open-in applications"),
        Some(&crate::i18n::translate("settings.version-control.open-in-desc-plural", "External editors in the Open-in menu. First app is the default.")),
        open_add,
    ));
    behavior_rows.extend(open_rows);
    let behavior_card = card_rows(theme, behavior_rows);

    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_child(page_header(
            theme,
            ui,
            &crate::i18n::translate("settings.version-control.title", "Version Control"),
            &crate::i18n::translate("settings.version-control.subtitle", "Git defaults: branch prefixes, commit templates, and worktree locations."),
        ))
        .with_child(first_group_label(theme, ui, &crate::i18n::translate("settings.version-control.branches", "Branches")))
        .with_child(branch_card)
        .with_child(group_label(theme, ui, &crate::i18n::translate("settings.version-control.diffs", "Diffs")))
        .with_child(diff_card)
        .with_child(group_label(theme, ui, &crate::i18n::translate("settings.version-control.sc-view", "Source-control view")))
        .with_child(sc_card)
        .with_child(group_label(theme, ui, &crate::i18n::translate("settings.version-control.behavior", "Git behavior")))
        .with_child(behavior_card)
        .finish()
}
