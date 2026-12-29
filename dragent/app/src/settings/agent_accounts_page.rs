//! Settings → Provider accounts as it is drawn: the machine picker, a section
//! per provider with its accounts, and the full screen switches.
use super::agent_accounts::*;
use super::widgets::{page_header, SelectItem};
use super::{SettingsAction, SettingsView};
use crate::icons::{render_icon, AppIcon};
use crate::machine_ui::{self as mui, Size, Variant};
use dragent_host::agent_accounts::Selection;
use dragent_host::provider_accounts as pa;
use warpui::color::ColorU;
use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded, Flex, MainAxisSize,
    ParentElement,
};
use warpui::fonts::FamilyId;
use warpui::SingletonEntity;
use warpui_core::elements::Hoverable;
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};

/// Where an account stands, as its status chip says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    Idle,
    Ready,
    Warning,
    Error,
}

pub(crate) fn tone_color(theme: &crate::theme::Theme, tone: Tone) -> ColorU {
    match tone {
        Tone::Idle => theme.disabled_text(),
        Tone::Ready => theme.ui_green(),
        Tone::Warning => theme.ui_yellow(),
        Tone::Error => theme.ui_red(),
    }
}

/// The account's status line: tone and headline.
pub(crate) fn account_status(
    snapshot: &MachineSnapshot,
    account: &AccountRef,
    usage_note: Option<&str>,
) -> (Tone, String) {
    if !snapshot.enabled(account) {
        return (Tone::Idle, crate::i18n::translate("settings.widgets.status-disabled", "Disabled").into());
    }
    let Some(provider) = snapshot.provider_of(account) else {
        return (Tone::Idle, crate::i18n::translate("settings.agent_accounts.checking-account-status", "Checking account status").into());
    };
    let Some(identity) = snapshot.identity_for(&provider, account.target()) else {
        if matches!(account, AccountRef::System(_))
            && !snapshot.loading
            && !snapshot.installed.is_empty()
            && !snapshot.installed.contains(&provider)
        {
            return (Tone::Error, crate::i18n::translate("settings.agent_accounts.unavailable", "Unavailable").into());
        }
        return (Tone::Idle, crate::i18n::translate("settings.agent_accounts.checking-account-status-2", "Checking account status").into());
    };
    if let Some(error) = identity.error.as_deref() {
        let lower = error.to_lowercase();
        if lower.contains("sign in") || lower.contains("set up for") {
            return (Tone::Warning, crate::i18n::translate("settings.agent_accounts.needs-attention", "Needs attention").into());
        }
        return (Tone::Error, crate::i18n::translate("settings.agent_accounts.unavailable", "Unavailable").into());
    }
    if identity.unknown {
        return (Tone::Ready, crate::i18n::translate("settings.agent_accounts.available", "Available").into());
    }
    if !identity.signed_in {
        return (Tone::Warning, crate::i18n::translate("settings.agent_accounts.not-authenticated", "Not authenticated").into());
    }
    if provider == "claude" && usage_note.is_some_and(|n| n.to_lowercase().contains("sign in")) {
        return (Tone::Warning, crate::i18n::translate("settings.agent_accounts.usage-needs-attention", "Usage needs attention").into());
    }
    // The plan shows on the identity line under it.
    let headline = if provider == "claude" {
        crate::i18n::translate("settings.agent_accounts.signed-in-locally", "Signed in locally")
    } else {
        crate::i18n::translate("settings.agent_accounts.authenticated", "Authenticated")
    };
    (Tone::Ready, headline.into())
}

/// Switched on, CLI there, and clearly not signed in.
pub(crate) fn needs_sign_in(snapshot: &MachineSnapshot, account: &AccountRef) -> bool {
    let Some(provider) = snapshot.provider_of(account) else {
        return false;
    };
    snapshot.enabled(account)
        && snapshot
            .identity_for(&provider, account.target())
            .is_some_and(|i| !i.signed_in && !i.unknown && i.error.is_none())
}

/// The names of the accent swatches, drawn in the theme's own colours.
pub(crate) const ACCENTS: [&str; 6] = ["red", "orange", "green", "cyan", "blue", "purple"];

