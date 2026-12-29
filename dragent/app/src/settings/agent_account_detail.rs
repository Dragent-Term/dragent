//! One provider account's editor: its header (tile, name, status, Sign in,
//! Remove or Reset), then Identity, Runtime and Environment, with its usage
//! card above.
use super::agent_accounts::{
    accent_color, account_status, avatar, default_badge, dot, empty_block, now_secs, tone_color,
    AccountAction, AccountRef, MachineSnapshot, Tone, ACCENTS,
};
use super::{SettingsAction, SettingsView};
use crate::workspace::spread_row::SpreadRow;
use crate::workspace::usage_words::window_name;
use crate::icons::{render_icon, AppIcon};
use crate::machine_ui::{self as mui, Size, Variant};
use crate::shared_input::{shared_input, SharedInputOpts};
use crate::theme::Theme;
use crate::workspace::InputEditor;
use dragent_host::provider_accounts as pa;
use warpui::elements::{
    Align, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded, Flex,
    MainAxisSize, ParentElement,
};
use warpui::fonts::FamilyId;
use warpui::ViewHandle;
use warpui_core::elements::Hoverable;
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};

fn act(action: AccountAction) -> SettingsAction {
    SettingsAction::AgentAccount(action)
}

/// A text field at the compact control height.
pub(crate) fn input(theme: &Theme, editor: &ViewHandle<InputEditor>) -> Box<dyn Element> {
    shared_input(
        theme,
        editor,
        SharedInputOpts {
            height: Some(mui::CONTROL_HEIGHT_SM + 2.0),
            radius: mui::RADIUS_CONTROL,
            pad_left: 10.0,
            pad_right: 10.0,
            pad_top: 0.0,
            pad_bottom: 0.0,
            background: Some(theme.surface_1()),
            border: Some(theme.outline()),
            ..Default::default()
        },
    )
}

/// A field label (12px medium) over its control, with optional help.
pub(crate) fn labelled(
    theme: &Theme,
    font: FamilyId,
    label: &str,
    control: Box<dyn Element>,
    help: Option<(String, bool)>,
) -> Box<dyn Element> {
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(4.0)
        .with_child(mui::medium(font, label, 12.0, theme.main_text()))
        .with_child(control);
    if let Some((help, error)) = help {
        column = column.with_child(mui::text(
            font,
            help,
            12.0,
            if error {
                theme.ui_red()
            } else {
                theme.sub_text()
            },
        ));
    }
    column.finish()
}

/// The accent swatches: none, then each theme colour.
pub(crate) fn accent_control(
    view: &SettingsView,
    theme: &Theme,
    key: &str,
    current: Option<&str>,
    pick: impl Fn(Option<String>) -> AccountAction,
) -> Box<dyn Element> {
    let mut row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(6.0);
    let options = std::iter::once(None).chain(ACCENTS.iter().map(|a| Some(a.to_string())));
    for option in options {
        let selected = option.as_deref() == current;
        let color = option.as_deref().and_then(|name| accent_color(theme, name));
        let action = act(pick(option.clone()));
        let id = view.view_id;
        let theme_c = *theme;
        let swatch = Hoverable::new(
            view.hover(&format!(
                "accent-{key}-{}",
                option.as_deref().unwrap_or("none")
            )),
            move |state| {
                let ring = if selected {
                    theme_c.main_text()
                } else if state.is_hovered() {
                    theme_c.border()
                } else {
                    theme_c.outline()
                };
                let inner: Box<dyn Element> = match color {
                    Some(color) => dot(color, 14.0),
                    None => render_icon(AppIcon::XClose, theme_c.disabled_text(), 10.0),
                };
                ConstrainedBox::new(
                    Container::new(Align::new(inner).finish())
                        .with_border(
                            Border::all(if selected { 2.0 } else { 1.0 }).with_border_color(ring),
                        )
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(11.0)))
                        .finish(),
                )
                .with_width(22.0)
                .with_height(22.0)
                .finish()
            },
        )
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(id, action.clone()))
        .finish();
        row = row.with_child(swatch);
    }
    ConstrainedBox::new(row.finish())
        .with_min_height(28.0)
        .finish()
}

