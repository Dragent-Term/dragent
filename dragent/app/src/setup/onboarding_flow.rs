use std::collections::HashMap;
#[cfg(target_os = "windows")]
use std::process::Command;

use warpui::elements::{Container, Element, ParentElement};
use warpui::fonts::FamilyId;
use warpui::{
    AppContext, Entity, EntityId, GetSingletonModelHandle, SingletonEntity, TypedActionView,
    UpdateModel, UpdateView, View, ViewContext, ViewHandle,
};
use warpui_core::clipboard::ClipboardContent;
use warpui_core::elements::MouseStateHandle;
use warpui_core::fonts::Cache as FontCache;

use crate::auth::{handle_open_url, AuthManager, AuthManagerEvent};
use crate::process_ext::NoWindow;
use crate::terminal::{TerminalEvent, TerminalView};
use crate::theme::Theme;
use crate::workspace::{InputEditor, InputMode};

use super::checklist_slide::{render_checklist, ChecklistViewState};
use super::git_provider::GitProvider;
use super::github_auth_view::render_git_auth_view;
use super::intro_slide::render_intro_slide;
use super::settings::UiSettings;

/// Welcome, the person's agent and projects, then a "Get set up" checklist.
pub const SLIDE_COUNT: usize = 3;
/// The agent's step. The web viewer runs no agents and passes it by.
const AGENT_SLIDE: usize = 1;
/// Connections offered during setup: Dragent account and a Git provider.
/// Both are optional; either can be done later from Settings.
pub const TASK_COUNT: usize = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitCliState {
    Checking,
    Missing,
    Installing,
    ReadyToConnect,
    AwaitingAuthentication,
    Connected,
    Error(String),
}

#[derive(Clone, Debug)]
pub enum OnboardingAction {
    Next,
    Back,
    StartBrowserAuth,
    CancelBrowserAuth,
    SelectGitProvider(GitProvider),
    CheckGitCli,
    InstallGitCli,
    ConnectGitCli,
    CancelGitAuth,
    RetryGitAuth,
    CopyGitCode,
    ConnectWithToken,
    Finish,
}

pub enum OnboardingEvent {
    Completed { theme_id: String },
}

pub struct OnboardingFlow {
    slide: usize,
    theme_id: String,
    ui_font: FamilyId,
    view_id: EntityId,
    hover_states: HashMap<String, MouseStateHandle>,
    browser_auth_active: bool,
    sign_in_url: Option<String>,
    auth_error: Option<String>,
    git_provider: GitProvider,
    git_cli_state: GitCliState,
    git_auth_terminal: Option<ViewHandle<TerminalView>>,
    git_auth_host: Option<crate::terminal::manager::transient_host::TransientHostTerminal>,
    git_auth_generation: u64,
    git_auth_output: String,
    git_auth_code: Option<String>,
    git_auth_message: Option<String>,
    token_editor: ViewHandle<InputEditor>,
    token_status: Option<String>,
    token_busy: bool,
    account_connected: bool,
    #[cfg(not(target_family = "wasm"))]
    agent_setup: ViewHandle<crate::agent_setup::AgentSetupView>,
}

