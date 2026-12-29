//! The guided sign-in dialog for a provider account.
//!
//! It runs the provider's own login in the pop-up terminal with the
//! account's environment, and follows it: a status check every few seconds,
//! the login exiting, a link or a code in its output, and a stall after two
//! minutes with nothing back. The person approves in the browser (or in the
//! terminal, for logins that happen there); Dragent never handles the login
//! itself. The rules live in `dragent_host::provider_accounts::Attempt`.
use super::{InputEditor, InputMode, PromptAgent, WorkspaceAction, WorkspaceView};
use crate::icons::{render_icon, AppIcon};
use crate::machine_ui::{self as mui, Size, Variant};
use crate::terminal::TerminalEvent;
use crate::theme::Theme;
use dragent_host::development::{
    AccountIdentityView, AccountsRequest, AccountsResponse, DevelopmentRequest, DevelopmentResponse,
};
use dragent_host::provider_accounts::{self as pa, Flow, Phase};
use std::cell::RefCell;
use std::collections::HashMap;
use warpui::elements::{
    Align, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, EventHandler, Expanded,
    Flex, MainAxisAlignment, MainAxisSize, MouseStateHandle, ParentElement,
};
use warpui::fonts::FamilyId;
use warpui::{EntityId, SingletonEntity, UpdateView, ViewContext, ViewHandle};
use warpui_core::elements::DispatchEventResult;
use warpui_core::scene::{Border, CornerRadius, Radius};

/// What Settings asks the workspace to sign in.
#[derive(Clone, Debug)]
pub struct SignInRequest {
    pub machine_id: Option<String>,
    pub provider: String,
    /// None is the provider's default account.
    pub target: Option<uuid::Uuid>,
    pub label: String,
    /// The login, run in the account's environment.
    pub command: String,
    /// What the account said before; only a change counts as signed in.
    pub baseline: Option<pa::Probe>,
    pub close_when_connected: bool,
    /// The chat tab (its pane) that waits for this sign-in.
    pub chat: Option<uuid::Uuid>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SignInAction {
    Retry,
    Close,
    ToggleDetails,
    OpenLink,
    CopyLink,
    SubmitCode,
    /// Type the agent's own sign-in command into its session once.
    Options,
    /// The person says they are done, where nothing else can tell.
    Finished,
}

pub(crate) struct ProviderSignIn {
    pub request: SignInRequest,
    pub attempt: pa::Attempt,
    pub output: String,
    pub url: Option<String>,
    pub asks_code: bool,
    /// Seconds since the login started (counted by the ticker).
    pub elapsed: u64,
    pub details_open: bool,
    pub code: ViewHandle<InputEditor>,
    pub copied: bool,
    pub alert: Option<String>,
    pub options_sent: bool,
    pub probing: bool,
    /// The pop-up terminal's generation this attempt runs in.
    pub generation: u64,
}

impl ProviderSignIn {
    fn running(&self) -> bool {
        matches!(self.attempt.phase, Phase::Waiting | Phase::Stalled)
    }
}

pub(crate) fn probe_of(identity: &AccountIdentityView) -> pa::Probe {
    pa::Probe {
        signed_in: identity.signed_in,
        unknown: identity.unknown,
        email: identity.email.clone(),
        error: identity.error.clone(),
        changed_at: identity.credentials_changed_at,
    }
}

impl WorkspaceView {
    /// Open the dialog and start the login.
    pub(crate) fn start_provider_sign_in(
        &mut self,
        request: SignInRequest,
        ctx: &mut ViewContext<Self>,
    ) {
        let provider_name = pa::provider_name(&request.provider);
        let title = crate::i18n::translate_fmt("workspace.provider_sign_in.sign-in-to", "Sign in to {provider}", &[("provider", provider_name.as_str())]);
        match &request.machine_id {
            None => self.open_page_command_terminal(&title, None, &request.command, ctx),
            Some(id) => self.open_account_sign_in_terminal(id, &title, &request.command, ctx),
        }
        let flow = pa::sign_in(&request.provider)
            .map(|s| s.flow)
            .unwrap_or(Flow::Browser);
        let mut attempt = pa::Attempt::new(flow, request.baseline.clone());
        if self.prompt_install_terminal.is_none() {
            attempt.on_failed(
                crate::i18n::translate("workspace.provider_sign_in.machine-not-connected", "The machine is not connected. Connect it in Settings → Machines."),
            );
        }
        let theme = self.theme;
        let mono = warpui::fonts::Cache::handle(ctx)
            .update(ctx, |cache, _| crate::fonts::code_family(cache));
        let code = ctx.add_typed_action_view(|c| {
            InputEditor::new(
                &crate::i18n::translate("workspace.provider_sign_in.paste-code", "Paste code"),
                mono,
                crate::theme::scaled(13.0),
                theme.main_text(),
                theme.disabled_text(),
                theme.accent,
                theme,
                InputMode::Plain {
                    key: "provider_sign_in_code".into(),
                },
                c.focus_handle(),
            )
        });
        ctx.subscribe_to_view(&code, |_, _, event, ctx| {
            if let super::InputEditorEvent::Changed { .. } = event {
                ctx.notify();
            }
        });
        let generation = self.prompt_install_generation;
        let failed = attempt.phase == Phase::Failed;
        self.provider_sign_in = Some(ProviderSignIn {
            request,
            attempt,
            output: String::new(),
            url: None,
            asks_code: false,
            elapsed: 0,
            details_open: flow == Flow::Interactive || failed,
            code,
            copied: false,
            alert: None,
            options_sent: false,
            probing: false,
            generation,
        });
        if let Some(terminal) = self.prompt_install_terminal.clone() {
            let model = terminal.read(ctx, |view, _| view.terminal_model());
            ctx.subscribe_to_model(&model, move |view, _, event, ctx| {
                let Some(sign_in) = view.provider_sign_in.as_mut() else {
                    return;
                };
                if sign_in.generation != generation || view.prompt_install_generation != generation
                {
                    return;
                }
                match event {
                    TerminalEvent::OutputChunk { bytes, .. } => {
                        pa::push_output(&mut sign_in.output, &String::from_utf8_lossy(bytes));
                        let clean = pa::strip_ansi(&sign_in.output);
                        let url = pa::find_sign_in_url(&clean);
                        let asks = pa::asks_for_code(&clean);
                        // A link stays once found, and grows if a later
                        // chunk completes it.
                        if let Some(url) = url {
                            if sign_in
                                .url
                                .as_ref()
                                .is_none_or(|old| url.starts_with(old.as_str()))
                            {
                                sign_in.url = Some(url);
                            }
                        }
                        if asks != sign_in.asks_code {
                            sign_in.asks_code = asks;
                        }
                        ctx.notify();
                    }
                    TerminalEvent::BlockCompleted { .. } => {
                        sign_in.attempt.on_exit();
                        view.probe_sign_in(ctx);
                        ctx.notify();
                    }
                    _ => {}
                }
            });
            if flow == Flow::Interactive {
                ctx.focus(&terminal);
            } else {
                // The terminal stays ready but the keyboard belongs to the
                // dialog until details open.
                ctx.focus_self();
            }
        }
        self.schedule_sign_in_tick(generation, ctx);
        ctx.notify();
    }

