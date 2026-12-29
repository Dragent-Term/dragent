use warpui::color::ColorU;
use warpui::elements::{
    ChildView, Container, CrossAxisAlignment, Element, Flex, MainAxisAlignment, MainAxisSize,
    ParentElement, Shrinkable, Text,
};
use warpui::AppContext;

use crate::theme::Theme;
use warpui::{GetSingletonModelHandle, ReadModel, SingletonEntity};
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::super::action::SettingsAction;
use super::super::app_settings::{AgentUpdates, ApprovalMode, ContextScope, McpTransport};
use super::super::settings_view::SettingsView;
use super::super::widgets::{
    alert_banner, card_rows, choice_row, first_group_label, group_label, info_row, mcp_installed_row, next_card, page_header,
    primary_button, secondary_button, segmented_control, select_control, setting_group,
    setting_row, slider_control, toggle_row, McpToolToggle, SegmentOption, SelectItem,
};
use crate::workspace::PromptAgent;

pub fn render_agent_general(
    view: &SettingsView,
    theme: &Theme,
    _app: &AppContext,
) -> Box<dyn Element> {
    let ui_font = view.ui_font;
    let id = view.view_id;
    let agent = &view.app_settings.agent;

    // ── Autonomy ──────────────────────────────────────────────────────────────
    let approval = agent.approval_mode();
    let approval_segmented = segmented_control(
        theme,
        ui_font,
        id,
        ApprovalMode::ALL
            .into_iter()
            .map(|mode| SegmentOption {
                label: mode.label().to_string(),
                selected: approval == mode,
                hover: view.hover(&format!("approval_{mode:?}")),
                action: SettingsAction::SelectApprovalMode(mode),
            })
            .collect(),
    );
    let approval_summary = crate::i18n::translate_fmt(
        "settings.agent.terminals-follow-own-launch",
        "{summary} Agents you start in terminals follow their own launch settings.",
        &[("summary", approval.summary())],
    );

    // ── Idle agents sleep ─────────────────────────────────────────────────────
    let idle_sleep = agent.idle_sleep_minutes;
    let idle_sleep_segmented = segmented_control(
        theme,
        ui_font,
        id,
        dragent_agent::autonomy::IDLE_SLEEP_CHOICES
            .into_iter()
            .map(|minutes| SegmentOption {
                label: match minutes {
                    0 => crate::i18n::translate("settings.agent.idle-sleep-never", "Never").to_string(),
                    60 => crate::i18n::translate("settings.agent.idle-sleep-hour", "1 hour").to_string(),
                    m => format!("{m} min"),
                },
                selected: idle_sleep == minutes,
                hover: view.hover(&format!("idle_sleep_{minutes}")),
                action: SettingsAction::SelectIdleSleepMinutes(minutes),
            })
            .collect(),
    );
    let idle_sleep_card = card_rows(
        theme,
        vec![setting_row(
            theme,
            ui_font,
            &crate::i18n::translate("settings.agent.idle-sleep", "Ask to put idle agents to sleep after"),
            Some(
                &crate::i18n::translate("settings.agent.when-more-than-5-agents-are-running-dragent-asks", "When more than 5 agents are running, Dragent asks before stopping ones that have \
                 finished and sit unused off screen. Opening the tab resumes the same conversation. \
                 Agents that are working, running something in the background, waiting for you or \
                 open on your phone are never offered. When memory runs low it asks after 2 minutes."),
            ),
            idle_sleep_segmented,
        )],
    );

    // ── Agent updates ─────────────────────────────────────────────────────────
    let updates = agent.agent_updates;
    let updates_off = crate::i18n::translate("settings.agent.dragent-doesn-t-look-for-new-versions-you-can-st", "Dragent doesn't look for new versions. You can still check from the update icon in the bottom bar.");
    let updates_remind = crate::i18n::translate("settings.agent.the-update-icon-in-the-bottom-bar-shows-when-the", "The update icon in the bottom bar shows when there is one. You choose when to install it.");
    let updates_auto = crate::i18n::translate("settings.agent.installed-in-the-background-when-no-session-of-t", "Installed in the background when no session of that agent is running anywhere on this computer. Agents you've told not to update themselves, and updates that need your password, are left for you.");
    let updates_card = card_rows(
        theme,
        vec![setting_row(
            theme,
            ui_font,
            &crate::i18n::translate("settings.agent.new-versions-of-your-agents", "New versions of your agents"),
            Some(match updates {
                AgentUpdates::Off => updates_off.as_str(),
                AgentUpdates::Remind => updates_remind.as_str(),
                AgentUpdates::Auto => updates_auto.as_str(),
            }),
            segmented_control(
                theme,
                ui_font,
                id,
                AgentUpdates::ALL
                    .into_iter()
                    // Updates still run in a terminal on Windows.
                    .filter(|choice| *choice != AgentUpdates::Auto || !cfg!(windows))
                    .map(|choice| SegmentOption {
                        label: choice.label().to_string(),
                        selected: updates == choice,
                        hover: view.hover(&format!("agent_updates_{choice:?}")),
                        action: SettingsAction::SelectAgentUpdates(choice),
                    })
                    .collect(),
            ),
        )],
    );

    let scope_select = select_control(
        theme,
        ui_font,
        id,
        view.hover("ctx_scope_btn"),
        agent.context_scope.label(),
        180.0,
        view.picker_open("ctx_scope"),
        SettingsAction::TogglePicker("ctx_scope".to_string()),
        [
            ContextScope::CurrentDir,
            ContextScope::Workspace,
            ContextScope::GitTracked,
        ]
        .into_iter()
        .map(|scope| SelectItem {
            label: scope.label().to_string(),
            selected: agent.context_scope == scope,
            enabled: true,
            hover: view.hover(&format!("ctx_scope_{scope:?}")),
            action: SettingsAction::SelectContextScope(scope),
        })
        .collect(),
    );

    let autonomy_card = card_rows(
        theme,
        vec![
            setting_row(
                theme,
                ui_font,
                &crate::i18n::translate("settings.agent.approval-mode", "Approval mode"),
                Some(&approval_summary),
                approval_segmented,
            ),
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("auto_run_safe"),
                &crate::i18n::translate("settings.agent.auto-run-safe", "Auto-run safe commands"),
                Some(&crate::i18n::translate("settings.agent.auto-run-safe-desc", "Let the agent run read-only commands (ls, cat, git status) without asking.")),
                agent.auto_run_safe_commands,
                SettingsAction::ToggleAutoRunSafeCommands,
            ),
            setting_row(
                theme,
                ui_font,
                &crate::i18n::translate("settings.agent.context-scope", "Context scope"),
                Some(&crate::i18n::translate("settings.agent.context-scope-desc", "Which files the agent's automatic code context may draw from.")),
                scope_select,
            ),
        ],
    );

    let mut experimental = Vec::new();
    if crate::workspace_features::WORK_ITEMS_OFFERED {
        experimental.push(toggle_row(
            theme,
            ui_font,
            id,
            view.hover("agentic_workspace"),
            &crate::i18n::translate("settings.agent.work-items", "Work items (earlier workflow)"),
            Some(&crate::i18n::translate("settings.agent.work-items-desc", "The Shape → Coordinate → Review work items that Agent Coordination replaces. Turn on to keep starting them from the + menu on this device; work items you already have open either way.")),
            agent.agentic_workspace_enabled,
            SettingsAction::ToggleAgenticWorkspace,
        ));
    }
    let mut experimental_group = Flex::column()
        .with_cross_axis_alignment(warpui::elements::CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min);
    if !experimental.is_empty() {
        experimental_group = experimental_group
            .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.agent.experimental", "Experimental")))
            .with_child(card_rows(theme, experimental));
    }

    #[cfg(not(target_family = "wasm"))]
    let terminal_agent_card = super::terminal_agent::render_card(view, theme);
    #[cfg(target_family = "wasm")]
    let terminal_agent_card: Box<dyn Element> = warpui::elements::Empty::new().finish();

    // Agent resource limits next to the memory settings above. Native
    // only: the web viewer runs no agents.
    #[cfg(not(target_family = "wasm"))]
    let resources_card: Box<dyn Element> = Flex::column()
        .with_cross_axis_alignment(warpui::elements::CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.tasks-hosts.resources", "Resources")))
        .with_child(crate::settings::settings_tasks_hosts::render_resources_card(view, theme))
        .finish();
    #[cfg(target_family = "wasm")]
    let resources_card: Box<dyn Element> = warpui::elements::Empty::new().finish();

    Flex::column()
        .with_cross_axis_alignment(warpui::elements::CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_child(page_header(
            theme,
            ui_font,
            &crate::i18n::translate("settings.agent.title", "General"),
            &crate::i18n::translate("settings.agent.how-agents-work", "Which agents you use, and what they may do."),
        ))
        .with_child(first_group_label(theme, ui_font, &crate::i18n::translate("settings.terminal-agent.title", "Help in the terminal")))
        .with_child(terminal_agent_card)
        .with_child(render_privacy_group(view, theme, ui_font, id))
        .with_child(experimental_group.finish())
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.chat-box.title", "Message box")))
        .with_child(crate::settings::chat_box::card(view, theme))
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.agent.autonomy", "Autonomy")))
        .with_child(autonomy_card)
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.agent.agents", "Agents")))
        .with_child(render_agent_picker_card(view, theme, ui_font, id))
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.agent.agent-updates", "Agent updates")))
        .with_child(updates_card)
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.agent.memory", "Memory")))
        .with_child(idle_sleep_card)
        .with_child(resources_card)
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.agent.agents-offered", "Agents offered")))
        .with_child(render_disabled_agents_card(view, theme, ui_font, id))
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.agent.workspace", "Workspace")))
        .with_child(render_workspace_trust_card(view, theme, ui_font, id))
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.agent.codex", "Codex")))
        .with_child(render_codex_launch_card(view, theme, ui_font, id))
        .finish()
}

/// The agent CLIs installed on this computer, as the last check found them.
fn installed_agents() -> Vec<PromptAgent> {
    #[cfg(not(target_family = "wasm"))]
    {
        crate::workspace::installed_agents()
    }
    #[cfg(target_family = "wasm")]
    {
        Vec::new()
    }
}

/// The agent a stored key (`claude`, `codex`, …) names.
fn agent_for_key(key: &str) -> Option<PromptAgent> {
    PromptAgent::ALL
        .into_iter()
        .find(|candidate| candidate.command_key() == key)
}

/// The name of the agent a stored key names, or the key itself.
fn agent_name(key: &str) -> String {
    agent_for_key(key).map_or_else(|| key.to_string(), |agent| agent.label().to_string())
}

/// An agent's icon, for the label of its row.
fn agent_icon(theme: &Theme, agent: PromptAgent) -> Box<dyn Element> {
    crate::workspace::prompt_agent_image(agent, theme, 16.0, 1.0)
}

/// Agents section: the default agent, picked with the prompt screen's own
/// chip and menu (installed agents only).
fn render_agent_picker_card(
    view: &SettingsView,
    theme: &Theme,
    ui_font: warpui::fonts::FamilyId,
    id: warpui::EntityId,
) -> Box<dyn Element> {
    let current = view
        .app_settings
        .agent
        .default_agent
        .as_deref()
        .and_then(agent_for_key);
    let toggle = move |ectx: &mut warpui::EventContext| {
        ectx.dispatch_typed_action_for(
            id,
            SettingsAction::TogglePicker("default_agent".to_string()),
        )
    };
    let chip = match current {
        Some(agent) => crate::workspace::agent_chip(
            theme,
            view.ui_font,
            Some(agent),
            view.hover("default_agent_btn"),
            toggle,
        ),
        None => crate::workspace::labelled_agent_chip(
            theme,
            view.ui_font,
            crate::icons::render_icon(crate::icons::AppIcon::Agent, theme.sub_text(), 16.0),
            crate::i18n::translate("settings.agent.system-default", "System default").to_string(),
            None,
            None,
            view.hover("default_agent_btn"),
            toggle,
        ),
    };
    let mut control = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(10.0)
        .with_child(
            warpui::elements::SavePosition::new(
                chip,
                super::super::settings_view::DEFAULT_AGENT_CHIP_TAG,
            )
            .finish(),
        );
    if current.is_some() {
        control = control.with_child(super::super::widgets::link_button(
            theme,
            ui_font,
            id,
            view.hover("default_agent_reset"),
            &crate::i18n::translate("settings.agent.use-default", "Use default"),
            SettingsAction::SelectDefaultAgent(None),
        ));
    }
    #[allow(unused_mut)]
    let mut rows = vec![
        setting_row(
            theme,
            ui_font,
            &crate::i18n::translate("settings.agent.default-agent", "Default agent"),
            Some(&crate::i18n::translate("settings.agent.default-agent-desc", "The agent new tabs and runs start with. Turned-off agents are skipped.")),
            control.finish(),
        ),
        super::super::agent_accounts::new_chat_default_row(view, theme),
    ];
    // The web viewer installs nothing.
    #[cfg(not(target_family = "wasm"))]
    {
        use crate::machine_ui::{button, Size, Variant};
        let set_up = button(
            theme,
            ui_font,
            id,
            view.hover("set_up_agent"),
            None,
            &crate::i18n::translate("agent-setup.set-up", "Set up"),
            Variant::Secondary,
            Size::Xs,
            true,
            crate::workspace::WorkspaceAction::SetUpAgent { agent: None },
        );
        rows.push(setting_row(
            theme,
            ui_font,
            &crate::i18n::translate("agent-setup.title-window", "Set up an agent"),
            Some(&crate::i18n::translate("agent-setup.settings-desc", "Install an agent, sign in with the plan you already have, or bring in the projects you use it with. No terminal needed.")),
            set_up,
        ));
    }
    card_rows(theme, rows)
}

/// The menu that is open on the page, and the chip it hangs from.
pub(crate) fn agent_page_menu(view: &SettingsView, theme: &Theme) -> Option<(Box<dyn Element>, &'static str)> {
    #[cfg(not(target_family = "wasm"))]
    if view.section == crate::settings::SettingsSection::VersionControl && view.picker_open(super::commit_agent::MENU) {
        return Some((super::commit_agent::render_menu(view, theme), super::commit_agent::CHIP_TAG));
    }
    if view.section != crate::settings::SettingsSection::AgentGeneral {
        return None;
    }
    #[cfg(not(target_family = "wasm"))]
    if view.picker_open(super::terminal_agent::MENU) {
        let menu = super::terminal_agent::render_menu(view, theme);
        return Some((menu, super::terminal_agent::CHIP_TAG));
    }
    view.picker_open("default_agent")
        .then(|| (render_default_agent_menu(view, theme), super::super::settings_view::DEFAULT_AGENT_CHIP_TAG))
}

/// The default-agent menu, opened under its chip: the prompt screen's agent
/// menu, listing the installed agents only.
fn render_default_agent_menu(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    let id = view.view_id;
    let installed: std::collections::HashSet<PromptAgent> =
        installed_agents().into_iter().collect();
    let selected = view
        .app_settings
        .agent
        .default_agent
        .as_deref()
        .and_then(agent_for_key);
    let menu = crate::workspace::render_agent_menu(crate::workspace::AgentMenuProps {
        view_id: id,
        agent: selected.unwrap_or(crate::workspace::PromptAgent::Dragent),
        accounts: &[],
        selected_account: &dragent_host::agent_accounts::Selection::Inherit,
        models: &[],
        selected_model: None,
        favorites: &[],
        effort_stops: &[],
        current_effort: None,
        no_effort: false,
        fast: None,
        ultracode: None,
        mode_chat: Some(false),
        theme,
        ui: view.ui_font,
        states: &view.hover_states,
        scroll: &view.agent_menu_scroll,
        strip_scroll: &view.agent_menu_strip_scroll,
        act: crate::workspace::agent_menu_acts_with(id, move |ectx| {
            ectx.dispatch_typed_action_for(id, SettingsAction::TogglePicker("default_agent".to_string()))
        }),
        highlight: None,
        search_editor: &view.agent_menu_search_editor,
        search: &view.agent_menu_search,
        selected,
        installed: &installed,
        checking: false,
        installed_only: true,
        signed_out: &crate::agent_offer::all_out(),
        not_installed_from: None,
        with_dragent: true,
        can_set_up: true,
        pick: std::rc::Rc::new(move |ectx, agent, _| {
            ectx.dispatch_typed_action_for(
                id,
                SettingsAction::SelectDefaultAgent(Some(agent.command_key().to_string())),
            );
        }),
        clear_search: std::rc::Rc::new(move |ectx| {
            ectx.dispatch_typed_action_for(id, SettingsAction::ClearAgentMenuSearch);
        }),
    });
    warpui_core::elements::Dismiss::new(menu)
        .on_dismiss(move |ectx, _| {
            ectx.dispatch_typed_action_for(
                id,
                SettingsAction::TogglePicker("default_agent".to_string()),
            )
        })
        .prevent_interaction_with_other_elements()
        .finish()
}

/// Which installed agents Dragent offers: a switch per agent, on for the ones
/// that are switched on and signed in.
fn render_disabled_agents_card(
    view: &SettingsView,
    theme: &Theme,
    ui_font: warpui::fonts::FamilyId,
    id: warpui::EntityId,
) -> Box<dyn Element> {
    let installed = installed_agents();
    if installed.is_empty() {
        return card_rows(
            theme,
            vec![info_row(
                theme,
                ui_font,
                &crate::i18n::translate("settings.agent.no-coding-agents-found", "No coding agents found"),
                &crate::i18n::translate("settings.agent.no-agents-desc", "install one from the new-workspace screen's agent menu."),
            )],
        );
    }
    let rows = installed
        .into_iter()
        .map(|candidate| {
            let key = candidate.command_key().to_string();
            let on = !view.app_settings.agent.is_agent_disabled(&key);
            let offered = on && !crate::agent_offer::is_out(&key);
            super::super::widgets::toggle_row_with_icon(
                theme,
                ui_font,
                id,
                view.hover(&format!("disabled_agent_{key}")),
                Some(agent_icon(theme, candidate)),
                candidate.label(),
                Some(&match (offered, on) {
                    (true, _) => crate::i18n::translate("settings.agent.offered-in-chats", "In chats, new workspaces and every agent menu."),
                    (false, true) => crate::i18n::translate("settings.agent.offered-signed-out", "Not signed in. Switch it on to sign in."),
                    (false, false) => crate::i18n::translate("settings.agent.offered-only-in-row", "Only in a workspace's own agent row. Switch it on to use it everywhere."),
                }),
                offered,
                SettingsAction::ToggleDisabledAgent(key),
            )
        })
        .collect();
    card_rows(theme, rows)
}

/// What agents can't open. Nothing where nothing can hold an agent to it.
fn render_privacy_group(
    view: &SettingsView,
    theme: &Theme,
    ui_font: warpui::fonts::FamilyId,
    id: warpui::EntityId,
) -> Box<dyn Element> {
    #[cfg(not(target_family = "wasm"))]
    let here = dragent_host::chat_service::wall::HERE;
    #[cfg(target_family = "wasm")]
    let here = false;
    if !here {
        return warpui::elements::Empty::new().finish();
    }
    let agent = &view.app_settings.agent;
    let mut rows = Vec::new();
    rows.push(toggle_row(
        theme,
        ui_font,
        id,
        view.hover("secrets_in_chats"),
        &crate::i18n::translate("settings.agent.close-in-chats", "Close files with secrets in chats"),
        Some(&crate::i18n::translate(
            "settings.agent.close-in-chats-desc",
            "The agent in a chat, and anything it runs, can't open .env files, SSH keys or cloud logins. A command that needs one is left for you to run.",
        )),
        agent.close_secrets_in_chats,
        SettingsAction::ToggleSecretsInChats,
    ));
    let about = if cfg!(target_os = "macos") {
        crate::i18n::translate(
            "settings.agent.close-logins-desc",
            "Wherever files with secrets are closed, in the terminal or in chats, so are your npm and GitHub logins and the Keychain. Your agent may no longer push or publish for you. Agents that sign in through the Keychain, such as Claude Code, can still reach it.",
        )
    } else {
        crate::i18n::translate(
            "settings.agent.close-logins-files-desc",
            "Wherever files with secrets are closed, in the terminal or in chats, so are your npm and GitHub logins. Your agent may no longer push or publish for you.",
        )
    };
    rows.push(toggle_row(
        theme,
        ui_font,
        id,
        view.hover("close_logins"),
        &crate::i18n::translate("settings.agent.close-logins", "Close your other logins too"),
        Some(&about),
        agent.close_logins,
        SettingsAction::ToggleCloseLogins,
    ));
    Flex::column()
        .with_cross_axis_alignment(warpui::elements::CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_child(group_label(theme, ui_font, &crate::i18n::translate("settings.privacy.title", "Privacy")))
        .with_child(card_rows(theme, rows))
        .finish()
}

/// Workspace trust gate.
fn render_workspace_trust_card(
    view: &SettingsView,
    theme: &Theme,
    ui_font: warpui::fonts::FamilyId,
    id: warpui::EntityId,
) -> Box<dyn Element> {
    let agent = &view.app_settings.agent;
    let rows = vec![toggle_row(
        theme,
        ui_font,
        id,
        view.hover("workspace_trust"),
        &crate::i18n::translate("settings.agent.workspace-trust", "Workspace trust"),
        Some(&crate::i18n::translate("settings.agent.workspace-trust-desc", "Ask before opening untrusted folders. Off opens everything as if trusted.")),
        agent.workspace_trust_enabled,
        SettingsAction::ToggleWorkspaceTrust,
    )];
    card_rows(theme, rows)
}

fn render_codex_launch_card(
    view: &SettingsView,
    theme: &Theme,
    ui_font: warpui::fonts::FamilyId,
    id: warpui::EntityId,
) -> Box<dyn Element> {
    let agent = &view.app_settings.agent;
    card_rows(
        theme,
        vec![
            toggle_row(
                theme,
                ui_font,
                id,
                view.hover("server_isolation"),
                &crate::i18n::translate("settings.agent.codex-sandbox", "Let Codex skip its sandbox and approvals"),
                Some(&crate::i18n::translate("settings.agent.codex-sandbox-desc", "On keeps bypass flags in Codex launch commands. Off uses Codex's sandbox and approval prompts.")),
                agent.terminal_server_isolation,
                SettingsAction::ToggleServerIsolation,
            ),
        ],
    )
}

pub fn render_agent_mcp(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    let ui = view.ui_font;
    let id = view.view_id;
    let servers = &view.app_settings.mcp_servers;
    let q = view.mcp_search_query.to_lowercase();

    // ── Header ────────────────────────────────────────────────────────────────
    let header = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_child(page_header(
            theme,
            ui,
            &crate::i18n::translate("settings.agent.mcp-title", "MCP Servers"),
            &crate::i18n::translate("settings.agent.mcp-subtitle", "Connect Model Context Protocol servers to give the agent new tools and data sources."),
        ))
        .with_child(
            Flex::row()
                .with_spacing(8.0)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(secondary_button(
                    theme,
                    ui,
                    id,
                    view.hover("mcp_refresh_all"),
                    &crate::i18n::translate("settings.agent.refresh-all", "Refresh all"),
                    SettingsAction::RefreshAllMcpServers,
                ))
                .with_child(primary_button(
                    theme,
                    ui,
                    id,
                    view.hover("mcp_add_custom"),
                    &crate::i18n::translate("settings.agent.mcp-add", "+ Add"),
                    SettingsAction::ShowMcpForm(None),
                ))
                .finish(),
        )
        .finish();

    // ── Search bar ────────────────────────────────────────────────────────────
    let search_bar = crate::shared_input::shared_input(
        theme,
        &view.mcp_search_editor,
        crate::shared_input::SharedInputOpts {
            leading_icon: Some(crate::shared_input::SharedInputIcon {
                icon: crate::icons::AppIcon::Search,
                size: 14.0,
            }),
            width: crate::shared_input::SharedInputWidth::Fill,
            radius: 8.0,
            background: Some(theme.surface_1()),
            border: Some(theme.outline()),
            pad_left: 12.0,
            pad_right: 12.0,
            spacing: 8.0,
            ..Default::default()
        },
    );

    let sign_in_once = dragent_host::mcp_gateway::sign_in_once();
    let mut options = vec![toggle_row(
        theme,
        ui,
        id,
        view.hover("mcp_gateway_sign_in"),
        &crate::i18n::translate("settings.agent.sign-in-once-for-all-agents", "Sign in once for all agents"),
        Some(&crate::i18n::translate("settings.agent.agents-reach-these-servers-through-dragent-s-loc", "Agents reach these servers through Dragent's local gateway instead of holding each server's own token.")),
        sign_in_once,
        SettingsAction::ToggleMcpGatewaySignIn,
    )];
    if sign_in_once {
        options.push(setting_row(
            theme,
            ui,
            &crate::i18n::translate("settings.agent.gateway-key", "Gateway key"),
            Some(&crate::i18n::translate("settings.agent.gateway-key-desc", "What agents show the gateway. A new one replaces it for all of them.")),
            secondary_button(
                theme,
                ui,
                id,
                view.hover("mcp_gateway_rotate"),
                &crate::i18n::translate("settings.agent.rotate-key", "Rotate key"),
                SettingsAction::RotateMcpGatewayKey,
            ),
        ));
    }
    options.push(toggle_row(
        theme,
        ui,
        id,
        view.hover("mcp_on_demand_tools"),
        &crate::i18n::translate("settings.agent.load-mcp-tools-on-demand", "Load MCP tools on demand"),
        Some(&crate::i18n::translate("settings.agent.above-20-connected-mcp-tools-the-agent-gets-a-se", "Above 20 connected MCP tools, the agent gets a search tool instead of every tool on every turn. Below that, nothing changes.")),
        view.app_settings.load_mcp_tools_on_demand,
        SettingsAction::ToggleMcpOnDemandTools,
    ));
    let mut col = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_child(header)
        .with_child(search_bar)
        .with_child(next_card(card_rows(theme, options)));

    // A Dev build never writes into other apps' settings, so the servers
    // below stay inside this build.
    if dragent_paths::is_dev() {
        col = col.with_child(
            next_card(Container::new(crate::settings::widgets::note_text(crate::i18n::translate("settings.agent.dev-note", "Dev builds don't change other apps' settings.").to_string(), ui)
            .with_color(theme.sub_text())
            .finish())
            .finish()),
        );
    }

    // ── MY SERVERS ────────────────────────────────────────────────────────────
    let installed: Vec<_> = servers
        .iter()
        .enumerate()
        .filter(|(_, s)| q.is_empty() || s.name.to_lowercase().contains(&q))
        .collect();

    if !installed.is_empty() {
        col = col.with_child(group_label(theme, ui, &crate::i18n::translate("settings.agent.my-servers", "My servers")));
        let mut list = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Min);

        for (i, (idx, entry)) in installed.iter().enumerate() {
            if i > 0 {
                list = list.with_child(
                    Container::new(warpui::elements::Empty::new().finish())
                        .with_border(Border::top(1.0).with_border_color(theme.outline()))
                        .finish(),
                );
            }
            let is_sse = entry.transport == McpTransport::Sse;
            let tool_count = crate::agent::mcp::tool_count_for(&entry.name);
            let prompt_count = crate::agent::mcp::prompt_count_for(&entry.name);
            let resource_count = crate::agent::mcp::resource_count_for(&entry.name);
            let tool_names = crate::agent::mcp::tools_for(&entry.name)
                .into_iter()
                .map(|tool| McpToolToggle {
                    enabled: !entry.disabled_tools.contains(&tool),
                    hover: view.hover(&format!("mcp_tool_{idx}_{tool}")),
                    name: tool,
                })
                .collect::<Vec<_>>();
            let prompt_names = crate::agent::mcp::prompts_for(&entry.name);
            let resource_names = crate::agent::mcp::resources_for(&entry.name);

            // The counts live on the row's expand toggle, not in the address.
            let desc = if is_sse {
                format!("SSE · {}", entry.command)
            } else {
                entry.display_command()
            };
            let has_oauth = crate::settings::settings_view::mcp_token_exists(&entry.name);

            // SSE servers without a stored token → OAuth discovery flow.
            // Stdio servers with any empty env var (e.g. GITHUB_TOKEN) → open Edit
            // form so the user can fill in the required value.
            let needs_oauth = is_sse && !has_oauth;
            let needs_env_setup = !is_sse && entry.env.values().any(|v| v.is_empty());

            let (connect_hover, connect_action) = if needs_oauth {
                (
                    Some(view.hover(&format!("mcp_connect_{idx}"))),
                    Some(SettingsAction::TriggerMcpOAuth(*idx)),
                )
            } else if needs_env_setup {
                (
                    Some(view.hover(&format!("mcp_connect_{idx}"))),
                    Some(SettingsAction::ShowMcpForm(Some(*idx))),
                )
            } else {
                (None, None)
            };

            let disconnect_hover = if is_sse && has_oauth {
                Some(view.hover(&format!("mcp_disconnect_{idx}")))
            } else {
                None
            };
            list = list.with_child(mcp_installed_row(
                theme,
                ui,
                id,
                view.hover(&format!("mcp_edit_{idx}")),
                view.hover(&format!("mcp_toggle_{idx}")),
                view.hover(&format!("mcp_remove_{idx}")),
                connect_hover,
                connect_action,
                disconnect_hover,
                view.hover(&format!("mcp_capabilities_{idx}")),
                view.hover(&format!("mcp_refresh_{idx}")),
                crate::agent::mcp::server_state(&entry.name),
                &entry.name,
                &desc,
                crate::agent::mcp_agent_sync::agent_labels(&entry.sync_agents),
                *idx,
                entry.enabled,
                has_oauth,
                view.mcp_expanded.contains(&entry.name),
                tool_count,
                tool_names,
                prompt_count,
                prompt_names,
                resource_count,
                resource_names,
            ));
        }

        col = col.with_child(
            super::super::widgets::card_surface(theme, list.finish()),
        );
    }

    // ── Status ────────────────────────────────────────────────────────────────
    if let Some(msg) = &view.mcp_status_message {
        col = col.with_child(next_card(alert_banner(theme, ui, msg)));
    }

    col.with_child(super::skills::render_mcp_access(view, theme))
        .finish()
}