impl OnboardingFlow {
    pub fn new(ctx: &mut ViewContext<Self>) -> Self {
        let settings = UiSettings::load();

        let font_cache = ctx.get_singleton_model_handle::<FontCache>();
        let ui_font = ctx.update_model(&font_cache, |cache, _| crate::fonts::ui_family(cache));

        let view_id = ctx.view_id();
        let token_editor = {
            let theme = Theme::default();
            ctx.add_typed_action_view(move |inner| {
                InputEditor::new(
                    "ghp_… or github_pat_…",
                    ui_font,
                    crate::theme::type_scale::body(),
                    theme.main_text(),
                    theme.disabled_text(),
                    theme.accent,
                    theme,
                    InputMode::Plain {
                        key: "onboarding_git_token".to_string(),
                    },
                    inner.focus_handle(),
                )
            })
        };

        let mut hover_states: HashMap<String, MouseStateHandle> = HashMap::new();
        for key in [
            "next",
            "back",
            "finish",
            "signin",
            "github_action",
            "github_cancel",
            "github_retry",
            "github_copy_code",
            "github_verify",
            "provider_github",
            "provider_gitlab",
            "cancel_browser",
            "token_connect",
        ] {
            hover_states.insert(key.to_string(), MouseStateHandle::default());
        }

        let auth = AuthManager::handle(ctx);
        let account_connected = ctx.update_model(&auth, |auth, _| auth.is_logged_in());
        ctx.subscribe_to_model(&auth, |flow, _, event, ctx| {
            match event {
                AuthManagerEvent::AuthComplete => {
                    flow.browser_auth_active = false;
                    flow.auth_error = None;
                    flow.account_connected = true;
                    ctx.notify();
                }
                AuthManagerEvent::AuthFailed { message } => {
                    flow.auth_error = Some(message.clone());
                    ctx.notify();
                }
                AuthManagerEvent::LoggedOut => {
                    flow.account_connected = false;
                    ctx.notify();
                }
                AuthManagerEvent::SessionRestored => {
                    flow.account_connected = true;
                    ctx.notify();
                }
                // Session died mid-onboarding: surface it on the setup screen
                // so the user knows why they're being asked to sign in again.
                AuthManagerEvent::SessionExpired => {
                    flow.browser_auth_active = false;
                    flow.account_connected = false;
                    flow.auth_error = Some(crate::i18n::translate(
                        "setup.onboarding-flow.session-expired",
                        &crate::i18n::translate("settings.view.session-expired", "Your session expired. Please sign in again."),
                    ));
                    ctx.notify();
                }
            }
        });

        #[cfg(not(target_family = "wasm"))]
        let agent_setup = {
            use crate::agent_setup::{AgentSetupView, Place, SetupEvent};
            let screen = ctx.add_typed_action_view(|ctx| AgentSetupView::new(Place::FirstLaunch, Theme::default(), ctx));
            ctx.subscribe_to_view(&screen, |flow, _, event, ctx| match event {
                SetupEvent::Next => flow.handle_action(&OnboardingAction::Next, ctx),
                SetupEvent::Back => flow.handle_action(&OnboardingAction::Back, ctx),
                SetupEvent::BringIn(projects) => {
                    crate::agent_setup::bring_in(projects.clone());
                    flow.handle_action(&OnboardingAction::Next, ctx);
                }
                // The workspace asks which agents can be used when it opens.
                SetupEvent::Ready(_) | SetupEvent::InTerminal(_) | SetupEvent::Close => {}
            });
            screen
        };

        Self {
            slide: 0,
            theme_id: settings.theme_id,
            ui_font,
            view_id,
            hover_states,
            browser_auth_active: false,
            sign_in_url: None,
            auth_error: None,
            git_provider: if settings.gitlab_cli_setup_completed
                && !settings.github_cli_setup_completed
            {
                GitProvider::Gitlab
            } else {
                GitProvider::Github
            },
            git_cli_state: GitCliState::Checking,
            git_auth_terminal: None,
            git_auth_host: None,
            git_auth_generation: 0,
            git_auth_output: String::new(),
            git_auth_code: None,
            git_auth_message: None,
            token_editor,
            token_status: None,
            token_busy: false,
            account_connected,
            #[cfg(not(target_family = "wasm"))]
            agent_setup,
        }
    }

    fn hover(&self, key: &str) -> MouseStateHandle {
        self.hover_states.get(key).cloned().unwrap_or_default()
    }

    fn complete(&mut self, ctx: &mut ViewContext<Self>) {
        let mut settings = UiSettings::load();
        settings.onboarding_completed = true;
        match self.git_provider {
            GitProvider::Github => settings.github_cli_setup_completed = true,
            GitProvider::Gitlab => settings.gitlab_cli_setup_completed = true,
        }
        settings.theme_id = self.theme_id.clone();
        settings.save();
        super::backdrop::forget();
        ctx.emit(OnboardingEvent::Completed {
            theme_id: self.theme_id.clone(),
        });
    }

    fn current_theme(&self) -> Theme {
        Theme::default()
    }