/// An accent's colour in this theme.
pub(crate) fn accent_color(theme: &crate::theme::Theme, name: &str) -> Option<ColorU> {
    Some(match name {
        "red" => theme.ansi(1),
        "orange" => theme.ui_yellow(),
        "green" => theme.ansi(2),
        "cyan" => theme.ansi(6),
        "blue" => theme.ansi(4),
        "purple" => theme.ansi(5),
        _ => return None,
    })
}

fn act(action: AccountAction) -> SettingsAction {
    SettingsAction::AgentAccount(action)
}

pub fn render(
    view: &SettingsView,
    theme: &crate::theme::Theme,
    app: &warpui::AppContext,
) -> Box<dyn Element> {
    let font = view.ui_font;
    let state = &view.agent_accounts;
    let mut page = Flex::column()
        .with_main_axis_size(MainAxisSize::Min)
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    if state.open.is_none() {
        page = page
            .with_child(page_header(
                theme,
                font,
                &crate::i18n::translate("settings.agent_accounts.provider-accounts", "Provider accounts"),
                &crate::i18n::translate("settings.agent_accounts.sign-in-to-each-agent-with-as-many-accounts-as-y", "Sign in to each agent with as many accounts as you need. Every account keeps its own login, usage and terminal command."),
            ))
            .with_child(Container::new(machine_picker(view, theme, app)).with_padding_bottom(24.0).finish());
    }
    if let Some((title, body)) = &state.notice {
        page = page.with_child(
            Container::new(mui::notice(
                theme,
                font,
                mui::Tone::Success,
                title,
                Some(body.clone()),
                Some(mui::button(
                    theme,
                    font,
                    view.view_id,
                    view.hover("accounts-notice-close"),
                    Some(AppIcon::XClose),
                    "",
                    Variant::Ghost,
                    Size::Xs,
                    true,
                    act(AccountAction::DismissNotice),
                )),
            ))
            .with_padding_bottom(16.0)
            .finish(),
        );
    }
    let snapshot = state.snapshot();
    if let Some(error) = snapshot.error.clone() {
        page = page.with_child(
            Container::new(mui::text(font, error, 11.5, theme.sub_text()))
                .with_padding_bottom(12.0)
                .finish(),
        );
        if snapshot.not_connected {
            return page.finish();
        }
    }
    if let Some(account) = &state.open {
        return page
            .with_child(super::agent_account_detail::render(
                view, theme, &snapshot, account, app,
            ))
            .finish();
    }
    if snapshot.loading && snapshot.profiles.is_empty() && snapshot.identities.is_empty() {
        return page
            .with_child(empty_block(theme, font, &crate::i18n::translate("settings.agent-accounts.checking-accounts", "Checking accounts…"), false))
            .finish();
    }
    let full_screen = super::agent_screen::render(view, theme, &snapshot);
    let listed = snapshot.listed();
    if listed.is_empty() {
        return page
            .with_child(empty_block(
                theme,
                font,
                &crate::i18n::translate("settings.agent_accounts.turn-on-an-agent-under-providers-before-adding-a", "Turn on an agent under Providers before adding accounts for it."),
                true,
            ))
            .with_children(full_screen)
            .finish();
    }
    let mut sections = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(24.0);
    for provider in &listed {
        sections = sections.with_child(provider_section(view, theme, &snapshot, provider));
    }
    page = page.with_child(sections.finish());
    let missing: Vec<String> = pa::PROVIDERS
        .iter()
        .filter(|p| !listed.contains(p))
        .map(|p| pa::provider_name(p))
        .collect();
    let mut notes = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(6.0);
    if !missing.is_empty() && !snapshot.installed.is_empty() {
        notes = notes.with_child(mui::text(
            font,
            crate::i18n::translate_fmt("settings.agent_accounts.missing-install-them-under-providers-to-start-ad", "Missing: {value}. Install them under Providers to start adding accounts.", &[("value", &(missing.join(", ")).to_string())]),
            11.5,
            theme.sub_text(),
        ));
    }
    notes = notes.with_child(mui::text(
        font,
        crate::i18n::translate("settings.agent_accounts.each-chat-keeps-the-account-it-began-with-choose", "Each chat keeps the account it began with. Choose the account for a fresh chat in the model picker. Providers is where CLI versions, updates and executable paths are managed."),
        11.5,
        theme.sub_text(),
    ));
    page.with_child(
        Container::new(notes.finish())
            .with_padding_top(16.0)
            .finish(),
    )
    .with_children(full_screen)
    .finish()
}

