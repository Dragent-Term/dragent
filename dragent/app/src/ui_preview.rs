//! A window that draws chosen screens with sample data and saves each as a
//! PNG, so UI work can be looked at without running Dragent itself: no
//! sign-in, no keychain, no workspaces, nothing written but the images.
//!
//! `cargo run -p dragent --example ui_preview -- <folder>`

mod demo;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use warpui::elements::{
    Align, ChildAnchor, ClippedScrollStateHandle, ConstrainedBox, Container, Element,
    OffsetPositioning, ParentAnchor, ParentElement, ParentOffsetBounds, Stack, Text,
};
use warpui::fonts::{Cache as FontCache, FamilyId};
use warpui::geometry::vector::vec2f;
use warpui::platform::{CapturedFrame, WindowBounds};
use warpui::{
    AppContext, Entity, EntityId, ReadView, SingletonEntity, TypedActionView, UpdateView, View,
    ViewContext, ViewHandle, WindowId,
};
use warpui_core::elements::MouseStateHandle;

use crate::integrations::{Provider, Source, Status};
use crate::settings::integrations::IntegrationsState;
use crate::settings::pages::integrations::{dialog, page, Model};
use crate::settings::SettingsSection;
use crate::theme::Theme;
use crate::workspace::{InputEditor, InputMode, LinkKind, PromptAgent, PromptLink, PromptMenu};
use crate::workspace::{RailPreviewMenu, WindowPreviewScreen};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Scene {
    /// The navbar's notification badge and popover.
    NotificationBell {
        all_read: bool,
    },
    WorkspaceActivity {
        dark: bool,
    },
    CoordinationSidebar {
        dark: bool,
    },
    EnvironmentPanel {
        dark: bool,
    },
    /// The main window's tones in one named theme: rail, sidebar panel,
    /// a terminal pane with blocks, a card and an open menu.
    ThemeTones(&'static str),
    /// The rail's app update control in one state, with its tooltip, the
    /// Help menu's update row or a manual check's notice.
    AppUpdate {
        dark: bool,
        view: UpdatePreview,
    },
    /// The app rail beside the sidebar panel.
    AppRail {
        dark: bool,
        menu: RailPreviewMenu,
    },
    /// The whole window in a named theme, with real panes on the content
    /// surface: Home (terminal + editor + right sidebar), a browser pane,
    /// Settings or Automations.
    ThemedWindow {
        theme: &'static str,
        screen: demo::ThemedScreen,
    },
    /// The whole window: Home with the left panel, or a full-window screen.
    WindowScreens {
        dark: bool,
        screen: WindowPreviewScreen,
    },
    /// A start screen on its slow glow, in the whole window: Start with a
    /// project, or the New Workspace prompt.
    AmbientScreen {
        theme: &'static str,
        prompt: bool,
    },
    /// The search window over Home: nothing typed (recent items), a
    /// query with results, or one with none.
    SearchPalette {
        dark: bool,
        query: &'static str,
    },
    /// The editor's file tab strip: open, unsaved and idle tabs.
    EditorTabs {
        dark: bool,
    },
    /// A rail usage ring's hover card: Codex (one ring) or Claude (two
    /// rings, Details open).
    RailUsageCard {
        dark: bool,
        claude: bool,
    },
    /// The chat's effort slider at several levels.
    EffortSlider {
        dark: bool,
    },
    /// The provider-account sign-in dialog in one state.
    ProviderSignIn {
        dark: bool,
        state: SignInPreview,
    },
    /// A provider account's usage card: limits, or a sign-in note.
    AccountUsage {
        dark: bool,
        ok: bool,
    },
    /// The current sidebar, for the marketing site's Codex clip.
    MarketingSidebar,
    LanguageServers,
    HoverCard {
        dark: bool,
    },
    /// Project/workspace menus and the Pinned section (0, 1, 2).
    ProjectMenus {
        dark: bool,
        kind: u8,
    },
    /// The header usage popover on one agent's tab (0 Claude, 1 Codex, 2 OpenCode).
    UsagePopover(usize),
    AgentTranscript {
        narrow: bool,
        dark: bool,
    },
    PullRequests(usize),
    CommandTerminal {
        remote: bool,
    },
    /// A terminal pane a phone has sized, under its cover.
    PhoneCover {
        dark: bool,
        held: bool,
    },
    ReviewSetup,
    ComputerAsk {
        dark: bool,
    },
    OpenReviewWorkspace,
    Page {
        dark: bool,
    },
    Dialog(Provider),
    AddMenu,
    Results,
    NewTabMenu {
        dark: bool,
    },
    /// The Dev edition's header marker: the DEV badge beside a window title.
    DevBadge {
        dark: bool,
    },
    Teams {
        dark: bool,
    },
    /// The Tasks page with sample tasks.
    Tasks {
        dark: bool,
        board: bool,
        tracker: bool,
    },
    TeamsActivity,
    /// The coordination's Board; `adding` opens the new-task form.
    TeamsBoard {
        dark: bool,
        adding: bool,
    },
    /// The Board while the lead writes the plan (no tasks yet).
    TeamsPlanning,
    TeamsMessage,
    TeamsScrolled,
    TeamsNarrow,
    TeamsLeadStopped,
    TeamsLeadStarting,
    TeamsNoPlan,
    TeamsFinished,
    TeamsDelete,
    TeamsStoppedEarly,
    TeamsEmpty,
    TeamMenu,
    /// The creation prompt's agent picker: agents strip, models, and the
    /// account / effort / mode pane, with three accounts to choose from.
    AgentPicker {
        dark: bool,
    },
    LeadModelMenu,
    TaskModelMenu,
    /// The dev-only performance overlay card over a plain backdrop.
    PerfOverlay {
        dark: bool,
    },
    Demo(demo::DemoScene),
    CoordinationComposer {
        narrow: bool,
        solo: bool,
    },
    GitSetup {
        gitlab: bool,
        connected: bool,
        signing_in: bool,
    },
}

const SCENES: &[(&str, Scene)] = &[
    (
        "workspace_activity_dark",
        Scene::WorkspaceActivity { dark: true },
    ),
    (
        "workspace_activity_light",
        Scene::WorkspaceActivity { dark: false },
    ),
    ("marketing_sidebar", Scene::MarketingSidebar),
    (
        "theme_tones_gruvbox_dark",
        Scene::ThemeTones("gruvbox_dark"),
    ),
    ("theme_tones_github_dark", Scene::ThemeTones("github_dark")),
    ("theme_tones_ayu_dark", Scene::ThemeTones("ayu_dark")),
    (
        "theme_tones_gruvbox_light",
        Scene::ThemeTones("gruvbox_light"),
    ),
    ("theme_tones_light", Scene::ThemeTones("light")),
    (
        "app_update_downloading_dark",
        Scene::AppUpdate {
            dark: true,
            view: UpdatePreview::Downloading(Some(42)),
        },
    ),
    (
        "app_update_downloading_light",
        Scene::AppUpdate {
            dark: false,
            view: UpdatePreview::Downloading(Some(42)),
        },
    ),
    (
        "app_update_downloading_waiting_dark",
        Scene::AppUpdate {
            dark: true,
            view: UpdatePreview::Downloading(None),
        },
    ),
    (
        "app_update_downloading_waiting_light",
        Scene::AppUpdate {
            dark: false,
            view: UpdatePreview::Downloading(None),
        },
    ),
    (
        "app_update_ready_dark",
        Scene::AppUpdate {
            dark: true,
            view: UpdatePreview::Ready,
        },
    ),
    (
        "app_update_ready_light",
        Scene::AppUpdate {
            dark: false,
            view: UpdatePreview::Ready,
        },
    ),
    (
        "app_update_ready_help_menu_dark",
        Scene::AppUpdate {
            dark: true,
            view: UpdatePreview::ReadyHelpMenu,
        },
    ),
    (
        "app_update_ready_help_menu_light",
        Scene::AppUpdate {
            dark: false,
            view: UpdatePreview::ReadyHelpMenu,
        },
    ),
    (
        "app_update_installing_dark",
        Scene::AppUpdate {
            dark: true,
            view: UpdatePreview::Installing,
        },
    ),
    (
        "app_update_installing_light",
        Scene::AppUpdate {
            dark: false,
            view: UpdatePreview::Installing,
        },
    ),
    (
        "app_update_error_dark",
        Scene::AppUpdate {
            dark: true,
            view: UpdatePreview::Error,
        },
    ),
    (
        "app_update_error_light",
        Scene::AppUpdate {
            dark: false,
            view: UpdatePreview::Error,
        },
    ),
    (
        "app_update_updated_dark",
        Scene::AppUpdate {
            dark: true,
            view: UpdatePreview::Updated,
        },
    ),
    (
        "app_update_updated_light",
        Scene::AppUpdate {
            dark: false,
            view: UpdatePreview::Updated,
        },
    ),
    (
        "app_update_up_to_date_dark",
        Scene::AppUpdate {
            dark: true,
            view: UpdatePreview::UpToDate,
        },
    ),
    (
        "app_update_up_to_date_light",
        Scene::AppUpdate {
            dark: false,
            view: UpdatePreview::UpToDate,
        },
    ),
    (
        "app_update_check_failed_dark",
        Scene::AppUpdate {
            dark: true,
            view: UpdatePreview::CheckFailed,
        },
    ),
    (
        "app_update_check_failed_light",
        Scene::AppUpdate {
            dark: false,
            view: UpdatePreview::CheckFailed,
        },
    ),
    (
        "app_update_offline_dark",
        Scene::AppUpdate {
            dark: true,
            view: UpdatePreview::Offline,
        },
    ),
    (
        "app_update_offline_light",
        Scene::AppUpdate {
            dark: false,
            view: UpdatePreview::Offline,
        },
    ),
    (
        "app_rail_dark",
        Scene::AppRail {
            dark: true,
            menu: RailPreviewMenu::None,
        },
    ),
    (
        "app_rail_light",
        Scene::AppRail {
            dark: false,
            menu: RailPreviewMenu::None,
        },
    ),
    (
        "app_rail_account_menu_dark",
        Scene::AppRail {
            dark: true,
            menu: RailPreviewMenu::Account,
        },
    ),
    (
        "app_rail_account_menu_light",
        Scene::AppRail {
            dark: false,
            menu: RailPreviewMenu::Account,
        },
    ),
    (
        "app_rail_signed_out_menu_dark",
        Scene::AppRail {
            dark: true,
            menu: RailPreviewMenu::AccountSignedOut,
        },
    ),
    (
        "app_rail_signed_out_menu_light",
        Scene::AppRail {
            dark: false,
            menu: RailPreviewMenu::AccountSignedOut,
        },
    ),
    (
        "app_rail_help_menu_dark",
        Scene::AppRail {
            dark: true,
            menu: RailPreviewMenu::Help,
        },
    ),
    (
        "app_rail_help_menu_light",
        Scene::AppRail {
            dark: false,
            menu: RailPreviewMenu::Help,
        },
    ),
    (
        "dark_panes_gruvbox_dark_home",
        Scene::ThemedWindow {
            theme: "gruvbox_dark",
            screen: demo::ThemedScreen::Home,
        },
    ),
    (
        "dark_panes_gruvbox_dark_browser",
        Scene::ThemedWindow {
            theme: "gruvbox_dark",
            screen: demo::ThemedScreen::Browser,
        },
    ),
    (
        "dark_panes_gruvbox_dark_settings",
        Scene::ThemedWindow {
            theme: "gruvbox_dark",
            screen: demo::ThemedScreen::Settings,
        },
    ),
    (
        "dark_panes_gruvbox_dark_automations",
        Scene::ThemedWindow {
            theme: "gruvbox_dark",
            screen: demo::ThemedScreen::Automations,
        },
    ),
    (
        "dark_panes_github_dark_home",
        Scene::ThemedWindow {
            theme: "github_dark",
            screen: demo::ThemedScreen::Home,
        },
    ),
    (
        "dark_panes_github_dark_browser",
        Scene::ThemedWindow {
            theme: "github_dark",
            screen: demo::ThemedScreen::Browser,
        },
    ),
    (
        "dark_panes_github_dark_settings",
        Scene::ThemedWindow {
            theme: "github_dark",
            screen: demo::ThemedScreen::Settings,
        },
    ),
    (
        "dark_panes_github_dark_automations",
        Scene::ThemedWindow {
            theme: "github_dark",
            screen: demo::ThemedScreen::Automations,
        },
    ),
    (
        "dark_panes_gruvbox_light_home",
        Scene::ThemedWindow {
            theme: "gruvbox_light",
            screen: demo::ThemedScreen::Home,
        },
    ),
    (
        "dark_panes_gruvbox_light_browser",
        Scene::ThemedWindow {
            theme: "gruvbox_light",
            screen: demo::ThemedScreen::Browser,
        },
    ),
    (
        "dark_panes_gruvbox_light_settings",
        Scene::ThemedWindow {
            theme: "gruvbox_light",
            screen: demo::ThemedScreen::Settings,
        },
    ),
    (
        "dark_panes_gruvbox_light_automations",
        Scene::ThemedWindow {
            theme: "gruvbox_light",
            screen: demo::ThemedScreen::Automations,
        },
    ),
    (
        "search_empty_dark",
        Scene::SearchPalette {
            dark: true,
            query: "",
        },
    ),
    (
        "search_empty_light",
        Scene::SearchPalette {
            dark: false,
            query: "",
        },
    ),
    (
        "search_results_dark",
        Scene::SearchPalette {
            dark: true,
            query: "login",
        },
    ),
    (
        "search_results_light",
        Scene::SearchPalette {
            dark: false,
            query: "login",
        },
    ),
    (
        "search_none_dark",
        Scene::SearchPalette {
            dark: true,
            query: "zqxv",
        },
    ),
    (
        "search_none_light",
        Scene::SearchPalette {
            dark: false,
            query: "zqxv",
        },
    ),
    (
        "ambient_start_dark",
        Scene::AmbientScreen {
            theme: "dark",
            prompt: false,
        },
    ),
    (
        "ambient_start_light",
        Scene::AmbientScreen {
            theme: "light",
            prompt: false,
        },
    ),
    (
        "ambient_prompt_dark",
        Scene::AmbientScreen {
            theme: "dark",
            prompt: true,
        },
    ),
    (
        "ambient_prompt_light",
        Scene::AmbientScreen {
            theme: "light",
            prompt: true,
        },
    ),
    (
        "ambient_start_gruvbox",
        Scene::AmbientScreen {
            theme: "gruvbox_dark",
            prompt: false,
        },
    ),
    (
        "ambient_prompt_gruvbox_light",
        Scene::AmbientScreen {
            theme: "gruvbox_light",
            prompt: true,
        },
    ),
    (
        "window_home_dark",
        Scene::WindowScreens {
            dark: true,
            screen: WindowPreviewScreen::Home,
        },
    ),
    (
        "window_home_light",
        Scene::WindowScreens {
            dark: false,
            screen: WindowPreviewScreen::Home,
        },
    ),
    (
        "window_automations_dark",
        Scene::WindowScreens {
            dark: true,
            screen: WindowPreviewScreen::Automations,
        },
    ),
    (
        "window_automations_light",
        Scene::WindowScreens {
            dark: false,
            screen: WindowPreviewScreen::Automations,
        },
    ),
    (
        "window_settings_dark",
        Scene::WindowScreens {
            dark: true,
            screen: WindowPreviewScreen::Settings,
        },
    ),
    (
        "window_settings_light",
        Scene::WindowScreens {
            dark: false,
            screen: WindowPreviewScreen::Settings,
        },
    ),
    ("editor_tabs_dark", Scene::EditorTabs { dark: true }),
    ("editor_tabs_light", Scene::EditorTabs { dark: false }),
    (
        "rail_usage_card_one_dark",
        Scene::RailUsageCard {
            dark: true,
            claude: false,
        },
    ),
    (
        "rail_usage_card_one_light",
        Scene::RailUsageCard {
            dark: false,
            claude: false,
        },
    ),
    (
        "rail_usage_card_two_dark",
        Scene::RailUsageCard {
            dark: true,
            claude: true,
        },
    ),
    (
        "rail_usage_card_two_light",
        Scene::RailUsageCard {
            dark: false,
            claude: true,
        },
    ),
    ("language_servers", Scene::LanguageServers),
    (
        "provider_sign_in_waiting_dark",
        Scene::ProviderSignIn {
            dark: true,
            state: SignInPreview::Waiting,
        },
    ),
    (
        "provider_sign_in_waiting_light",
        Scene::ProviderSignIn {
            dark: false,
            state: SignInPreview::Waiting,
        },
    ),
    (
        "provider_sign_in_connected_dark",
        Scene::ProviderSignIn {
            dark: true,
            state: SignInPreview::Connected,
        },
    ),
    (
        "provider_sign_in_connected_light",
        Scene::ProviderSignIn {
            dark: false,
            state: SignInPreview::Connected,
        },
    ),
    (
        "provider_sign_in_stalled_dark",
        Scene::ProviderSignIn {
            dark: true,
            state: SignInPreview::Stalled,
        },
    ),
    (
        "provider_sign_in_stalled_light",
        Scene::ProviderSignIn {
            dark: false,
            state: SignInPreview::Stalled,
        },
    ),
    (
        "provider_sign_in_ended_dark",
        Scene::ProviderSignIn {
            dark: true,
            state: SignInPreview::Ended,
        },
    ),
    (
        "provider_sign_in_ended_light",
        Scene::ProviderSignIn {
            dark: false,
            state: SignInPreview::Ended,
        },
    ),
    (
        "provider_sign_in_failed_dark",
        Scene::ProviderSignIn {
            dark: true,
            state: SignInPreview::Failed,
        },
    ),
    (
        "provider_sign_in_failed_light",
        Scene::ProviderSignIn {
            dark: false,
            state: SignInPreview::Failed,
        },
    ),
    (
        "provider_sign_in_unverified_dark",
        Scene::ProviderSignIn {
            dark: true,
            state: SignInPreview::Unverified,
        },
    ),
    (
        "provider_sign_in_unverified_light",
        Scene::ProviderSignIn {
            dark: false,
            state: SignInPreview::Unverified,
        },
    ),
    (
        "provider_sign_in_paste_code_dark",
        Scene::ProviderSignIn {
            dark: true,
            state: SignInPreview::PasteCode,
        },
    ),
    (
        "provider_sign_in_paste_code_light",
        Scene::ProviderSignIn {
            dark: false,
            state: SignInPreview::PasteCode,
        },
    ),
    (
        "provider_sign_in_interactive_dark",
        Scene::ProviderSignIn {
            dark: true,
            state: SignInPreview::Interactive,
        },
    ),
    (
        "provider_sign_in_interactive_light",
        Scene::ProviderSignIn {
            dark: false,
            state: SignInPreview::Interactive,
        },
    ),
    (
        "provider_usage_card_ok_dark",
        Scene::AccountUsage {
            dark: true,
            ok: true,
        },
    ),
    (
        "provider_usage_card_ok_light",
        Scene::AccountUsage {
            dark: false,
            ok: true,
        },
    ),
    (
        "provider_usage_card_needs_sign_in_dark",
        Scene::AccountUsage {
            dark: true,
            ok: false,
        },
    ),
    (
        "provider_usage_card_needs_sign_in_light",
        Scene::AccountUsage {
            dark: false,
            ok: false,
        },
    ),
    ("effort_slider_dark", Scene::EffortSlider { dark: true }),
    ("effort_slider_light", Scene::EffortSlider { dark: false }),
    (
        "coordination_sidebar_dark",
        Scene::CoordinationSidebar { dark: true },
    ),
    (
        "coordination_sidebar_light",
        Scene::CoordinationSidebar { dark: false },
    ),
    (
        "environment_panel_dark",
        Scene::EnvironmentPanel { dark: true },
    ),
    (
        "environment_panel_light",
        Scene::EnvironmentPanel { dark: false },
    ),
    ("usage_popover_claude", Scene::UsagePopover(0)),
    ("usage_popover_codex", Scene::UsagePopover(1)),
    ("usage_popover_opencode", Scene::UsagePopover(2)),
    ("hover_card_dark", Scene::HoverCard { dark: true }),
    ("hover_card_light", Scene::HoverCard { dark: false }),
    (
        "project_menu_dark",
        Scene::ProjectMenus {
            dark: true,
            kind: 0,
        },
    ),
    (
        "project_menu_light",
        Scene::ProjectMenus {
            dark: false,
            kind: 0,
        },
    ),
    (
        "workspace_menu_dark",
        Scene::ProjectMenus {
            dark: true,
            kind: 1,
        },
    ),
    (
        "workspace_menu_light",
        Scene::ProjectMenus {
            dark: false,
            kind: 1,
        },
    ),
    (
        "pinned_section_dark",
        Scene::ProjectMenus {
            dark: true,
            kind: 2,
        },
    ),
    (
        "pinned_section_light",
        Scene::ProjectMenus {
            dark: false,
            kind: 2,
        },
    ),
    ("pr_overview", Scene::PullRequests(0)),
    ("pr_files", Scene::PullRequests(1)),
    ("pr_checks", Scene::PullRequests(2)),
    ("pr_activity", Scene::PullRequests(3)),
    ("pr_create", Scene::PullRequests(4)),
    ("pr_light", Scene::PullRequests(5)),
    ("pr_empty", Scene::PullRequests(6)),
    ("pr_narrow", Scene::PullRequests(7)),
    ("pr_merge_confirm", Scene::PullRequests(8)),
    ("pr_split", Scene::PullRequests(9)),
    ("pr_draft_review", Scene::PullRequests(10)),
    ("pr_admin_merge", Scene::PullRequests(11)),
    ("pr_narrow_files", Scene::PullRequests(12)),
    ("pr_ready", Scene::PullRequests(13)),
    ("gitlab_overview", Scene::PullRequests(14)),
    ("gitlab_files", Scene::PullRequests(15)),
    ("gitlab_create", Scene::PullRequests(16)),
    ("gitlab_checks", Scene::PullRequests(17)),
    ("review_connections", Scene::PullRequests(18)),
    ("reviews_loading", Scene::PullRequests(19)),
    ("reviews_connection_error", Scene::PullRequests(20)),
    ("reviews_background_refresh", Scene::PullRequests(21)),
    (
        "setup_github",
        Scene::GitSetup {
            gitlab: false,
            connected: false,
            signing_in: false,
        },
    ),
    (
        "setup_signin_code",
        Scene::GitSetup {
            gitlab: false,
            connected: false,
            signing_in: true,
        },
    ),
    (
        "setup_gitlab",
        Scene::GitSetup {
            gitlab: true,
            connected: false,
            signing_in: false,
        },
    ),
    (
        "setup_gitlab_connected",
        Scene::GitSetup {
            gitlab: true,
            connected: true,
            signing_in: false,
        },
    ),
    ("review_overview_arriving", Scene::PullRequests(25)),
    ("review_files_arriving", Scene::PullRequests(26)),
    ("review_discussion_arriving", Scene::PullRequests(27)),
    ("review_project_picker", Scene::PullRequests(28)),
    ("review_state_picker", Scene::PullRequests(29)),
    ("review_filter_picker", Scene::PullRequests(30)),
    ("review_branch_picker", Scene::PullRequests(31)),
    ("review_merge_picker", Scene::PullRequests(32)),
    ("review_narrow_picker", Scene::PullRequests(33)),
    ("review_merged_activity", Scene::PullRequests(34)),
    ("review_merged_line_comment", Scene::PullRequests(35)),
    ("pr_create_choose_source", Scene::PullRequests(36)),
    ("review_source_picker", Scene::PullRequests(37)),
    ("review_template_picker", Scene::PullRequests(38)),
    ("pr_create_preview", Scene::PullRequests(39)),
    ("pr_check_log", Scene::PullRequests(40)),
    (
        "review_login_terminal",
        Scene::CommandTerminal { remote: false },
    ),
    (
        "review_ssh_login_terminal",
        Scene::CommandTerminal { remote: true },
    ),
    (
        "terminal_phone_cover_dark",
        Scene::PhoneCover {
            dark: true,
            held: false,
        },
    ),
    (
        "terminal_phone_cover_light",
        Scene::PhoneCover {
            dark: false,
            held: false,
        },
    ),
    (
        "terminal_phone_cover_held",
        Scene::PhoneCover {
            dark: true,
            held: true,
        },
    ),
    ("review_agent_setup", Scene::ReviewSetup),
    ("review_open_workspace", Scene::OpenReviewWorkspace),
    ("integrations_dark", Scene::Page { dark: true }),
    ("integrations_light", Scene::Page { dark: false }),
    ("dialog_jira_connect", Scene::Dialog(Provider::Jira)),
    ("dialog_linear_connected", Scene::Dialog(Provider::Linear)),
    ("dialog_github_missing", Scene::Dialog(Provider::Github)),
    ("dialog_sentry_team", Scene::Dialog(Provider::Sentry)),
    ("dialog_notion_share", Scene::Dialog(Provider::Notion)),
    ("prompt_add_menu", Scene::AddMenu),
    ("prompt_linear_results", Scene::Results),
    ("header_new_tab_dark", Scene::NewTabMenu { dark: true }),
    ("header_new_tab_light", Scene::NewTabMenu { dark: false }),
    ("dev_badge_dark", Scene::DevBadge { dark: true }),
    ("dev_badge_light", Scene::DevBadge { dark: false }),
    (
        "tasks_list_dark",
        Scene::Tasks {
            dark: true,
            board: false,
            tracker: false,
        },
    ),
    (
        "tasks_board_dark",
        Scene::Tasks {
            dark: true,
            board: true,
            tracker: false,
        },
    ),
    (
        "tasks_list_light",
        Scene::Tasks {
            dark: false,
            board: false,
            tracker: false,
        },
    ),
    (
        "tasks_tracker_dark",
        Scene::Tasks {
            dark: true,
            board: false,
            tracker: true,
        },
    ),
    (
        "notification_bell",
        Scene::NotificationBell { all_read: false },
    ),
    (
        "notification_bell_empty",
        Scene::NotificationBell { all_read: true },
    ),
    ("teams_dark", Scene::Teams { dark: true }),
    ("teams_light", Scene::Teams { dark: false }),
    ("teams_activity", Scene::TeamsActivity),
    (
        "teams_board_dark",
        Scene::TeamsBoard {
            dark: true,
            adding: false,
        },
    ),
    (
        "teams_board_light",
        Scene::TeamsBoard {
            dark: false,
            adding: false,
        },
    ),
    (
        "teams_board_adding",
        Scene::TeamsBoard {
            dark: true,
            adding: true,
        },
    ),
    ("teams_planning", Scene::TeamsPlanning),
    ("teams_message_multiline", Scene::TeamsMessage),
    ("teams_plan_scrolled", Scene::TeamsScrolled),
    ("teams_narrow", Scene::TeamsNarrow),
    ("teams_lead_stopped", Scene::TeamsLeadStopped),
    ("teams_lead_starting", Scene::TeamsLeadStarting),
    ("teams_no_plan", Scene::TeamsNoPlan),
    ("teams_finished", Scene::TeamsFinished),
    ("teams_delete", Scene::TeamsDelete),
    ("teams_stopped_early", Scene::TeamsStoppedEarly),
    ("teams_empty", Scene::TeamsEmpty),
    ("prompt_team_menu", Scene::TeamMenu),
    ("agent_picker_dark", Scene::AgentPicker { dark: true }),
    ("agent_picker_light", Scene::AgentPicker { dark: false }),
    ("coordination_lead_model", Scene::LeadModelMenu),
    ("coordination_task_model", Scene::TaskModelMenu),
    (
        "coordination_composer_wide",
        Scene::CoordinationComposer {
            narrow: false,
            solo: false,
        },
    ),
    (
        "coordination_composer_narrow",
        Scene::CoordinationComposer {
            narrow: true,
            solo: false,
        },
    ),
    (
        "solo_composer_model",
        Scene::CoordinationComposer {
            narrow: false,
            solo: true,
        },
    ),
    ("demo_overview", Scene::Demo(demo::DemoScene::Terminal)),
    ("demo_project_solo", Scene::Demo(demo::DemoScene::Solo)),
    (
        "demo_project_creating",
        Scene::Demo(demo::DemoScene::SoloBusy),
    ),
    (
        "demo_project_coordinate",
        Scene::Demo(demo::DemoScene::Coordinate),
    ),
    ("demo_ssh_machines", Scene::Demo(demo::DemoScene::Machines)),
    (
        "demo_ssh_machines_light",
        Scene::Demo(demo::DemoScene::MachinesLight),
    ),
    (
        "demo_ssh_system",
        Scene::Demo(demo::DemoScene::MachineSystem),
    ),
    (
        "demo_ssh_system_light",
        Scene::Demo(demo::DemoScene::MachineSystemLight),
    ),
    (
        "demo_ssh_agents",
        Scene::Demo(demo::DemoScene::MachineAgents),
    ),
    ("demo_editor", Scene::Demo(demo::DemoScene::Editor)),
    (
        "editor_find_counter_312",
        Scene::Demo(demo::DemoScene::EditorFind { matches: 312 }),
    ),
    (
        "editor_find_counter_12345",
        Scene::Demo(demo::DemoScene::EditorFind { matches: 12345 }),
    ),
    ("demo_diff", Scene::Demo(demo::DemoScene::Diff)),
    ("demo_pr_review", Scene::Demo(demo::DemoScene::Review)),
    (
        "demo_sidebar_search",
        Scene::Demo(demo::DemoScene::SidebarSearch),
    ),
    (
        "demo_sidebar_git_filter",
        Scene::Demo(demo::DemoScene::SidebarGitFilter),
    ),
    (
        "demo_automations",
        Scene::Demo(demo::DemoScene::Automations),
    ),
    ("demo_accounts", Scene::Demo(demo::DemoScene::Accounts)),
    ("demo_models_settings", Scene::Demo(demo::DemoScene::Models)),
    ("demo_mcp", Scene::Demo(demo::DemoScene::Mcp)),
    ("demo_skills", Scene::Demo(demo::DemoScene::Skills)),
    (
        "demo_notifications",
        Scene::Demo(demo::DemoScene::Notifications),
    ),
    ("demo_appearance", Scene::Demo(demo::DemoScene::Appearance)),
    ("demo_privacy", Scene::Demo(demo::DemoScene::Privacy)),
    (
        "agent_transcript",
        Scene::AgentTranscript {
            narrow: false,
            dark: true,
        },
    ),
    (
        "agent_transcript_narrow",
        Scene::AgentTranscript {
            narrow: true,
            dark: true,
        },
    ),
    (
        "agent_transcript_light",
        Scene::AgentTranscript {
            narrow: false,
            dark: false,
        },
    ),
    ("settings_account", settings(SettingsSection::Account)),
    ("settings_general", settings(SettingsSection::General)),
    ("settings_appearance", settings(SettingsSection::Appearance)),
    (
        "settings_appearance_light",
        settings_after(SettingsSection::Appearance, "appearance_light"),
    ),
    (
        "settings_appearance_editor",
        settings_after(SettingsSection::Appearance, "theme_editor"),
    ),
    (
        "settings_appearance_editor_advanced",
        settings_after(SettingsSection::Appearance, "theme_editor_advanced_light"),
    ),
    (
        "settings_appearance_typography",
        settings_after(SettingsSection::Appearance, "typography"),
    ),
    (
        "settings_appearance_typography_light",
        settings_after(SettingsSection::Appearance, "typography_light"),
    ),
    (
        "settings_appearance_import",
        settings_after(SettingsSection::Appearance, "theme_import"),
    ),
    (
        "settings_terminal_input",
        settings(SettingsSection::TerminalInput),
    ),
    (
        "settings_version_control",
        settings(SettingsSection::VersionControl),
    ),
    (
        "settings_version_control_custom",
        settings_after(SettingsSection::VersionControl, "custom_prefix"),
    ),
    (
        "settings_keyboard",
        settings(SettingsSection::KeyboardShortcuts),
    ),
    (
        "settings_keyboard_rebind",
        settings_after(SettingsSection::KeyboardShortcuts, "rebind"),
    ),
    (
        "settings_agent_general",
        settings(SettingsSection::AgentGeneral),
    ),
    (
        "settings_agent_general_agents",
        settings_after(SettingsSection::AgentGeneral, "behavior_agents"),
    ),
    (
        "settings_agent_general_picker",
        settings_after(SettingsSection::AgentGeneral, "behavior_picker"),
    ),
    (
        "settings_agent_models",
        settings(SettingsSection::AgentModels),
    ),
    ("settings_agent_mcp", settings(SettingsSection::AgentMcp)),
    (
        "settings_agent_mcp_form",
        settings_after(SettingsSection::AgentMcp, "mcp_form"),
    ),
    (
        "settings_agent_skills",
        settings(SettingsSection::AgentSkills),
    ),
    (
        "settings_agent_skills_search",
        settings_after(SettingsSection::AgentSkills, "skills_search"),
    ),
    (
        "settings_agent_skills_menu",
        settings_after(SettingsSection::AgentSkills, "skills_menu"),
    ),
    (
        "settings_agent_skills_all",
        settings_after(SettingsSection::AgentSkills, "skills_all"),
    ),
    (
        "settings_agent_skills_details",
        settings_after(SettingsSection::AgentSkills, "skills_details"),
    ),
    (
        "settings_agent_skills_empty",
        settings_after(SettingsSection::AgentSkills, "skills_empty"),
    ),
    (
        "settings_agent_skills_create",
        settings_after(SettingsSection::AgentSkills, "skills_create"),
    ),
    (
        "settings_agent_skills_create_error",
        settings_after(SettingsSection::AgentSkills, "skills_create_error"),
    ),
    (
        "settings_agent_commands",
        settings(SettingsSection::AgentCommands),
    ),
    (
        "settings_agent_accounts",
        settings(SettingsSection::AgentAccounts),
    ),
    (
        "provider_new_chat_row_dark",
        settings_after(SettingsSection::AgentGeneral, "accounts_new_chat_dark"),
    ),
    (
        "provider_new_chat_row_light",
        settings_after(SettingsSection::AgentGeneral, "accounts_new_chat_light"),
    ),
    (
        "provider_accounts_list_dark",
        settings_after(SettingsSection::AgentAccounts, "accounts_list_dark"),
    ),
    (
        "provider_accounts_list_light",
        settings_after(SettingsSection::AgentAccounts, "accounts_list_light"),
    ),
    (
        "provider_accounts_detail_dark",
        settings_after(SettingsSection::AgentAccounts, "accounts_detail_dark"),
    ),
    (
        "provider_accounts_detail_light",
        settings_after(SettingsSection::AgentAccounts, "accounts_detail_light"),
    ),
    (
        "provider_accounts_detail_default_dark",
        settings_after(
            SettingsSection::AgentAccounts,
            "accounts_detail_default_dark",
        ),
    ),
    (
        "provider_accounts_detail_default_light",
        settings_after(
            SettingsSection::AgentAccounts,
            "accounts_detail_default_light",
        ),
    ),
    (
        "provider_accounts_detail_signed_out_dark",
        settings_after(
            SettingsSection::AgentAccounts,
            "accounts_detail_signed_out_dark",
        ),
    ),
    (
        "provider_accounts_detail_signed_out_light",
        settings_after(
            SettingsSection::AgentAccounts,
            "accounts_detail_signed_out_light",
        ),
    ),
    (
        "provider_accounts_add_dark",
        settings_after(SettingsSection::AgentAccounts, "accounts_add_dark"),
    ),
    (
        "provider_accounts_add_light",
        settings_after(SettingsSection::AgentAccounts, "accounts_add_light"),
    ),
    (
        "provider_accounts_add_error_dark",
        settings_after(SettingsSection::AgentAccounts, "accounts_add_error_dark"),
    ),
    (
        "provider_accounts_add_error_light",
        settings_after(SettingsSection::AgentAccounts, "accounts_add_error_light"),
    ),
    ("settings_usage", settings(SettingsSection::Usage)),
    ("settings_editor", settings(SettingsSection::Editor)),
    ("settings_code_index", settings(SettingsSection::CodeIndex)),
    ("settings_teams", settings(SettingsSection::Teams)),
    ("settings_projects", settings(SettingsSection::Projects)),
    (
        "project_settings_general_dark",
        settings_after(SettingsSection::Projects, "project_general_dark"),
    ),
    (
        "project_settings_general_light",
        settings_after(SettingsSection::Projects, "project_general_light"),
    ),
    (
        "project_settings_general_saved_dark",
        settings_after(SettingsSection::Projects, "project_general_saved_dark"),
    ),
    (
        "project_settings_general_saved_light",
        settings_after(SettingsSection::Projects, "project_general_saved_light"),
    ),
    (
        "project_settings_workspaces_dark",
        settings_after(SettingsSection::Projects, "project_workspaces_dark"),
    ),
    (
        "project_settings_workspaces_light",
        settings_after(SettingsSection::Projects, "project_workspaces_light"),
    ),
    (
        "project_settings_commands_dark",
        settings_after(SettingsSection::Projects, "project_commands_dark"),
    ),
    (
        "project_settings_commands_light",
        settings_after(SettingsSection::Projects, "project_commands_light"),
    ),
    (
        "project_settings_commands_unsaved_dark",
        settings_after(SettingsSection::Projects, "project_commands_unsaved_dark"),
    ),
    (
        "project_settings_commands_unsaved_light",
        settings_after(SettingsSection::Projects, "project_commands_unsaved_light"),
    ),
    (
        "project_settings_commands_error_dark",
        settings_after(SettingsSection::Projects, "project_commands_error_dark"),
    ),
    (
        "project_settings_commands_error_light",
        settings_after(SettingsSection::Projects, "project_commands_error_light"),
    ),
    (
        "project_settings_commands_empty_dark",
        settings_after(SettingsSection::Projects, "project_commands_empty_dark"),
    ),
    (
        "project_settings_commands_empty_light",
        settings_after(SettingsSection::Projects, "project_commands_empty_light"),
    ),
    (
        "project_settings_files_dark",
        settings_after(SettingsSection::Projects, "project_files_dark"),
    ),
    (
        "project_settings_files_light",
        settings_after(SettingsSection::Projects, "project_files_light"),
    ),
    (
        "project_settings_defaults_dark",
        settings_after(SettingsSection::Projects, "project_defaults_dark"),
    ),
    (
        "project_settings_defaults_light",
        settings_after(SettingsSection::Projects, "project_defaults_light"),
    ),
    (
        "project_settings_defaults_menu_dark",
        settings_after(SettingsSection::Projects, "project_defaults_menu_dark"),
    ),
    (
        "project_settings_defaults_menu_light",
        settings_after(SettingsSection::Projects, "project_defaults_menu_light"),
    ),
    (
        "project_settings_danger_dark",
        settings_after(SettingsSection::Projects, "project_danger_dark"),
    ),
    (
        "project_settings_danger_light",
        settings_after(SettingsSection::Projects, "project_danger_light"),
    ),
    ("settings_members", settings(SettingsSection::Members)),
    ("settings_billing", settings(SettingsSection::Billing)),
    (
        "settings_integrations",
        settings_after(SettingsSection::Integrations, "integrations_services"),
    ),
    (
        "settings_integrations_tasks",
        settings_after(SettingsSection::Integrations, "integrations_tasks"),
    ),
    (
        "settings_integrations_agents",
        settings_after(SettingsSection::Integrations, "integrations_agents"),
    ),
    (
        "settings_integrations_tools_confirm",
        settings_after(SettingsSection::Integrations, "integrations_tools_confirm"),
    ),
    (
        "settings_skills_confirm",
        settings_after(SettingsSection::AgentSkills, "skills_confirm"),
    ),
    ("settings_privacy", settings(SettingsSection::Privacy)),
    (
        "settings_notifications",
        settings(SettingsSection::Notifications),
    ),
    ("settings_voice", settings(SettingsSection::Voice)),
    (
        "settings_voice_engine_picker",
        settings_after(SettingsSection::Voice, "voice_engine"),
    ),
    (
        "settings_voice_language_picker",
        settings_after(SettingsSection::Voice, "voice_lang"),
    ),
    (
        "settings_voice_legacy_model",
        settings_after(SettingsSection::Voice, "voice_legacy"),
    ),
    (
        "settings_voice_system",
        settings_after(SettingsSection::Voice, "voice_system"),
    ),
    (
        "settings_developer_permissions",
        settings(SettingsSection::DeveloperPermissions),
    ),
    ("computer_ask_dark", Scene::ComputerAsk { dark: true }),
    ("computer_ask_light", Scene::ComputerAsk { dark: false }),
    (
        "settings_computer_use",
        settings(SettingsSection::ComputerUse),
    ),
    (
        "settings_computer_reset",
        settings_after(SettingsSection::ComputerUse, "computer_reset"),
    ),
    (
        "settings_remote_access",
        settings(SettingsSection::RemoteAccess),
    ),
    ("settings_machines", settings(SettingsSection::Machines)),
    (
        "settings_mobile_signed_out",
        settings(SettingsSection::Mobile),
    ),
    (
        "settings_mobile_idle",
        settings_after(SettingsSection::Mobile, "idle"),
    ),
    (
        "settings_mobile_live",
        settings_after(SettingsSection::Mobile, "live"),
    ),
    (
        "settings_mobile_live_light",
        settings_after(SettingsSection::Mobile, "live_light"),
    ),
    (
        "settings_mobile_enlarged",
        settings_after(SettingsSection::Mobile, "enlarged"),
    ),
    (
        "settings_mobile_expired",
        settings_after(SettingsSection::Mobile, "expired"),
    ),
    (
        "settings_mobile_paired",
        settings_after(SettingsSection::Mobile, "paired"),
    ),
    (
        "settings_mobile_revoke",
        settings_after(SettingsSection::Mobile, "revoke"),
    ),
    (
        "settings_mobile_narrow",
        settings_after(SettingsSection::Mobile, "narrow"),
    ),
    (
        "settings_mobile_reset",
        settings_after(SettingsSection::Mobile, "reset"),
    ),
    (
        "settings_mobile_no_store",
        settings_after(SettingsSection::Mobile, "no_store"),
    ),
    (
        "settings_mobile_records_reset",
        settings_after(SettingsSection::Mobile, "records_reset"),
    ),
    ("settings_about", settings(SettingsSection::About)),
    ("perf_overlay_dark", Scene::PerfOverlay { dark: true }),
    ("perf_overlay_light", Scene::PerfOverlay { dark: false }),
];

/// Which update control state an `AppUpdate` scene shows (fixtures only:
/// nothing is checked, downloaded, installed or restarted).
#[derive(Clone, Copy, Debug, PartialEq)]
enum UpdatePreview {
    Downloading(Option<u8>),
    Ready,
    ReadyHelpMenu,
    Installing,
    Error,
    Updated,
    UpToDate,
    CheckFailed,
    Offline,
}

fn app_update_preview(
    ui: FamilyId,
    theme: &Theme,
    view_id: EntityId,
    search: &ViewHandle<InputEditor>,
    view: UpdatePreview,
) -> Box<dyn Element> {
    use crate::autoupdate::{CheckOutcome, UpdateState};
    use crate::workspace::{RailPreviewMenu, RailUpdate};
    const VERSION: &str = "0.3.0";
    let state = match view {
        UpdatePreview::Downloading(percent) => UpdateState::Downloading {
            version: VERSION.into(),
            percent,
        },
        UpdatePreview::Ready | UpdatePreview::ReadyHelpMenu => UpdateState::Ready(VERSION.into()),
        UpdatePreview::Installing => UpdateState::Installing(VERSION.into()),
        UpdatePreview::Error => UpdateState::Error("The download didn't pass verification".into()),
        UpdatePreview::Updated => UpdateState::Updated(VERSION.into()),
        UpdatePreview::UpToDate | UpdatePreview::CheckFailed | UpdatePreview::Offline => {
            UpdateState::Idle
        }
    };
    let update = RailUpdate {
        state: state.clone(),
        // A quarter turn into the waiting ring.
        clock_ms: 250,
        updated_elapsed: Some(std::time::Duration::from_millis(1_800)),
    };
    let notice = |outcome: CheckOutcome| {
        let states = RefCell::new(HashMap::new());
        let notice = crate::workspace::UpdateNotice::from_outcome(&outcome, 1)
            .expect("outcome has a notice");
        Some(crate::workspace::render_update_notice(
            &notice, theme, ui, view_id, &states,
        ))
    };
    let (menu, overlay) = match view {
        UpdatePreview::ReadyHelpMenu => (RailPreviewMenu::Help, None),
        UpdatePreview::UpToDate => (
            RailPreviewMenu::None,
            notice(CheckOutcome::UpToDate(VERSION.into())),
        ),
        UpdatePreview::CheckFailed => (
            RailPreviewMenu::None,
            notice(CheckOutcome::Failed(String::new())),
        ),
        UpdatePreview::Offline => (RailPreviewMenu::None, notice(CheckOutcome::Offline)),
        _ => (
            RailPreviewMenu::None,
            Some(crate::workspace::rail_tooltip_beside(
                crate::workspace::RAIL_UPDATE_TAG,
                crate::autoupdate::tooltip(&state),
                theme,
                ui,
            )),
        ),
    };
    crate::workspace::app_rail_preview_with(ui, theme, view_id, search, menu, update, overlay)
}

const fn settings(section: SettingsSection) -> Scene {
    Scene::Demo(demo::DemoScene::Settings(section))
}

const fn settings_after(section: SettingsSection, state: &'static str) -> Scene {
    Scene::Demo(demo::DemoScene::SettingsAfter(section, state))
}

/// `DRAGENT_PREVIEW_ONLY=settings_,demo_ssh` limits a run to the scenes whose
/// names start with one of the comma-separated prefixes.
fn wanted(scene: usize) -> bool {
    std::env::var("DRAGENT_PREVIEW_ONLY").map_or(true, |prefixes| {
        prefixes
            .split(',')
            .any(|prefix| SCENES[scene].0.starts_with(prefix.trim()))
    })
}

fn next_wanted(after: usize) -> Option<usize> {
    (after + 1..SCENES.len()).find(|&scene| wanted(scene))
}

/// Writes one captured frame as an image (the example brings the encoder,
/// so the app itself doesn't depend on one).
pub type Save = fn(CapturedFrame, &std::path::Path) -> Result<(), String>;

pub fn run(out: PathBuf, save: Save) {
    let builder = warpui::platform::AppBuilder::new(
        warpui::platform::AppCallbacks::default(),
        Box::new(dragent_assets::DragentAssets),
        None,
    );
    let _ = builder.run(move |ctx| {
        ctx.add_singleton_model(crate::settings::AccountStore::new);
        demo::register(ctx);
        let options = warpui::AddWindowOptions {
            window_bounds: WindowBounds::ExactSize(vec2f(
                if std::env::var_os("DRAGENT_DEMO_CAPTURE").is_some() {
                    1600.0
                } else {
                    1180.0
                },
                // Tall runs (DRAGENT_PREVIEW_HEIGHT) show a long page's Save
                // button, Saved note and validation errors in one frame.
                std::env::var("DRAGENT_PREVIEW_HEIGHT")
                    .ok()
                    .and_then(|h| h.parse::<f32>().ok())
                    .unwrap_or(900.0),
            )),
            window_style: warpui::platform::WindowStyle::NotStealFocus,
            ..Default::default()
        };
        #[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
        let (window_id, _) =
            ctx.add_window(options, move |view_ctx| Preview::new(view_ctx, out, save));
        #[cfg(target_os = "macos")]
        ctx.windows()
            .show_window_and_focus_app_without_ordering_front(window_id);
    });
}

struct Preview {
    window_id: WindowId,
    view_id: EntityId,
    save: Save,
    out: PathBuf,
    scene: usize,
    recorded_frames: usize,
    recorded_input_lines: usize,
    recorded_keys: std::collections::VecDeque<warpui_core::keymap::Keystroke>,
    recording_started: std::time::Instant,
    ui: FamilyId,
    code: FamilyId,
    integrations: IntegrationsState,
    hovers: RefCell<HashMap<String, MouseStateHandle>>,
    scroll: ClippedScrollStateHandle,
    /// The Environment card's Servers list.
    servers_scroll: ClippedScrollStateHandle,
    search: ViewHandle<InputEditor>,
    /// The sign-in dialog's code field, per theme.
    paste_code: [ViewHandle<InputEditor>; 2],
    palette: ViewHandle<InputEditor>,
    teams: ViewHandle<crate::teams::TeamsView>,
    tasks: ViewHandle<crate::tasks_page::TasksView>,
    demo: demo::DemoViews,
    prs: ViewHandle<crate::pull_requests::PullRequestsView>,
    review_editor: ViewHandle<InputEditor>,
    review_setup: Option<crate::pull_requests::ReviewSetup>,
}

fn editor(
    ctx: &mut ViewContext<Preview>,
    ui: FamilyId,
    theme: Theme,
    placeholder: &'static str,
) -> ViewHandle<InputEditor> {
    ctx.add_typed_action_view(move |inner| {
        InputEditor::new(
            placeholder,
            ui,
            crate::theme::type_scale::body(),
            theme.main_text(),
            theme.disabled_text(),
            theme.accent,
            theme,
            InputMode::Plain {
                key: format!("preview_{placeholder}"),
            },
            inner.focus_handle(),
        )
    })
}

impl Preview {
    /// The search field's text and colours for a search window scene.
    fn prepare_palette(&mut self, dark: bool, query: &str, ctx: &mut ViewContext<Self>) {
        let theme = if dark { Theme::dark() } else { Theme::light() };
        let query = query.to_string();
        ctx.update_view(&self.palette, |editor, editor_ctx| {
            editor.set_theme(theme, editor_ctx);
            editor.set_text(&query, editor_ctx);
        });
    }

    fn new(ctx: &mut ViewContext<Self>, out: PathBuf, save: Save) -> Self {
        let ui = FontCache::handle(ctx).update(ctx, |cache, _| crate::fonts::ui_family(cache));
        let theme = Theme::dark();
        let mut integrations = IntegrationsState::new(ctx, ui, theme);
        integrations.statuses = sample_statuses();
        integrations.server = true;
        integrations.admin = true;
        let search = editor(ctx, ui, theme, "Search");
        let palette = ctx.add_typed_action_view(move |inner| {
            InputEditor::new(
                crate::workspace::search_palette_view::PLACEHOLDER,
                ui,
                crate::theme::type_scale::large(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "preview_search_palette".into(),
                },
                inner.focus_handle(),
            )
        });
        let mono = FontCache::handle(ctx).update(ctx, |cache, _| crate::fonts::code_family(cache));
        let paste_code = [
            editor(ctx, mono, Theme::dark(), "Paste code"),
            editor(ctx, mono, Theme::light(), "Paste code"),
        ];
        let teams =
            ctx.add_typed_action_view(|inner| crate::teams::TeamsView::new(inner, ui, mono, theme));
        ctx.update_view(&teams, |page, page_ctx| {
            sample_teams(page);
            page_ctx.notify();
        });
        let tasks = ctx.add_typed_action_view(|inner| {
            crate::tasks_page::TasksView::new(inner, ui, mono, theme)
        });
        ctx.update_view(&tasks, |page, page_ctx| {
            crate::tasks_page::preview::seed(page, crate::tasks_page::Layout::Table, false);
            page_ctx.notify();
        });
        let demo = demo::DemoViews::new(ctx, ui, mono, theme);
        let prs = ctx.add_typed_action_view(|c| {
            crate::pull_requests::PullRequestsView::new(c, ui, mono, theme)
        });
        ctx.subscribe_to_view(&prs,|preview,_,event,c| {
            if let crate::pull_requests::Event::ReviewSetup(review)=event {
                assert!(review.head.len()>=40);
                if !review.launch_agent {
                    assert!(review.instructions.is_empty());
                    println!("Open workspace handoff is deferred and starts no agent");
                    return;
                }
                assert!(review.instructions.contains(&review.url));
                assert!(review.instructions.contains(&review.head));
                assert!(review.instructions.contains("Present findings"));
                preview.review_setup=Some(review.clone());
                c.update_view(&preview.review_editor,|e,c| {
                    e.set_text(&review.instructions,c);e.schedule_width_reflow(650.0,c);
                });
                println!("Review setup handoff contains pinned identity and prefilled instructions (no fetch)");
            }
        });
        ctx.update_view(&prs, |p, c| {
            crate::pull_requests::preview::seed(p, 0, c);
            if std::env::var_os("DRAGENT_PREVIEW_PR_ONLY").is_some() {
                crate::pull_requests::preview::smoke(p, c);
            }
        });
        let review_editor = ctx.add_typed_action_view(|c| {
            InputEditor::new(
                "Review instructions…",
                mono,
                crate::theme::type_scale::body(),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::MultiLine {
                    key: "preview_review".into(),
                    max_height: 220,
                },
                c.focus_handle(),
            )
        });
        ctx.update_view(&review_editor,|e,c|e.set_text("Review pull request #128: Add secure team invitations\nhttps://github.com/acme/app/pull/128\n\nCompare feat/team-invites against main at the pinned commit. Inspect the changed files, checks, and unresolved threads.\n\nRun relevant tests and report actionable findings with file and line references. Present findings first. Do not edit tracked files, commit, push, merge, or publish comments unless the user asks.",c));
        ctx.update_view(&review_editor, |e, c| e.schedule_width_reflow(650.0, c));
        let _ = std::fs::create_dir_all(&out);
        let initial_scene = if std::env::var_os("DRAGENT_PREVIEW_AGENT_ONLY").is_some() {
            SCENES
                .iter()
                .position(|(name, _)| *name == "agent_transcript")
                .unwrap()
        } else if std::env::var_os("DRAGENT_PREVIEW_TEAMS_ONLY").is_some() {
            ctx.update_view(&teams, |page, c| page.set_theme(Theme::default(), c));
            SCENES
                .iter()
                .position(|(name, _)| *name == "teams_dark")
                .unwrap()
        } else {
            (0..SCENES.len())
                .find(|&scene| wanted(scene))
                .expect("DRAGENT_PREVIEW_ONLY matches no scene")
        };
        let initial_scene = std::env::var("DRAGENT_PREVIEW_INTERACTIVE")
            .ok()
            .map(|name| {
                SCENES
                    .iter()
                    .position(|(scene, _)| *scene == name)
                    .unwrap_or_else(|| panic!("Unknown interactive preview scene: {name}"))
            })
            .unwrap_or(initial_scene);
        let mut preview = Self {
            window_id: ctx.window_id(),
            view_id: ctx.view_id(),
            save,
            out,
            scene: initial_scene,
            recorded_frames: 0,
            recorded_input_lines: 0,
            recorded_keys: std::collections::VecDeque::new(),
            recording_started: std::time::Instant::now(),
            ui,
            code: mono,
            integrations,
            hovers: RefCell::default(),
            scroll: ClippedScrollStateHandle::default(),
            servers_scroll: ClippedScrollStateHandle::default(),
            search,
            paste_code,
            palette,
            teams,
            tasks,
            demo,
            prs,
            review_editor,
            review_setup: None,
        };
        if std::env::var_os("DRAGENT_PREVIEW_INTERACTIVE").is_some() {
            // Hold a sample-data window for recording actual native interactions.
            // No account, provider, SSH connection, or scheduler is started.
            match SCENES[initial_scene].1 {
                Scene::Demo(scene) => preview.demo.prepare(scene, ctx),
                Scene::PullRequests(scene) => ctx.update_view(&preview.prs, |page, c| {
                    crate::pull_requests::preview::seed(page, scene, c);
                }),
                Scene::Teams { dark } => ctx.update_view(&preview.teams, |page, c| {
                    page.set_theme(
                        if dark {
                            Theme::default()
                        } else {
                            Theme::light()
                        },
                        c,
                    );
                }),
                _ => {}
            }
            if std::env::var_os("DRAGENT_PREVIEW_RECORD").is_some() {
                preview.schedule_recording(ctx);
            }
        } else {
            if let Scene::Demo(scene) = SCENES[initial_scene].1 {
                preview.demo.prepare(scene, ctx);
            }
            if let Scene::WindowScreens { dark, screen } = SCENES[initial_scene].1 {
                preview.demo.prepare_window_screen(screen, dark, ctx);
            }
            if let Scene::SearchPalette { dark, query } = SCENES[initial_scene].1 {
                preview.prepare_palette(dark, query, ctx);
            }
            if let Scene::ThemedWindow { theme, screen } = SCENES[initial_scene].1 {
                preview.demo.prepare_themed_window(screen, theme, ctx);
            }
            preview.schedule_capture(ctx);
        }
        preview
    }

    // Capture the live window framebuffer while native controls are operated.
    // Unlike a desktop recording this cannot include other apps or notifications.
    fn schedule_recording(&self, ctx: &mut ViewContext<Self>) {
        ctx.spawn(
            async { warpui::r#async::Timer::after(std::time::Duration::from_millis(67)).await },
            |view, _, ctx| view.record_frame(ctx),
        );
    }

    fn record_frame(&mut self, ctx: &mut ViewContext<Self>) {
        let elapsed = self.recording_started.elapsed().as_millis();
        let seconds = std::env::var("DRAGENT_PREVIEW_RECORD_SECONDS")
            .ok()
            .and_then(|s| s.parse::<u128>().ok())
            .unwrap_or(90);
        if elapsed >= seconds * 1000 {
            std::process::exit(0);
        }
        // Optional local keyboard replay for repeatable native UI recordings.
        // Each key passes through the production editor action handler; this does
        // not set a rendered frame or simulate agent/backend results.
        if let Ok(input) = std::fs::read_to_string(self.out.join("input.jsonl")) {
            let lines: Vec<_> = input.lines().collect();
            for line in lines.iter().skip(self.recorded_input_lines) {
                if let Ok(command) = serde_json::from_str::<serde_json::Value>(line) {
                    if command["select_all"].as_bool() == Some(true) {
                        self.recorded_keys
                            .push_back(warpui_core::keymap::Keystroke::parse("cmd-a").unwrap());
                    }
                    if let Some(text) = command["text"].as_str() {
                        for ch in text.chars() {
                            self.recorded_keys
                                .push_back(warpui_core::keymap::Keystroke {
                                    key: if ch == ' ' {
                                        "space".into()
                                    } else {
                                        ch.to_string()
                                    },
                                    ..Default::default()
                                });
                        }
                    }
                }
            }
            self.recorded_input_lines = lines.len();
        }
        if let Some(key) = self.recorded_keys.pop_front() {
            let editor = match SCENES[self.scene].1 {
                Scene::PullRequests(_) => {
                    Some(ctx.read_view(&self.prs, |view, _| view.composer.clone()))
                }
                Scene::Teams { .. } => {
                    Some(ctx.read_view(&self.teams, |view, _| view.message_editor.clone()))
                }
                Scene::Demo(_) => Some(self.demo.recording_prompt()),
                _ => None,
            };
            if let Some(editor) = editor {
                ctx.update_view(&editor, |editor, c| {
                    c.focus_self();
                    editor.handle_action(&crate::workspace::InputEditorAction::KeyDown(key), c);
                });
            }
        }
        let path = self.out.join(format!(
            "frame-{:06}-{elapsed:08}.png",
            self.recorded_frames
        ));
        self.recorded_frames += 1;
        let save = self.save;
        if let Some(window) = ctx.windows().platform_window(self.window_id) {
            window
                .as_ctx()
                .request_frame_capture(Box::new(move |frame| {
                    if let Err(error) = save(frame, &path) {
                        eprintln!("Recording frame failed: {error}");
                    }
                }));
        }
        ctx.notify();
        self.schedule_recording(ctx);
    }

    fn schedule_capture(&self, ctx: &mut ViewContext<Self>) {
        ctx.spawn(
            async { warpui::r#async::Timer::after(std::time::Duration::from_millis(900)).await },
            |view, _, ctx| view.capture(ctx),
        );
    }

    fn capture(&mut self, ctx: &mut ViewContext<Self>) {
        let (name, _) = SCENES[self.scene];
        let path = self.out.join(format!("{name}.png"));
        let last = (std::env::var_os("DRAGENT_PREVIEW_AGENT_ONLY").is_some()
            && matches!(
                SCENES[self.scene].1,
                Scene::AgentTranscript {
                    narrow: true,
                    dark: true,
                }
            ))
            || next_wanted(self.scene).is_none()
            || (std::env::var_os("DRAGENT_PREVIEW_PR_ONLY").is_some()
                && SCENES[self.scene].0 == "review_open_workspace")
            || (std::env::var_os("DRAGENT_PREVIEW_TEAMS_ONLY").is_some()
                && matches!(SCENES[self.scene].1, Scene::TeamsEmpty));
        let save = self.save;
        if let Some(window) = ctx.windows().platform_window(self.window_id) {
            window
                .as_ctx()
                .request_frame_capture(Box::new(move |frame| {
                    match save(frame, &path) {
                        Ok(()) => println!("saved {}", path.display()),
                        Err(error) => eprintln!("couldn't save {}: {error}", path.display()),
                    }
                    if last {
                        std::process::exit(0);
                    }
                }));
        }
        if !last {
            ctx.spawn(
                async {
                    warpui::r#async::Timer::after(std::time::Duration::from_millis(500)).await
                },
                |view, _, ctx| {
                    view.scene = next_wanted(view.scene).unwrap_or(view.scene + 1);
                    view.integrations.open = match SCENES[view.scene].1 {
                        Scene::Dialog(provider) => Some(provider),
                        _ => None,
                    };
                    let scene = SCENES[view.scene].1;
                    if let Scene::PullRequests(scene)=scene { let prs=view.prs.clone();ctx.update_view(&prs,|p,c|crate::pull_requests::preview::seed(p,scene,c)); }
                    if let Scene::Demo(scene) = scene { view.demo.prepare(scene, ctx); }
                    if let Scene::WindowScreens { dark, screen } = scene { view.demo.prepare_window_screen(screen, dark, ctx); }
                    if let Scene::SearchPalette { dark, query } = scene { view.prepare_palette(dark, query, ctx); }
                    if let Scene::ThemedWindow { theme, screen } = scene { view.demo.prepare_themed_window(screen, theme, ctx); }
                    if let Scene::Tasks { dark, board, tracker } = scene {
                        let tasks = view.tasks.clone();
                        ctx.update_view(&tasks, |page, page_ctx| {
                            page.set_theme(if dark { Theme::default() } else { Theme::light() }, page_ctx);
                            let layout = if board { crate::tasks_page::Layout::Board } else { crate::tasks_page::Layout::Table };
                            crate::tasks_page::preview::seed(page, layout, tracker);
                            page_ctx.notify();
                        });
                    }
                    let teams = view.teams.clone();
                    ctx.update_view(&teams, |page, page_ctx| {
                        match scene {
                            Scene::Teams { dark } => {
                                page.set_theme(
                                    if dark { Theme::default() } else { Theme::light() },
                                    page_ctx,
                                );
                                sample_teams(page);
                            }
                            Scene::TaskModelMenu => {
                                page.set_theme(Theme::default(), page_ctx);
                                sample_teams(page);
                                page.model_task = Some("t2".into());
                                page.model_tab = crate::teams::models::ModelTab::Agent(PromptAgent::Claude);
                                page.model_query = "opus".into();
                                let editor = page.model_editor.clone();
                                page_ctx.update_view(&editor, |editor, ctx| editor.set_text("opus", ctx));
                            }
                            Scene::TeamsMessage | Scene::TeamsScrolled => {
                                page.set_theme(Theme::default(),page_ctx);
                                sample_teams(page);
                                page.message="Please verify the login flow.\n\nInclude expired tokens and explain any failing tests before continuing.".into();
                                let text=page.message.clone();
                                page_ctx.update_view(&page.message_editor,|editor,c| {editor.set_text(&text,c);editor.schedule_width_reflow(238.0,c);});
                                if matches!(scene,Scene::TeamsScrolled) {
                                    use warpui_core::units::IntoPixels;
                                    if let Some(team)=page.team.as_mut() {
                                        let template=team.tasks[0].clone();
                                        for n in 0..24 {let mut task=template.clone();task.id=format!("extra-{n}");task.title=format!("Verify additional coordination scenario {}",n+1);team.tasks.push(task);}
                                    }
                                    page.detail_scroll.scroll_to(750.0.into_pixels());
                                }
                            }
                            Scene::TeamsActivity => {
                                page.set_theme(Theme::default(), page_ctx);
                                sample_teams(page);
                                page.tab = crate::teams::DetailTab::Activity;
                            }
                            Scene::TeamsBoard { dark, adding } => {
                                page.set_theme(if dark { Theme::default() } else { Theme::light() }, page_ctx);
                                sample_teams(page);
                                page.tab = crate::teams::DetailTab::Board;
                                page.adding_task = adding;
                            }
                            Scene::TeamsPlanning => {
                                page.set_theme(Theme::default(), page_ctx);
                                sample_teams(page);
                                page.tab = crate::teams::DetailTab::Board;
                                if let Some(team) = page.team.as_mut() {
                                    team.status = dragent_host::team::TeamStatus::Planning;
                                    team.tasks.clear();
                                }
                            }
                            Scene::TeamsNarrow => {
                                page.set_theme(Theme::default(), page_ctx);
                                sample_teams(page);
                                page.width.set(1000.0);
                                page_ctx.update_view(&page.message_editor,|editor,c|editor.schedule_width_reflow(618.0,c));
                            }
                            Scene::TeamsLeadStopped => {
                                page.set_theme(Theme::default(), page_ctx);
                                sample_teams(page);
                                page.lead = crate::teams::LeadState::default();
                            }
                            Scene::TeamsLeadStarting => {
                                page.set_theme(Theme::default(), page_ctx);
                                sample_teams(page);
                                page.lead = crate::teams::LeadState::default();
                                page.starting_lead = Some(std::time::Instant::now());
                                page.lead_spin = 3;
                            }
                            Scene::TeamsNoPlan => {
                                page.set_theme(Theme::default(), page_ctx);
                                sample_teams(page);
                                page.lead = crate::teams::LeadState::default();
                                if let Some(team) = page.team.as_mut() {
                                    team.status = dragent_host::team::TeamStatus::Planning;
                                    team.title = "iwant to build a greenfield app, using the latest sdk, building similar features".into();
                                    team.tasks.clear();
                                    team.messages.clear();
                                }
                                page.workers.clear();
                            }
                            Scene::TeamsStoppedEarly => {
                                page.set_theme(Theme::default(), page_ctx);
                                sample_teams(page);
                                sample_stopped_early(page);
                                page.tab = crate::teams::DetailTab::Overview;
                            }
                            Scene::TeamsFinished => {
                                page.set_theme(Theme::default(), page_ctx);
                                sample_teams(page);
                                sample_finished(page);
                                page.expanded.insert("t1".to_string());
                            }
                            Scene::TeamsDelete => {
                                page.set_theme(Theme::dark(), page_ctx);
                                sample_teams(page);
                                sample_finished(page);
                                page.confirm_delete = Some(crate::teams::DeletePlan {
                                    remove: vec![
                                        ("t2".into(), "/work/app-auth-api".into()),
                                        ("t3".into(), "/work/app-auth-ui".into()),
                                        ("t4".into(), "/work/app-auth-tests".into()),
                                    ],
                                    dirty: vec!["t3".into()],
                                    workers: vec!["w1".into(), "w2".into(), "w3".into()],
                                });
                            }
                            Scene::TeamsEmpty => {
                                page.set_theme(Theme::dark(), page_ctx);
                                page.teams.clear();
                                page.team = None;
                                page.loading = false;
                            }
                            _ => {}
                        }
                        page_ctx.notify();
                    });
                    ctx.notify();
                    view.schedule_capture(ctx);
                },
            );
        }
    }

    fn hover(&self, key: &str) -> MouseStateHandle {
        self.hovers
            .borrow_mut()
            .entry(key.to_string())
            .or_default()
            .clone()
    }
}

fn sample_statuses() -> HashMap<Provider, Status> {
    let mut statuses: HashMap<Provider, Status> = Provider::ALL
        .into_iter()
        .map(|provider| {
            let status = match provider.unavailable() {
                Some(reason) => Status::Unavailable(reason.to_string()),
                None => Status::NotConnected,
            };
            (provider, status)
        })
        .collect();
    statuses.insert(
        Provider::Linear,
        Status::Connected {
            account: Some("Ada Lovelace (ada@acme.dev)".into()),
            source: Source::Account,
        },
    );
    statuses.insert(
        Provider::Sentry,
        Status::Connected {
            account: Some("Acme".into()),
            source: Source::Team {
                by: "Grace Hopper".into(),
                manageable: true,
            },
        },
    );
    statuses.insert(
        Provider::Github,
        Status::Unavailable(
            "The GitHub CLI isn't signed in. Run gh auth login in a terminal.".into(),
        ),
    );
    statuses
}

/// A team at work: one task done and approved, one working (at an
/// approval prompt), one blocked on a question, one waiting; and a
/// question for the person.
fn sample_teams(page: &mut crate::teams::TeamsView) {
    use crate::teams::WorkerState;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0);
    let min = 60_000_i64;
    let task = |id: &str, title: &str, status: &str, agent: &str, model: Option<&str>| {
        serde_json::json!({
            "id": id, "title": title, "prompt": "", "kind": "work", "status": status,
            "agent": agent, "model": model, "created_at_ms": now, "updated_at_ms": now,
        })
    };
    let mut tasks = vec![
        task("t1", "Invite API", "done", "codex", Some("gpt-5-codex")),
        task("t2", "Invite page", "running", "claude", Some("sonnet")),
        task("t3", "Review the API", "done", "claude", Some("opus")),
        task("t4", "Expiry emails", "blocked", "codex", None),
        task("t5", "Integrate", "pending", "claude", None),
        task(
            "t6",
            "QA the whole feature",
            "pending",
            "claude",
            Some("opus"),
        ),
    ];
    tasks[0]["result"] = serde_json::json!({"summary": "POST /invites sends a signed link that expires; 14 tests pass."});
    tasks[0]["branch"] = "invite-api-t1-1b4f".into();
    tasks[0]["attempts"] = 2.into();
    tasks[1]["depends_on"] = serde_json::json!(["t1"]);
    tasks[1]["branch"] = "invite-page-t2-1b4f".into();
    tasks[1]["worker"] =
        serde_json::json!({"pane": "00000000-0000-0000-0000-000000000002", "agent": "claude"});
    tasks[2]["kind"] = "review".into();
    tasks[2]["review_of"] = "t1".into();
    tasks[2]["depends_on"] = serde_json::json!(["t1"]);
    tasks[2]["result"] = serde_json::json!({"summary": "Email validation and token hashing are right; tests pass.", "verdict": "approve"});
    tasks[3]["reason"] =
        "Which mail provider should the expiry emails go through: Resend or SES?".into();
    tasks[3]["worker"] =
        serde_json::json!({"pane": "00000000-0000-0000-0000-000000000004", "agent": "codex"});
    tasks[4]["depends_on"] = serde_json::json!(["t2", "t3", "t4"]);
    tasks[5]["kind"] = "review".into();
    tasks[5]["qa"] = true.into();
    tasks[5]["review_of"] = "t5".into();
    tasks[5]["depends_on"] = serde_json::json!(["t5"]);
    let message = |id: u64,
                   from: serde_json::Value,
                   to: serde_json::Value,
                   kind: &str,
                   body: &str,
                   ago: i64| {
        serde_json::json!({"id": id, "from": from, "to": to, "kind": kind, "body": body, "at_ms": now - ago * min, "read": true})
    };
    let event = |revision: u64, ago: i64, change: serde_json::Value| serde_json::json!({"revision": revision, "at_ms": now - ago * min, "change": change});
    let team = serde_json::json!({
        "id": "team-1b4f4a69",
        "title": "Let teammates invite people by email",
        "project_root": "/Users/ada/code/acme-app",
        "status": "running",
        "lead": {"pane": "00000000-0000-0000-0000-000000000001", "agent": "claude"},
        "roster": [{"agent": "claude", "models": []}, {"agent": "codex", "models": []}],
        "cost": "balanced",
        "max_parallel_per_agent": 3,
        "tasks": tasks,
        "messages": [
            message(1, serde_json::json!({"task": "t4"}), "lead".into(), "question", "Which mail provider should the expiry emails go through: Resend or SES?", 25),
            message(2, "lead".into(), "user".into(), "needs_user", "The expiry emails need a sender. Should they go through Resend (already used for receipts) or SES?", 12),
            message(3, "dragent".into(), "lead".into(), "finding", "The worker on t2 (Invite page) is waiting for an approval in its terminal.", 4),
        ],
        "events": [
            event(1, 118, serde_json::json!({"team": {"status": "planning"}})),
            event(2, 115, serde_json::json!({"task_added": {"task": "t1"}})),
            event(3, 115, serde_json::json!({"task_added": {"task": "t2"}})),
            event(4, 114, serde_json::json!({"task_added": {"task": "t3"}})),
            event(5, 114, serde_json::json!({"task_added": {"task": "t4"}})),
            event(6, 113, serde_json::json!({"task_added": {"task": "t5"}})),
            event(6, 113, serde_json::json!({"task_added": {"task": "t6"}})),
            event(7, 104, serde_json::json!({"task": {"task": "t1", "status": "running"}})),
            event(8, 101, serde_json::json!({"task": {"task": "t4", "status": "running"}})),
            event(9, 62, serde_json::json!({"task": {"task": "t1", "status": "done"}})),
            event(10, 58, serde_json::json!({"task": {"task": "t2", "status": "running"}})),
            event(11, 25, serde_json::json!({"message": {"id": 1, "to": "lead"}})),
            event(12, 24, serde_json::json!({"task": {"task": "t4", "status": "blocked"}})),
            event(13, 19, serde_json::json!({"task": {"task": "t3", "status": "done"}})),
            event(14, 12, serde_json::json!({"message": {"id": 2, "to": "user"}})),
            event(15, 4, serde_json::json!({"message": {"id": 3, "to": "lead"}})),
        ],
        "created_at_ms": now - 118 * min,
        "updated_at_ms": now - 4 * min,
    });
    let team: dragent_host::team::Team = serde_json::from_value(team).expect("a sample team");
    let summary = |id: &str,
                   title: &str,
                   status: &str,
                   tasks: usize,
                   done: usize,
                   running: usize,
                   blocked: usize,
                   needs: usize| {
        serde_json::from_value::<dragent_host::team::TeamSummary>(serde_json::json!({
            "id": id, "title": title, "project_root": "/Users/ada/code/acme-app", "status": status,
            "tasks": tasks, "done": done, "running": running, "blocked": blocked, "needs_user": needs,
            "updated_at_ms": now - (tasks as i64 * 37 % 300) * min,
        }))
        .expect("a sample summary")
    };
    page.teams = vec![
        summary(
            "team-1b4f4a69",
            "Let teammates invite people by email",
            "running",
            6,
            2,
            1,
            1,
            1,
        ),
        summary(
            "team-77828b44",
            "Fix the flaky upload tests",
            "done",
            3,
            3,
            0,
            0,
            0,
        ),
        summary(
            "team-9c2e0d11",
            "Dark mode for the settings pages",
            "planning",
            0,
            0,
            0,
            0,
            0,
        ),
    ];
    page.selected = Some(team.id.clone());
    page.team = Some(team);
    page.workers = [
        ("t2".to_string(), WorkerState::NeedsApproval),
        ("t4".to_string(), WorkerState::Idle),
    ]
    .into();
    page.loading = false;
    page.error = None;
    page.lead = crate::teams::LeadState {
        state: Some(WorkerState::Idle),
        cwd: None,
        asleep: None,
    };
    page.cleanup = None;
    page.confirm_cleanup = false;
    page.tab = crate::teams::DetailTab::Overview;
    page.width.set(1180.0);
}

/// The sample team, finished, about to be cleaned up.
/// A run from before plain summaries: dense reports, no outcome from its lead,
/// and work it never got to.
fn sample_stopped_early(page: &mut crate::teams::TeamsView) {
    use dragent_host::team::{TaskResult, TaskStatus, TeamStatus};
    let dense = [
        "Scaffolded invite service on branch invite-api-t1-1b4f (commit d089dff). Fresh package.json (zod ~3.25.1, resend 4.7.1, drizzle 0.44.2); dropped nodemailer, bull. Router layout (index + accept), token contract at src/invites/types.ts. Legacy src files removed (recoverable from master). Did not touch app/accept.tsx (later tasks).",
        "Committed a4c51f0: token signer + pure expiry reducer + standalone mailer, all five ordered states, unified limits, percentage progress, reset handling, adapter contract. Only five owned files changed. 30 tests pass and strict owned-file typecheck passes using isolated /tmp tooling.",
        "t3: added app/accept.tsx (signed link check + expired state wired to invite engine, 325px layout preserved, Alert+router.back on success), src/components/InviteCard.tsx. Committed a3a514a. Isolated strict tsc clean on owned files, engine tests 30/30 pass.",
    ];
    if let Some(team) = page.team.as_mut() {
        team.status = TeamStatus::Stopped;
        team.messages.clear();
        for (index, task) in team.tasks.iter_mut().enumerate() {
            task.reason = None;
            if let Some(report) = dense.get(index) {
                task.status = TaskStatus::Done;
                task.result = Some(TaskResult {
                    summary: report.to_string(),
                    files: vec!["src/invites/types.ts".into(), "app/accept.tsx".into()],
                    checks: vec!["npm test: 30 passed".into()],
                    ..Default::default()
                });
            } else {
                task.status = TaskStatus::Cancelled;
                task.result = None;
            }
        }
    }
    page.teams[0].status = dragent_host::team::TeamStatus::Stopped;
    page.replies.lead = Some(
        "The invite flow works end to end: people get a signed link by email and can accept it. \
         Expiry emails and the final QA pass didn't run before this was stopped.\n\n\
         Start with the accept screen if you pick this up again."
            .to_string(),
    );
}

fn sample_finished(page: &mut crate::teams::TeamsView) {
    use dragent_host::team::{TaskResult, TaskStatus, TeamStatus};
    if let Some(team) = page.team.as_mut() {
        team.status = TeamStatus::Done;
        team.outcome = Some(
            "Teammates can now invite people by email. Each invite is a signed link that expires \
             after a week, and the new page shows who is still pending. Everything is uncommitted \
             in your checkout, ready for you to try and commit."
                .to_string(),
        );
        for task in &mut team.tasks {
            task.status = TaskStatus::Done;
            task.reason = None;
            if task.qa {
                task.result = Some(TaskResult {
                    summary: "Invited, accepted and expired invites as a user; edge cases and all 212 tests pass.".into(),
                    verdict: Some(dragent_host::team::Verdict::Approve),
                    ..Default::default()
                });
            } else if task.result.is_none() {
                task.result = Some(TaskResult {
                    summary: format!("{} works, and its checks pass.", task.title),
                    details: Some("Uses the shared mailer; no new dependencies.".to_string()),
                    files: vec!["src/invites/page.tsx".into(), "src/invites/api.ts".into()],
                    checks: vec!["npm test: 212 passed".into()],
                    ..Default::default()
                });
            }
        }
        team.messages.clear();
    }
    page.teams[0].status = dragent_host::team::TeamStatus::Done;
    page.teams[0].done = 6;
    page.teams[0].running = 0;
    page.teams[0].blocked = 0;
    page.teams[0].needs_user = 0;
    page.workers.clear();
    let worktree = |name: &str| {
        std::path::PathBuf::from(format!("/Users/ada/.dragent/worktrees/acme-app/{name}"))
    };
    page.cleanup = Some(crate::teams::Cleanup {
        remove: vec![
            ("t1".into(), worktree("invite-api-t1-1b4f")),
            ("t2".into(), worktree("invite-page-t2-1b4f")),
        ],
        dirty: vec![("t4".into(), worktree("expiry-emails-t4-1b4f"))],
        keep: vec![("t5".into(), worktree("integrate-t5-1b4f"))],
    });
    page.confirm_cleanup = true;
}

fn sample_links() -> Vec<PromptLink> {
    let link = |key: &str, title: &str, detail: &str| PromptLink {
        kind: LinkKind::Item(Provider::Linear),
        identifier: key.into(),
        title: title.into(),
        url: format!("https://linear.app/acme/issue/{key}"),
        body: String::new(),
        number: None,
        head_branch: None,
        branch: None,
        detail: Some(detail.into()),
        reference: None,
    };
    vec![
        link(
            "ENG-128",
            "Retry failed uploads with backoff",
            "Engineering · In Progress",
        ),
        link(
            "ENG-131",
            "Checkout page shows the wrong currency for EU customers",
            "Engineering · Todo",
        ),
        link(
            "DES-14",
            "New empty state for the inbox",
            "Design · Backlog",
        ),
        link(
            "ENG-97",
            "Flaky test: sync resumes after reconnect",
            "Engineering · Todo",
        ),
    ]
}

impl Entity for Preview {
    type Event = ();
}

impl View for Preview {
    fn ui_name() -> &'static str {
        "UiPreview"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let scene = SCENES[self.scene].1;
        let theme = match scene {
            Scene::ComputerAsk { dark: false }
            | Scene::Page { dark: false }
            | Scene::NewTabMenu { dark: false }
            | Scene::DevBadge { dark: false }
            | Scene::PhoneCover { dark: false, .. }
            | Scene::Teams { dark: false }
            | Scene::AgentPicker { dark: false }
            | Scene::AgentTranscript { dark: false, .. }
            | Scene::Demo(demo::DemoScene::MachinesLight)
            | Scene::Demo(demo::DemoScene::MachineSystemLight)
            | Scene::Demo(demo::DemoScene::SettingsAfter(SettingsSection::Mobile, "live_light")) => {
                Theme::light()
            }
            Scene::Demo(demo::DemoScene::SettingsAfter(
                SettingsSection::Projects
                | SettingsSection::AgentAccounts
                | SettingsSection::AgentGeneral,
                state,
            )) if state.ends_with("_light") => Theme::light(),
            _ => Theme::dark(),
        };
        let hover = |key: &str| self.hover(key);
        let model = Model {
            ui: self.ui,
            theme: &theme,
            view_id: self.view_id,
            state: &self.integrations,
            hover: &hover,
            columns: crate::settings::pages::integrations::grid_columns(900.0),
        };
        let content: Box<dyn Element> = match scene {
            Scene::WorkspaceActivity { dark } => {
                let theme = if dark { Theme::dark() } else { Theme::light() };
                crate::workspace::workspace_activity::preview(self.ui, &theme)
            }
            Scene::ThemeTones(id) => {
                let theme = Theme::from_id(id);
                theme_tones_preview(self.ui, &theme, self.view_id, &self.search)
            }
            Scene::AppUpdate { dark, view } => {
                let theme = if dark { Theme::dark() } else { Theme::light() };
                app_update_preview(self.ui, &theme, self.view_id, &self.search, view)
            }
            Scene::AppRail { dark, menu } => {
                let theme = if dark { Theme::dark() } else { Theme::light() };
                crate::workspace::app_rail_preview(
                    self.ui,
                    &theme,
                    self.view_id,
                    &self.search,
                    menu,
                )
            }
            Scene::ThemedWindow { theme, screen } => {
                let theme = Theme::from_id(theme);
                let content = self.demo.themed_window_content(screen, self.ui, &theme);
                crate::workspace::window_screens_preview(
                    self.ui,
                    &theme,
                    self.view_id,
                    &self.search,
                    screen.window(),
                    content,
                )
            }
            Scene::SearchPalette { dark, query } => {
                let theme = if dark { Theme::dark() } else { Theme::light() };
                let content =
                    self.demo
                        .window_screen_content(WindowPreviewScreen::Home, self.ui, &theme);
                let window = crate::workspace::window_screens_preview(
                    self.ui,
                    &theme,
                    self.view_id,
                    &self.search,
                    WindowPreviewScreen::Home,
                    content,
                );
                let state = crate::workspace::search_palette_view::preview_state(query, dark);
                let mut stack = Stack::new().with_child(window);
                stack.add_overlay_child(
                    crate::workspace::search_palette_view::search_palette_overlay(
                        crate::workspace::search_palette_view::SearchPaletteProps {
                            state: &state,
                            editor: &self.palette,
                            theme: &theme,
                            ui: self.ui,
                            view_id: self.view_id,
                            window: Some(warpui::geometry::vector::vec2f(1180.0, 900.0)),
                        },
                    ),
                );
                stack.finish()
            }
            Scene::AmbientScreen { theme, prompt } => {
                let theme = Theme::from_id(theme);
                let content = self.demo.ambient_screen(prompt, self, &theme);
                crate::workspace::window_screens_preview(
                    self.ui,
                    &theme,
                    self.view_id,
                    &self.search,
                    WindowPreviewScreen::Home,
                    content,
                )
            }
            Scene::WindowScreens { dark, screen } => {
                let theme = if dark { Theme::dark() } else { Theme::light() };
                let content = self.demo.window_screen_content(screen, self.ui, &theme);
                crate::workspace::window_screens_preview(
                    self.ui,
                    &theme,
                    self.view_id,
                    &self.search,
                    screen,
                    content,
                )
            }
            Scene::EditorTabs { dark } => {
                use crate::workspace::editor_tabs::{render, HeaderTab};
                let theme = if dark { Theme::dark() } else { Theme::light() };
                let tab = |path: &str, active: bool, dirty: bool| HeaderTab {
                    path: path.into(),
                    label: None,
                    active,
                    dirty,
                    work_item: None,
                    agent: None,
                };
                let tabs = vec![
                    tab("src/invitations.ts", true, false),
                    tab("src/mail.ts", false, true),
                    tab("tests/invitations.test.ts", false, false),
                    tab("README.md", false, false),
                ];
                let states = std::cell::RefCell::new(std::collections::HashMap::new());
                let drags = std::cell::RefCell::new(std::collections::HashMap::new());
                let strip = render(
                    tabs,
                    &theme,
                    self.ui,
                    self.view_id,
                    &states,
                    &drags,
                    Default::default(),
                );
                warpui::elements::Container::new(crate::workspace::ide_chrome::nav_header_bar(
                    strip, &theme, 0.0, 8.0, 0.0,
                ))
                .with_background_color(theme.content_background())
                .finish()
            }
            Scene::RailUsageCard { dark, claude } => {
                let theme = if dark { Theme::dark() } else { Theme::light() };
                crate::workspace::usage_card_preview(self.ui, &theme, self.view_id, claude)
            }
            Scene::EnvironmentPanel { dark } => {
                let theme = if dark { Theme::dark() } else { Theme::light() };
                crate::workspace::environment_panel_preview(self.ui, &theme, self.view_id)
            }
            Scene::CoordinationSidebar { dark } => {
                let theme = if dark { Theme::dark() } else { Theme::light() };
                crate::workspace::panel_coordination_preview(self.ui, &theme, self.view_id)
            }
            Scene::LanguageServers => {
                use crate::workspace::language_services_tray::{
                    render_tray, ServiceSnapshot, ServiceState,
                };
                let row = |id: &str, label: &str, detail: &str, state, memory: Option<u64>| {
                    ServiceSnapshot {
                        server_id: id.into(),
                        label: label.into(),
                        detail: detail.into(),
                        state,
                        installable: true,
                        memory,
                    }
                };
                let services = [
                    row(
                        "rust-analyzer",
                        "rust-analyzer",
                        "Ready",
                        ServiceState::Ready,
                        Some(9_473 * 1024 * 1024),
                    ),
                    row(
                        "typescript-language-server",
                        "TypeScript",
                        "Asleep · wakes when you open its files",
                        ServiceState::Stopped,
                        None,
                    ),
                    row(
                        "pyright",
                        "Pyright",
                        "Not installed",
                        ServiceState::Unavailable,
                        None,
                    ),
                    row(
                        "gopls",
                        "gopls",
                        "Initializing",
                        ServiceState::Starting,
                        None,
                    ),
                ];
                let states = std::cell::RefCell::new(std::collections::HashMap::new());
                Container::new(render_tray(
                    &services,
                    &theme,
                    self.ui,
                    self.ui,
                    self.view_id,
                    &states,
                ))
                .with_uniform_padding(24.0)
                .finish()
            }
            Scene::MarketingSidebar => crate::workspace::panel_coordination::marketing_sidebar(
                self.ui,
                // The clip was recorded in Onyx.
                &Theme::all_infos()
                    .into_iter()
                    .find(|info| info.id == "onyx")
                    .map(|info| info.theme)
                    .unwrap_or_else(Theme::dark),
                self.view_id,
                &self.search,
                (252.0, 900.0),
            ),
            Scene::ProviderSignIn { dark, state } => {
                let theme = if dark { Theme::dark() } else { Theme::light() };
                provider_sign_in_preview(
                    self.ui,
                    self.code,
                    &theme,
                    self.view_id,
                    &self.hovers,
                    &self.paste_code[usize::from(!dark)],
                    state,
                )
            }
            Scene::AccountUsage { dark, ok } => {
                let theme = if dark { Theme::dark() } else { Theme::light() };
                account_usage_preview(self.ui, &theme, ok)
            }
            Scene::EffortSlider { dark } => {
                let theme = if dark { Theme::dark() } else { Theme::light() };
                crate::terminal::view::effort_slider_preview(self.ui, &theme)
            }
            Scene::UsagePopover(tab) => {
                use crate::workspace::PromptAgent;
                let agent = [
                    PromptAgent::Claude,
                    PromptAgent::Codex,
                    PromptAgent::OpenCode,
                ][tab.min(2)];
                crate::workspace::usage_popover_preview(
                    self.ui,
                    &Theme::from_id("github_dark"),
                    self.view_id,
                    agent,
                )
            }
            Scene::HoverCard { dark } => {
                let theme = if dark { Theme::dark() } else { Theme::light() };
                crate::workspace::hover_card_preview(self.ui, &theme, self.view_id)
            }
            Scene::ProjectMenus { dark, kind } => {
                let theme = if dark { Theme::dark() } else { Theme::light() };
                crate::workspace::project_menus_preview(self.ui, &theme, self.view_id, kind)
            }
            Scene::AgentTranscript { narrow, dark } => {
                self.agent_transcript_preview(narrow, dark)
            }
            Scene::ComputerAsk { .. } => crate::workspace::render_computer_preview(
                &theme,
                self.ui,
                self.view_id,
                &hover,
                &self.scroll,
            ),
            Scene::GitSetup {
                gitlab,
                connected,
                signing_in,
            } => {
                use crate::setup::{
                    checklist_slide::{render_checklist, ChecklistViewState},
                    git_provider::GitProvider,
                    onboarding_flow::GitCliState,
                };
                let status = if connected {
                    GitCliState::Connected
                } else {
                    GitCliState::ReadyToConnect
                };
                render_checklist(
                    &theme,
                    self.ui,
                    self.view_id,
                    ChecklistViewState {
                        account_connected: !signing_in,
                        browser_auth_active: signing_in,
                        auth_error: None,
                        sign_in_code: signing_in.then(|| "K7Q-M2X".to_string()),
                        provider: if gitlab {
                            GitProvider::Gitlab
                        } else {
                            GitProvider::Github
                        },
                        git: &status,
                        token_editor: None,
                        token_status: None,
                        token_busy: false,
                    },
                    |key| self.hover(key),
                    self.hover("back"),
                    self.hover("finish"),
                )
            }
            Scene::Page { .. } | Scene::Dialog(_) => {
                let page = Container::new(
                    ConstrainedBox::new(page(&model, || warpui::elements::Empty::new().finish()))
                        .with_max_width(900.0)
                        .finish(),
                )
                .with_padding_left(48.0)
                .with_padding_right(48.0)
                .with_padding_top(36.0)
                .finish();
                match dialog(&model) {
                    Some(dialog) => Stack::new().with_child(page).with_child(dialog).finish(),
                    None => page,
                }
            }
            Scene::Teams { .. }
            | Scene::TeamsActivity
            | Scene::TeamsBoard { .. }
            | Scene::TeamsPlanning
            | Scene::TeamsMessage
            | Scene::TeamsScrolled
            | Scene::TeamsNarrow
            | Scene::TeamsLeadStopped
            | Scene::TeamsLeadStarting
            | Scene::TeamsNoPlan
            | Scene::TeamsFinished
            | Scene::TeamsDelete
            | Scene::TeamsStoppedEarly
            | Scene::TeamsEmpty
            | Scene::TaskModelMenu => {
                let page = warpui::elements::ChildView::new(&self.teams).finish();
                if matches!(SCENES[self.scene].1, Scene::TeamsNarrow) {
                    ConstrainedBox::new(page).with_width(1000.0).finish()
                } else {
                    page
                }
            }
            Scene::Tasks { .. } => warpui::elements::ChildView::new(&self.tasks).finish(),
            Scene::CoordinationComposer { narrow, solo } => {
                let composer = crate::workspace::prompt_box(
                    &theme,
                    self.ui,
                    self.view_id,
                    &self.search,
                    PromptAgent::Dragent,
                    (
                        !solo,
                        &[
                            PromptAgent::Claude,
                            PromptAgent::Codex,
                            PromptAgent::Gemini,
                            PromptAgent::OpenCode,
                            PromptAgent::Copilot,
                        ],
                    ),
                    Some("Sonnet 4.6"),
                    None,
                    false,
                    narrow,
                    crate::voice::VoiceUiState::Idle,
                    0,
                    &self.hovers,
                    Vec::new(),
                    Vec::new(),
                    None,
                );
                Container::new(
                    Align::new(
                        ConstrainedBox::new(composer)
                            .with_width(if narrow { 360.0 } else { 680.0 })
                            .finish(),
                    )
                    .top_left()
                    .finish(),
                )
                .with_padding_left(40.0)
                .with_padding_top(60.0)
                .finish()
            }
            Scene::ReviewSetup | Scene::OpenReviewWorkspace => {
                let review = crate::pull_requests::ReviewSetup {
                    target: crate::pull_requests::data::Target {
                        root: "/demo/acme".into(),
                        label: "Acme".into(),
                    },
                    number: 128,
                    head: "a1b2c3d4e5f6789012345678901234567890abcd".into(),
                    source: "feat/team-invites".into(),
                    base: "main".into(),
                    title: "Add secure team invitations".into(),
                    url: "https://github.com/acme/app/pull/128".into(),
                    gitlab: false,
                    instructions: String::new(),
                    launch_agent: true,
                };
                let mut review = self.review_setup.as_ref().unwrap_or(&review).clone();
                review.launch_agent = matches!(SCENES[self.scene].1, Scene::ReviewSetup);
                let modal = crate::workspace::render_review_setup(
                    self.view_id,
                    &theme,
                    self.ui,
                    &self.hovers,
                    &review,
                    &self.review_editor,
                    PromptAgent::Claude,
                    "Sonnet 4.6",
                    false,
                    None,
                );
                let mut stack =
                    Stack::new().with_child(warpui::elements::ChildView::new(&self.prs).finish());
                stack.add_overlay_child(
                    Container::new(Align::new(modal).finish())
                        .with_background_color(warpui::color::ColorU::new(0, 0, 0, 150))
                        .finish(),
                );
                stack.finish()
            }
            Scene::PhoneCover { held, .. } => {
                use crate::realtime::phone_control::Control;
                let control = if held {
                    Control::Held { cols: 46, rows: 28 }
                } else {
                    Control::Phone {
                        phone_name: "Ada's iPhone".into(),
                        cols: 46,
                        rows: 28,
                    }
                };
                let lines = "~/dev/shop  main\n$ npm run dev\n\n> shop@0.1.0 dev\n> next dev\n\n  ▲ Next.js 15.1\n  - Local:   http://localhost:3000\n\n ✓ Ready in 1.4s\n ○ Compiling / ...\n ✓ Compiled / in 812ms\n GET / 200 in 941ms\n GET /favicon.ico 200 in 12ms";
                let terminal = Container::new(
                    Align::new(
                        warpui::elements::Text::new(
                            lines.to_string(),
                            self.ui,
                            crate::theme::type_scale::body(),
                        )
                        .with_color(theme.main_text())
                        .finish(),
                    )
                    .top_left()
                    .finish(),
                )
                .with_uniform_padding(18.0)
                .with_background_color(theme.content_background())
                .finish();
                let cover = crate::terminal::view::terminal_overlays::phone_cover_copy(&control)
                    .expect("covered");
                let veil = crate::terminal::view::terminal_overlays::render_phone_cover(
                    theme,
                    self.ui,
                    self.ui,
                    cover,
                    self.hover("phone_cover"),
                    |_| {},
                );
                Box::new(Stack::new().with_child(terminal).with_child(veil)) as Box<dyn Element>
            }
            Scene::CommandTerminal { remote } => {
                let samples = if remote {
                    "$ glab auth login\n\n? What GitLab instance do you want to log into? GitLab.com\n? How would you like to log in? Device\n\nOpen the displayed URL in your browser to continue.\n\nSample terminal output · no command is executed in this preview"
                } else {
                    "$ gh auth login --hostname github.com --git-protocol https --web\n\n! Copy your one-time code: ABCD-EFGH\nPress Enter to open github.com in your browser…\n\nSample terminal output · no command is executed in this preview"
                };
                let content = Container::new(
                    warpui::elements::Text::new(
                        samples.to_string(),
                        self.ui,
                        crate::theme::type_scale::body(),
                    )
                    .with_color(theme.main_text())
                    .finish(),
                )
                .with_uniform_padding(16.0)
                .finish();
                let modal = crate::workspace::render_embedded_terminal_modal(
                    self.view_id,
                    &theme,
                    self.ui,
                    &self.hovers,
                    if remote {
                        "Sign in to GitLab"
                    } else {
                        "Sign in to GitHub"
                    },
                    "",
                    if remote {
                        "Running on SSH machine production. Answer prompts here, then close this window to return to the page."
                    } else {
                        "Running on this computer. Answer prompts here, then close this window to return to the page."
                    },
                    Some(content),
                    false,
                    None,
                    false,
                    false,
                    None,
                );
                let mut stack =
                    Stack::new().with_child(warpui::elements::ChildView::new(&self.prs).finish());
                stack.add_overlay_child(
                    Container::new(Align::new(modal).finish())
                        .with_background_color(warpui::color::ColorU::new(0, 0, 0, 150))
                        .finish(),
                );
                stack.finish()
            }
            Scene::PullRequests(scene) => {
                let child = warpui::elements::ChildView::new(&self.prs).finish();
                if scene == 7 || scene == 12 || scene == 33 {
                    ConstrainedBox::new(child)
                        .with_width(if scene == 12 || scene == 33 {
                            760.0
                        } else {
                            1000.0
                        })
                        .finish()
                } else {
                    child
                }
            }
            Scene::Demo(scene) => self.demo.render(scene, self, app),
            Scene::LeadModelMenu => {
                let choices = vec![
                    ("sonnet".into(), "Sonnet".into()),
                    ("opus".into(), "Opus".into()),
                ];
                Container::new(
                    Align::new(crate::teams::models::picker(
                        &theme,
                        self.ui,
                        self.view_id,
                        &self.hovers,
                        &self.scroll,
                        &self.search,
                        "",
                        PromptAgent::Claude,
                        Some("sonnet"),
                        &choices,
                        |model| crate::workspace::WorkspaceAction::SetPromptLeadModel { model },
                        crate::workspace::WorkspaceAction::ClosePromptMenus,
                        crate::workspace::WorkspaceAction::ClearPromptAgentSearch,
                        Some(crate::teams::models::prompt_panel(
                            PromptAgent::Claude,
                            &[
                                PromptAgent::Claude,
                                PromptAgent::Codex,
                                PromptAgent::Gemini,
                                PromptAgent::OpenCode,
                            ]
                            .into(),
                            app,
                            crate::teams::models::ModelTab::Agent(PromptAgent::Claude),
                        )),
                    ))
                    .top_left()
                    .finish(),
                )
                .with_padding_left(60.0)
                .with_padding_top(60.0)
                .finish()
            }
            Scene::AgentPicker { .. } => {
                use dragent_host::agent_accounts::Selection;
                let installed: HashSet<PromptAgent> = [
                    PromptAgent::Claude,
                    PromptAgent::Codex,
                    PromptAgent::Gemini,
                    PromptAgent::OpenCode,
                    PromptAgent::Copilot,
                ]
                .into();
                let work = Selection::Profile(uuid::Uuid::from_u128(2));
                let accounts = vec![
                    crate::workspace::PickerAccount {
                        label: "Personal".into(),
                        short: "Personal".into(),
                        selection: Selection::Profile(uuid::Uuid::from_u128(1)),
                        accent: Some(theme.ansi_normal[2]),
                    },
                    crate::workspace::PickerAccount {
                        label: "Work".into(),
                        short: "Work".into(),
                        selection: work.clone(),
                        accent: Some(theme.ansi_normal[4]),
                    },
                    crate::workspace::PickerAccount {
                        label: "System login".into(),
                        short: "System".into(),
                        selection: Selection::System,
                        accent: None,
                    },
                ];
                let models: Vec<(Option<String>, String)> = vec![
                    (None, "Default".into()),
                    (Some("opus".into()), "Opus 5.5".into()),
                    (Some("sonnet".into()), "Sonnet 5.5".into()),
                    (Some("fable".into()), "Fable 5.2".into()),
                    (Some("haiku".into()), "Haiku 5.5".into()),
                ];
                let stops: Vec<String> = ["low", "medium", "high", "xhigh", "max"]
                    .iter()
                    .map(|s| s.to_string())
                    .collect();
                let strip_scroll = warpui::elements::ClippedScrollStateHandle::new();
                let menu = crate::workspace::render_prompt_menu(
                    self.view_id,
                    &theme,
                    self.ui,
                    &self.hovers,
                    &self.scroll,
                    &strip_scroll,
                    PromptMenu::Agent,
                    PromptAgent::Claude,
                    (false, &[], dragent_host::team::Cost::Balanced),
                    &[],
                    None,
                    None,
                    &installed,
                    false,
                    "This Mac",
                    false,
                    &[],
                    &[],
                    None,
                    None,
                    &[],
                    &Default::default(),
                    None,
                    &self.search,
                    "",
                    &self.search,
                    "",
                    &self.search,
                    &[],
                    &[],
                    false,
                    None,
                    false,
                    &[],
                    &accounts,
                    &work,
                    &models,
                    Some("opus"),
                    Some("high"),
                    &stops,
                    None,
                    false,
                    None,
                    crate::workspace::CreationReposMenu {
                        expanded: None,
                        statuses: &Default::default(),
                        pinned: &[],
                        notice: None,
                        member_bases: &Default::default(),
                        member_branches: None,
                        workspace_repos: &[],
                        batch_excluded: &Default::default(),
                        batch_busy: None,
                    },
                );
                Container::new(Align::new(menu).top_left().finish())
                    .with_padding_left(40.0)
                    .with_padding_top(40.0)
                    .finish()
            }
            Scene::TeamMenu => {
                let installed: HashSet<PromptAgent> = [
                    PromptAgent::Claude,
                    PromptAgent::Codex,
                    PromptAgent::Gemini,
                    PromptAgent::OpenCode,
                    PromptAgent::Copilot,
                ]
                .into();
                let menu_for = |menu: PromptMenu| {
                    let strip_scroll = warpui::elements::ClippedScrollStateHandle::new();
                    crate::workspace::render_prompt_menu(
                        self.view_id,
                        &theme,
                        self.ui,
                        &self.hovers,
                        &self.scroll,
                        &strip_scroll,
                        menu,
                        PromptAgent::Claude,
                        (
                            true,
                            &[PromptAgent::Codex],
                            dragent_host::team::Cost::Balanced,
                        ),
                        &[],
                        None,
                        None,
                        &installed,
                        false,
                        "This Mac",
                        false,
                        &[],
                        &[],
                        None,
                        None,
                        &[],
                        &Default::default(),
                        None,
                        &self.search,
                        "",
                        &self.search,
                        "",
                        &self.search,
                        &[],
                        &[],
                        false,
                        None,
                        false,
                        &[],
                        &[],
                        &dragent_host::agent_accounts::Selection::Inherit,
                        &[],
                        None,
                        None,
                        &[],
                        None,
                        false,
                        None,
                        crate::workspace::CreationReposMenu {
                            expanded: None,
                            statuses: &Default::default(),
                            pinned: &[],
                            notice: None,
                            member_bases: &Default::default(),
                            member_branches: None,
                            workspace_repos: &[],
                            batch_excluded: &Default::default(),
                            batch_busy: None,
                        },
                    )
                };
                // The agent menu beside it: the two should look alike.
                let menu = warpui::elements::Flex::row()
                    .with_spacing(48.0)
                    .with_child(menu_for(PromptMenu::Agent))
                    .with_child(menu_for(PromptMenu::Team))
                    .finish();
                Container::new(Align::new(menu).top_left().finish())
                    .with_padding_left(60.0)
                    .with_padding_top(60.0)
                    .finish()
            }
            Scene::NotificationBell { all_read } => {
                use warpui::elements::{CrossAxisAlignment, Flex};
                let notice =
                    |id: &str, name: &str, detail: &str| crate::workspace::AutomationNotice {
                        run_id: id.into(),
                        automation_id: id.into(),
                        name: name.into(),
                        detail: detail.into(),
                    };
                let notices = if all_read {
                    Vec::new()
                } else {
                    vec![
                        notice("a", "Morning dependency check", "Finished · 5m"),
                        notice("b", "Nightly test run", "Failed · 2h"),
                        notice("c", "Triage new issues", "Waiting for you · 3h"),
                    ]
                };
                let bell = crate::workspace::render_attention_bell(
                    self.ui,
                    &theme,
                    self.view_id,
                    self.hovers
                        .borrow_mut()
                        .entry("preview_bell".to_string())
                        .or_default()
                        .clone(),
                    0,
                    notices.len(),
                    false,
                );
                let (menu, _, _) = crate::workspace::attention_menu_overlay(
                    &[],
                    &notices,
                    None,
                    &self.review_editor,
                    "",
                    &theme,
                    self.ui,
                    self.view_id,
                );
                Container::new(
                    Align::new(
                        Flex::column()
                            .with_cross_axis_alignment(CrossAxisAlignment::End)
                            .with_spacing(6.0)
                            .with_child(bell)
                            .with_child(menu)
                            .finish(),
                    )
                    .top_left()
                    .finish(),
                )
                .with_padding_left(60.0)
                .with_padding_top(40.0)
                .finish()
            }
            Scene::NewTabMenu { .. } => {
                let menu = crate::workspace::render_header_new_tab_menu(
                    self.view_id,
                    &theme,
                    self.ui,
                    &self.hovers,
                    false,
                );
                Container::new(Align::new(menu).top_left().finish())
                    .with_padding_left(60.0)
                    .with_padding_top(60.0)
                    .finish()
            }
            Scene::PerfOverlay { dark } => {
                let theme = if dark { Theme::dark() } else { Theme::light() };
                // Drive the overlay with this window's own frames so the
                // capture shows live numbers: one seeded key event, then a
                // tick per render (dev-only paths, no-ops when off).
                static SEEDED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
                SEEDED.get_or_init(|| crate::perf_overlay::note_key());
                crate::perf_overlay::note_frame_tick();
                let backdrop = Container::new(
                    Align::new(
                        Text::new(
                            "dev perf overlay (cmd-shift-O)",
                            self.ui,
                            crate::theme::type_scale::body(),
                        )
                        .with_color(theme.sub_text())
                        .finish(),
                    )
                    .finish(),
                )
                .finish();
                match crate::perf_overlay::render_overlay(&theme, self.ui) {
                    Some(card) => {
                        let offset = OffsetPositioning::offset_from_parent(
                            vec2f(-12.0, 12.0),
                            ParentOffsetBounds::WindowByPosition,
                            ParentAnchor::TopRight,
                            ChildAnchor::TopRight,
                        );
                        Box::new(
                            Stack::new()
                                .with_child(backdrop)
                                .with_positioned_overlay_child(card, offset),
                        ) as Box<dyn Element>
                    }
                    None => backdrop,
                }
            }
            Scene::DevBadge { .. } => {
                // Preview builds are the Dev edition, so the badge renders
                // here exactly as it does in the workspace header; in a
                // Release build this row would show only the title.
                use warpui::elements::{CrossAxisAlignment, Flex};
                let mut row = Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(8.0);
                if let Some(badge) = crate::workspace::render_dev_badge(self.ui, &theme) {
                    row = row.with_child(badge);
                }
                row = row.with_child(
                    warpui::elements::Text::new(
                        crate::workspace::window_title("acme"),
                        self.ui,
                        crate::theme::type_scale::body(),
                    )
                    .with_color(theme.main_text())
                    .finish(),
                );
                Container::new(Align::new(row.finish()).top_left().finish())
                    .with_padding_left(60.0)
                    .with_padding_top(60.0)
                    .finish()
            }
            Scene::AddMenu | Scene::Results => {
                let results = if scene == Scene::Results {
                    sample_links()
                } else {
                    Vec::new()
                };
                let linked = if scene == Scene::Results {
                    vec![results[0].clone()]
                } else {
                    Vec::new()
                };
                let strip_scroll = warpui::elements::ClippedScrollStateHandle::new();
                let menu = crate::workspace::render_prompt_menu(
                    self.view_id,
                    &theme,
                    self.ui,
                    &self.hovers,
                    &self.scroll,
                    &strip_scroll,
                    if scene == Scene::Results {
                        PromptMenu::Links(LinkKind::Item(Provider::Linear))
                    } else {
                        PromptMenu::Add
                    },
                    PromptAgent::Claude,
                    (false, &[], dragent_host::team::Cost::Balanced),
                    &[],
                    None,
                    None,
                    &HashSet::new(),
                    false,
                    "This Mac",
                    false,
                    &[],
                    &[],
                    None,
                    None,
                    &[],
                    &Default::default(),
                    None,
                    &self.search,
                    "",
                    &self.search,
                    "",
                    &self.search,
                    &linked,
                    &results,
                    false,
                    None,
                    false,
                    &[
                        LinkKind::Item(Provider::Github),
                        LinkKind::Item(Provider::Linear),
                        LinkKind::Item(Provider::Sentry),
                        LinkKind::Item(Provider::Slack),
                    ],
                    &[],
                    &dragent_host::agent_accounts::Selection::Inherit,
                    &[],
                    None,
                    None,
                    &[],
                    None,
                    false,
                    None,
                    crate::workspace::CreationReposMenu {
                        expanded: None,
                        statuses: &Default::default(),
                        pinned: &[],
                        notice: None,
                        member_bases: &Default::default(),
                        member_branches: None,
                        workspace_repos: &[],
                        batch_excluded: &Default::default(),
                        batch_busy: None,
                    },
                );
                Container::new(Align::new(menu).top_left().finish())
                    .with_padding_left(60.0)
                    .with_padding_top(60.0)
                    .finish()
            }
        };
        Container::new(content)
            .with_background_color(theme.content_background())
            .finish()
    }
}

impl TypedActionView for Preview {
    type Action = crate::settings::SettingsAction;

    fn handle_action(&mut self, _: &Self::Action, _: &mut ViewContext<Self>) {}
}

impl Preview {
    fn agent_transcript_preview(&self, narrow: bool, dark: bool) -> Box<dyn Element> {
        use crate::agent::controller::block::{AgentBlock, AgentBlockKind as Kind, ToolStepStatus};
        use warpui::elements::{ClippedScrollable, CrossAxisAlignment, Flex, ScrollbarWidth};
        let theme = if dark {
            Theme::default()
        } else {
            Theme::light()
        };
        let make = |id, kind| AgentBlock::new(id, uuid::Uuid::nil(), kind);
        let tool = |id, name: &str, args: &str, output: &str, expanded| {
            make(
                id,
                Kind::ToolStep {
                    tool_id: format!("preview-{id}"),
                    name: name.into(),
                    icon: String::new(),
                    args_summary: args.into(),
                    status: ToolStepStatus::Done,
                    result_summary: Some(output.into()),
                    duration_ms: Some(340),
                    expanded,
                    diff: None,
                },
            )
        };
        let blocks = vec![
            make(1, Kind::UserQuery { text: "Fix the checkout redirect and verify the payment flow.".into(), author: None, attached_blocks: Vec::new(), attachments: Vec::new(), checkpoint: None }),
            make(2, Kind::TurnGroup { expanded: true, started_at_ms: 0, duration_ms: Some(12400), status_note: None, children: vec![
                make(3, Kind::AgentMessage { text: "I found the redirect happens before the payment result is saved. I’ll check the handler, then run the focused tests.".into(), is_streaming: false }),
                tool(4, "Read File", "src/checkout/payment.ts", "Read 148 lines", false),
                tool(13, "Search Files", "pattern=redirectAfterPayment", "src/checkout/payment.ts:42: redirectAfterPayment(order)", false),
                tool(5, "Run Command", "pnpm test checkout --runInBand", "PASS checkout/payment.test.ts\n  ✓ persists the payment before redirecting\n  ✓ keeps declined payments on the checkout page\nwarning: src/legacy/cart.ts uses a deprecated API\n\nTests: 2 passed, 0 failed, 2 total\nTime: 1.24 s", true),
                make(6, Kind::AgentMessage { text: "The payment is now saved before navigation. Both checkout tests pass.\n\n**Changed:** `src/checkout/payment.ts`\n\nThe failed-payment path still keeps the user on checkout.\n\n- `src/checkout/redirect.ts:12-30`: the old redirect helper is now unused.".into(), is_streaming: false }),
            ]}),
            make(8, Kind::UserQuery { text: "hello".into(), author: None, attached_blocks: Vec::new(), attachments: Vec::new(), checkpoint: None }),
            make(9, Kind::TurnGroup { expanded: true, started_at_ms: 0, duration_ms: Some(6000), status_note: None, children: vec![
                make(10, Kind::AgentMessage { text: "Hello! How can I help?".into(), is_streaming: false }),
            ]}),
            make(11, Kind::Empty),
            make(12, Kind::UserQuery { text: "run the review again".into(), author: None, attached_blocks: Vec::new(), attachments: Vec::new(), checkpoint: None }),
            make(7, Kind::ApprovalRequest { action_id: uuid::Uuid::nil(), command: "pnpm install".into(), reason: "Install the updated dependencies before running the full suite. This runs in the background.".into(), status: crate::agent::controller::block::ApprovalStatus::Pending }),
        ];
        let shimmers = RefCell::new(HashMap::new());
        let diagrams = RefCell::new(HashMap::new());
        let context = crate::terminal::render::BlockRenderContext {
            entry_hint: None,
            link_hint: None,
            hovered_link: None,
            dir_hover: Default::default(),
            mouse_states: &self.hovers,
            shimmer_states: &shimmers,
            diagram_states: &diagrams,
            content_width_px: if narrow { 430.0 } else { 850.0 },
            theme,
            mono: self.code,
            dir_sort: Default::default(),
            dir_view: Default::default(),
            feedback_editor: None,
            question_editor: None,
            block_filter_editor: None,
            block_filter_match_index: 0,
            block_divider_enabled: true,
            copied_key: None,
        };
        // Laid out as `render_agent_transcript` lays out the real conversation.
        use crate::terminal::render::agent_transcript::{renders_nothing, MESSAGE_GAP};
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(MESSAGE_GAP);
        for block in blocks.iter().filter(|block| !renders_nothing(block)) {
            column = column.with_child(crate::terminal::render::build_agent_block_element(
                block,
                &context,
                theme,
                self.code,
                &HashSet::new(),
            ));
        }
        let edge = crate::theme::TERMINAL_PADDING_LEFT;
        let body = Container::new(column.finish())
            .with_padding_left(edge)
            .with_padding_right(edge)
            .with_padding_top(16.0)
            .with_padding_bottom(24.0)
            .with_background_color(theme.content_background())
            .finish();
        let body = ConstrainedBox::new(body)
            .with_width(if narrow { 490.0 } else { 950.0 })
            .finish();
        ClippedScrollable::vertical(
            self.scroll.clone(),
            Align::new(body).top_center().finish(),
            ScrollbarWidth::Auto,
            theme.sub_text().into(),
            theme.main_text().into(),
            theme.content_background().into(),
        )
        .finish()
    }
}

/// The main window in one theme, for comparing surface tones: rail and
/// sidebar panel, a terminal pane with two blocks, a card, and a menu with
/// one hovered row, all on the window body.
fn theme_tones_preview(
    ui: FamilyId,
    theme: &Theme,
    view_id: EntityId,
    search: &ViewHandle<InputEditor>,
) -> Box<dyn Element> {
    use warpui::elements::{CrossAxisAlignment, Expanded, Flex, MainAxisSize};
    use warpui_core::scene::{Border, CornerRadius, Radius};
    let label = |text: &str, size: f32, color| {
        Text::new(text.to_owned(), ui, crate::theme::text_size(size))
            .with_color(color)
            .finish()
    };
    let round = |r: f32| CornerRadius::with_all(Radius::Pixels(r));
    let block = |cmd: &str, out: &str| {
        Container::new(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(8.0)
                .with_child(label(&format!("›  {cmd}"), 13.0, theme.accent))
                .with_child(label(out, 13.0, theme.main_text()))
                .with_child(label("finished in 1.2 s", 12.0, theme.sub_text()))
                .with_child(label("exit 0", 12.0, theme.disabled_text()))
                .finish(),
        )
        .with_uniform_padding(16.0)
        .with_background_color(theme.block_background())
        .with_corner_radius(round(8.0))
        .finish()
    };
    let card = Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(10.0)
            .with_child(label("Card on the panel tone", 13.0, theme.main_text()))
            .with_child(
                Container::new(label("Input on surface 1", 13.0, theme.sub_text()))
                    .with_uniform_padding(8.0)
                    .with_background_color(theme.surface_1())
                    .with_border(Border::all(1.0).with_border_color(theme.outline()))
                    .with_corner_radius(round(6.0))
                    .finish(),
            )
            .with_child(
                Container::new(label("Accent fill", 13.0, theme.main_text()))
                    .with_uniform_padding(8.0)
                    .with_background_color(theme.accent_bg())
                    .with_corner_radius(round(6.0))
                    .finish(),
            )
            .finish(),
    )
    .with_uniform_padding(16.0)
    .with_background_color(theme.panel_background())
    .with_border(Border::all(1.0).with_border_color(theme.outline()))
    .with_corner_radius(round(10.0))
    .finish();
    let menu_row = |text: &str, hovered: bool| {
        let row = Container::new(label(text, 13.0, theme.main_text()))
            .with_padding_left(10.0)
            .with_padding_right(10.0)
            .with_padding_top(6.0)
            .with_padding_bottom(6.0)
            .with_corner_radius(round(6.0));
        if hovered {
            row.with_background_color(theme.sidebar_menu_hover())
                .finish()
        } else {
            row.finish()
        }
    };
    let menu = Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(menu_row("Rename", false))
            .with_child(menu_row("Duplicate", true))
            .with_child(menu_row("Close tab", false))
            .finish(),
    )
    .with_uniform_padding(5.0)
    .with_background_color(theme.sidebar_menu_background())
    .with_border(Border::all(1.0).with_border_color(theme.outline()))
    .with_corner_radius(round(10.0))
    .finish();
    let pane = Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Max)
            .with_spacing(14.0)
            .with_child(block("git status --short", " M src/theme.rs"))
            .with_child(block("cargo test", "test result: ok. 42 passed"))
            .with_child(
                Flex::row()
                    .with_spacing(14.0)
                    .with_child(ConstrainedBox::new(card).with_width(300.0).finish())
                    .with_child(ConstrainedBox::new(menu).with_width(180.0).finish())
                    .finish(),
            )
            .finish(),
    )
    .with_uniform_padding(20.0)
    .with_background_color(theme.pane_surface())
    .with_border(Border::all(1.0).with_border_color(theme.border()))
    .with_corner_radius(round(8.0))
    .finish();
    let tab_strip = Container::new(label(theme.id, 13.0, theme.sub_text()))
        .with_padding_left(14.0)
        .with_padding_top(11.0)
        .with_padding_bottom(11.0)
        .finish();
    Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(crate::workspace::app_rail_preview(
                ui,
                theme,
                view_id,
                search,
                crate::workspace::RailPreviewMenu::None,
            ))
            .with_child(
                Expanded::new(
                    1.0,
                    Flex::column()
                        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                        .with_child(tab_strip)
                        .with_child(
                            Expanded::new(
                                1.0,
                                Container::new(pane)
                                    .with_padding_right(6.0)
                                    .with_padding_bottom(6.0)
                                    .finish(),
                            )
                            .finish(),
                        )
                        .finish(),
                )
                .finish(),
            )
            .finish(),
    )
    .with_background_color(theme.window_background())
    .finish()
}