    fn check_git_cli(&mut self, ctx: &mut ViewContext<Self>) {
        self.git_cli_state = GitCliState::Checking;
        let generation = self.git_auth_generation;
        let provider = self.git_provider;
        ctx.spawn(
            background(move || detect_git_cli(provider)),
            move |flow, result, ctx| {
                if flow.git_auth_generation != generation || flow.git_provider != provider {
                    return;
                }
                let result = result.unwrap_or_else(GitCliState::Error);
                if flow.git_auth_terminal.is_some() {
                    if matches!(result, GitCliState::Connected) {
                        flow.close_git_auth(ctx);
                    } else {
                        flow.git_auth_message = Some(crate::i18n::translate_fmt(
                            "setup.onboarding-flow.not-connected-yet",
                            "{provider} is not connected yet. Finish the prompts below or restart sign-in.",
                            &[("provider", provider.label())],
                        ));
                    }
                }
                flow.git_cli_state = result;
                ctx.notify();
            },
        );
    }

    fn connect_with_token(&mut self, ctx: &mut ViewContext<Self>) {
        if self.token_busy {
            return;
        }
        if self.git_provider != GitProvider::Github {
            self.token_status =
                Some(crate::i18n::translate("setup.onboarding-flow.token-github-only", "Token sign-in is for GitHub. Use the GitLab CLI for GitLab."));
            return;
        }
        let token = self
            .token_editor
            .read(ctx, |editor, _| editor.get_text().to_string());
        let token = token.trim().to_string();
        if token.is_empty() {
            self.token_status = Some(crate::i18n::translate("setup.onboarding-flow.paste-token-first", "Paste a token first."));
            return;
        }
        self.token_busy = true;
        self.token_status = None;
        let generation = self.git_auth_generation;
        ctx.spawn(
            background(move || {
                let mut command = crate::process_ext::gh_command();
                command
                    .args(["auth", "login", "--with-token"])
                    .env("GH_PROMPT_DISABLED", "1")
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped())
                    .no_window();
                let mut child = command
                    .spawn()
                    .map_err(|error| crate::i18n::translate_fmt("setup.onboarding-flow.couldnt-run-cli", "Couldn't run the GitHub CLI: {error}", &[("error", error.to_string().as_str())]))?;
                if let Some(mut stdin) = child.stdin.take() {
                    use std::io::Write as _;
                    stdin
                        .write_all(token.as_bytes())
                        .and_then(|_| stdin.flush())
                        .map_err(|error| {
                            crate::i18n::translate_fmt("setup.onboarding-flow.couldnt-hand-token", "Couldn't hand the token to the GitHub CLI: {error}", &[("error", error.to_string().as_str())])
                        })?;
                }
                let output = child
                    .wait_with_output()
                    .map_err(|error| crate::i18n::translate_fmt("setup.onboarding-flow.cli-didnt-finish", "The GitHub CLI didn't finish: {error}", &[("error", error.to_string().as_str())]))?;
                if output.status.success() {
                    Ok(())
                } else {
                    Err(crate::i18n::translate_fmt(
                        "setup.onboarding-flow.cli-said",
                        "The GitHub CLI said: {message}",
                        &[("message", String::from_utf8_lossy(&output.stderr).trim())],
                    ))
                }
            }),
            move |flow, result, ctx| {
                if flow.git_auth_generation != generation {
                    return;
                }
                flow.token_busy = false;
                match result {
                    Ok(Ok(())) => {
                        ctx.update_view(&flow.token_editor, |editor, editor_ctx| {
                            editor.set_text("", editor_ctx);
                        });
                        flow.check_git_cli(ctx);
                    }
                    Ok(Err(error)) | Err(error) => {
                        flow.token_status = Some(error);
                        ctx.notify();
                    }
                }
            },
        );
    }

    fn install_git_cli(&mut self, ctx: &mut ViewContext<Self>) {
        self.git_cli_state = GitCliState::Installing;
        let provider = self.git_provider;
        let generation = self.git_auth_generation;
        ctx.spawn(
            background(move || {
                install_git_cli(provider)?;
                Ok::<_, String>(detect_git_cli(provider))
            }),
            move |flow, result, ctx| {
                if flow.git_auth_generation != generation || flow.git_provider != provider {
                    return;
                }
                flow.git_cli_state = result.and_then(|r| r).unwrap_or_else(GitCliState::Error);
                ctx.notify();
            },
        );
    }

    fn connect_git_cli(&mut self, ctx: &mut ViewContext<Self>) {
        self.close_git_auth(ctx);
        self.git_auth_output.clear();
        self.git_auth_code = None;
        self.git_auth_message = None;
        self.git_cli_state = GitCliState::AwaitingAuthentication;
        let provider = self.git_provider;
        let generation = self.git_auth_generation;
        let cwd = dirs::home_dir()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(std::env::temp_dir);
        let theme = Theme::default();
        let slot = std::sync::Arc::new(crate::terminal::manager::pty_writer::HostPtyBinding::new());
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let shell = dragent_pty::resolve_shell(
            crate::console::editor_settings::EditorSettings::global()
                .terminal
                .default_shell
                .clone()
                .or_else(|| std::env::var("SHELL").ok()),
        );
        let terminal = ctx.add_typed_action_view(|terminal_ctx| {
            TerminalView::new_host(cwd.clone(), slot.clone(), terminal_ctx)
        });
        let feed = terminal.read(ctx, |view, _| view.host_output_sink(cancel.clone()));
        let (host, events) = crate::terminal::manager::transient_host::TransientHostTerminal::start(
            cwd, shell, slot, cancel, feed,
        );
        self.git_auth_host = Some(host);
        let event_terminal = terminal.clone();
        ctx.spawn_stream_local(
            events,
            move |flow, event, ctx| {
                if flow.git_auth_generation != generation {
                    return;
                }
                use crate::terminal::manager::transient_host::TransientHostEvent;
                ctx.update_view(&event_terminal, |view, tctx| match event {
                    TransientHostEvent::Ready => view.set_host_notice(None, tctx),
                    TransientHostEvent::Error(error) => view.set_host_notice(Some(error), tctx),
                    TransientHostEvent::Exited(code) => view.mark_remote_exited(code, tctx),
                });
            },
            |_, _| {},
        );
        let model = terminal.read(ctx, |view, _| view.terminal_model());
        ctx.subscribe_to_model(&model, move |flow, _, event, ctx| {
            if flow.git_auth_generation != generation || flow.git_auth_terminal.is_none() {
                return;
            }
            match event {
                TerminalEvent::OutputChunk { bytes, .. } => {
                    if provider != GitProvider::Github {
                        return;
                    }
                    if flow.git_auth_code.is_some() {
                        return;
                    }
                    flow.git_auth_output
                        .push_str(&String::from_utf8_lossy(bytes));
                    if flow.git_auth_output.len() > 4096 {
                        let keep_from = flow.git_auth_output.len() - 4096;
                        let keep_from = flow.git_auth_output.ceil_char_boundary(keep_from);
                        flow.git_auth_output.drain(..keep_from);
                    }
                    if let Some(code) = find_github_device_code(&flow.git_auth_output) {
                        ctx.clipboard()
                            .write(ClipboardContent::plain_text(code.clone()));
                        flow.git_auth_code = Some(code);
                        if let Some(terminal) = &flow.git_auth_terminal {
                            ctx.update_view(terminal, |view, _| view.write_pty_bytes(b"\r"));
                        }
                        ctx.notify();
                    }
                }
                TerminalEvent::BlockCompleted { context }
                    if context
                        .command
                        .starts_with(&format!("{} auth login", provider.cli())) =>
                {
                    flow.check_git_cli(ctx);
                }
                _ => {}
            }
        });
        self.git_auth_terminal = Some(terminal.clone());
        ctx.update_view(&terminal, |view, terminal_ctx| {
            view.set_theme(theme, terminal_ctx);
            view.submit_shell_command(provider.login_command(), terminal_ctx);
        });
        ctx.notify();
    }

    fn close_git_auth(&mut self, ctx: &mut ViewContext<Self>) {
        self.git_auth_generation = self.git_auth_generation.wrapping_add(1);
        self.git_auth_host.take();
        if let Some(terminal) = self.git_auth_terminal.take() {
            ctx.update_view(&terminal, |view, _| view.shutdown());
        }
        self.git_auth_output.clear();
        self.git_auth_code = None;
        self.git_auth_message = None;
    }
}

