mod action;
mod action_enums;
pub(crate) mod provider_sign_in;
mod sign_in_words;
#[cfg(not(target_family = "wasm"))]
mod offered_agents;
pub(crate) mod prompt_picks;
mod team_cleanup;
pub use provider_sign_in::SignInRequest;
mod action_agent;
mod action_agents;
mod action_editor;
mod action_explorer;
mod action_menus;
mod action_projects;
mod action_review_git;
mod action_settings;
mod action_shaping;
mod action_sharing;
mod action_tabs;
mod action_terminal;
mod action_workspace_tabs;
mod agent_definition;
mod agent_launch_picker;
pub(crate) mod ambient_background;
pub(crate) mod prompt_marks;
pub(crate) mod canonical_memo;
mod chrome_frame;
mod slide_panel;
pub(crate) use agent_launch_picker::{
    arranged_models, effort_stop_label, picker_effort_at, PickerAccount,
};
mod agent_rail;
mod agent_resources;
pub(crate) mod agent_sleep;
mod agents_panel;
mod app_rail;
#[cfg(not(target_family = "wasm"))]
mod agent_set_up;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod agent_updates;
mod app_update;
mod auth_modals;
#[cfg(not(target_family = "wasm"))]
mod automation_runs;
mod bindings;
mod browser_design;
mod browser_ownership;
mod browser_tabs;
mod build_finish;
#[cfg(not(target_family = "wasm"))]
mod chat_copies;
#[cfg(not(target_family = "wasm"))]
mod chat_moves;
mod chat_start;
pub(crate) mod chat_list;
mod chat_projects;
mod ask_others;
mod chat_session;
mod chat_tabs;
pub use chat_list::ChatListAction;
#[cfg(not(target_family = "wasm"))]
pub(crate) use chat_tabs::{open_shared_chat, ChatTabAction};
#[cfg(not(target_family = "wasm"))]
mod chat_workers;
mod chrome_inset;
mod composer_input;
#[cfg(test)]
mod composer_input_tests;
mod content_header;
mod coordination_principal;
mod copy_picture;
#[cfg(not(target_family = "wasm"))]
mod snap;
mod docked_terminal;
pub(crate) mod documents_entries;
mod documents_ignore;
mod documents_imports;
mod documents_io;
mod editor_palette;
pub(crate) mod editor_render;
mod feedback;
#[cfg(not(target_family = "wasm"))]
mod linked_issue;
mod theme_sync;
pub(crate) use editor_render::highlighted_source;
#[cfg(not(target_family = "wasm"))]
mod cli_requests;
#[cfg(not(target_family = "wasm"))]
mod page_preview;
#[cfg(not(target_family = "wasm"))]
mod companion_starts;
mod companion_tabs;
#[cfg(not(target_family = "wasm"))]
mod computer_tools;
pub(crate) mod desktop_catalog;
mod diff_comments;
pub(crate) mod line_comments;
#[cfg(all(test, not(target_family = "wasm")))]
mod line_comments_tests;
pub(crate) mod editor_tabs;
mod error_notices;
pub(crate) use error_notices::ErrorNotice;
mod exec_view_attention;
mod exec_view_cards;
mod exec_view_main;
mod exec_view_tasks;
mod execution_delivery;
mod execution_workspace;
pub mod git_graph;
pub mod git_status_bar;
mod header;
mod header_menus;
#[cfg(not(target_family = "wasm"))]
mod header_usage;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod listening_ports;
mod nav;
mod nav_history;
#[cfg(not(target_family = "wasm"))]
mod past_chats;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod past_sessions;
#[cfg(not(target_family = "wasm"))]
mod snoozed;
mod rail_usage_card;
pub(crate) mod spread_row;
pub(crate) mod usage_ring;
pub(crate) mod usage_words;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod remote_ports;
mod status_awake;
#[cfg(not(target_family = "wasm"))]
mod status_disk;
#[cfg(not(target_family = "wasm"))]
mod status_load;
#[cfg(not(target_family = "wasm"))]
mod status_updates;
pub(crate) use header::render_dev_badge;
pub(crate) use header_menus::{attention_menu_overlay, render_attention_bell, AutomationNotice};
pub(crate) mod host_mirror;
mod host_tabs;
pub(crate) mod ide_chrome;
pub(crate) mod home;
pub(crate) mod input_editor;
mod language_nav;
pub(crate) mod language_services_prompt;
pub(crate) mod language_services_tray;
pub(crate) mod launch_env_cache;
pub(crate) mod left_panel;
mod machine_sidebar;
pub mod multi_diff_editor;
mod open_in_owner;
pub(crate) mod open_named;
mod outside_files;
#[cfg(all(test, not(target_family = "wasm")))]
mod open_in_owner_tests;
mod org_menu;
pub(crate) use chat_start::can_chat;
pub(crate) use org_menu::render_demo_org_footer;
mod overlays_sharing;
mod pane;
mod pane_layout;
pub(crate) mod coordination_row;
pub(crate) mod panel_coordination;
pub(crate) use app_rail::{
    app_rail_preview, home_terminal_preview, window_screens_preview, RailPreviewMenu,
    WindowPreviewScreen,
};
#[cfg_attr(target_family = "wasm", allow(unused_imports))]
pub(crate) use app_rail::{
    app_rail_preview_with, rail_tooltip_beside, RailUpdate, UPDATE_TAG as RAIL_UPDATE_TAG,
};
#[cfg_attr(target_family = "wasm", allow(unused_imports))]
pub(crate) use app_update::{render_update_notice, UpdateNotice};
pub(crate) use environment_panel::preview as environment_panel_preview;
pub(crate) use header_usage::usage_popover_preview;
pub(crate) use panel_coordination::preview as panel_coordination_preview;
pub(crate) use panel_tabs::hover_card_preview;
pub(crate) use panel_tabs::project_menus_preview;
pub(crate) use rail_usage_card::{usage_card_long_preview, usage_card_preview};
mod package_scripts;
pub(crate) mod panel_nav;
mod panel_nav_rows;
mod panel_tabs;
mod panel_tabs_preview;
pub mod persistence;
mod ports_bar;
pub mod prewarm;
mod principal_normalize;
mod principal_stream;
mod principal_text;
mod principal_tools;
mod principal_types;
mod principal_validate;
mod project_context;
mod project_data;
pub(crate) mod project_documents;
pub(crate) mod project_icons;
pub(crate) mod project_links;
pub(crate) mod project_naming;
mod settings_projects;
mod worktree_recovery;
#[cfg(not(target_family = "wasm"))]
pub(crate) use computer_tools::render_computer_preview;
#[cfg(not(target_family = "wasm"))]
mod cli_workers;
#[cfg(test)]
mod import_worktree_tests;
#[cfg(test)]
mod dock_fit_tests;
#[cfg(test)]
mod editor_tools_tests;
#[cfg(test)]
mod full_screen_offer_tests;
#[cfg(test)]
mod installs_tests;
#[cfg(test)]
mod hint_language_tests;
#[cfg(test)]
mod language_services_prompt_tests;
#[cfg(test)]
mod pane_focus_tests;
#[cfg(not(target_family = "wasm"))]
mod dock_panes;
#[cfg(not(target_family = "wasm"))]
mod editor_tools;
#[cfg(not(target_family = "wasm"))]
pub(crate) mod open_now;
#[cfg(not(target_family = "wasm"))]
mod pane_tools;
#[cfg(all(test, unix))]
mod popup_terminal_tests;
#[cfg(test)]
mod project_action_tests;
#[cfg(not(target_family = "wasm"))]
pub(crate) use cli_workers::{installed_agents, remember_installed_agents};
mod prompt_effort;
pub(crate) mod project_prompt;
pub(crate) use project_prompt::render_embedded_terminal_modal;
#[cfg(not(target_family = "wasm"))]
pub(crate) use project_prompt::render_review_setup;
pub mod project_sidebar;
mod project_start;
pub(crate) use project_start::{render as render_project_start, ProjectStartProps};
#[cfg(not(target_family = "wasm"))]
pub(crate) use project_start::{render_with as project_start_preview, StartMachine};
#[cfg(not(target_family = "wasm"))]
mod kanban_page;
pub(crate) mod project_workspace_creation;
mod naming;
mod render_editor;
mod render_layout;
mod render_overlays;
mod render_picker;
mod render_sheets;
mod tasks_host;
#[cfg(not(target_family = "wasm"))]
mod team_automation;
pub(crate) mod team_place;
mod team_prompt;
#[cfg(not(target_family = "wasm"))]
mod teams_page;
#[cfg(not(target_family = "wasm"))]
mod dragent_sign_in;
pub(crate) use render_picker::render_header_new_tab_menu;
pub(crate) use tasks_host::origin_url;
mod action_creation_repos;
mod action_workspace_repos;
pub(crate) mod add_project;
pub(crate) mod creation_repos;
mod dock_browsers;
mod documents_remote;
pub(crate) mod environment_card;
mod environment_float;
mod environment_team;
pub(crate) mod environment_panel;
pub(crate) mod local_servers;
mod publish_dialog;
pub(crate) mod remote_banner;
pub(crate) mod installs;
mod full_screen_offer;
#[cfg(not(target_family = "wasm"))]
mod install_rows;
pub(crate) mod remote_project;
pub(crate) mod review_pr_service;
mod review_tabs;
#[cfg(test)]
mod review_tabs_tests;
mod changes_repositories;
#[cfg(test)]
mod changes_repositories_tests;
mod review_workspace;
mod search_palette;
pub(crate) mod search_palette_view;
pub(crate) mod search_panel;
mod shape_build;
mod shape_parse;
mod shape_principal;
mod shape_view_composer;
mod shape_view_edit;
mod shape_view_nav;
mod shape_view_plan;
mod shape_view_roles;
mod shape_workspace;
mod shaping_edit;
mod shaping_turn;
mod shaping_voice;
pub(crate) mod share_sheet;
mod sidebar;
pub(crate) mod dock_fit;
mod document_actions;
pub(crate) mod sidebar_cards_width;
pub(crate) mod sidebar_order;
pub mod smart_indent;
mod split_tab_header;
pub(crate) mod ssh;
mod surface_changes;
mod surface_composer;
mod surface_header;
mod surface_plan;
mod surface_text;
mod tabs_git;
mod tabs_panes;
pub(crate) mod task_detail;
pub(crate) mod task_folder;
mod title;
pub(crate) mod tour;
pub(crate) mod workspace_move;
pub(crate) mod workspace_repos;
pub(crate) use title::{window_title, window_title_for};
mod trust_prompt;
pub(crate) mod trust_store;
mod view;
mod view_actions;
mod view_attention;
mod view_build;
mod view_documents;
mod view_events;
mod view_exec_control;
mod view_exec_launch;
mod view_explorer;
mod view_language;
mod view_overlays;
mod view_persistence;
mod view_principal;
mod view_projects;
mod view_render;
mod view_render_agentic;
mod view_render_chrome;
mod view_session;
mod view_shaping;
mod view_state;
mod view_tabs;
mod view_tool_exec;
mod viewer_bar;
mod work_canvas;
mod work_item_surface;
mod work_journey;
mod worker_tools;
pub(crate) mod agent_now;
pub(crate) mod work_stage;
pub(crate) mod workspace_activity;
pub(crate) mod workspace_setup;
mod workspace_tab;
mod workspace_tab_strip;
pub(crate) mod worktree_status;