/// A provider's identity folder field: its label, placeholder and help.
pub(crate) fn dir_field(provider: &str) -> Option<(&'static str, &'static str, &'static str)> {
    match provider {
        "codex" => Some((
            "CODEX_HOME path",
            "~/.codex-work",
            crate::i18n::intern_label(crate::i18n::translate("settings.agent_account_detail.no-folder-set-dragent-stores-this-account-s-logi", "No folder set: Dragent stores this account's login in a folder of its own.")),
        )),
        "claude" => Some((
            crate::i18n::intern_label(crate::i18n::translate("settings.agent_account_detail.claude-config-directory", "Claude config directory")),
            "~/.claude-work",
            crate::i18n::intern_label(crate::i18n::translate("settings.agent_account_detail.no-folder-set-pick-a-claude-folder-to-reuse", "No folder set: Dragent stores this account's login in a folder of its own. Pick one to reuse a Claude config folder that is already signed in.")),
        )),
        "pi" | "omp" => None,
        _ => Some((
            crate::i18n::intern_label(crate::i18n::translate("settings.agent_account_detail.profile-directory", "Profile directory")),
            crate::i18n::intern_label(crate::i18n::translate("settings.agent_account_detail.provider-account-directory", "Provider account directory")),
            crate::i18n::intern_label(crate::i18n::translate("settings.agent_account_detail.this-account-reads-its-provider-settings-from-he", "This account reads its provider settings from here; your shell files stay untouched.")),
        )),
    }
}

/// The detail view: back, usage card, editor.
pub fn render(
    view: &SettingsView,
    theme: &Theme,
    snapshot: &MachineSnapshot,
    account: &AccountRef,
    app: &warpui::AppContext,
) -> Box<dyn Element> {
    let font = view.ui_font;
    let back = Container::new(mui::button(
        theme,
        font,
        view.view_id,
        view.hover("accounts-back"),
        Some(AppIcon::ChevronLeft),
        &crate::i18n::translate("settings.agent_account_detail.provider-accounts", "Provider accounts"),
        Variant::Ghost,
        Size::Xs,
        true,
        act(AccountAction::Back),
    ))
    .with_margin_left(-8.0)
    .finish();
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(24.0)
        .with_child(mui::hug(back));
    let Some(provider) = snapshot.provider_of(account) else {
        return column
            .with_child(empty_block(
                theme,
                font,
                &crate::i18n::translate("settings.agent_account_detail.we-can-t-find-this-account-it-was-probably-delet", "We can't find this account. It was probably deleted."),
                true,
            ))
            .finish();
    };
    if let Some(usage) = view.agent_accounts.usage_of(&provider, account) {
        let label = snapshot.label_of(account);
        let label = (label != pa::provider_name(&provider)).then_some(label);
        column = column.with_child(usage_card(
            theme,
            font,
            &provider,
            label.as_deref(),
            usage.usage.as_ref(),
        ));
    }
    column
        .with_child(editor(view, theme, snapshot, account, &provider, app))
        .finish()
}