    fn schedule_sign_in_tick(&mut self, generation: u64, ctx: &mut ViewContext<Self>) {
        ctx.spawn(
            warpui::r#async::Timer::after(std::time::Duration::from_secs(1)),
            move |view, _, ctx| view.sign_in_tick(generation, ctx),
        );
    }

    fn sign_in_tick(&mut self, generation: u64, ctx: &mut ViewContext<Self>) {
        let Some(sign_in) = self.provider_sign_in.as_mut() else {
            return;
        };
        if sign_in.generation != generation || !sign_in.running() || sign_in.attempt.exited {
            return;
        }
        sign_in.elapsed += 1;
        let before = sign_in.attempt.phase;
        sign_in.attempt.on_tick(sign_in.elapsed);
        if before != sign_in.attempt.phase && sign_in.attempt.phase == Phase::Stalled {
            sign_in.details_open = true;
        }
        if sign_in.elapsed % pa::STATUS_POLL_SECS == 0 {
            self.probe_sign_in(ctx);
        }
        self.schedule_sign_in_tick(generation, ctx);
        ctx.notify();
    }

    /// Ask the account's machine whether it's signed in now.
    pub(crate) fn probe_sign_in(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(sign_in) = self.provider_sign_in.as_mut() else {
            return;
        };
        if sign_in.probing {
            return;
        }
        sign_in.probing = true;
        let generation = sign_in.generation;
        let provider = sign_in.request.provider.clone();
        let target = sign_in.request.target;
        let machine_id = sign_in.request.machine_id.clone();
        let request = DevelopmentRequest::Accounts(AccountsRequest::Status {
            provider: provider.clone(),
            target,
        });
        let list = DevelopmentRequest::Accounts(AccountsRequest::List);
        let run = move |request: DevelopmentRequest| -> Result<DevelopmentResponse, String> {
            match &machine_id {
                None => dragent_host::development::execute(request),
                Some(id) => crate::remote_fs::client(id)?.development(request),
            }
        };
        ctx.spawn(
            async move {
                match run(request) {
                    Ok(DevelopmentResponse::Accounts(AccountsResponse::Status(identity))) => {
                        Ok(identity)
                    }
                    // An older machine without single-account checks: read
                    // them all.
                    Ok(_) | Err(_) => match run(list) {
                        Ok(DevelopmentResponse::Accounts(AccountsResponse::List {
                            identities,
                            ..
                        })) => identities
                            .into_iter()
                            .find(|i| i.provider == provider && i.target == target)
                            .ok_or_else(|| {
                                crate::i18n::translate("workspace.provider_sign_in.account-not-on-machine", "The account is not on this machine any more.")
                            }),
                        Ok(_) => Err(crate::i18n::translate("workspace.provider_sign_in.invalid-answer", "The machine returned an invalid answer.")),
                        Err(error) => Err(error),
                    },
                }
            },
            move |view, result, ctx| view.sign_in_probed(generation, result, ctx),
        );
    }