async fn background<T: Send + 'static>(
    job: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = futures::channel::oneshot::channel();
    crate::bg::detach(move || {
        let _ = tx.send(job());
    });
    rx.await.map_err(|_| {
        crate::i18n::translate(
            "setup.onboarding-flow.worker-stopped",
            "Repository setup worker stopped",
        )
    })
}

fn detect_git_cli(provider: GitProvider) -> GitCliState {
    let mut command = dragent_host::host_tools::command(provider.cli());
    let installed = command.arg("--version").no_window().output();
    if !matches!(installed, Ok(output) if output.status.success()) {
        return GitCliState::Missing;
    }

    let mut command = dragent_host::host_tools::command(provider.cli());
    if let Some(home) = dirs::home_dir() {
        command.current_dir(home);
    }
    match command.args(provider.status_args()).no_window().output() {
        Ok(output) if output.status.success() => GitCliState::Connected,
        Ok(_) => GitCliState::ReadyToConnect,
        Err(error) => GitCliState::Error(crate::i18n::translate_fmt(
            "setup.onboarding-flow.could-not-check-cli",
            "Could not check {provider} CLI: {error}",
            &[
                ("provider", provider.label()),
                ("error", &error.to_string()),
            ],
        )),
    }
}

fn install_git_cli(provider: GitProvider) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = dragent_host::host_tools::command("brew");
        command.args(["install", provider.cli()]);
        command
    };
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut command = Command::new("winget");
        command.args([
            "install",
            "--id",
            provider.winget_package(),
            "--exact",
            "--accept-source-agreements",
            "--accept-package-agreements",
        ]);
        command
    };
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    return Err(crate::i18n::translate_fmt(
        "setup.onboarding-flow.install-cli-manually",
        "Install {provider} CLI from {url}, then choose Retry.",
        &[
            ("provider", provider.label()),
            ("url", provider.install_url()),
        ],
    ));

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        let output = command.no_window().output().map_err(|error| {
            crate::i18n::translate_fmt(
                "setup.onboarding-flow.could-not-start-installer",
                "Could not start the {provider} CLI installer: {error}",
                &[
                    ("provider", provider.label()),
                    ("error", &error.to_string()),
                ],
            )
        })?;
        if output.status.success() {
            Ok(())
        } else {
            let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
            Err(if detail.is_empty() {
                crate::i18n::translate_fmt(
                    "setup.onboarding-flow.installation-exited",
                    "{provider} CLI installation exited with {status}",
                    &[
                        ("provider", provider.label()),
                        ("status", &output.status.to_string()),
                    ],
                )
            } else {
                detail
            })
        }
    }
}