/// One account's usage card (the detail view's, and the Usage page's look).
pub(crate) fn usage_card(
    theme: &Theme,
    font: FamilyId,
    provider: &str,
    label: Option<&str>,
    usage: Option<&dragent_host::agent_usage::Usage>,
) -> Box<dyn Element> {
    let now = now_secs();
    let needs_sign_in = usage
        .and_then(|u| u.note.as_deref())
        .is_some_and(|n| n.to_lowercase().contains("sign in"));
    let windows = usage.map_or_else(Vec::new, |usage| usage.windows_at(now));
    let pill: Box<dyn Element> = if needs_sign_in && windows.is_empty() {
        tone_pill(theme, font, &crate::i18n::translate("settings.agent_account_detail.needs-sign-in", "Needs sign-in"), Some(theme.ui_yellow()))
    } else if let Some(plan) = usage.and_then(|u| u.plan.clone()) {
        tone_pill(theme, font, &plan, None)
    } else {
        Empty::new().finish()
    };
    let mut names = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(1.0)
        .with_child(mui::semibold(
            font,
            pa::provider_name(provider),
            14.0,
            theme.main_text(),
        ));
    if let Some(label) = label {
        names = names.with_child(mui::line(font, label, 11.5, theme.sub_text()));
    }
    let header = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(10.0)
        .with_child(avatar(theme, provider, None, 28.0, 16.0))
        .with_child(Expanded::new(1.0, names.finish()).finish())
        .with_child(crate::settings::widgets::trailing_control(pill, 10.0))
        .finish();
    let mut body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(14.0)
        .with_child(header);
    if windows.is_empty() {
        let text = match usage.and_then(|u| u.note.clone()) {
            Some(note) => note,
            None if needs_sign_in => crate::i18n::translate_fmt("settings.agent_account_detail.sign-in-with-to-see-usage", "Sign in with `{value}` to see usage.", &[("value", &(pa::cli(provider)).to_string())]),
            None if usage.is_some() => crate::i18n::translate("settings.agent_account_detail.no-usage-data-reported-yet", "No usage data reported yet.").to_string(),
            None => dragent_host::agent_usage::pending_text(provider).to_string(),
        };
        body = body.with_child(mui::text(font, text, 11.5, theme.sub_text()));
    } else {
        if let Some(note) = usage.and_then(|u| u.note.clone()) {
            body = body.with_child(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Start)
                    .with_spacing(8.0)
                    .with_child(render_icon(AppIcon::TriangleAlert, theme.ui_yellow(), 14.0))
                    .with_child(
                        Expanded::new(1.0, mui::text(font, note, 13.0, theme.ui_yellow())).finish(),
                    )
                    .finish(),
            );
        }
        for window in windows {
            let left = (100.0 - window.used_percent).clamp(0.0, 100.0);
            let resets = window
                .resets_at
                .map(|at| crate::i18n::translate_fmt("settings.usage.resets-when", "resets {when}", &[("when", super::usage::resets_in(at, now).as_str())]))
                .into_iter();
            let left = crate::i18n::translate_fmt("workspace.rail_usage_card.percent-left", "{percent}% left", &[("percent", &format!("{left:.0}"))]);
            let left = std::iter::once(left).chain(resets).collect::<Vec<_>>().join(" · ");
            body = body.with_child(
                Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_spacing(6.0)
                    .with_child(
                        Box::new(SpreadRow::apart(
                            mui::text(font, window_name(&window.label), 12.0, theme.main_text()),
                            mui::text(font, left, 11.5, theme.sub_text()),
                        )),
                    )
                    .with_child(mui::meter(
                        theme,
                        (window.used_percent / 100.0) as f32,
                        mui::usage_color(theme, (window.used_percent / 100.0) as f32),
                    ))
                    .finish(),
            );
        }
        let lines: Vec<_> = usage.map(|u| u.lines.clone()).unwrap_or_default();
        if !lines.is_empty() {
            let mut list = Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(4.0);
            for line in lines {
                list = list.with_child(
                    Box::new(SpreadRow::apart(
                        mui::text(font, window_name(&line.label), 11.5, theme.sub_text()),
                        mui::text(font, line.value, 12.0, theme.main_text()),
                    )),
                );
            }
            body = body.with_child(
                Container::new(list.finish())
                    .with_border(Border::top(1.0).with_border_color(theme.outline()))
                    .with_padding_top(12.0)
                    .finish(),
            );
        }
    }
    Container::new(body.finish())
        .with_background_color(mui::alpha(theme.main_text(), 5))
        .with_border(Border::all(1.0).with_border_color(theme.card_edge()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(crate::theme::CARD_RADIUS)))
        .with_uniform_padding(16.0)
        .finish()
}