/// Settings → Agent's "Agent and account" row: which provider and account
/// new chats start on. Lists every turned-on account of the providers on
/// this computer.
pub(crate) fn new_chat_default_row(
    view: &SettingsView,
    theme: &crate::theme::Theme,
) -> Box<dyn Element> {
    let font = view.ui_font;
    let snapshot = view
        .agent_accounts
        .snapshots
        .get("")
        .cloned()
        .unwrap_or_default();
    let default_agent = view.app_settings.agent.default_agent.clone();
    let mut items = Vec::new();
    let mut current = None;
    for provider in snapshot.listed() {
        let accounts = snapshot.accounts_of(provider);
        let lone = accounts.len() == 1;
        let chosen = snapshot
            .defaults
            .get(provider)
            .cloned()
            .unwrap_or(Selection::System);
        for account in accounts.iter().filter(|a| snapshot.enabled(a)) {
            let selection = match account {
                AccountRef::System(_) => Selection::System,
                AccountRef::Profile(id) => Selection::Profile(*id),
            };
            // The default account is the provider itself unless renamed.
            let label = if lone || snapshot.label_of(account) == pa::provider_name(provider) {
                pa::provider_name(provider)
            } else {
                format!(
                    "{} · {}",
                    pa::provider_name(provider),
                    snapshot.label_of(account)
                )
            };
            let is_current = default_agent.as_deref() == Some(provider)
                && (chosen == selection
                    || (selection == Selection::System && chosen == Selection::Inherit));
            if is_current {
                current = Some(label.clone());
            }
            items.push(SelectItem {
                label,
                selected: is_current,
                enabled: true,
                hover: view.hover(&format!("new-chat-account-{provider}-{}", account.key())),
                action: act(AccountAction::NewChatDefault {
                    provider: provider.to_string(),
                    selection,
                }),
            });
        }
    }
    let enabled = !items.is_empty();
    let label = current.unwrap_or_else(|| crate::i18n::translate("settings.agent_accounts.choose-an-enabled-account", "Choose an enabled account").to_string());
    let control = crate::settings::widgets::select_control(
        theme,
        font,
        view.view_id,
        view.hover("new-chat-account"),
        &label,
        280.0,
        enabled && view.picker_open("new_chat_account"),
        SettingsAction::TogglePicker("new_chat_account".to_string()),
        items,
    );
    crate::settings::widgets::setting_row(
        theme,
        font,
        &crate::i18n::translate("settings.agent_accounts.agent-and-account", "Agent and account"),
        Some(&crate::i18n::translate("settings.agent_accounts.fresh-chats-begin-on-this-account-until-you-choo", "Fresh chats begin on this account until you choose a different one in the model picker; from then on your latest pick is used.")),
        control,
    )
}

/// A dashed empty state.
pub(crate) fn empty_block(
    theme: &crate::theme::Theme,
    font: FamilyId,
    message: &str,
    tall: bool,
) -> Box<dyn Element> {
    Container::new(
        Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_child(
                Expanded::new(
                    1.0,
                    warpui::elements::Align::new(mui::text(font, message, 11.5, theme.sub_text()))
                        .finish(),
                )
                .finish(),
            )
            .finish(),
    )
    .with_border(Border {
        dash: Some(warpui_core::scene::Dash {
            dash_length: 4.0,
            gap_length: 3.0,
            force_consistent_gap_length: false,
        }),
        ..Border::all(1.0).with_border_color(theme.outline())
    })
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(mui::RADIUS_CARD)))
    .with_padding_left(16.0)
    .with_padding_right(16.0)
    .with_padding_top(if tall { 40.0 } else { 24.0 })
    .with_padding_bottom(if tall { 40.0 } else { 24.0 })
    .finish()
}