pub(crate) use sidebar::tab_color_options;
pub use sidebar::SidebarFocus;

#[cfg(not(target_family = "wasm"))]
pub(crate) use action::PromptMenu;
pub use action::{
    DropSide, LanguageNavigationKind, PaneDropZone, ProjectFolderIntent, PromptAgent,
    ShapePlanTaskMove, ShapeRecordEditTarget, WorkItemView, WorkspaceAction,
};
pub(crate) use action_projects::{
    agent_command_config, default_agent_command_config, detect_prompt_agents,
    prompt_agent_interactive_command, prompt_agent_launch_command,
};
#[cfg(not(target_family = "wasm"))]
pub(crate) use agent_definition::stage_custom_recovery;
pub(crate) use agent_definition::{
    all_definitions, builtin_image_for_cli, builtin_image_for_id, custom_id, definition_by_cli,
    definition_by_id, detect_custom_agents, is_custom_id, AgentDefinition, AgentImage,
    CustomAgentDefinition,
};
pub use chrome_inset::sync_native_window_chrome;
pub use input_editor::*;
pub(crate) use pane_layout::{
    PaneId, PaneLayout, SplitDirection, SplitId, SplitSide, EDITOR_PANE_ID, MIN_PANE_HEIGHT,
    MIN_PANE_WIDTH,
};
#[cfg(not(target_family = "wasm"))]
pub(crate) use project_links::{LinkKind, PromptLink};
pub(crate) use project_prompt::{
    agent_chip, agent_image, labelled_agent_chip, render_agent_menu, render_branch_menu,
    agent_menu_acts_with, AgentMenuProps, BranchMenuProps,
};
#[cfg(not(target_family = "wasm"))]
pub(crate) use project_prompt::{
    agent_image as prompt_agent_image, menu_caption as prompt_menu_caption,
    menu_list as prompt_menu_list, prompt_box, render as render_demo_project_prompt,
    render_prompt_menu, CreationReposMenu, ProjectPromptProps,
};
pub(crate) use project_prompt::{
    agent_search_field as picker_search, menu_caption as picker_caption, menu_card as picker_card,
    menu_list as picker_list, menu_row as picker_row,
};
pub(crate) use project_prompt::{
    agent_target_chip, agent_target_image, default_agent_target, remember_agent_target,
    render_agent_target_menu, visible_agent_targets, AgentTarget, AgentTargetMenuProps,
};
pub(crate) use panel_nav::project_badge;
pub use title::DEFAULT_SESSION_TITLE;
pub use view::{PaneTab, WorkspaceView};
pub(crate) use workspace_tab::WorkspaceTab;

pub fn register_bindings(ctx: &mut warpui::AppContext) {
    bindings::register(ctx);
    ctx.add_global_action(
        dragent_viewer::terminal::render::markdown_code::COPY_ACTION,
        |text: &String, ctx: &mut warpui::AppContext| {
            ctx.clipboard()
                .write(warpui::clipboard::ClipboardContent::plain_text(text.clone()));
        },
    );
    copy_picture::register(ctx);
    #[cfg(not(target_family = "wasm"))]
    snap::register(ctx);
}

pub(crate) use bindings::shortcut_label;

/// Re-apply shortcut overrides to the live keymap (rebind/reset without a
/// restart). Safe to call on every `AppSettingsChanged`.
pub fn sync_shortcut_bindings(ctx: &mut warpui::AppContext) {
    bindings::apply_shortcut_overrides(ctx);
    #[cfg(not(target_family = "wasm"))]
    snap::sync_shortcut(ctx);
}

#[cfg(not(target_family = "wasm"))]
mod pull_requests_page;
