//! Settings → Integrations, in three tabs: Services (what's connected, then
//! every other service by what it's for, as cards; a card opens its dialog —
//! the connection, or a form to connect it), Task defaults, and Agent access
//! (which coding agents get the connected services).
//!
//! Drawn from a [`Model`] rather than the whole settings view, so the UI
//! preview can draw it with sample data.

use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Expanded, Flex, MainAxisSize,
    ParentElement, Shrinkable,
};
use warpui::fonts::FamilyId;
use warpui::EntityId;
use warpui_core::elements::{Hoverable, MouseStateHandle};
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};

use crate::icons::{render_icon, AppIcon};
use crate::integrations::{marks, Auth, Category, Provider, Source, Status};
use crate::machine_ui::{self as mui, Size, Tone, Variant};
use crate::shared_input::{shared_input, SharedInputOpts};
use crate::theme::Theme;

use super::super::action::SettingsAction;
use super::super::integrations::{IntegrationAction as I, IntegrationsState, IntegrationsTab};
use super::super::settings_view::SettingsView;
use super::super::widgets::{card_rows, page_header, toggle_row};

/// The narrowest a service card gets before the grid drops a column.
const CARD_MIN_WIDTH: f32 = 320.0;
const CARD_HEIGHT: f32 = 72.0;
const GRID_GAP: f32 = 12.0;
const DIALOG_WIDTH: f32 = 520.0;

/// What the page draws from.
pub(crate) struct Model<'a> {
    pub ui: FamilyId,
    pub theme: &'a Theme,
    pub view_id: EntityId,
    pub state: &'a IntegrationsState,
    pub hover: &'a dyn Fn(&str) -> MouseStateHandle,
    /// Service cards per row.
    pub columns: usize,
}

/// Service cards per row in a content area `width` wide.
pub(crate) fn grid_columns(width: f32) -> usize {
    (((width + GRID_GAP) / (CARD_MIN_WIDTH + GRID_GAP)).floor() as usize).clamp(1, 3)
}

fn act(action: I) -> SettingsAction {
    SettingsAction::Integration(action)
}

pub fn render_integrations(view: &SettingsView, theme: &Theme) -> Box<dyn Element> {
    let hover = |key: &str| view.hover(key);
    page(
        &Model {
            ui: view.ui_font,
            theme,
            view_id: view.view_id,
            state: &view.integrations,
            hover: &hover,
            columns: grid_columns(super::super::settings_view::content_width(view.content_pane_width)),
        },
        || super::super::settings_tasks_hosts::render_tasks_card(view, theme),
    )
}

/// The open dialog, over the page.
pub fn render_integration_dialog(view: &SettingsView, theme: &Theme) -> Option<Box<dyn Element>> {
    let hover = |key: &str| view.hover(key);
    dialog(&Model {
        ui: view.ui_font,
        theme,
        view_id: view.view_id,
        state: &view.integrations,
        hover: &hover,
        columns: 1,
    })
}

fn connected(state: &IntegrationsState, provider: Provider) -> bool {
    matches!(
        state.statuses.get(&provider),
        Some(Status::Connected { .. })
    )
}

/// The page: its tabs, and the open one. `task_defaults` draws the Task
/// defaults tab, which needs the whole settings view.
pub(crate) fn page(
    model: &Model,
    task_defaults: impl FnOnce() -> Box<dyn Element>,
) -> Box<dyn Element> {
    let (ui, theme) = (model.ui, model.theme);
    let linked: Vec<Provider> = Provider::ALL
        .into_iter()
        .filter(|p| p.offered() && connected(model.state, *p))
        .collect();
    let open = model.state.tab;
    let tabs = [
        (
            IntegrationsTab::Services,
            AppIcon::Plug,
            crate::i18n::translate("settings.integrations.tab-services", "Services"),
            Some(linked.len()),
        ),
        (
            IntegrationsTab::Tasks,
            AppIcon::TaskList,
            crate::i18n::translate("settings.integrations.tab-tasks", "Task defaults"),
            None,
        ),
        (
            IntegrationsTab::Agents,
            AppIcon::Agent,
            crate::i18n::translate("settings.integrations.tab-agents", "Agent access"),
            None,
        ),
    ]
    .into_iter()
    .map(|(tab, icon, label, count)| {
        mui::tab(
            theme,
            ui,
            model.view_id,
            (model.hover)(&format!("integrations_tab_{label}")),
            icon,
            &label,
            count,
            open == tab,
            act(I::Tab(tab)),
        )
    })
    .collect();
    let content = match open {
        IntegrationsTab::Services => services(model, &linked),
        IntegrationsTab::Tasks => task_defaults(),
        IntegrationsTab::Agents => agent_access(model),
    };
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_child(page_header(
            theme,
            ui,
            &crate::i18n::translate("settings.integrations.title", "Integrations"),
            &crate::i18n::translate("settings.integrations.connect-the-tools-your-work-lives-in-then-start", "Connect the tools your work lives in, then start a workspace from any of their \
             issues, tasks or messages with + on the new-workspace screen."),
        ))
        .with_child(mui::tab_strip(theme, tabs))
        .with_child(Container::new(content).with_padding_top(24.0).finish())
        .finish()
}