    fn sign_in_probed(
        &mut self,
        generation: u64,
        result: Result<AccountIdentityView, String>,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(sign_in) = self.provider_sign_in.as_mut() else {
            return;
        };
        if sign_in.generation != generation {
            return;
        }
        sign_in.probing = false;
        let probe = match result {
            Ok(identity) => probe_of(&identity),
            Err(error) => {
                // Only a check after the login ended decides anything.
                if !sign_in.attempt.exited {
                    return;
                }
                pa::Probe {
                    error: Some(error),
                    ..pa::Probe::default()
                }
            }
        };
        let was = sign_in.attempt.phase;
        sign_in.attempt.on_probe(&probe);
        let now = sign_in.attempt.phase;
        if now == Phase::Ended {
            sign_in.details_open = true;
        }
        if now == Phase::Unverified && sign_in.request.chat.is_some() {
            // Its message goes out: that shows whether it worked.
            return self.sign_in_is_done(ctx);
        }
        if now == Phase::Connected && was != Phase::Connected {
            self.sign_in_finished(ctx);
            ctx.spawn(
                warpui::r#async::Timer::after(std::time::Duration::from_millis(pa::AUTO_CLOSE_MS)),
                move |view, _, ctx| {
                    let still = view.provider_sign_in.as_ref().is_some_and(|s| {
                        s.generation == generation && s.attempt.phase == Phase::Connected
                    });
                    if still {
                        view.close_prompt_agent_install(ctx);
                    }
                },
            );
        }
        ctx.notify();
    }

    /// Close the dialog and let what waited for the sign-in go on.
    fn sign_in_is_done(&mut self, ctx: &mut ViewContext<Self>) {
        self.sign_in_finished(ctx);
        self.close_prompt_agent_install(ctx);
    }

    /// Tell the chat that asked, and Settings to read the accounts again.
    fn sign_in_finished(&mut self, ctx: &mut ViewContext<Self>) {
        let asked = self.provider_sign_in.as_ref().and_then(|sign_in| sign_in.request.chat);
        if let Some(chat) = asked.and_then(|pane| self.chat_in_pane(pane, ctx)) {
            chat.update(ctx, |chat, ctx| chat.signed_in(ctx));
        }
        ctx.update_view(&self.settings_view, |page, c| {
            page.handle_agent_account(&crate::settings::AccountAction::SignInFinished, c)
        });
        #[cfg(not(target_family = "wasm"))]
        self.look_who_is_signed_in(true, ctx);
    }

    pub(crate) fn handle_sign_in_action(
        &mut self,
        action: &SignInAction,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(sign_in) = self.provider_sign_in.as_mut() else {
            return;
        };
        match action {
            SignInAction::Retry => {
                let mut request = sign_in.request.clone();
                // A signed-in account stays the baseline: only a new
                // sign-in finishes the next attempt.
                request.baseline = request.baseline.or(Some(pa::Probe::default()));
                self.start_provider_sign_in(request, ctx);
            }
            SignInAction::Close => self.close_prompt_agent_install(ctx),
            SignInAction::ToggleDetails => {
                sign_in.details_open = !sign_in.details_open;
                let open = sign_in.details_open;
                if let (true, Some(terminal)) = (open, self.prompt_install_terminal.clone()) {
                    ctx.focus(&terminal);
                }
                ctx.notify();
            }
            SignInAction::OpenLink => {
                if let Some(url) = sign_in.url.clone() {
                    ctx.open_url(&url);
                }
            }
            SignInAction::CopyLink => {
                if let Some(url) = sign_in.url.clone() {
                    ctx.clipboard()
                        .write(warpui_core::clipboard::ClipboardContent::plain_text(url));
                    sign_in.copied = true;
                    ctx.notify();
                }
            }
            SignInAction::SubmitCode => {
                let code = sign_in
                    .code
                    .read(ctx, |e, _| e.get_text().trim().to_string());
                if code.is_empty() {
                    return;
                }
                let editor = sign_in.code.clone();
                ctx.update_view(&editor, |e, c| e.set_text("", c));
                if let Some(terminal) = self.prompt_install_terminal.clone() {
                    let bytes = format!("{code}\r");
                    ctx.update_view(&terminal, |view, _| view.write_pty_bytes(bytes.as_bytes()));
                }
                self.probe_sign_in(ctx);
                ctx.notify();
            }
            SignInAction::Options => {
                if sign_in.options_sent {
                    return;
                }
                sign_in.options_sent = true;
                let command = pa::sign_in(&sign_in.request.provider).and_then(|s| s.slash);
                if let Some((terminal, command)) = self.prompt_install_terminal.clone().zip(command) {
                    let typed = format!("{command}\r");
                    ctx.update_view(&terminal, |view, _| view.write_pty_bytes(typed.as_bytes()));
                    ctx.focus(&terminal);
                }
                ctx.notify();
            }
            SignInAction::Finished => self.sign_in_is_done(ctx),
        }
    }
}

fn state(states: &RefCell<HashMap<String, MouseStateHandle>>, key: &str) -> MouseStateHandle {
    states
        .borrow_mut()
        .entry(format!("sign_in_{key}"))
        .or_default()
        .clone()
}

fn act(action: SignInAction) -> WorkspaceAction {
    WorkspaceAction::ProviderSignIn(action)
}

/// Everything the dialog shows, without the workspace.
pub(crate) struct SignInProps<'a> {
    pub view_id: EntityId,
    pub theme: &'a Theme,
    pub ui: FamilyId,
    pub states: &'a RefCell<HashMap<String, MouseStateHandle>>,
    pub sign_in: &'a ProviderSignIn,
    pub terminal: Option<Box<dyn Element>>,
    pub code: Option<Box<dyn Element>>,
}