fn find_github_device_code(output: &str) -> Option<String> {
    let mut plain = String::with_capacity(output.len());
    let mut chars = output.chars();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' && chars.next() == Some('[') {
            for control in chars.by_ref() {
                if ('@'..='~').contains(&control) {
                    break;
                }
            }
        } else if ch != '\r' {
            plain.push(ch);
        }
    }
    let start = plain.rfind("one-time code:")? + "one-time code:".len();
    let code = plain[start..].trim_start().get(..9)?;
    let bytes = code.as_bytes();
    (bytes.len() == 9
        && bytes[4] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(i, byte)| i == 4 || byte.is_ascii_uppercase() || byte.is_ascii_digit()))
    .then(|| code.to_string())
}

impl Entity for OnboardingFlow {
    type Event = OnboardingEvent;
}

impl View for OnboardingFlow {
    fn ui_name() -> &'static str {
        "OnboardingFlow"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let theme = self.current_theme();
        let flow_id = self.view_id;
        let ui_font = self.ui_font;

        let content: Box<dyn Element> = match self.slide {
            0 => render_intro_slide(&theme, ui_font, flow_id, self.hover("next")),
            #[cfg(not(target_family = "wasm"))]
            AGENT_SLIDE => {
                let note = crate::i18n::translate("agent-setup.story", "YOUR PLAN, YOUR AGENT");
                super::checklist_slide::beside_the_story(
                    &theme,
                    ui_font,
                    &note,
                    warpui::elements::ChildView::new(&self.agent_setup).finish(),
                )
            }
            _ if self.git_auth_terminal.is_some() => render_git_auth_view(
                &theme,
                ui_font,
                flow_id,
                self.git_provider,
                self.git_auth_terminal.as_ref().unwrap(),
                self.git_auth_code.as_deref(),
                self.git_auth_message.as_deref(),
                self.hover("github_cancel"),
                self.hover("github_retry"),
                self.hover("github_copy_code"),
                self.hover("github_verify"),
            ),
            _ => render_checklist(
                &theme,
                ui_font,
                flow_id,
                ChecklistViewState {
                    account_connected: self.account_connected,
                    browser_auth_active: self.browser_auth_active,
                    auth_error: self.auth_error.as_deref(),
                    sign_in_code: warpui::ReadModel::read_model(
                        app,
                        &AuthManager::handle(app),
                        |a: &AuthManager, _| a.pending_sign_in_code(),
                    ),
                    provider: self.git_provider,
                    git: &self.git_cli_state,
                    token_editor: Some(&self.token_editor),
                    token_status: self.token_status.as_deref(),
                    token_busy: self.token_busy,
                },
                |key| self.hover(key),
                self.hover("back"),
                self.hover("finish"),
            ),
        };