/// A rounded pill: a status in its tone at 12%, or a plan on the muted fill.
pub(crate) fn tone_pill(
    theme: &Theme,
    font: FamilyId,
    label: &str,
    tone: Option<warpui::color::ColorU>,
) -> Box<dyn Element> {
    let (bg, fg) = match tone {
        Some(color) => (mui::alpha(color, 31), color),
        None => (theme.surface_2(), theme.sub_text()),
    };
    mui::hug(
        Container::new(mui::medium(font, label, 12.0, fg))
            .with_background_color(bg)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
            .with_padding_left(8.0)
            .with_padding_right(8.0)
            .with_padding_top(4.0)
            .with_padding_bottom(4.0)
            .finish(),
    )
}

/// The status pill under the name: a dot and the headline in its tone.
fn status_pill(theme: &Theme, font: FamilyId, tone: Tone, headline: &str) -> Box<dyn Element> {
    let color = tone_color(theme, tone);
    let (bg, fg) = match tone {
        Tone::Idle => (theme.surface_2(), theme.sub_text()),
        _ => (mui::alpha(color, 26), color),
    };
    mui::hug(
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_main_axis_size(MainAxisSize::Min)
                .with_spacing(6.0)
                .with_child(dot(color, 6.0))
                .with_child(mui::medium(font, headline, 11.0, fg))
                .finish(),
        )
        .with_background_color(bg)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
        .with_padding_left(7.0)
        .with_padding_right(8.0)
        .with_padding_top(2.0)
        .with_padding_bottom(2.0)
        .finish(),
    )
}

fn section(
    theme: &Theme,
    font: FamilyId,
    title: &str,
    content: Box<dyn Element>,
    last: bool,
) -> Box<dyn Element> {
    let mut container = Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(8.0)
            .with_child(mui::medium(
                font,
                title.to_uppercase(),
                11.0,
                theme.sub_text(),
            ))
            .with_child(content)
            .finish(),
    )
    .with_padding_left(12.0)
    .with_padding_right(12.0)
    .with_padding_top(12.0)
    .with_padding_bottom(12.0);
    if !last {
        container = container.with_border(Border::bottom(1.0).with_border_color(theme.outline()));
    }
    container.finish()
}