/// An eyebrow over what it names.
fn group(model: &Model, title: &str, body: Box<dyn Element>) -> Box<dyn Element> {
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(10.0)
        .with_child(mui::eyebrow(model.ui, model.theme, title))
        .with_child(body)
        .finish()
}

/// What's connected, then every other service by what it's for.
fn services(model: &Model, linked: &[Provider]) -> Box<dyn Element> {
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(28.0);
    if !linked.is_empty() {
        let rows = linked
            .iter()
            .map(|provider| connected_row(model, *provider))
            .collect();
        column = column.with_child(group(model, &crate::i18n::translate("settings.integrations.connected", "Connected"), mui::list_card(model.theme, rows)));
    }
    let categories = [
        Category::Code,
        Category::Issues,
        Category::Projects,
        Category::Docs,
        Category::Support,
        Category::Monitoring,
        Category::Messages,
    ];
    for category in categories {
        let providers: Vec<Provider> = Provider::ALL
            .into_iter()
            .filter(|p| p.offered() && p.category() == category && !connected(model.state, *p))
            .collect();
        if !providers.is_empty() {
            column = column.with_child(group(model, category.label(), grid(model, &providers)));
        }
    }
    column.finish()
}

/// A connected service: who it's connected as and how, and a way in.
fn connected_row(model: &Model, provider: Provider) -> Box<dyn Element> {
    let (ui, theme) = (model.ui, model.theme);
    let Some(Status::Connected { account, source }) = model.state.statuses.get(&provider) else {
        return warpui::elements::Empty::new().finish();
    };
    let detail = match account {
        Some(account) => format!("{account} · {}", source.label()),
        None => source.label(),
    };
    let pill = match source {
        Source::Team { .. } => mui::pill(theme, ui, &crate::i18n::translate("settings.integrations.pill-team", "Team"), Tone::Info),
        _ => mui::pill(theme, ui, &crate::i18n::translate("settings.integrations.pill-connected", "Connected"), Tone::Success),
    };
    let manage = mui::button(
        theme,
        ui,
        model.view_id,
        (model.hover)(&format!("integration_manage_{}", provider.key())),
        None,
        &crate::i18n::translate("settings.integrations.manage", "Manage"),
        Variant::Secondary,
        Size::Xs,
        true,
        act(I::Open(provider)),
    );
    mui::list_row(
        ui,
        theme,
        Some(marks::tile(theme, ui, provider, 32.0)),
        mui::medium(ui, provider.label(), 14.0, theme.main_text()),
        Some(detail),
        vec![pill, manage],
    )
}

/// Cards in rows of `model.columns`, every card as wide as the others.
fn grid(model: &Model, providers: &[Provider]) -> Box<dyn Element> {
    let columns = model.columns.max(1);
    let mut rows = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(GRID_GAP);
    for chunk in providers.chunks(columns) {
        let mut row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_spacing(GRID_GAP);
        for provider in chunk {
            row = row.with_child(Expanded::new(1.0, card(model, *provider)).finish());
        }
        for _ in chunk.len()..columns {
            row = row
                .with_child(Expanded::new(1.0, warpui::elements::Empty::new().finish()).finish());
        }
        rows = rows.with_child(row.finish());
    }
    rows.finish()
}