pub(super) fn machine_label_for(app: &warpui::AppContext, machine_id: &Option<String>) -> String {
    match machine_id {
        None => crate::i18n::translate("settings.agent-accounts.this-computer-3", "This computer"),
        Some(id) => {
            let store = crate::settings::machines_store::MachinesStore::handle(app);
            store
                .read(app, |s, _| s.machine(id).map(|m| m.name()))
                .unwrap_or_else(|| id.clone())
        }
    }
}

/// Machine picker at the top of the page.
fn machine_picker(
    view: &SettingsView,
    theme: &crate::theme::Theme,
    app: &warpui::AppContext,
) -> Box<dyn Element> {
    let font = view.ui_font;
    let store = crate::settings::machines_store::MachinesStore::handle(app);
    let machines: Vec<(String, String)> = store.read(app, |s, _| {
        s.registry
            .machines
            .iter()
            .map(|m| (m.id.clone(), m.name()))
            .collect()
    });
    let current = machine_label_for(app, &view.agent_accounts.selected);
    let mut items = vec![SelectItem {
        label: crate::i18n::translate("settings.agent-accounts.this-computer-4", "This computer"),
        selected: view.agent_accounts.selected.is_none(),
        enabled: true,
        hover: view.hover("accounts-machine-local"),
        action: act(AccountAction::SelectMachine(None)),
    }];
    for (id, name) in machines {
        let selected = view.agent_accounts.selected.as_deref() == Some(id.as_str());
        items.push(SelectItem {
            label: name,
            selected,
            enabled: true,
            hover: view.hover(&format!("accounts-machine-{id}")),
            action: act(AccountAction::SelectMachine(Some(id))),
        });
    }
    Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(12.0)
        .with_child(crate::settings::widgets::title_text(crate::i18n::translate("settings.agent-accounts.machine", "Machine"), font).with_color(theme.main_text()).finish())
        .with_child(crate::settings::widgets::select_control(
            theme,
            font,
            view.view_id,
            view.hover("accounts-machine-picker"),
            &current,
            280.0,
            view.picker_open("accounts_machine"),
            SettingsAction::TogglePicker("accounts_machine".to_string()),
            items,
        ))
        .finish()
}

/// The provider's icon, as everywhere an agent is shown.
pub(crate) fn provider_icon(
    theme: &crate::theme::Theme,
    provider: &str,
    size: f32,
) -> Box<dyn Element> {
    match crate::workspace::PromptAgent::ALL
        .into_iter()
        .find(|a| a.command_key() == provider)
    {
        Some(agent) => crate::workspace::agent_image(agent, theme, size, 1.0),
        None => render_icon(AppIcon::Agent, theme.sub_text(), size),
    }
}

/// The account's tile: the provider icon on a soft square, washed with the
/// account's accent when it has one.
pub(crate) fn avatar(
    theme: &crate::theme::Theme,
    provider: &str,
    accent: Option<&str>,
    size: f32,
    icon: f32,
) -> Box<dyn Element> {
    let accent = accent.and_then(|a| accent_color(theme, a));
    let (fill, ring) = match accent {
        Some(color) => (mui::alpha(color, 36), mui::alpha(color, 115)),
        None => (theme.surface_2(), theme.outline()),
    };
    ConstrainedBox::new(
        Container::new(warpui::elements::Align::new(provider_icon(theme, provider, icon)).finish())
            .with_background_color(fill)
            .with_border(Border::all(1.0).with_border_color(ring))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
            .finish(),
    )
    .with_width(size)
    .with_height(size)
    .finish()
}

/// "Default", in a thin pill.
pub(crate) fn default_badge(theme: &crate::theme::Theme, font: FamilyId) -> Box<dyn Element> {
    mui::hug(
        Container::new(mui::medium(font, crate::i18n::translate("settings.agent-accounts.default", "Default"), 10.0, theme.sub_text()))
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
            .with_padding_left(6.0)
            .with_padding_right(6.0)
            .with_padding_top(1.0)
            .with_padding_bottom(1.0)
            .finish(),
    )
}