fn editor(
    view: &SettingsView,
    theme: &Theme,
    snapshot: &MachineSnapshot,
    account: &AccountRef,
    provider: &str,
    app: &warpui::AppContext,
) -> Box<dyn Element> {
    let font = view.ui_font;
    let state = &view.agent_accounts;
    let label = snapshot.label_of(account);
    let usage = state
        .usage_of(provider, account)
        .and_then(|u| u.usage.as_ref());
    let (tone, headline) = account_status(snapshot, account, usage.and_then(|u| u.note.as_deref()));
    let identity = snapshot.identity_for(
        provider,
        match account {
            AccountRef::System(_) => None,
            AccountRef::Profile(id) => Some(*id),
        },
    );
    let enabled = snapshot.enabled(account);
    let available = !matches!(tone, Tone::Error);
    let is_default = matches!(account, AccountRef::System(_));
    let key = match account {
        AccountRef::System(p) => format!("system-{p}"),
        AccountRef::Profile(id) => id.to_string(),
    };

    // Header band.
    let mut title = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(
            warpui::elements::Shrinkable::new(
                1.0,
                mui::line(font, label.clone(), 14.0, theme.main_text()),
            )
            .finish(),
        );
    if is_default {
        title = title.with_child(default_badge(theme, font));
    }
    let mut middle = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(2.0)
        .with_child(title.finish());
    if let Some(email) = identity
        .and_then(|i| i.email.clone())
        .filter(|e| !e.is_empty())
    {
        middle = middle.with_child(mui::line(font, email, 11.5, theme.sub_text()));
    }
    middle = middle.with_child(
        Container::new(status_pill(theme, font, tone, &headline))
            .with_margin_top(4.0)
            .finish(),
    );
    let sign_in = mui::button(
        theme,
        font,
        view.view_id,
        view.hover(&format!("accounts-detail-signin-{key}")),
        Some(if state.starting_sign_in {
            AppIcon::RefreshCw
        } else {
            AppIcon::Play
        }),
        &crate::i18n::translate("settings.mobile.sign-in", "Sign in"),
        Variant::Secondary,
        Size::Xs,
        enabled && available && !state.starting_sign_in,
        act(AccountAction::SignIn(account.clone())),
    );
    let customised = match account {
        AccountRef::System(p) => snapshot
            .system
            .get(p)
            .is_some_and(|s| s.accent.is_some() || !s.enabled),
        AccountRef::Profile(_) => false,
    };
    let right: Option<Box<dyn Element>> = match account {
        AccountRef::Profile(id) => Some(mui::button(
            theme,
            font,
            view.view_id,
            view.hover(&format!("accounts-remove-{key}")),
            Some(AppIcon::XClose),
            &crate::i18n::translate("settings.mobile.remove", "Remove"),
            Variant::Ghost,
            Size::Xs,
            true,
            act(AccountAction::Remove(*id)),
        )),
        AccountRef::System(p) if customised => Some(mui::button(
            theme,
            font,
            view.view_id,
            view.hover(&format!("accounts-reset-{key}")),
            Some(AppIcon::RotateCcw),
            &crate::i18n::translate("settings.general.guide-reset", "Reset"),
            Variant::Ghost,
            Size::Xs,
            true,
            act(AccountAction::Reset(p.clone())),
        )),
        AccountRef::System(_) => None,
    };
    let mut header = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(12.0)
        .with_child(avatar(
            theme,
            provider,
            snapshot.accent_of(account).as_deref(),
            36.0,
            18.0,
        ))
        .with_child(Expanded::new(1.0, middle.finish()).finish())
        .with_child(crate::settings::widgets::trailing_control(sign_in, 12.0));
    if let Some(right) = right {
        header = header.with_child(right);
    }
    let header = Container::new(header.finish())
        .with_background_color(mui::alpha(theme.main_text(), 5))
        .with_border(Border::bottom(1.0).with_border_color(theme.outline()))
        .with_uniform_padding(12.0)
        .finish();

    let mut surface = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(header);
    if matches!(tone, Tone::Warning | Tone::Error) {
        let detail = if headline == crate::i18n::translate("settings.agent_account_detail.not-authenticated", "Not authenticated") {
            crate::i18n::translate("settings.agent_account_detail.press-sign-in-then-follow-the-provider-s-steps-t", "Press Sign in, then follow the provider's steps to log this account in.").to_string()
        } else {
            identity
                .and_then(|i| i.error.clone())
                .unwrap_or_else(|| headline.clone())
        };
        surface = surface.with_child(
            Container::new(mui::text(font, detail, 11.5, theme.sub_text()))
                .with_border(Border::bottom(1.0).with_border_color(theme.outline()))
                .with_padding_left(12.0)
                .with_padding_right(12.0)
                .with_padding_top(8.0)
                .with_padding_bottom(8.0)
                .finish(),
        );
    }
    if let Some(error) = &state.editor_error {
        surface = surface.with_child(
            Container::new(mui::text(font, error.clone(), 12.0, theme.ui_red()))
                .with_border(Border::bottom(1.0).with_border_color(theme.outline()))
                .with_padding_left(12.0)
                .with_padding_right(12.0)
                .with_padding_top(8.0)
                .with_padding_bottom(8.0)
                .finish(),
        );
    }

    // Identity.
    let editors = &state.editors;
    let account_c = account.clone();
    let identity_section = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(8.0)
        .with_child(labelled(
            theme,
            font,
            &crate::i18n::translate("settings.agent_account_detail.display-name", "Display name"),
            input(theme, &editors.label),
            None,
        ))
        .with_child(labelled(
            theme,
            font,
            &crate::i18n::translate("settings.agent_account_detail.accent-color", "Accent color"),
            accent_control(
                view,
                theme,
                &key,
                snapshot.accent_of(account).as_deref(),
                move |accent| AccountAction::SetAccent(account_c.clone(), accent),
            ),
            None,
        ))
        .finish();
    surface = surface.with_child(section(theme, font, &crate::i18n::translate("settings.agent_account_detail.identity", "Identity"), identity_section, false));

    // Runtime.
    let runtime: Box<dyn Element> = match account {
        AccountRef::System(_) => mui::text(
            font,
            crate::i18n::translate_fmt("settings.agent_account_detail.find-the-executable-path-and-its-other-cli-optio", "Find the {value} executable path and its other CLI options under Providers.", &[("value", &(pa::provider_name(provider)).to_string())]),
            11.5,
            theme.sub_text(),
        ),
        AccountRef::Profile(id) => runtime_fields(view, theme, snapshot, *id, provider, &key, app),
    };
    surface = surface.with_child(section(
        theme,
        font,
        &crate::i18n::translate("settings.agent_account_detail.runtime", "Runtime"),
        runtime,
        !matches!(account, AccountRef::Profile(_)),
    ));
    if let AccountRef::Profile(id) = account {
        surface = surface.with_child(section(
            theme,
            font,
            &crate::i18n::translate("settings.agent_account_detail.environment", "Environment"),
            environment(view, theme, snapshot, *id),
            true,
        ));
    }
    Container::new(surface.finish())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(mui::RADIUS_CONTROL)))
        .finish()
}