/// A provider or app tile: 56px, radius 16, with a faint fill.
fn tile(theme: &Theme, icon: Box<dyn Element>) -> Box<dyn Element> {
    ConstrainedBox::new(
        Container::new(Align::new(icon).finish())
            .with_background_color(mui::alpha(theme.main_text(), 10))
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(16.0)))
            .finish(),
    )
    .with_width(56.0)
    .with_height(56.0)
    .finish()
}

fn dot(color: warpui::color::ColorU, size: f32) -> Box<dyn Element> {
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

pub(crate) fn render(props: SignInProps<'_>) -> Box<dyn Element> {
    let SignInProps {
        view_id,
        theme,
        ui,
        states,
        sign_in,
        terminal,
        code,
    } = props;
    let provider = &sign_in.request.provider;
    let name = pa::provider_name(provider);
    let attempt = &sign_in.attempt;
    let phase = attempt.phase;
    let flow = attempt.flow;
    let interactive = flow == Flow::Interactive;
    let width = if interactive { 672.0 } else { 440.0 };

    // Header: provider tile · dots · Dragent tile.
    let agent = PromptAgent::ALL
        .into_iter()
        .find(|a| a.command_key() == provider.as_str());
    let provider_icon = match agent {
        Some(agent) => super::agent_image(agent, theme, 28.0, 1.0),
        None => render_icon(AppIcon::Agent, theme.sub_text(), 28.0),
    };
    let (dot_color, centre) = match phase {
        Phase::Connected => (theme.ui_green(), theme.ui_green()),
        Phase::Waiting => (theme.outline(), theme.accent),
        _ => (theme.ui_yellow(), theme.ui_yellow()),
    };
    let mut dots = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(6.0);
    for i in 0..5 {
        dots = dots.with_child(if i == 2 {
            dot(centre, 6.0)
        } else {
            dot(dot_color, 4.0)
        });
    }
    let graphic = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(10.0)
        .with_child(tile(theme, provider_icon))
        .with_child(dots.finish())
        .with_child(tile(
            theme,
            super::agent_image(PromptAgent::Dragent, theme, 36.0, 1.0),
        ))
        .finish();
    let title = match phase {
        Phase::Waiting if interactive => crate::i18n::translate_fmt("workspace.provider_sign_in.sign-in-to", "Sign in to {provider}", &[("provider", name.as_str())]),
        Phase::Waiting => crate::i18n::translate_fmt("workspace.provider_sign_in.finish-signing-in", "Finish signing in to {name} in your browser", &[("name", name.as_str())]),
        Phase::Connected => crate::i18n::translate_fmt("workspace.provider_sign_in.name-connected", "{name} is connected", &[("name", name.as_str())]),
        Phase::Stalled => crate::i18n::translate_fmt("workspace.provider_sign_in.still-waiting", "Still waiting for {name}", &[("name", name.as_str())]),
        Phase::Ended => crate::i18n::translate("workspace.provider_sign_in.sign-in-stopped-early", "The sign-in stopped early"),
        Phase::Unverified => crate::i18n::translate_fmt("workspace.provider_sign_in.finished-name-sign-in", "Finished {name}'s sign-in?", &[("name", name.as_str())]),
        Phase::Failed => crate::i18n::translate("workspace.provider_sign_in.sign-in-could-not-start", "The sign-in could not start"),
    };
    let instructions = super::sign_in_words::instructions(provider);
    let description = match phase {
        Phase::Waiting if interactive => instructions,
        Phase::Waiting => crate::i18n::translate("workspace.provider_sign_in.sign-in-on-page", "Sign in on the page that just opened and allow access. Dragent finishes the connection on its own."),
        Phase::Connected => match attempt.email.as_deref().filter(|e| !e.is_empty()) {
            Some(account) => crate::i18n::translate_fmt("workspace.provider_sign_in.signed-in-as", "Signed in as {account}. {name} is ready in the model picker.", &[("account", account), ("name", &name)]),
            None => crate::i18n::translate_fmt("workspace.provider_sign_in.name-ready-in-picker", "{name} is ready in the model picker.", &[("name", name.as_str())]),
        },
        Phase::Stalled => crate::i18n::translate("workspace.provider_sign_in.no-response-2-minutes", "No response in 2 minutes. Maybe the browser tab was closed, or access was never granted."),
        Phase::Ended => crate::i18n::translate_fmt("workspace.provider_sign_in.login-exited-early", "{name}'s login exited before the account got connected. Try once more, or check the technical details below.", &[("name", name.as_str())]),
        Phase::Unverified => crate::i18n::translate_fmt("workspace.provider_sign_in.no-way-to-confirm", "{name} gives Dragent no way to confirm a sign-in. If you went through its steps, the account is ready.", &[("name", name.as_str())]),
        Phase::Failed => crate::i18n::translate_fmt("workspace.provider_sign_in.unable-to-launch-login", "Dragent was unable to launch {name}'s login. See the technical details below for the error.", &[("name", name.as_str())]),
    };
    let header = Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(Container::new(graphic).with_margin_bottom(16.0).finish())
            .with_child(
                warpui::elements::Text::new(title, ui, crate::theme::type_scale::headline())
                    .with_color(theme.main_text())
                    .with_style(
                        warpui::fonts::Properties::default()
                            .weight(warpui::fonts::Weight::Semibold),
                    )
                    .with_alignment(warpui_core::text_layout::TextAlignment::Center)
                    .finish(),
            )
            .with_child(
                ConstrainedBox::new(
                    warpui::elements::Text::new(description, ui, crate::theme::type_scale::body())
                        .with_color(theme.sub_text())
                        .with_alignment(warpui_core::text_layout::TextAlignment::Center)
                        .finish(),
                )
                .with_max_width(360.0)
                .finish(),
            )
            .finish(),
    )
    .with_padding_left(32.0)
    .with_padding_right(32.0)
    .with_padding_top(36.0)
    .with_padding_bottom(28.0)
    .finish();
    let mut body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(header);
    let hairline = |child: Box<dyn Element>| -> Box<dyn Element> {
        Container::new(child)
            .with_border(Border::top(1.0).with_border_color(theme.outline()))
            .finish()
    };
    // A button exactly `w` wide (the shared button hugs its label).
    let wide =
        |key: &str, label: &str, primary: bool, action: SignInAction, w: f32| -> Box<dyn Element> {
            let theme = *theme;
            let label = label.to_string();
            warpui_core::elements::Hoverable::new(state(states, key), move |mouse| {
                let hovered = mouse.is_hovered();
                let (bg, fg, border) = if primary {
                    (
                        if hovered {
                            mui::alpha(theme.solid_button_background(), 220)
                        } else {
                            theme.solid_button_background()
                        },
                        theme.solid_button_text(),
                        None,
                    )
                } else {
                    (
                        if hovered {
                            theme.surface_2()
                        } else {
                            theme.surface_1()
                        },
                        theme.main_text(),
                        Some(if hovered {
                            theme.border()
                        } else {
                            theme.outline()
                        }),
                    )
                };
                let mut c = Container::new(
                    ConstrainedBox::new(
                        Align::new(mui::medium(ui, label.clone(), 13.0, fg)).finish(),
                    )
                    .with_width(w)
                    .with_height(mui::CONTROL_HEIGHT)
                    .finish(),
                )
                .with_background_color(bg)
                .with_corner_radius(CornerRadius::with_all(crate::theme::PILL));
                if let Some(border) = border {
                    c = c.with_border(Border::all(1.0).with_border_color(border));
                }
                c.finish()
            })
            .with_cursor(warpui_core::platform::Cursor::PointingHand)
            .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(view_id, act(action.clone())))
            .finish()
        };

    if phase == Phase::Connected {
        let done = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(8.0)
            .with_child(wide(
                "done",
                &crate::i18n::translate("automations.agent-state.done", "Done"),
                true,
                SignInAction::Close,
                width - 64.0,
            ))
            .with_child(
                Align::new(mui::text(
                    ui,
                    &crate::i18n::translate("workspace.provider_sign_in.window-will-close", "This window will close shortly on its own."),
                    12.0,
                    theme.sub_text(),
                ))
                .finish(),
            )
            .finish();
        body = body.with_child(
            Container::new(done)
                .with_padding_left(32.0)
                .with_padding_right(32.0)
                .with_padding_bottom(28.0)
                .finish(),
        );
        return sheet(theme, view_id, width, body.finish());
    }

    // Steps.
    let link = |key: &str, label: &str, action: SignInAction| -> Box<dyn Element> {
        let theme = *theme;
        let label = label.to_string();
        warpui_core::elements::Hoverable::new(state(states, key), move |mouse| {
            let color = if mouse.is_hovered() {
                mui::alpha(theme.accent, 190)
            } else {
                theme.accent
            };
            mui::medium(ui, label.clone(), 12.0, color)
        })
        .with_cursor(warpui_core::platform::Cursor::PointingHand)
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(view_id, act(action.clone())))
        .finish()
    };
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        Done,
        Current,
        Warning,
        Upcoming(u8),
    }
    let mark = |mark: Mark| -> Box<dyn Element> {
        let inner: Box<dyn Element> = match mark {
            Mark::Done => render_icon(AppIcon::Check, theme.ui_green(), 12.0),
            Mark::Current => render_icon(AppIcon::RefreshCw, theme.accent, 14.0),
            Mark::Warning => Empty::new().finish(),
            Mark::Upcoming(n) => mui::medium(ui, n.to_string(), 11.0, theme.sub_text()),
        };
        let (fill, ring, width) = match mark {
            Mark::Done => (Some(mui::alpha(theme.ui_green(), 38)), None, 0.0),
            Mark::Current => (None, None, 0.0),
            Mark::Warning => (None, Some(theme.ui_yellow()), 2.0),
            Mark::Upcoming(_) => (None, Some(theme.border()), 1.0),
        };
        let mut c = Container::new(Align::new(inner).finish())
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(11.0)));
        if let Some(fill) = fill {
            c = c.with_background_color(fill);
        }
        if let Some(ring) = ring {
            c = c.with_border(Border::all(width).with_border_color(ring));
        }
        ConstrainedBox::new(c.finish())
            .with_width(22.0)
            .with_height(22.0)
            .finish()
    };
    let row = |m: Mark, label: String, trailing: Option<Box<dyn Element>>| -> Box<dyn Element> {
        let color = match m {
            Mark::Current => theme.main_text(),
            Mark::Warning => theme.ui_yellow(),
            _ => theme.sub_text(),
        };
        let text: Box<dyn Element> = if matches!(m, Mark::Current | Mark::Warning) {
            mui::medium(ui, label, 13.0, color)
        } else {
            mui::line(ui, label, 13.0, color)
        };
        let mut r = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(12.0)
            .with_child(mark(m))
            .with_child(Expanded::new(1.0, text).finish());
        if let Some(trailing) = trailing {
            r = r.with_child(trailing);
        }
        ConstrainedBox::new(r.finish()).with_height(52.0).finish()
    };
    let started = sign_in.elapsed > 0 || sign_in.url.is_some() || !sign_in.output.is_empty();
    let first_label = if sign_in.url.is_some() {
        crate::i18n::translate("workspace.provider_sign_in.browser-tab-opened", "Browser tab opened")
    } else if started {
        crate::i18n::translate("workspace.provider_sign_in.sign-in-started", "Sign-in started")
    } else {
        crate::i18n::translate("workspace.provider_sign_in.starting-sign-in", "Starting sign-in…")
    };
    let first_mark = if started || phase != Phase::Waiting {
        Mark::Done
    } else {
        Mark::Current
    };
    let first_trailing = sign_in.url.as_ref().map(|_| {
        Flex::row()
            .with_main_axis_size(MainAxisSize::Min)
            .with_spacing(12.0)
            .with_child(link("open", crate::i18n::intern_label(crate::i18n::translate("workspace.provider_sign_in.open-again", "Open again")), SignInAction::OpenLink))
            .with_child(link(
                "copy",
                if sign_in.copied {
                    crate::i18n::intern_label(crate::i18n::translate("workspace.provider_sign_in.copied", "Copied"))
                } else {
                    crate::i18n::intern_label(crate::i18n::translate("workspace.provider_sign_in.copy-link", "Copy link"))
                },
                SignInAction::CopyLink,
            ))
            .finish()
    });
    let (second_mark, second_label, clock) = match phase {
        Phase::Waiting if attempt.exited => {
            (Mark::Current, crate::i18n::translate("workspace.provider_sign_in.checking-account", "Checking the account…"), false)
        }
        Phase::Waiting if interactive => (
            Mark::Current,
            crate::i18n::translate("workspace.provider_sign_in.waiting-on-you-steps", "Waiting on you to complete the steps below"),
            true,
        ),
        Phase::Waiting => (
            Mark::Current,
            crate::i18n::translate("workspace.provider_sign_in.waiting-on-you-browser", "Waiting on you to allow access in the browser"),
            true,
        ),
        Phase::Stalled => (Mark::Warning, crate::i18n::translate("workspace.provider_sign_in.no-approval-yet", "No approval yet"), true),
        _ => (Mark::Warning, crate::i18n::translate("workspace.provider_sign_in.account-not-connected", "Account not connected"), false),
    };
    let second_trailing = clock.then(|| {
        mui::line(
            ui,
            pa::elapsed_label(sign_in.elapsed),
            12.0,
            theme.sub_text(),
        )
    });
    let steps = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(row(first_mark, first_label.to_string(), first_trailing))
        .with_child(hairline(row(second_mark, second_label, second_trailing)))
        .with_child(hairline(row(
            Mark::Upcoming(3),
            crate::i18n::translate_fmt("workspace.provider_sign_in.name-ready-in-dragent", "{name} ready in Dragent", &[("name", name.as_str())]),
            None,
        )))
        .finish();
    body = body.with_child(hairline(
        Container::new(steps)
            .with_padding_left(32.0)
            .with_padding_right(32.0)
            .finish(),
    ));

    // The code form, while the login waits for one.
    if sign_in.asks_code && !attempt.exited && sign_in.running() {
        if let Some(code) = code {
            let form = Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(8.0)
                .with_child(mui::text(
                    ui,
                    &crate::i18n::translate("workspace.provider_sign_in.got-a-code", "Got a code in the browser rather than a redirect? Paste it here."),
                    12.0,
                    theme.sub_text(),
                ))
                .with_child(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(8.0)
                        .with_child(Expanded::new(1.0, code).finish())
                        .with_child(mui::button(
                            theme,
                            ui,
                            view_id,
                            state(states, "code"),
                            None,
                            crate::i18n::intern_label(crate::i18n::translate("workspace.provider_sign_in.continue", "Continue")),
                            Variant::Secondary,
                            Size::Md,
                            true,
                            act(SignInAction::SubmitCode),
                        ))
                        .finish(),
                )
                .finish();
            body = body.with_child(hairline(
                Container::new(form)
                    .with_background_color(mui::alpha(theme.main_text(), 5))
                    .with_padding_left(32.0)
                    .with_padding_right(32.0)
                    .with_padding_top(16.0)
                    .with_padding_bottom(20.0)
                    .finish(),
            ));
        }
    }

    // Footer actions once the login stopped or stalled.
    if phase != Phase::Waiting {
        // Two buttons sharing the row.
        let half = (width - 64.0 - 8.0) / 2.0;
        let row = if phase == Phase::Unverified {
            Flex::row()
                .with_spacing(8.0)
                .with_child(wide("done", crate::i18n::intern_label(crate::i18n::translate("automations.agent-state.done", "Done")), true, SignInAction::Close, half))
                .with_child(wide("retry", &crate::i18n::translate("reviews.empty.retry", "Try again"), false, SignInAction::Retry, half))
        } else {
            Flex::row()
                .with_spacing(8.0)
                .with_child(wide("retry", crate::i18n::intern_label(crate::i18n::translate("reviews.empty.retry", "Try again")), true, SignInAction::Retry, half))
                .with_child(wide("cancel", &crate::i18n::translate("tasks.form.cancel", "Cancel"), false, SignInAction::Close, half))
        };
        body = body.with_child(hairline(
            Container::new(row.finish())
                .with_padding_left(32.0)
                .with_padding_right(32.0)
                .with_padding_top(16.0)
                .with_padding_bottom(16.0)
                .finish(),
        ));
    }
    let alert = sign_in.alert.clone().or_else(|| attempt.problem.clone());
    if let Some(alert) = alert {
        body = body.with_child(hairline(
            Container::new(mui::text(ui, alert, 12.0, theme.ui_red()))
                .with_padding_left(32.0)
                .with_padding_right(32.0)
                .with_padding_top(12.0)
                .with_padding_bottom(12.0)
                .finish(),
        ));
    }

    // Technical details.
    let toggle = {
        let theme = *theme;
        let label = if sign_in.details_open {
            crate::i18n::translate("workspace.provider_sign_in.hide-details", "Hide technical details")
        } else {
            crate::i18n::translate("workspace.provider_sign_in.show-details", "Show technical details")
        };
        warpui_core::elements::Hoverable::new(state(states, &crate::i18n::translate("teams.details.details", "details")), move |mouse| {
            let color = if mouse.is_hovered() {
                theme.main_text()
            } else {
                theme.sub_text()
            };
            mui::line(ui, label, 12.0, color)
        })
        .with_cursor(warpui_core::platform::Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action_for(view_id, act(SignInAction::ToggleDetails))
        })
        .finish()
    };
    let mut right = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(8.0);
    if pa::sign_in(provider).is_some_and(|s| s.slash.is_some()) && sign_in.running() {
        right = right.with_child(mui::button(
            theme,
            ui,
            view_id,
            state(states, "options"),
            None,
            crate::i18n::intern_label(crate::i18n::translate("workspace.provider_sign_in.sign-in-options", "Sign-in options")),
            Variant::Secondary,
            Size::Xs,
            !sign_in.options_sent,
            act(SignInAction::Options),
        ));
    }
    if phase == Phase::Waiting {
        right = right.with_child(mui::button(
            theme,
            ui,
            view_id,
            state(states, "cancel_waiting"),
            None,
            crate::i18n::intern_label(crate::i18n::translate("workspace.common.cancel", "Cancel")),
            Variant::Ghost,
            Size::Xs,
            true,
            act(SignInAction::Close),
        ));
        // Such a login goes on as the agent itself, and never ends.
        if interactive && sign_in.request.chat.is_some() {
            right = right.with_child(mui::button(
                theme,
                ui,
                view_id,
                state(states, "finished"),
                None,
                crate::i18n::intern_label(crate::i18n::translate("workspace.provider_sign_in.signed-in-now", "I've signed in")),
                Variant::Primary,
                Size::Xs,
                true,
                act(SignInAction::Finished),
            ));
        }
    }
    let bar = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
        .with_child(Expanded::new(1.0, Container::new(toggle).finish()).finish())
        .with_child(right.finish())
        .finish();
    body = body.with_child(hairline(
        ConstrainedBox::new(
            Container::new(bar)
                .with_padding_left(32.0)
                .with_padding_right(32.0)
                .with_padding_top(10.0)
                .with_padding_bottom(10.0)
                .finish(),
        )
        .with_min_height(48.0)
        .finish(),
    ));
    if sign_in.details_open {
        let location = match &sign_in.request.machine_id {
            None => crate::i18n::translate("workspace.provider_sign_in.this-computer-lower", "this computer"),
            Some(id) => crate::i18n::translate_fmt("workspace.provider_sign_in.the-machine-id", "the machine {id}", &[("id", id.as_str())]),
        };
        let account = if sign_in.request.label.is_empty() {
            name.clone()
        } else {
            sign_in.request.label.clone()
        };
        let caption = crate::i18n::translate_fmt("workspace.provider_sign_in.runs-on-location", "This runs on {location} for the {account} account.", &[("location", location.as_str()), ("account", account.as_str())]);
        let height = if interactive { 320.0 } else { 208.0 };
        let terminal = terminal.unwrap_or_else(|| {
            Align::new(mui::text(ui, &crate::i18n::translate("workspace.add_project.connecting", "Connecting…"), 12.0, theme.sub_text())).finish()
        });
        let terminal_box = Container::new(
            warpui::elements::SavePosition::new(
                ConstrainedBox::new(terminal).with_height(height).finish(),
                "popup_terminal_body",
            )
            .finish(),
        )
        .with_background_color(theme.solid_bg())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
        .finish();
        let terminal_box = EventHandler::new(terminal_box)
            .with_always_handle()
            .on_left_mouse_down(move |event_ctx, _, _| {
                event_ctx.dispatch_typed_action_for(view_id, WorkspaceAction::FocusPopupTerminal);
                DispatchEventResult::StopPropagation
            })
            .finish();
        body = body.with_child(
            Container::new(
                Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_spacing(8.0)
                    .with_child(mui::text(ui, caption, 11.0, theme.sub_text()))
                    .with_child(terminal_box)
                    .finish(),
            )
            .with_padding_left(32.0)
            .with_padding_right(32.0)
            .with_padding_bottom(24.0)
            .finish(),
        );
    }
    sheet(theme, view_id, width, body.finish())
}

fn sheet(theme: &Theme, view_id: EntityId, width: f32, body: Box<dyn Element>) -> Box<dyn Element> {
    let _ = view_id;
    let sheet = Container::new(ConstrainedBox::new(body).with_width(width).finish())
        .with_background_color(theme.surface_1())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(mui::RADIUS_DIALOG)))
        .finish();
    // A click in the sheet stays in it.
    EventHandler::new(sheet)
        .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
        .finish()
}

/// The dialog's code field.
pub(crate) fn code_field(theme: &Theme, editor: &ViewHandle<InputEditor>) -> Box<dyn Element> {
    crate::shared_input::shared_input(
        theme,
        editor,
        crate::shared_input::SharedInputOpts {
            height: Some(mui::CONTROL_HEIGHT),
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