/// A status dot and headline.
pub(crate) fn status_chip(
    theme: &crate::theme::Theme,
    font: FamilyId,
    tone: Tone,
    headline: &str,
) -> Box<dyn Element> {
    Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.0)
        .with_child(dot(tone_color(theme, tone), 8.0))
        .with_child(mui::line(font, headline, 11.0, theme.sub_text()))
        .finish()
}

pub(crate) fn dot(color: ColorU, size: f32) -> Box<dyn Element> {
    ConstrainedBox::new(
        Container::new(Empty::new().finish())
            .with_background_color(color)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(size / 2.0)))
            .finish(),
    )
    .with_width(size)
    .with_height(size)
    .finish()
}

/// One provider: its name with Import directory and Add account, then a
/// card of its accounts.
fn provider_section(
    view: &SettingsView,
    theme: &crate::theme::Theme,
    snapshot: &MachineSnapshot,
    provider: &str,
) -> Box<dyn Element> {
    let font = view.ui_font;
    let local = view.agent_accounts.selected.is_none();
    let import = {
        let theme_c = *theme;
        let view_id = view.view_id;
        let button_hover = view.hover(&format!("accounts-import-{provider}"));
        let tip = if local {
            crate::i18n::translate_fmt("settings.agent_accounts.turn-a-folder-you-already-have-into-an-account-l", "Turn a {value} folder you already have into an account, leaving it where it is.", &[("value", &(pa::provider_name(provider)).to_string())])
        } else {
            crate::i18n::translate("settings.agent_accounts.directory-import-is-available-for-this-computer", "Directory import is available for this computer's accounts.").to_string()
        };
        let provider = provider.to_string();
        Hoverable::new(
            view.hover(&format!("accounts-import-tip-{provider}")),
            move |state| {
                let button = mui::button(
                    &theme_c,
                    font,
                    view_id,
                    button_hover.clone(),
                    Some(AppIcon::FolderOpen),
                    &crate::i18n::translate("settings.agent_accounts.import-directory", "Import directory"),
                    Variant::Ghost,
                    Size::Xs,
                    local,
                    act(AccountAction::Import(provider.clone())),
                );
                mui::with_tooltip(&theme_c, font, button, state.is_hovered(), &tip)
            },
        )
        .finish()
    };
    let add = mui::button(
        theme,
        font,
        view.view_id,
        view.hover(&format!("accounts-add-{provider}")),
        Some(AppIcon::Plus),
        &crate::i18n::translate("settings.agent-accounts.add-account", "Add account"),
        Variant::Secondary,
        Size::Xs,
        true,
        act(AccountAction::StartAdd(provider.to_string())),
    );
    let header = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(
            Expanded::new(
                1.0,
                Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(8.0)
                        .with_child(provider_icon(theme, provider, 16.0))
                        .with_child(crate::settings::widgets::section_title(theme, font, &pa::provider_name(provider)))
                        .finish(),
            )
            .finish(),
        )
        .with_child(import)
        .with_child(add)
        .finish();
    let accounts = snapshot.accounts_of(provider);
    let many = accounts.len() > 1;
    let rows: Vec<Box<dyn Element>> = accounts
        .iter()
        .map(|account| account_row(view, theme, snapshot, provider, account, many))
        .collect();
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(8.0)
        .with_child(header)
        .with_child(mui::list_card(theme, rows))
        .finish()
}