/// Which state a `ProviderSignIn` scene shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SignInPreview {
    Waiting,
    Connected,
    Stalled,
    Ended,
    Failed,
    Unverified,
    PasteCode,
    Interactive,
}

fn provider_sign_in_preview(
    ui: FamilyId,
    code: FamilyId,
    theme: &Theme,
    view_id: EntityId,
    hovers: &RefCell<HashMap<String, MouseStateHandle>>,
    editor: &ViewHandle<InputEditor>,
    state: SignInPreview,
) -> Box<dyn Element> {
    use crate::workspace::provider_sign_in::{self as sign_in, ProviderSignIn, SignInRequest};
    use dragent_host::provider_accounts::{Attempt, Flow, Phase};
    let provider = match state {
        SignInPreview::Interactive => "pi",
        SignInPreview::Unverified => "opencode",
        SignInPreview::PasteCode => "claude",
        _ => "codex",
    };
    let flow = if state == SignInPreview::Interactive {
        Flow::Interactive
    } else {
        Flow::Browser
    };
    let mut attempt = Attempt::new(flow, None);
    attempt.phase = match state {
        SignInPreview::Connected => Phase::Connected,
        SignInPreview::Stalled => Phase::Stalled,
        SignInPreview::Ended => Phase::Ended,
        SignInPreview::Failed => Phase::Failed,
        SignInPreview::Unverified => Phase::Unverified,
        _ => Phase::Waiting,
    };
    if state == SignInPreview::Connected {
        attempt.email = Some("coder@example.com".into());
    }
    if state == SignInPreview::Failed {
        attempt.problem = Some("Agent CLI is unavailable on this host".into());
    }
    attempt.exited = matches!(state, SignInPreview::Ended | SignInPreview::Unverified);
    let url = matches!(
        state,
        SignInPreview::Waiting | SignInPreview::Stalled | SignInPreview::PasteCode
    )
    .then(|| "https://auth.example.com/oauth/authorize?client_id=demo".to_string());
    let elapsed = match state {
        SignInPreview::Stalled => 121,
        SignInPreview::Interactive => 42,
        _ => 7,
    };
    let sign_in = ProviderSignIn {
        request: SignInRequest {
            machine_id: None,
            provider: provider.into(),
            target: None,
            label: "Work".into(),
            command: String::new(),
            baseline: None,
            close_when_connected: false,
        },
        attempt,
        output: String::new(),
        url,
        asks_code: state == SignInPreview::PasteCode,
        elapsed,
        details_open: matches!(
            state,
            SignInPreview::Stalled
                | SignInPreview::Ended
                | SignInPreview::Failed
                | SignInPreview::Interactive
        ),
        code: editor.clone(),
        copied: false,
        alert: None,
        options_sent: false,
        probing: false,
        generation: 0,
    };
    let lines = match state {
        SignInPreview::Interactive => "$ pi\nWelcome to Pi. Choose a provider to sign in:\n> Anthropic\n  OpenAI",
        SignInPreview::Failed => "$ codex login\nzsh: command not found: codex",
        _ => "$ codex login\nStarting local login server on http://localhost:1455.\nIf your browser did not open, navigate to this URL to authenticate:",
    };
    let terminal = Container::new(
        warpui::elements::Text::new(lines.to_string(), code, crate::theme::type_scale::body())
            .with_color(theme.main_text())
            .finish(),
    )
    .with_uniform_padding(10.0)
    .finish();
    let dialog = sign_in::render(sign_in::SignInProps {
        view_id,
        theme,
        ui,
        states: hovers,
        sign_in: &sign_in,
        terminal: Some(terminal),
        code: Some(sign_in::code_field(theme, editor)),
    });
    Container::new(Align::new(dialog).finish())
        .with_background_color(theme.solid_background())
        .with_uniform_padding(24.0)
        .finish()
}