/// A service that isn't connected: its logo, name and what it does, and
/// what clicking it does.
fn card(model: &Model, provider: Provider) -> Box<dyn Element> {
    let (ui, theme) = (model.ui, *model.theme);
    let needs_cli = provider == Provider::Github
        && matches!(
            model.state.statuses.get(&provider),
            Some(Status::Unavailable(_))
        );
    let view_id = model.view_id;
    Hoverable::new(
        (model.hover)(&format!("integration_card_{}", provider.key())),
        move |state| {
            let hovered = state.is_hovered();
            let trailing = if needs_cli {
                mui::pill(&theme, ui, &crate::i18n::translate("settings.integrations.needs-cli", "Needs GitHub CLI"), Tone::Warning)
            } else {
                connect_chip(&theme, ui, hovered)
            };
            // The action sits on the name's line so the description gets the
            // card's whole width.
            let title = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(
                    Expanded::new(
                        1.0,
                        mui::medium(ui, provider.label(), 14.0, theme.main_text()),
                    )
                    .finish(),
                )
                .with_child(crate::settings::widgets::trailing_control(trailing, 8.0))
                .finish();
            let labels = Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(2.0)
                .with_child(title)
                .with_child(mui::line(
                    ui,
                    provider.description(),
                    11.5,
                    theme.sub_text(),
                ))
                .finish();
            let row = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(12.0)
                .with_child(marks::tile(&theme, ui, provider, 36.0))
                .with_child(Expanded::new(1.0, labels).finish())
                .finish();
            ConstrainedBox::new(
                Container::new(warpui::elements::Align::new(row).left().finish())
                    .with_background_color(if hovered {
                        theme.surface_2()
                    } else {
                        theme.surface_1()
                    })
                    .with_border(Border::all(1.0).with_border_color(theme.card_edge()))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(mui::RADIUS_CARD)))
                    .with_padding_left(14.0)
                    .with_padding_right(14.0)
                    .finish(),
            )
            .with_height(CARD_HEIGHT)
            .finish()
        },
    )
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(view_id, act(I::Open(provider))))
    .finish()
}

/// The card's "Connect": drawn like a small button, but the whole card is
/// what takes the click.
fn connect_chip(theme: &Theme, ui: FamilyId, hovered: bool) -> Box<dyn Element> {
    let color = if hovered {
        theme.accent
    } else {
        theme.sub_text()
    };
    Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(4.0)
            .with_child(render_icon(AppIcon::Plus, color, 12.0))
            .with_child(mui::medium(ui, crate::i18n::translate("settings.integrations.connect-button", "Connect"), 12.0, color))
            .finish(),
    )
    .with_border(Border::all(1.0).with_border_color(if hovered {
        theme.accent
    } else {
        theme.outline()
    }))
    .with_corner_radius(CornerRadius::with_all(crate::theme::PILL))
    .with_padding_left(9.0)
    .with_padding_right(10.0)
    .with_padding_top(4.0)
    .with_padding_bottom(4.0)
    .finish()
}