        Container::new(content)
            .with_background_color(theme.solid_bg())
            .finish()
    }
}

impl TypedActionView for OnboardingFlow {
    type Action = OnboardingAction;

    fn handle_action(&mut self, action: &OnboardingAction, ctx: &mut ViewContext<Self>) {
        match action {
            OnboardingAction::Next => {
                if self.slide + 1 < SLIDE_COUNT {
                    self.slide += 1;
                    if cfg!(target_family = "wasm") && self.slide == AGENT_SLIDE {
                        self.slide += 1;
                    }
                    if self.slide > AGENT_SLIDE {
                        self.check_git_cli(ctx);
                    }
                }
            }
            OnboardingAction::Back => {
                if self.git_auth_terminal.is_some() {
                    self.close_git_auth(ctx);
                    self.check_git_cli(ctx);
                } else if self.browser_auth_active {
                    self.browser_auth_active = false;
                    let auth = AuthManager::handle(ctx);
                    ctx.update_model(&auth, |auth, _| auth.cancel_browser_sign_in());
                } else if self.slide > 0 {
                    self.slide -= 1;
                    if cfg!(target_family = "wasm") && self.slide == AGENT_SLIDE {
                        self.slide -= 1;
                    }
                }
            }
            OnboardingAction::StartBrowserAuth => {
                let auth = AuthManager::handle(ctx);
                let url =
                    ctx.update_model(&auth, |auth, auth_ctx| auth.begin_browser_sign_in(auth_ctx));
                if url.is_empty() {
                    // Local mode: no sign-in; the failure event explains why.
                    return;
                }
                ctx.open_url(&url);
                self.sign_in_url = Some(url);
                self.browser_auth_active = true;
                self.auth_error = None;
            }
            OnboardingAction::CancelBrowserAuth => {
                let auth = AuthManager::handle(ctx);
                ctx.update_model(&auth, |auth, _| auth.cancel_browser_sign_in());
                self.browser_auth_active = false;
                self.auth_error = None;
            }
            OnboardingAction::CheckGitCli => self.check_git_cli(ctx),
            OnboardingAction::SelectGitProvider(provider) => {
                if self.git_provider != *provider {
                    self.close_git_auth(ctx);
                    self.git_provider = *provider;
                    self.check_git_cli(ctx);
                }
            }
            OnboardingAction::InstallGitCli => self.install_git_cli(ctx),
            OnboardingAction::ConnectGitCli => self.connect_git_cli(ctx),
            OnboardingAction::CancelGitAuth => {
                self.close_git_auth(ctx);
                self.check_git_cli(ctx);
            }
            OnboardingAction::RetryGitAuth => self.connect_git_cli(ctx),
            OnboardingAction::CopyGitCode => {
                if let Some(code) = &self.git_auth_code {
                    ctx.clipboard()
                        .write(ClipboardContent::plain_text(code.clone()));
                }
            }
            OnboardingAction::ConnectWithToken => self.connect_with_token(ctx),
            // Neither the account nor the Git provider is required to finish;
            // both can be connected later from Settings.
            OnboardingAction::Finish => self.complete(ctx),
        }
        ctx.notify();
    }
}