fn runtime_fields(
    view: &SettingsView,
    theme: &Theme,
    snapshot: &MachineSnapshot,
    id: uuid::Uuid,
    provider: &str,
    key: &str,
    app: &warpui::AppContext,
) -> Box<dyn Element> {
    let font = view.ui_font;
    let state = &view.agent_accounts;
    let editors = &state.editors;
    let command = snapshot.command_of(&AccountRef::Profile(id));
    let copied = state.copied.as_deref() == Some(command.as_str());
    let chip = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.0)
        .with_child(
            Expanded::new(
                1.0,
                Container::new(mui::line(
                    state.mono,
                    command.clone(),
                    12.0,
                    theme.main_text(),
                ))
                .with_background_color(mui::alpha(theme.solid_background(), 153))
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
                .with_padding_left(10.0)
                .with_padding_right(10.0)
                .with_padding_top(6.0)
                .with_padding_bottom(6.0)
                .finish(),
            )
            .finish(),
        )
        .with_child(mui::button(
            theme,
            font,
            view.view_id,
            view.hover(&format!("accounts-copy-{key}")),
            Some(if copied {
                AppIcon::Check
            } else {
                AppIcon::Copy
            }),
            "",
            Variant::Ghost,
            Size::Xs,
            true,
            act(AccountAction::Copy(command.clone())),
        ))
        .finish();
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(8.0)
        .with_child(labelled(theme, font, &crate::i18n::translate("settings.agent_account_detail.terminal-command", "Terminal command"), chip, None));
    if let Some((label, _, help)) = dir_field(provider) {
        let label = if provider == "codex" {
            "CODEX_HOME path"
        } else {
            label
        };
        column = column.with_child(labelled(
            theme,
            font,
            label,
            input(theme, &editors.dir),
            Some((help.to_string(), false)),
        ));
    }
    let chevron = if state.advanced_open {
        AppIcon::ChevronDown
    } else {
        AppIcon::ChevronRight
    };
    column = column.with_child(mui::hug(mui::button(
        theme,
        font,
        view.view_id,
        view.hover(&format!("accounts-advanced-{key}")),
        Some(chevron),
        &crate::i18n::translate("machines.form.advanced", "Advanced"),
        Variant::Ghost,
        Size::Xs,
        true,
        act(AccountAction::ToggleAdvanced),
    )));
    if state.advanced_open {
        let typed = editors.alias.read(app, |e, _| e.get_text().to_string());
        let help = match pa::validate_command(&typed, &snapshot.other_commands(Some(id))) {
            Ok(()) => (pa::COMMAND_OK.to_string(), false),
            Err(error) => (error.to_string(), true),
        };
        column = column
            .with_child(labelled(
                theme,
                font,
                &crate::i18n::translate("settings.agent_account_detail.command-override", "Command override"),
                input(theme, &editors.alias),
                Some(help),
            ))
            .with_child(labelled(
                theme,
                font,
                &crate::i18n::translate("settings.agent_account_detail.binary-path", "Binary path"),
                input(theme, &editors.binary),
                None,
            ));
        if provider == "claude" {
            column = column.with_child(labelled(
                theme,
                font,
                &crate::i18n::translate("settings.agent_account_detail.claude-credential-directory", "Claude credential directory"),
                input(theme, &editors.secure),
                Some((
                    crate::i18n::translate("settings.agent_account_detail.only-fill-this-in-if-you-already-keep-credential", "Only fill this in if you already keep credentials in a different folder; otherwise the config directory stores this account's login.").into(),
                    false,
                )),
            ));
        }
    }
    column.finish()
}