fn account_usage_preview(ui: FamilyId, theme: &Theme, ok: bool) -> Box<dyn Element> {
    use dragent_host::agent_usage::{Usage, UsageLine, Window};
    let now = crate::settings::agent_accounts::now_secs();
    let usage = if ok {
        Usage {
            provider: "claude".into(),
            account: "work".into(),
            windows: vec![
                Window {
                    label: "5h".into(),
                    used_percent: 42.0,
                    resets_at: Some(now + 2 * 3600),
                },
                Window {
                    label: "Weekly".into(),
                    used_percent: 81.0,
                    resets_at: Some(now + 3 * 86400),
                },
            ],
            plan: Some("Max".into()),
            updated_at: now,
            note: None,
            lines: vec![UsageLine {
                label: "Extra usage".into(),
                value: "Off".into(),
            }],
        }
    } else {
        Usage {
            provider: "codex".into(),
            account: "work".into(),
            windows: Vec::new(),
            plan: None,
            updated_at: now,
            note: Some("Sign in with `codex` to see usage.".into()),
            lines: Vec::new(),
        }
    };
    let provider = if ok { "claude" } else { "codex" };
    let card = crate::settings::agent_account_detail::usage_card(
        theme,
        ui,
        provider,
        Some("Work"),
        Some(&usage),
    );
    Container::new(Align::new(ConstrainedBox::new(card).with_width(560.0).finish()).finish())
        .with_background_color(theme.solid_background())
        .with_uniform_padding(24.0)
        .finish()
}