/// Which coding agents get the connected services, each with its icon.
fn agent_access(model: &Model) -> Box<dyn Element> {
    use crate::agent::mcp_agent_sync::{prompt_agent, SyncAgent};
    use crate::workspace::PromptAgent;
    let (ui, theme) = (model.ui, model.theme);
    let switch = mui::notice(
        theme,
        ui,
        Tone::Info,
        &crate::i18n::translate("settings.integrations.tools-notice-title", "Dragent's tools work only in agents you start from Dragent"),
        Some(
            crate::i18n::translate("settings.integrations.claude-code-codex-and-opencode-get-them-when-dra", "Claude Code, Codex and OpenCode get them when Dragent starts them, for that session \
             only. Cursor, Gemini and Qwen read tools only from their own settings, so they get \
             them once you add Dragent there; started outside Dragent, they get no tools.")
                .into(),
        ),
        None,
    );

    let mut rows = vec![mui::list_row(
        ui,
        theme,
        Some(agent_tile(theme, PromptAgent::Dragent, true)),
        mui::medium(ui, crate::i18n::translate("settings.integrations.dragent", "Dragent"), 14.0, theme.main_text()),
        Some(crate::i18n::translate("settings.integrations.dragent-row-detail", "Always has them, and asks before it posts anything.").into()),
        vec![mui::pill(theme, ui, &crate::i18n::translate("settings.integrations.built-in", "Built in"), Tone::Info)],
    )];
    for agent in SyncAgent::ALL {
        let present = model.state.agents_present.contains(&agent);
        let at_launch = crate::integrations::agents::takes_tools_at_launch(agent);
        let allowed = model.state.tools_allowed.contains(&agent);
        let busy = model.state.tools_busy == Some(agent);
        let idle = model.state.tools_busy.is_none();
        let key = format!("agent-tools-{}", agent.key());
        let (detail, trailing): (String, Vec<Box<dyn Element>>) = match present {
            false => (
                crate::i18n::translate("settings.integrations.agent-not-found", "Not found on this computer.").into(),
                vec![mui::pill(theme, ui, &crate::i18n::translate("settings.integrations.not-installed", "Not installed"), Tone::Neutral)],
            ),
            true if at_launch => (
                crate::i18n::translate("settings.integrations.agent-at-launch", "Gets Dragent's tools when you start it from Dragent.").into(),
                vec![mui::pill(theme, ui, &crate::i18n::translate("settings.integrations.in-dragent", "In Dragent"), Tone::Success)],
            ),
            true if allowed => (
                crate::i18n::translate_fmt("settings.integrations.dragent-s-entry-is-in-s-settings-it-has-the-tool", "Dragent's entry is in {value}'s settings; it has the tools when you start it from Dragent.", &[("value", &(agent.label()).to_string())]),
                vec![
                    mui::pill(theme, ui, &crate::i18n::translate("settings.integrations.in-dragent-2", "In Dragent"), Tone::Success),
                    button(model, &key, None, &if busy { crate::i18n::translate("settings.integrations.removing", "Removing…") } else { crate::i18n::translate("settings.integrations.remove", "Remove") }, Variant::Ghost, idle, I::RemoveAgentTools(agent)),
                ],
            ),
            true => (
                crate::i18n::translate_fmt("settings.integrations.reads-tools-only-from-its-own-settings-add-drage", "Reads tools only from its own settings; add Dragent there to use them in {value}.", &[("value", &(agent.label()).to_string())]),
                vec![button(
                    model,
                    &key,
                    None,
                    &if busy { crate::i18n::translate("settings.integrations.adding", "Adding…") } else { crate::i18n::translate("settings.integrations.add-to-settings", "Add to settings") },
                    Variant::Secondary,
                    idle,
                    I::AllowAgentTools(agent),
                )],
            ),
        };
        rows.push(mui::list_row(
            ui,
            theme,
            Some(agent_tile(theme, prompt_agent(agent), present)),
            mui::medium(
                ui,
                agent.label(),
                13.5,
                if present {
                    theme.main_text()
                } else {
                    theme.sub_text()
                },
            ),
            Some(detail),
            trailing,
        ));
    }
    let problem = model.state.tools_error.clone().map(|error| {
        mui::notice(
            theme,
            ui,
            Tone::Error,
            &crate::i18n::translate("settings.integrations.tools-error", "An agent's settings couldn't be changed"),
            Some(error),
            None,
        )
    });
    let dev = dragent_paths::is_dev().then(|| {
        mui::notice(
            theme,
            ui,
            Tone::Neutral,
            &crate::i18n::translate("settings.integrations.dev-note", "Dev builds don't change other apps' settings."),
            None,
            None,
        )
    });

    let kept = if model.state.server {
        crate::i18n::translate("settings.integrations.your-connections-stay-on-this-computer-in-its-ke", "Your connections stay on this computer, in its keychain, and requests go straight to the service. \
         Connections shared with your team are kept encrypted on Dragent's server, so teammates can use them.")
    } else {
        crate::i18n::translate("settings.integrations.kept-local", "Connections are yours and stay on this computer, in its keychain.")
    };
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(28.0)
        .with_child(switch)
        .with_child(group(model, &crate::i18n::translate("settings.integrations.agents-group", "Agents"), mui::list_card(theme, rows)))
        .with_children(problem)
        .with_children(dev)
        .with_child(mui::notice(
            theme,
            ui,
            Tone::Neutral,
            &crate::i18n::translate("settings.integrations.automation-note", "Automation runs only read from these services unless the automation allows changes."),
            Some(kept.to_string()),
            None,
        ))
        .finish()
}