/// One account row: tile, name (+ Default), status, identity, usage, then
/// Sign in, the switch and the way in.
fn account_row(
    view: &SettingsView,
    theme: &crate::theme::Theme,
    snapshot: &MachineSnapshot,
    provider: &str,
    account: &AccountRef,
    many: bool,
) -> Box<dyn Element> {
    let font = view.ui_font;
    let state = &view.agent_accounts;
    let key = format!("{}-{}", snapshot_key(&state.selected), account.key());
    let label = snapshot.label_of(account);
    let enabled = snapshot.enabled(account);
    let usage = state
        .usage_of(provider, account)
        .and_then(|u| u.usage.as_ref());
    let (tone, headline) = account_status(snapshot, account, usage.and_then(|u| u.note.as_deref()));
    let identity = snapshot.identity_for(provider, account.target());
    let email = identity
        .and_then(|i| i.email.clone())
        .filter(|e| !e.is_empty());
    let plan = usage
        .and_then(|u| u.plan.clone())
        .or_else(|| identity.and_then(|i| i.plan.clone()));
    let mut title = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(
            warpui::elements::Shrinkable::new(1.0, {
                let id = view.view_id;
                let open = account.clone();
                let label = label.clone();
                let theme = *theme;
                // A turned-off account reads dimmed, like the reference's 60%.
                let color = if enabled {
                    theme.main_text()
                } else {
                    theme.disabled_text()
                };
                Hoverable::new(view.hover(&format!("accounts-label-{key}")), move |_| {
                    mui::medium(font, label.clone(), 13.0, color)
                })
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action_for(id, act(AccountAction::Open(open.clone())))
                })
                .finish()
            })
            .finish(),
        );
    if many && matches!(account, AccountRef::System(_)) {
        title = title.with_child(default_badge(theme, font));
    }
    let mut text = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(2.0)
        .with_child(title.finish())
        .with_child(status_chip(theme, font, tone, &headline));
    let identity_line = match (email, plan.clone()) {
        (Some(email), Some(plan)) => Some(format!("{email} · {plan}")),
        (Some(email), None) => Some(email),
        (None, Some(plan)) if tone == Tone::Ready => Some(plan),
        _ => None,
    };
    let quiet = if enabled {
        theme.sub_text()
    } else {
        theme.disabled_text()
    };
    if let Some(line) = identity_line {
        text = text.with_child(mui::line(font, line, 12.0, quiet));
    }
    if let Some(summary) = usage
        .filter(|u| u.note.is_none() || !u.windows.is_empty())
        .and_then(|u| usage_summary(u, now_secs()))
    {
        text = text.with_child(mui::line(font, summary, 12.0, quiet));
    }
    let mut row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(12.0)
        .with_child(avatar(
            theme,
            provider,
            snapshot.accent_of(account).as_deref(),
            32.0,
            16.0,
        ))
        .with_child(Expanded::new(1.0, text.finish()).finish());
    let mut actions = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(8.0);
    if needs_sign_in(snapshot, account) && !state.starting_sign_in {
        actions = actions.with_child(mui::button(
            theme,
            font,
            view.view_id,
            view.hover(&format!("accounts-signin-{key}")),
            None,
            &crate::i18n::translate("settings.agent-accounts.sign-in", "Sign in"),
            Variant::Secondary,
            Size::Xs,
            true,
            act(AccountAction::SignIn(account.clone())),
        ));
    }
    actions = actions
        .with_child(mui::switch(
            theme,
            view.view_id,
            view.hover(&format!("accounts-switch-{key}")),
            enabled,
            act(AccountAction::SetEnabled(account.clone(), !enabled)),
        ))
        .with_child(mui::button(
            theme,
            font,
            view.view_id,
            view.hover(&format!("accounts-open-{key}")),
            Some(AppIcon::ChevronRight),
            "",
            Variant::Ghost,
            Size::Xs,
            true,
            act(AccountAction::Open(account.clone())),
        ));
    row = row.with_child(crate::settings::widgets::trailing_control(
        actions.finish(),
        12.0,
    ));
    Container::new(row.finish())
        .with_padding_left(crate::settings::widgets::ROW_INSET_X)
        .with_padding_right(crate::settings::widgets::ROW_INSET_X)
        .with_padding_top(10.0)
        .with_padding_bottom(10.0)
        .finish()
}

/// The agent menu under Settings' Agent chip: unused here since providers
/// are listed as sections; kept so the chip's overlay still has a menu.
pub fn render_agent_menu(view: &SettingsView, theme: &crate::theme::Theme) -> Box<dyn Element> {
    let _ = (view, theme);
    Empty::new().finish()
}