fn environment(
    view: &SettingsView,
    theme: &Theme,
    snapshot: &MachineSnapshot,
    id: uuid::Uuid,
) -> Box<dyn Element> {
    let font = view.ui_font;
    let state = &view.agent_accounts;
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(8.0);
    let vars = snapshot
        .profiles
        .iter()
        .find(|p| p.id == id)
        .map(|p| p.environment.clone())
        .unwrap_or_default();
    if vars.is_empty() {
        column = column.with_child(mui::text(
            font,
            crate::i18n::translate("settings.agent_account_detail.no-variables-add-one-to-set-it-for-this-account", "No variables. Add one to set it for this account's sessions, sign-in and terminal command."),
            11.5,
            theme.sub_text(),
        ));
    }
    for var in vars {
        let value = if var.sensitive {
            crate::i18n::translate("settings.agent_account_detail.secret-saved", "Secret saved").to_string()
        } else {
            var.value.clone().unwrap_or_default()
        };
        column = column.with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(
                    ConstrainedBox::new(mui::line(
                        state.mono,
                        var.name.clone(),
                        12.0,
                        theme.main_text(),
                    ))
                    .with_width(180.0)
                    .finish(),
                )
                .with_child(
                    Expanded::new(
                        1.0,
                        mui::line(
                            state.mono,
                            value,
                            12.0,
                            if var.sensitive {
                                theme.disabled_text()
                            } else {
                                theme.sub_text()
                            },
                        ),
                    )
                    .finish(),
                )
                .with_child(mui::button(
                    theme,
                    font,
                    view.view_id,
                    view.hover(&format!("accounts-env-remove-{id}-{}", var.name)),
                    Some(AppIcon::Trash),
                    "",
                    Variant::Ghost,
                    Size::Xs,
                    true,
                    act(AccountAction::RemoveEnv(var.name.clone())),
                ))
                .finish(),
        );
    }
    let sensitive = state.env_sensitive;
    column
        .with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(
                    ConstrainedBox::new(input(theme, &state.editors.env_name))
                        .with_width(180.0)
                        .finish(),
                )
                .with_child(Expanded::new(1.0, input(theme, &state.editors.env_value)).finish())
                .with_child(mui::text(font, crate::i18n::translate("settings.agent_account_detail.sensitive", "Sensitive"), 11.5, theme.sub_text()))
                .with_child(mui::switch(
                    theme,
                    view.view_id,
                    view.hover(&format!("accounts-env-sensitive-{id}")),
                    sensitive,
                    act(AccountAction::ToggleEnvSensitive),
                ))
                .with_child(mui::button(
                    theme,
                    font,
                    view.view_id,
                    view.hover(&format!("accounts-env-add-{id}")),
                    Some(AppIcon::Plus),
                    &crate::i18n::translate("settings.version-control.add-app-short", "Add"),
                    Variant::Secondary,
                    Size::Xs,
                    true,
                    act(AccountAction::AddEnv),
                ))
                .finish(),
        )
        .finish()
}