/// An agent's icon on a quiet tile, dimmed when it isn't installed.
fn agent_tile(
    theme: &Theme,
    agent: crate::workspace::PromptAgent,
    present: bool,
) -> Box<dyn Element> {
    Container::new(mui::sized(
        crate::workspace::prompt_agent_image(agent, theme, 18.0, if present { 1.0 } else { 0.45 }),
        32.0,
        32.0,
    ))
    .with_background_color(theme.surface_2())
    .with_border(Border::all(1.0).with_border_color(theme.outline()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(9.0)))
    .finish()
}

fn input(model: &Model, provider: Provider, field: &str) -> Option<Box<dyn Element>> {
    let editor = model.state.fields.get(&(provider, field))?;
    Some(shared_input(
        model.theme,
        editor,
        SharedInputOpts {
            height: Some(mui::CONTROL_HEIGHT),
            radius: mui::RADIUS_CONTROL,
            pad_left: 11.0,
            pad_right: 11.0,
            ..Default::default()
        },
    ))
}

fn button(
    model: &Model,
    key: &str,
    icon: Option<crate::icons::AppIcon>,
    label: &str,
    variant: Variant,
    enabled: bool,
    action: I,
) -> Box<dyn Element> {
    mui::button(
        model.theme,
        model.ui,
        model.view_id,
        (model.hover)(key),
        icon,
        label,
        variant,
        Size::Md,
        enabled,
        act(action),
    )
}

/// The open provider's dialog.
pub(crate) fn dialog(model: &Model) -> Option<Box<dyn Element>> {
    let provider = model.state.open?;
    let (ui, theme) = (model.ui, model.theme);
    let state = model.state;
    let status = state.statuses.get(&provider).cloned();
    let busy = state.busy == Some(provider);
    let key = provider.key();

    let title = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(12.0)
        .with_child(marks::tile(theme, ui, provider, 40.0))
        .with_child(
            Shrinkable::new(
                1.0,
                Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Start)
                    .with_spacing(3.0)
                    .with_child(mui::semibold(ui, provider.label(), 16.0, theme.main_text()))
                    .with_child(mui::text(
                        ui,
                        crate::i18n::translate_fmt(
                            "settings.integrations.link-its-items",
                            "{category} · Link its {item}s to a workspace",
                            &[("category", provider.category().label()), ("item", provider.item())],
                        ),
                        11.5,
                        theme.sub_text(),
                    ))
                    .finish(),
            )
            .finish(),
        )
        .finish();

    let mut body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(16.0)
        .with_child(mui::text(
            ui,
            provider.description(),
            13.0,
            theme.main_text(),
        ));
    let (help, _) = provider.help();
    let mut left: Option<Box<dyn Element>> = None;
    let mut actions: Vec<Box<dyn Element>> = Vec::new();
    let close = |label: &str, variant| {
        button(
            model,
            &format!("integration_close_{key}"),
            None,
            label,
            variant,
            true,
            I::Close,
        )
    };

    match (provider.auth(), &status) {
        (Auth::GithubCli, None) => {
            body = body.with_child(mui::notice(
                theme,
                ui,
                Tone::Neutral,
                &crate::i18n::translate("settings.integrations.githubcli-checking", "Checking the GitHub CLI…"),
                None,
                None,
            ));
            actions.push(close(&crate::i18n::translate("settings.integrations.githubcli-done", "Done"), Variant::Primary));
        }
        (Auth::GithubCli, Some(Status::Connected { account, .. })) => {
            body = body.with_child(mui::notice(
                theme,
                ui,
                Tone::Success,
                &match account {
                    Some(login) => crate::i18n::translate_fmt("settings.integrations.signed-in-as", "Signed in as {login}", &[("login", login.to_string().as_str())]),
                    None => crate::i18n::translate("settings.integrations.signed-in", "Signed in").to_string(),
                },
                Some(crate::i18n::translate("settings.integrations.through-cli", "Through the GitHub CLI. Issues and pull requests come from each project's own repository.").into()),
                None,
            ));
            actions.push(button(
                model,
                &format!("integration_refresh_{key}"),
                Some(crate::icons::AppIcon::RefreshCw),
                &crate::i18n::translate("settings.integrations.check-again", "Check again"),
                Variant::Secondary,
                true,
                I::Refresh,
            ));
            actions.push(close(&crate::i18n::translate("settings.integrations.githubcli-signedin-done", "Done"), Variant::Primary));
        }
        (Auth::GithubCli, Some(status)) => {
            let reason = match status {
                Status::Unavailable(reason) => reason.clone(),
                _ => crate::i18n::translate("settings.integrations.the-github-cli-isn-t-set-up", "The GitHub CLI isn't set up.").into(),
            };
            body = body.with_child(mui::notice(
                theme,
                ui,
                Tone::Warning,
                &reason,
                Some(help.to_string()),
                None,
            ));
            left = Some(button(
                model,
                &format!("integration_help_{key}"),
                None,
                &crate::i18n::translate("settings.integrations.get-cli", "Get the GitHub CLI"),
                Variant::Ghost,
                true,
                I::OpenHelp(provider),
            ));
            actions.push(button(
                model,
                &format!("integration_refresh_{key}"),
                Some(crate::icons::AppIcon::RefreshCw),
                &crate::i18n::translate("settings.integrations.check-again-2", "Check again"),
                Variant::Secondary,
                true,
                I::Refresh,
            ));
            actions.push(close(&crate::i18n::translate("settings.integrations.githubcli-unavailable-done", "Done"), Variant::Primary));
        }
        (_, Some(Status::Connected { account, source })) => {
            let team = matches!(source, Source::Team { .. });
            let disconnect = source.removable().then(|| {
                mui::button(
                    theme,
                    ui,
                    model.view_id,
                    (model.hover)(&format!("integration_disconnect_{key}")),
                    None,
                    &crate::i18n::translate("settings.integrations.disconnect", "Disconnect"),
                    Variant::Destructive,
                    Size::Xs,
                    true,
                    act(I::Disconnect(provider)),
                )
            });
            body = body.with_child(mui::list_card(
                theme,
                vec![mui::list_row(
                    ui,
                    theme,
                    Some(if team {
                        mui::pill(theme, ui, &crate::i18n::translate("settings.integrations.pill-team-2", "Team"), Tone::Info)
                    } else {
                        mui::pill(theme, ui, &crate::i18n::translate("settings.integrations.pill-connected-2", "Connected"), Tone::Success)
                    }),
                    mui::medium(
                        ui,
                        account
                            .clone()
                            .unwrap_or_else(|| provider.label().to_string()),
                        14.0,
                        theme.main_text(),
                    ),
                    Some(source.label().to_string()),
                    disconnect.into_iter().collect(),
                )],
            ));
            body = body.with_child(mui::text(
                ui,
                crate::i18n::translate_fmt("settings.integrations.link-with-on-the-new-workspace-screen-the-agent", "Link {value} with + on the new-workspace screen; the agent gets its text and its branch is named after it.", &[("value", &(provider.an_item()).to_string())]),
                11.5,
                theme.sub_text(),
            ));
            actions.push(close(&crate::i18n::translate("settings.integrations.connected-done", "Done"), Variant::Primary));
        }
        (Auth::OAuth(_), _) => {
            if let Some(reason) = provider.unavailable() {
                body = body.with_child(mui::notice(
                    theme,
                    ui,
                    Tone::Warning,
                    reason,
                    Some(crate::i18n::translate_fmt("settings.integrations.needs-app-registered", "{provider} needs Dragent's own app registered with {service}; it comes in a later release.", &[("provider", provider.label()), ("service", if provider == Provider::Gmail { "Google" } else { "Microsoft" })])),
                    None,
                ));
                actions.push(close(&crate::i18n::translate("settings.integrations.dialog-close", "Close"), Variant::Primary));
            } else {
                body = body.with_child(mui::notice(
                    theme,
                    ui,
                    Tone::Info,
                    &crate::i18n::translate("settings.integrations.signin-title", "You'll sign in in your browser"),
                    Some(help.to_string()),
                    None,
                ));
                actions.push(close(&crate::i18n::translate("settings.mobile.remove-cancel", "Cancel"), Variant::Secondary));
                let label = if busy {
                    crate::i18n::translate("settings.integrations.signin-waiting", "Waiting for the browser…").to_string()
                } else {
                    crate::i18n::translate_fmt("settings.integrations.sign-in-with", "Sign in with {value}", &[("value", &(if provider == Provider::Gmail {
                            crate::i18n::translate("settings.integrations.google", "Google")
                        } else {
                            crate::i18n::translate("settings.integrations.microsoft", "Microsoft")
                        }).to_string())])
                };
                actions.push(button(
                    model,
                    &format!("integration_connect_{key}"),
                    None,
                    &label,
                    Variant::Primary,
                    !busy,
                    I::Connect(provider),
                ));
            }
        }
        (Auth::Fields(fields), _) => {
            let mut form = Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(14.0);
            if state.server && state.admin && provider.shareable() {
                let choice = mui::segmented(
                    theme,
                    ui,
                    model.view_id,
                    vec![
                        mui::Segment {
                            hover: (model.hover)(&format!("integration_mine_{key}")),
                            icon: None,
                            label: crate::i18n::translate("settings.integrations.just-me", "Just me").into(),
                            selected: !state.shared,
                            action: act(I::SetShared(false)),
                        },
                        mui::Segment {
                            hover: (model.hover)(&format!("integration_team_{key}")),
                            icon: None,
                            label: crate::i18n::translate("settings.integrations.everyone-in-team", "Everyone in the team").into(),
                            selected: state.shared,
                            action: act(I::SetShared(true)),
                        },
                    ],
                    true,
                );
                let hint = if state.shared {
                    crate::i18n::translate("settings.integrations.shared-hint", "Everyone in the organization, and their agents, use this key. Use a key that belongs to the workspace, not to a person.")
                } else {
                    crate::i18n::translate("settings.integrations.mine-hint", "Only you, and your agents, use this key.")
                };
                form = form.with_child(mui::field(ui, theme, &crate::i18n::translate("settings.integrations.who-uses-it", "Who uses it"), choice, Some(&hint)));
            }
            for field in fields {
                let Some(control) = input(model, provider, field.id) else {
                    continue;
                };
                let hint = field.default.map(|default| {
                    crate::i18n::translate_fmt("settings.integrations.leave-empty-for", "Leave empty for {value}.", &[("value", &(default.trim_start_matches("https://")).to_string())])
                });
                form =
                    form.with_child(mui::field(ui, theme, field.label, control, hint.as_deref()));
            }
            body = body.with_child(form.finish());
            body = body.with_child(mui::notice(theme, ui, Tone::Neutral, help, None, None));
            if provider == Provider::Github {
                body = body.with_child(mui::notice(
                    theme,
                    ui,
                    Tone::Info,
                    &crate::i18n::translate("settings.integrations.prefer-the-github-cli", "Prefer the GitHub CLI?"),
                    Some(
                        crate::i18n::translate("settings.integrations.install-gh-from-cli-github-com-then-run-gh-auth", "Install gh from cli.github.com, then run gh auth login in a terminal.")
                            .into(),
                    ),
                    Some(button(
                        model,
                        "integration_gh_help",
                        None,
                        &crate::i18n::translate("settings.integrations.get-gh", "Get gh"),
                        Variant::Link,
                        true,
                        I::OpenGithubCli,
                    )),
                ));
            }
            left = Some(button(
                model,
                &format!("integration_help_{key}"),
                None,
                &crate::i18n::translate("settings.integrations.where-to-find-it", "Where to find it"),
                Variant::Link,
                true,
                I::OpenHelp(provider),
            ));
            actions.push(close(&crate::i18n::translate("settings.integrations.fields-cancel", "Cancel"), Variant::Secondary));
            actions.push(button(
                model,
                &format!("integration_connect_{key}"),
                None,
                &if busy { crate::i18n::translate("settings.integrations.checking", "Checking…") } else { crate::i18n::translate("settings.integrations.connect", "Connect").to_string() },
                Variant::Primary,
                !busy,
                I::Connect(provider),
            ));
        }
    }
    if let Some((_, error)) = state
        .error
        .as_ref()
        .filter(|(errored, _)| *errored == provider)
    {
        body = body.with_child(mui::notice(
            theme,
            ui,
            Tone::Error,
            &crate::i18n::translate("settings.integrations.that-didnt-work", "That didn't work"),
            Some(error.clone()),
            None,
        ));
    }

    Some(mui::dialog(
        theme,
        ui,
        model.view_id,
        (model.hover)(&format!("integration_x_{key}")),
        &state.scroll,
        title,
        body.finish(),
        Some(mui::dialog_footer(left, actions)),
        DIALOG_WIDTH,
        Some(act(I::Close)),
    ))
}
