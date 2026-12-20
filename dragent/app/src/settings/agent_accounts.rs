//! Settings → Provider accounts, per machine.
//!
//! The person picks a machine at the top ("This computer" plus every SSH
//! machine from Settings → Machines). Below it, one section per provider
//! lists its accounts: the default account (the machine's own login) and
//! every extra one, each with its status, who it's signed in as, its usage,
//! Sign in, an on/off switch and a way into its editor. Everything goes
//! through the host requests `DevelopmentRequest::Accounts(…)`: this
//! computer on a background thread, a machine through its `HostClient`.
//! Never block the UI thread.
use super::widgets::{page_header, SelectItem};
use super::{SettingsAction, SettingsEvent, SettingsView};
use crate::icons::{render_icon, AppIcon};
use crate::machine_ui::{self as mui, Size, Variant};
use crate::workspace::{InputEditor, InputEditorEvent, InputMode};
use dragent_host::agent_accounts::{AccountConfig, AccountPatch, EnvVar, Selection, SystemAccount};
use dragent_host::development::{
    AccountIdentityView, AccountProfileView, AccountsRequest, AccountsResponse, DevelopmentRequest,
    DevelopmentResponse,
};
use dragent_host::provider_accounts as pa;
use std::collections::{BTreeMap, HashMap};
use warpui::color::ColorU;
use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded, Flex, MainAxisSize,
    ParentElement,
};
use warpui::fonts::FamilyId;
use warpui::TypedActionView;
use warpui::{ReadView, SingletonEntity, UpdateView, ViewContext, ViewHandle};
use warpui_core::elements::Hoverable;
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};

/// Key into `AccountsState::snapshots`: "" is this computer.
fn snapshot_key(machine_id: &Option<String>) -> String {
    machine_id.clone().unwrap_or_default()
}

/// One account: a provider's default account (its machine login) or an
/// extra one.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum AccountRef {
    System(String),
    Profile(uuid::Uuid),
}

impl AccountRef {
    fn target(&self) -> Option<uuid::Uuid> {
        match self {
            Self::System(_) => None,
            Self::Profile(id) => Some(*id),
        }
    }

    fn key(&self) -> String {
        match self {
            Self::System(provider) => format!("system-{provider}"),
            Self::Profile(id) => id.to_string(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum AccountAction {
    SelectMachine(Option<String>),
    Refresh,
    /// Into an account's editor.
    Open(AccountRef),
    /// Back to the list.
    Back,
    SetEnabled(AccountRef, bool),
    SignIn(AccountRef),
    /// The workspace's sign-in dialog closed or connected.
    SignInFinished,
    /// The Add account dialog, for this provider.
    StartAdd(String),
    AddProvider(String),
    ToggleAddProvider,
    AddAccent(Option<String>),
    ConfirmAdd,
    CloseAdd,
    /// Use an existing folder as a new account.
    Import(String),
    Imported {
        provider: String,
        path: String,
    },
    SetAccent(AccountRef, Option<String>),
    /// Save the editor's typed fields (sent a moment after typing stops).
    CommitEdits(u64),
    ToggleAdvanced,
    Copy(String),
    AddEnv,
    RemoveEnv(String),
    ToggleEnvSensitive,
    Remove(uuid::Uuid),
    Reset(String),
    MakeDefault {
        provider: String,
        selection: Selection,
    },
    /// Settings → Agent: new chats start with this provider on this account.
    NewChatDefault {
        provider: String,
        selection: Selection,
    },
    DismissNotice,
}

/// The Add account dialog.
#[derive(Clone, Debug)]
pub(crate) struct AddDialog {
    pub provider: String,
    pub accent: Option<String>,
    /// The person typed an ID: it no longer follows the name.
    pub id_touched: bool,
    /// Add was pressed once: errors show from now on.
    pub attempted: bool,
    pub saving: bool,
    pub error: Option<String>,
    pub provider_open: bool,
    pub machine_id: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct MachineSnapshot {
    pub profiles: Vec<AccountProfileView>,
    pub defaults: BTreeMap<String, Selection>,
    pub identities: Vec<AccountIdentityView>,
    pub system: BTreeMap<String, SystemAccount>,
    pub installed: Vec<String>,
    pub loading: bool,
    pub error: Option<String>,
    pub not_connected: bool,
}

impl MachineSnapshot {
    pub(crate) fn identity_for(
        &self,
        provider: &str,
        target: Option<uuid::Uuid>,
    ) -> Option<&AccountIdentityView> {
        self.identities
            .iter()
            .find(|i| i.provider == provider && i.target == target)
    }

    fn profile(&self, id: uuid::Uuid) -> Option<&AccountProfileView> {
        self.profiles.iter().find(|p| p.id == id)
    }

    /// The providers the page lists: installed ones and any with accounts.
    pub(crate) fn listed(&self) -> Vec<&'static str> {
        pa::PROVIDERS
            .into_iter()
            .filter(|p| {
                self.installed.iter().any(|i| i == p)
                    || self.profiles.iter().any(|q| q.provider == *p)
                    || (self.installed.is_empty()
                        && self.identities.iter().any(|i| i.provider == *p))
            })
            .collect()
    }

    /// A provider's accounts, default first, then by name.
    pub(crate) fn accounts_of(&self, provider: &str) -> Vec<AccountRef> {
        let mut extras: Vec<&AccountProfileView> = self
            .profiles
            .iter()
            .filter(|p| p.provider == provider)
            .collect();
        extras.sort_by_key(|p| p.label.to_lowercase());
        std::iter::once(AccountRef::System(provider.to_string()))
            .chain(extras.into_iter().map(|p| AccountRef::Profile(p.id)))
            .collect()
    }

    pub(crate) fn provider_of(&self, account: &AccountRef) -> Option<String> {
        match account {
            AccountRef::System(provider) => Some(provider.clone()),
            AccountRef::Profile(id) => self.profile(*id).map(|p| p.provider.clone()),
        }
    }

    pub(crate) fn label_of(&self, account: &AccountRef) -> String {
        match account {
            AccountRef::System(provider) => self
                .system
                .get(provider)
                .and_then(|s| s.label.clone())
                .unwrap_or_else(|| pa::provider_name(provider)),
            AccountRef::Profile(id) => self
                .profile(*id)
                .map(|p| p.label.clone())
                .unwrap_or_default(),
        }
    }

    pub(crate) fn accent_of(&self, account: &AccountRef) -> Option<String> {
        match account {
            AccountRef::System(provider) => {
                self.system.get(provider).and_then(|s| s.accent.clone())
            }
            AccountRef::Profile(id) => self.profile(*id).and_then(|p| p.accent.clone()),
        }
    }

    pub(crate) fn enabled(&self, account: &AccountRef) -> bool {
        match account {
            AccountRef::System(provider) => self.system.get(provider).is_none_or(|s| s.enabled),
            AccountRef::Profile(id) => self.profile(*id).is_some_and(|p| p.enabled),
        }
    }

    /// The account's terminal command (`claude-work`).
    pub(crate) fn command_of(&self, account: &AccountRef) -> String {
        match account {
            AccountRef::System(provider) => pa::cli(provider).to_string(),
            AccountRef::Profile(id) => self.profile(*id).map(|p| p.command()).unwrap_or_default(),
        }
    }

    /// Every other account's command, the default accounts' included.
    pub(crate) fn other_commands(&self, skip: Option<uuid::Uuid>) -> Vec<String> {
        let mut out: Vec<String> = pa::PROVIDERS
            .iter()
            .map(|p| pa::cli(p).to_string())
            .collect();
        out.extend(
            self.profiles
                .iter()
                .filter(|p| Some(p.id) != skip)
                .map(|p| p.command()),
        );
        out
    }

    /// Whether an account ID is taken (another account's, or a default's).
    pub(crate) fn id_taken(&self, id: &str) -> bool {
        pa::PROVIDERS
            .iter()
            .any(|p| pa::id_prefix(p).eq_ignore_ascii_case(id))
            || self
                .profiles
                .iter()
                .any(|p| p.instance_id.eq_ignore_ascii_case(id))
    }
}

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
        return (Tone::Idle, "Disabled".into());
    }
    let Some(provider) = snapshot.provider_of(account) else {
        return (Tone::Idle, "Checking account status".into());
    };
    let Some(identity) = snapshot.identity_for(&provider, account.target()) else {
        if matches!(account, AccountRef::System(_))
            && !snapshot.loading
            && !snapshot.installed.is_empty()
            && !snapshot.installed.contains(&provider)
        {
            return (Tone::Error, "Unavailable".into());
        }
        return (Tone::Idle, "Checking account status".into());
    };
    if let Some(error) = identity.error.as_deref() {
        let lower = error.to_lowercase();
        if lower.contains("sign in") || lower.contains("set up for") {
            return (Tone::Warning, "Needs attention".into());
        }
        return (Tone::Error, "Unavailable".into());
    }
    if identity.unknown {
        return (Tone::Ready, "Available".into());
    }
    if !identity.signed_in {
        return (Tone::Warning, "Not authenticated".into());
    }
    if provider == "claude" && usage_note.is_some_and(|n| n.to_lowercase().contains("sign in")) {
        return (Tone::Warning, "Usage needs attention".into());
    }
    // The plan shows on the identity line under it.
    let headline = if provider == "claude" {
        "Signed in locally"
    } else {
        "Authenticated"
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

/// The editor's text fields.
pub(crate) struct AccountEditors {
    pub add_name: ViewHandle<InputEditor>,
    pub add_id: ViewHandle<InputEditor>,
    pub add_dir: ViewHandle<InputEditor>,
    pub label: ViewHandle<InputEditor>,
    pub dir: ViewHandle<InputEditor>,
    pub alias: ViewHandle<InputEditor>,
    pub binary: ViewHandle<InputEditor>,
    pub secure: ViewHandle<InputEditor>,
    pub env_name: ViewHandle<InputEditor>,
    pub env_value: ViewHandle<InputEditor>,
}

impl AccountEditors {
    pub(crate) fn all(&self) -> [&ViewHandle<InputEditor>; 10] {
        [
            &self.add_name,
            &self.add_id,
            &self.add_dir,
            &self.label,
            &self.dir,
            &self.alias,
            &self.binary,
            &self.secure,
            &self.env_name,
            &self.env_value,
        ]
    }
}

pub(crate) struct AccountsState {
    /// None is this computer; Some(id) is an SSH machine.
    pub selected: Option<String>,
    pub snapshots: HashMap<String, MachineSnapshot>,
    /// The account whose editor is open; None shows the list.
    pub open: Option<AccountRef>,
    pub add: Option<AddDialog>,
    pub scroll: warpui::elements::ClippedScrollStateHandle,
    pub editors: AccountEditors,
    pub mono: FamilyId,
    /// Local usage readings (this computer only).
    pub usage: Vec<dragent_host::agent_usage::AccountUsage>,
    pub advanced_open: bool,
    pub env_sensitive: bool,
    /// Bumped on every keystroke in the editor; only the last one saves.
    pub edit_generation: u64,
    /// The editor's fields were filled from this account.
    pub filled_for: Option<AccountRef>,
    /// A sign-in is being started (its command is on its way).
    pub starting_sign_in: bool,
    pub editor_error: Option<String>,
    /// A short note at the top ("Account added").
    pub notice: Option<(String, String)>,
    pub copied: Option<String>,
}

impl AccountsState {
    pub fn new(
        ctx: &mut ViewContext<SettingsView>,
        font: FamilyId,
        theme: crate::theme::Theme,
    ) -> Self {
        let mono = warpui::fonts::Cache::handle(ctx)
            .update(ctx, |cache, _| crate::fonts::code_family(cache));
        let mut make = |placeholder: &str, key: &str, mono_font: bool| {
            let family = if mono_font { mono } else { font };
            let key = key.to_string();
            let placeholder = placeholder.to_string();
            let editor = ctx.add_typed_action_view(|c| {
                InputEditor::new(
                    &placeholder,
                    family,
                    crate::theme::scaled(13.0),
                    theme.main_text(),
                    theme.disabled_text(),
                    theme.accent,
                    theme,
                    InputMode::Plain {
                        key: format!("provider_account_{key}"),
                    },
                    c.focus_handle(),
                )
            });
            editor
        };
        let editors = AccountEditors {
            add_name: make("e.g. Work", "add_name", false),
            add_id: make("claude_work", "add_id", true),
            add_dir: make("~/.claude-work", "add_dir", false),
            label: make("Work", "label", false),
            dir: make("~/.claude-work", "dir", false),
            alias: make("claude-work", "alias", true),
            binary: make("claude", "binary", false),
            secure: make("Optional shared credential directory", "secure", false),
            env_name: make("NAME", "env_name", true),
            env_value: make("value", "env_value", true),
        };
        // The Add dialog's ID follows its name until the person types one.
        ctx.subscribe_to_view(&editors.add_name, |view, _, event, ctx| {
            if let InputEditorEvent::Changed { text, .. } = event {
                view.add_name_changed(text.clone(), ctx);
            }
        });
        ctx.subscribe_to_view(&editors.add_id, |view, editor, event, ctx| {
            if let InputEditorEvent::Changed { text, .. } = event {
                let derived = view.agent_accounts.add.as_ref().map(|add| {
                    let name = view
                        .agent_accounts
                        .editors
                        .add_name
                        .read(ctx, |e, _| e.get_text().to_string());
                    pa::derive_account_id(&add.provider, &name)
                });
                if let Some(add) = view.agent_accounts.add.as_mut() {
                    if derived.as_deref() != Some(text.as_str()) {
                        add.id_touched = true;
                    }
                    add.error = None;
                }
                let _ = editor;
                ctx.notify();
            }
        });
        // Typing in the editor saves a moment after it stops.
        for editor in [
            editors.label.clone(),
            editors.dir.clone(),
            editors.alias.clone(),
            editors.binary.clone(),
            editors.secure.clone(),
        ] {
            ctx.subscribe_to_view(&editor, |view, _, event, ctx| {
                if let InputEditorEvent::Changed { .. } = event {
                    view.schedule_commit(ctx);
                }
            });
        }
        Self {
            selected: None,
            snapshots: HashMap::new(),
            open: None,
            add: None,
            scroll: Default::default(),
            editors,
            mono,
            usage: Vec::new(),
            advanced_open: false,
            env_sensitive: false,
            edit_generation: 0,
            filled_for: None,
            starting_sign_in: false,
            editor_error: None,
            notice: None,
            copied: None,
        }
    }

    pub(crate) fn snapshot(&self) -> MachineSnapshot {
        self.snapshots
            .get(&snapshot_key(&self.selected))
            .cloned()
            .unwrap_or_default()
    }

    /// The local usage reading for an account.
    pub(crate) fn usage_of(
        &self,
        provider: &str,
        account: &AccountRef,
    ) -> Option<&dragent_host::agent_usage::AccountUsage> {
        if self.selected.is_some() {
            return None;
        }
        let key = match account {
            AccountRef::System(_) => "system".to_string(),
            AccountRef::Profile(id) => id.to_string(),
        };
        self.usage
            .iter()
            .find(|u| u.provider == provider && u.account == key)
    }
}

pub(super) fn agent_label(provider: &str) -> String {
    pa::provider_name(provider)
}

/// The windows still running, as "5-hour 58% left · Weekly 39% left".
pub(crate) fn usage_summary(usage: &dragent_host::agent_usage::Usage, now: i64) -> Option<String> {
    let parts: Vec<String> = usage
        .windows
        .iter()
        .filter(|w| w.resets_at.is_none_or(|at| at > now))
        .map(|w| {
            format!(
                "{} {:.0}% left",
                w.label,
                (100.0 - w.used_percent).clamp(0.0, 100.0)
            )
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

pub(crate) fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

impl SettingsView {
    fn selected_machine_label(&self, ctx: &mut ViewContext<Self>) -> String {
        let selected = self.agent_accounts.selected.clone();
        match selected {
            None => "This computer".to_string(),
            Some(id) => {
                let store = self.machines_store(ctx);
                store
                    .read(ctx, |s, _| s.machine(&id).map(|m| m.name()))
                    .unwrap_or_else(|| id.clone())
            }
        }
    }

    fn ensure_snapshot(&mut self, machine_id: &Option<String>) {
        let key = snapshot_key(machine_id);
        self.agent_accounts
            .snapshots
            .entry(key)
            .or_insert_with(|| MachineSnapshot {
                loading: true,
                ..Default::default()
            });
    }

    /// Read this computer's accounts (Settings → Agent's new-chat row).
    pub(crate) fn refresh_local_accounts(&mut self, ctx: &mut ViewContext<Self>) {
        self.ensure_snapshot(&None);
        self.send_host_accounts(None, AccountsRequest::List, ctx, |view, result, ctx| {
            view.apply_list_result(&None, result, ctx);
        });
    }

    /// Fetch `Accounts::List` for the selected machine into its snapshot.
    fn refresh_current_accounts(&mut self, ctx: &mut ViewContext<Self>) {
        let machine_id = self.agent_accounts.selected.clone();
        self.ensure_snapshot(&machine_id);
        if let Some(snapshot) = self
            .agent_accounts
            .snapshots
            .get_mut(&snapshot_key(&machine_id))
        {
            snapshot.loading = true;
            snapshot.error = None;
            snapshot.not_connected = false;
        }
        if let Some(id) = &machine_id {
            if crate::remote_fs::client(id).is_err() {
                let label = self.selected_machine_label(ctx);
                if let Some(snapshot) = self
                    .agent_accounts
                    .snapshots
                    .get_mut(&snapshot_key(&machine_id))
                {
                    snapshot.loading = false;
                    snapshot.not_connected = true;
                    snapshot.error = Some(format!(
                        "{label} is not connected. Connect it in Settings → Machines."
                    ));
                }
                ctx.notify();
                return;
            }
        }
        let read_for = machine_id.clone();
        self.send_host_accounts(
            machine_id,
            AccountsRequest::List,
            ctx,
            move |view, result, ctx| {
                view.apply_list_result(&read_for, result, ctx);
                if read_for.is_none() {
                    view.load_account_usage(ctx);
                }
            },
        );
        ctx.notify();
    }

    fn apply_list_result(
        &mut self,
        machine_id: &Option<String>,
        result: Result<DevelopmentResponse, String>,
        ctx: &mut ViewContext<Self>,
    ) {
        let key = snapshot_key(machine_id);
        let snapshot = self.agent_accounts.snapshots.entry(key).or_default();
        snapshot.loading = false;
        match result {
            Ok(DevelopmentResponse::Accounts(AccountsResponse::List {
                profiles,
                defaults,
                identities,
                system,
                installed,
                ..
            })) => {
                snapshot.profiles = profiles;
                snapshot.defaults = defaults;
                // List carries only unresolvable-profile errors now;
                // merge them over the cached identities (the full probe
                // follows as `Identities` below) so reopening the page
                // paints from cache instead of a loading state.
                for view in identities {
                    match snapshot.identities.iter_mut().find(|known| {
                        known.provider == view.provider && known.target == view.target
                    }) {
                        Some(slot) => *slot = view,
                        None => snapshot.identities.push(view),
                    }
                }
                snapshot.system = system;
                snapshot.installed = installed;
                snapshot.error = None;
                snapshot.not_connected = false;
                drop(snapshot);
                let key = snapshot_key(machine_id);
                let machine = machine_id.clone();
                self.send_host_accounts(
                    machine,
                    AccountsRequest::Identities,
                    ctx,
                    move |view, result, ctx| {
                        view.apply_identities_result(&key, result, ctx);
                    },
                );
                return;
            }
            Ok(_) => snapshot.error = Some("The machine returned an invalid answer.".into()),
            Err(error) => snapshot.error = Some(error),
        }
        // An open editor whose account is gone shows "no longer exists".
        if machine_id == &self.agent_accounts.selected {
            self.fill_editor_fields(false, ctx);
        }
        ctx.notify();
    }

    fn apply_identities_result(
        &mut self,
        key: &str,
        result: Result<DevelopmentResponse, String>,
        ctx: &mut ViewContext<Self>,
    ) {
        if let Ok(DevelopmentResponse::Accounts(AccountsResponse::Identities(identities))) = result
        {
            let snapshot = self
                .agent_accounts
                .snapshots
                .entry(key.to_string())
                .or_default();
            snapshot.identities = identities;
            snapshot.loading = false;
        }
        if key == snapshot_key(&self.agent_accounts.selected) {
            self.fill_editor_fields(false, ctx);
        }
        ctx.notify();
    }

    pub(crate) fn send_host_accounts(
        &mut self,
        machine_id: Option<String>,
        request: AccountsRequest,
        ctx: &mut ViewContext<Self>,
        then: impl FnOnce(&mut Self, Result<DevelopmentResponse, String>, &mut ViewContext<Self>)
            + 'static,
    ) {
        match machine_id {
            None => {
                ctx.spawn(
                    async move {
                        dragent_host::development::execute(DevelopmentRequest::Accounts(request))
                    },
                    move |view, result, ctx| then(view, result, ctx),
                );
            }
            Some(id) => {
                let label = self.selected_machine_label(ctx);
                let Ok(client) = crate::remote_fs::client(&id) else {
                    then(
                        self,
                        Err(format!(
                            "{label} is not connected. Connect it in Settings → Machines."
                        )),
                        ctx,
                    );
                    return;
                };
                ctx.spawn(
                    async move { client.development(DevelopmentRequest::Accounts(request)) },
                    move |view, result, ctx| then(view, result, ctx),
                );
            }
        }
    }

    /// Send a change, then read the accounts again; a failure is shown in
    /// the editor (or as a notice on the list).
    fn send_change(&mut self, request: AccountsRequest, ctx: &mut ViewContext<Self>) {
        let machine_id = self.agent_accounts.selected.clone();
        self.send_host_accounts(machine_id, request, ctx, |view, result, ctx| {
            match result {
                Ok(DevelopmentResponse::Accounts(AccountsResponse::Ack)) => {
                    view.agent_accounts.editor_error = None;
                }
                Ok(_) => {
                    view.agent_accounts.editor_error =
                        Some("The machine returned an invalid answer.".into())
                }
                Err(error) => {
                    if view.agent_accounts.open.is_some() {
                        view.agent_accounts.editor_error = Some(error);
                    } else {
                        ctx.emit(SettingsEvent::AgentAccountError(error));
                    }
                }
            }
            view.refresh_current_accounts(ctx);
        });
    }

    fn patch(&mut self, account: &AccountRef, patch: AccountPatch, ctx: &mut ViewContext<Self>) {
        let request = match account {
            AccountRef::System(provider) => AccountsRequest::UpdateSystem {
                provider: provider.clone(),
                patch,
            },
            AccountRef::Profile(id) => AccountsRequest::Update { id: *id, patch },
        };
        self.send_change(request, ctx);
    }

    /// Fill the editor's fields from the open account. `force` refills them
    /// even when they already show it (opening it again).
    fn fill_editor_fields(&mut self, force: bool, ctx: &mut ViewContext<Self>) {
        let Some(account) = self.agent_accounts.open.clone() else {
            return;
        };
        if !force && self.agent_accounts.filled_for.as_ref() == Some(&account) {
            return;
        }
        let snapshot = self.agent_accounts.snapshot();
        let Some(provider) = snapshot.provider_of(&account) else {
            return;
        };
        let (label, config) = match &account {
            AccountRef::System(p) => (
                snapshot
                    .system
                    .get(p)
                    .and_then(|s| s.label.clone())
                    .unwrap_or_default(),
                AccountConfig::default(),
            ),
            AccountRef::Profile(id) => {
                let Some(profile) = snapshot.profile(*id) else {
                    return;
                };
                (profile.label.clone(), profile.config.clone())
            }
        };
        self.agent_accounts.filled_for = Some(account.clone());
        let editors = &self.agent_accounts.editors;
        let derived = match &account {
            AccountRef::Profile(id) => snapshot
                .profile(*id)
                .map(|p| pa::command_name(&p.provider, &p.instance_id, false, None))
                .unwrap_or_default(),
            AccountRef::System(p) => pa::cli(p).to_string(),
        };
        let placeholder = match &account {
            AccountRef::System(_) => pa::provider_name(&provider),
            AccountRef::Profile(_) => "Work".to_string(),
        };
        let dir_placeholder = match provider.as_str() {
            "codex" => "~/.codex_work",
            "claude" => "~/.claude-work",
            _ => "Provider account directory",
        };
        for (editor, value, hint) in [
            (editors.label.clone(), label, Some(placeholder)),
            (
                editors.dir.clone(),
                config.dir.unwrap_or_default(),
                Some(dir_placeholder.to_string()),
            ),
            (
                editors.alias.clone(),
                config.cli_alias.unwrap_or_default(),
                Some(derived),
            ),
            (
                editors.binary.clone(),
                config.binary_path.unwrap_or_default(),
                Some(pa::cli(&provider).to_string()),
            ),
            (
                editors.secure.clone(),
                config.secure_storage_dir.unwrap_or_default(),
                None,
            ),
            (editors.env_name.clone(), String::new(), None),
            (editors.env_value.clone(), String::new(), None),
        ] {
            ctx.update_view(&editor, |e, c| {
                e.set_text(&value, c);
                if let Some(hint) = &hint {
                    e.set_placeholder(hint, c);
                }
            });
        }
    }

    fn schedule_commit(&mut self, ctx: &mut ViewContext<Self>) {
        if self.agent_accounts.open.is_none() {
            return;
        }
        self.agent_accounts.edit_generation += 1;
        let generation = self.agent_accounts.edit_generation;
        ctx.spawn(
            warpui::r#async::Timer::after(std::time::Duration::from_millis(600)),
            move |view, _, ctx| {
                view.handle_agent_account(&AccountAction::CommitEdits(generation), ctx)
            },
        );
    }

    /// Save what the editor's fields say, when it differs from the account.
    fn commit_edits(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(account) = self.agent_accounts.open.clone() else {
            return;
        };
        if self.agent_accounts.filled_for.as_ref() != Some(&account) {
            return;
        }
        let snapshot = self.agent_accounts.snapshot();
        let read = |editor: &ViewHandle<InputEditor>, ctx: &mut ViewContext<Self>| {
            editor.read(ctx, |e, _| e.get_text().trim().to_string())
        };
        let editors = &self.agent_accounts.editors;
        let (label, dir, alias, binary, secure) = (
            editors.label.clone(),
            editors.dir.clone(),
            editors.alias.clone(),
            editors.binary.clone(),
            editors.secure.clone(),
        );
        let label = read(&label, ctx);
        match &account {
            AccountRef::System(provider) => {
                let current = snapshot
                    .system
                    .get(provider)
                    .and_then(|s| s.label.clone())
                    .unwrap_or_default();
                if label != current {
                    self.patch(
                        &account,
                        AccountPatch {
                            label: Some(label),
                            ..AccountPatch::default()
                        },
                        ctx,
                    );
                }
            }
            AccountRef::Profile(id) => {
                let Some(profile) = snapshot.profile(*id) else {
                    return;
                };
                let opt = |v: String| (!v.is_empty()).then_some(v);
                let config = AccountConfig {
                    dir: opt(read(&dir, ctx)),
                    secure_storage_dir: opt(read(&secure, ctx)),
                    binary_path: opt(read(&binary, ctx)),
                    cli_alias: opt(read(&alias, ctx)),
                };
                // A command that can't be used is shown under its field and
                // never sent.
                if let Some(alias) = &config.cli_alias {
                    if pa::validate_command(alias, &snapshot.other_commands(Some(*id))).is_err() {
                        ctx.notify();
                        return;
                    }
                }
                let mut patch = AccountPatch::default();
                if !label.is_empty() && label != profile.label {
                    patch.label = Some(label);
                }
                if config != profile.config {
                    patch.config = Some(config);
                }
                if patch.label.is_some() || patch.config.is_some() {
                    self.patch(&account, patch, ctx);
                }
            }
        }
    }

    fn add_name_changed(&mut self, name: String, ctx: &mut ViewContext<Self>) {
        let Some(add) = self.agent_accounts.add.as_ref() else {
            return;
        };
        if add.id_touched {
            return;
        }
        let derived = pa::derive_account_id(&add.provider, &name);
        let derived = if name.trim().is_empty() {
            String::new()
        } else {
            derived
        };
        let editor = self.agent_accounts.editors.add_id.clone();
        ctx.update_view(&editor, |e, c| e.set_text(&derived, c));
        // Setting the text reports a change; it still follows the name.
        if let Some(add) = self.agent_accounts.add.as_mut() {
            add.id_touched = false;
            add.error = None;
        }
        ctx.notify();
    }

    fn open_add(&mut self, provider: String, ctx: &mut ViewContext<Self>) {
        let placeholder_dir = match provider.as_str() {
            "codex" => "~/.codex-work",
            "claude" => "~/.claude-work",
            _ => "Provider account directory",
        };
        self.agent_accounts.add = Some(AddDialog {
            provider: provider.clone(),
            accent: None,
            id_touched: false,
            attempted: false,
            saving: false,
            error: None,
            provider_open: false,
            machine_id: self.agent_accounts.selected.clone(),
        });
        let editors = &self.agent_accounts.editors;
        let id_placeholder = pa::derive_account_id(&provider, "work");
        for (editor, hint) in [
            (editors.add_name.clone(), "e.g. Work".to_string()),
            (editors.add_id.clone(), id_placeholder),
            (editors.add_dir.clone(), placeholder_dir.to_string()),
        ] {
            ctx.update_view(&editor, |e, c| {
                e.set_text("", c);
                e.set_placeholder(&hint, c);
            });
        }
        if let Some(add) = self.agent_accounts.add.as_mut() {
            add.id_touched = false;
        }
        let name = self.agent_accounts.editors.add_name.clone();
        ctx.focus(&name);
        ctx.notify();
    }

    /// The Add dialog's ID check, as it would be on submit.
    pub(crate) fn add_id_error(&self, app: &warpui::AppContext) -> Option<String> {
        let add = self.agent_accounts.add.as_ref()?;
        let id = self
            .agent_accounts
            .editors
            .add_id
            .read(app, |e, _| e.get_text().to_string());
        let snapshot = self.agent_accounts.snapshot();
        pa::validate_account_id(&id, &|candidate| snapshot.id_taken(candidate))
            .err()
            .filter(|_| add.attempted)
    }

    fn confirm_add(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(add) = self.agent_accounts.add.clone() else {
            return;
        };
        if add.saving {
            return;
        }
        let editors = &self.agent_accounts.editors;
        let (name, id, dir) = (
            editors.add_name.clone(),
            editors.add_id.clone(),
            editors.add_dir.clone(),
        );
        let name = name.read(ctx, |e, _| e.get_text().trim().to_string());
        let id = id.read(ctx, |e, _| e.get_text().trim().to_string());
        let dir = dir.read(ctx, |e, _| e.get_text().trim().to_string());
        let snapshot = self.agent_accounts.snapshot();
        if let Some(add) = self.agent_accounts.add.as_mut() {
            add.attempted = true;
        }
        if pa::validate_account_id(&id, &|candidate| snapshot.id_taken(candidate)).is_err() {
            ctx.notify();
            return;
        }
        if let Some(add) = self.agent_accounts.add.as_mut() {
            add.saving = true;
            add.error = None;
        }
        let with_dir = !dir.is_empty();
        let provider = add.provider.clone();
        let config = AccountConfig {
            dir: with_dir.then_some(dir),
            ..AccountConfig::default()
        };
        let request = AccountsRequest::Create {
            provider: provider.clone(),
            label: name,
            instance_id: id,
            accent: add.accent.clone(),
            config,
        };
        self.send_host_accounts(
            add.machine_id.clone(),
            request,
            ctx,
            move |view, result, ctx| {
                match result {
                    Ok(DevelopmentResponse::Accounts(AccountsResponse::Added(profile))) => {
                        view.agent_accounts.add = None;
                        view.agent_accounts.notice = Some((
                            "Account added".into(),
                            format!(
                                "{} account '{}' was added.",
                                pa::provider_name(&provider),
                                profile.label
                            ),
                        ));
                        view.dismiss_notice_later(ctx);
                        if let Some(snapshot) = view
                            .agent_accounts
                            .snapshots
                            .get_mut(&snapshot_key(&view.agent_accounts.selected))
                        {
                            snapshot.profiles.push(profile.clone());
                        }
                        // A new folder has no login yet: sign in straight away.
                        if !with_dir {
                            view.start_sign_in(AccountRef::Profile(profile.id), true, ctx);
                        }
                        view.refresh_current_accounts(ctx);
                    }
                    other => {
                        if let Some(add) = view.agent_accounts.add.as_mut() {
                            add.saving = false;
                            add.error = Some(match other {
                                Err(error) => error,
                                _ => "The machine returned an invalid answer.".into(),
                            });
                        }
                        ctx.notify();
                    }
                }
            },
        );
        ctx.notify();
    }

    fn dismiss_notice_later(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.spawn(
            warpui::r#async::Timer::after(std::time::Duration::from_secs(5)),
            |view, _, ctx| view.handle_agent_account(&AccountAction::DismissNotice, ctx),
        );
    }

    /// Ask the account's machine for its sign-in command, then hand it to
    /// the workspace's guided sign-in dialog.
    pub(crate) fn start_sign_in(
        &mut self,
        account: AccountRef,
        created: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        if self.agent_accounts.starting_sign_in {
            return;
        }
        let snapshot = self.agent_accounts.snapshot();
        let Some(provider) = snapshot.provider_of(&account) else {
            return;
        };
        let label = snapshot.label_of(&account);
        let machine_id = self.agent_accounts.selected.clone();
        let baseline = (!created)
            .then(|| snapshot.identity_for(&provider, account.target()))
            .flatten()
            .map(|i| pa::Probe {
                signed_in: i.signed_in,
                unknown: i.unknown,
                email: i.email.clone(),
                error: i.error.clone(),
                changed_at: i.credentials_changed_at,
            });
        self.agent_accounts.starting_sign_in = true;
        ctx.notify();
        let request = AccountsRequest::SignInCommand {
            provider: provider.clone(),
            target: account.target(),
        };
        self.send_host_accounts(
            machine_id.clone(),
            request,
            ctx,
            move |view, result, ctx| {
                view.agent_accounts.starting_sign_in = false;
                match result {
                    Ok(DevelopmentResponse::Accounts(AccountsResponse::SignInCommand {
                        command,
                        ..
                    })) => {
                        ctx.emit(SettingsEvent::ProviderSignIn(
                            crate::workspace::SignInRequest {
                                machine_id,
                                provider,
                                target: account.target(),
                                label,
                                command,
                                baseline,
                                close_when_connected: false,
                            },
                        ));
                    }
                    Ok(_) => ctx.emit(SettingsEvent::AgentAccountError(
                        "Unable to start sign-in: the machine returned an invalid answer.".into(),
                    )),
                    Err(error) => ctx.emit(SettingsEvent::AgentAccountError(format!(
                        "Unable to start sign-in. {error}"
                    ))),
                }
                ctx.notify();
            },
        );
    }

    pub(crate) fn handle_agent_account(
        &mut self,
        action: &AccountAction,
        ctx: &mut ViewContext<Self>,
    ) {
        match action {
            AccountAction::SelectMachine(machine_id) => {
                self.agent_accounts.selected = machine_id.clone();
                self.agent_accounts.open = None;
                self.agent_accounts.add = None;
                self.open_picker = None;
                self.refresh_current_accounts(ctx);
            }
            AccountAction::Refresh | AccountAction::SignInFinished => {
                self.refresh_current_accounts(ctx)
            }
            AccountAction::Open(account) => {
                self.agent_accounts.open = Some(account.clone());
                self.agent_accounts.advanced_open = false;
                self.agent_accounts.editor_error = None;
                self.agent_accounts.filled_for = None;
                self.fill_editor_fields(true, ctx);
                self.agent_accounts.scroll = Default::default();
                ctx.notify();
            }
            AccountAction::Back => {
                self.commit_edits(ctx);
                self.agent_accounts.open = None;
                self.agent_accounts.filled_for = None;
                ctx.notify();
            }
            AccountAction::SetEnabled(account, on) => {
                let on = *on;
                // Shown at once; the machine's answer follows.
                let key = snapshot_key(&self.agent_accounts.selected);
                if let Some(snapshot) = self.agent_accounts.snapshots.get_mut(&key) {
                    match account {
                        AccountRef::System(p) => {
                            snapshot.system.entry(p.clone()).or_default().enabled = on
                        }
                        AccountRef::Profile(id) => {
                            if let Some(p) = snapshot.profiles.iter_mut().find(|p| p.id == *id) {
                                p.enabled = on;
                            }
                        }
                    }
                }
                self.patch(
                    account,
                    AccountPatch {
                        enabled: Some(on),
                        ..AccountPatch::default()
                    },
                    ctx,
                );
                ctx.notify();
            }
            AccountAction::SignIn(account) => {
                self.commit_edits(ctx);
                self.start_sign_in(account.clone(), false, ctx);
            }
            AccountAction::StartAdd(provider) => self.open_add(provider.clone(), ctx),
            AccountAction::AddProvider(provider) => {
                let name = self
                    .agent_accounts
                    .editors
                    .add_name
                    .read(ctx, |e, _| e.get_text().to_string());
                if let Some(add) = self.agent_accounts.add.as_mut() {
                    add.provider = provider.clone();
                    add.provider_open = false;
                }
                let placeholder = pa::derive_account_id(provider, "work");
                let id_editor = self.agent_accounts.editors.add_id.clone();
                ctx.update_view(&id_editor, |e, c| e.set_placeholder(&placeholder, c));
                self.add_name_changed(name, ctx);
            }
            AccountAction::ToggleAddProvider => {
                if let Some(add) = self.agent_accounts.add.as_mut() {
                    add.provider_open = !add.provider_open;
                }
                ctx.notify();
            }
            AccountAction::AddAccent(accent) => {
                if let Some(add) = self.agent_accounts.add.as_mut() {
                    add.accent = accent.clone();
                }
                ctx.notify();
            }
            AccountAction::ConfirmAdd => self.confirm_add(ctx),
            AccountAction::CloseAdd => {
                self.agent_accounts.add = None;
                ctx.notify();
            }
            AccountAction::Import(provider) => {
                if self.agent_accounts.selected.is_some() {
                    return;
                }
                let provider = provider.clone();
                ctx.open_file_picker(
                    move |result, ctx| {
                        if let Ok(paths) = result {
                            if let Some(path) = paths.into_iter().next() {
                                ctx.dispatch_typed_action_deferred(SettingsAction::AgentAccount(
                                    AccountAction::Imported {
                                        provider: provider.clone(),
                                        path,
                                    },
                                ));
                            }
                        }
                    },
                    warpui_core::platform::FilePickerConfiguration::new().folders_only(),
                );
            }
            AccountAction::Imported { provider, path } => {
                let snapshot = self.agent_accounts.snapshot();
                let instance_id = pa::import_account_id(provider, &|id| snapshot.id_taken(id));
                let label = std::path::Path::new(path)
                    .file_name()
                    .map(|n| n.to_string_lossy().trim_start_matches('.').to_string())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| instance_id.clone());
                let provider = provider.clone();
                let request = AccountsRequest::Create {
                    provider: provider.clone(),
                    label,
                    instance_id,
                    accent: None,
                    config: AccountConfig {
                        dir: Some(path.clone()),
                        ..AccountConfig::default()
                    },
                };
                self.send_host_accounts(None, request, ctx, move |view, result, ctx| {
                    match result {
                        Ok(DevelopmentResponse::Accounts(AccountsResponse::Added(_))) => {
                            view.agent_accounts.notice = Some((
                                format!("{} account imported", pa::provider_name(&provider)),
                                "Dragent just points at the folder you chose; nothing is moved or copied.".into(),
                            ));
                            view.dismiss_notice_later(ctx);
                        }
                        Ok(_) => ctx.emit(SettingsEvent::AgentAccountError("The machine returned an invalid answer.".into())),
                        Err(error) => ctx.emit(SettingsEvent::AgentAccountError(error)),
                    }
                    view.refresh_current_accounts(ctx);
                });
            }
            AccountAction::SetAccent(account, accent) => {
                let key = snapshot_key(&self.agent_accounts.selected);
                if let Some(snapshot) = self.agent_accounts.snapshots.get_mut(&key) {
                    match account {
                        AccountRef::System(p) => {
                            snapshot.system.entry(p.clone()).or_default().accent = accent.clone()
                        }
                        AccountRef::Profile(id) => {
                            if let Some(p) = snapshot.profiles.iter_mut().find(|p| p.id == *id) {
                                p.accent = accent.clone();
                            }
                        }
                    }
                }
                self.patch(
                    account,
                    AccountPatch {
                        accent: Some(accent.clone()),
                        ..AccountPatch::default()
                    },
                    ctx,
                );
                ctx.notify();
            }
            AccountAction::CommitEdits(generation) => {
                if *generation == self.agent_accounts.edit_generation {
                    self.commit_edits(ctx);
                }
            }
            AccountAction::ToggleAdvanced => {
                self.agent_accounts.advanced_open = !self.agent_accounts.advanced_open;
                ctx.notify();
            }
            AccountAction::Copy(text) => {
                ctx.clipboard()
                    .write(warpui_core::clipboard::ClipboardContent::plain_text(
                        text.clone(),
                    ));
                self.agent_accounts.copied = Some(text.clone());
                ctx.notify();
            }
            AccountAction::ToggleEnvSensitive => {
                self.agent_accounts.env_sensitive = !self.agent_accounts.env_sensitive;
                ctx.notify();
            }
            AccountAction::AddEnv | AccountAction::RemoveEnv(_) => {
                let Some(AccountRef::Profile(id)) = self.agent_accounts.open.clone() else {
                    return;
                };
                let snapshot = self.agent_accounts.snapshot();
                let Some(profile) = snapshot.profile(id) else {
                    return;
                };
                let mut environment = profile.environment.clone();
                match action {
                    AccountAction::RemoveEnv(name) => environment.retain(|v| &v.name != name),
                    _ => {
                        let editors = &self.agent_accounts.editors;
                        let (name_editor, value_editor) =
                            (editors.env_name.clone(), editors.env_value.clone());
                        let name = name_editor.read(ctx, |e, _| e.get_text().trim().to_string());
                        let value = value_editor.read(ctx, |e, _| e.get_text().to_string());
                        if !EnvVar::valid_name(&name) {
                            self.agent_accounts.editor_error = Some(format!(
                                "{} isn't a variable name. Use letters, digits and _, starting with a letter or _.",
                                if name.is_empty() { "An empty name" } else { name.as_str() }
                            ));
                            ctx.notify();
                            return;
                        }
                        environment.retain(|v| v.name != name);
                        environment.push(EnvVar {
                            name,
                            value: Some(value),
                            sensitive: self.agent_accounts.env_sensitive,
                        });
                        ctx.update_view(&name_editor, |e, c| e.set_text("", c));
                        ctx.update_view(&value_editor, |e, c| e.set_text("", c));
                        self.agent_accounts.env_sensitive = false;
                    }
                }
                self.patch(
                    &AccountRef::Profile(id),
                    AccountPatch {
                        environment: Some(environment),
                        ..AccountPatch::default()
                    },
                    ctx,
                );
            }
            AccountAction::Remove(id) => {
                // Immediate, like the reference: the account's folder and
                // login stay on disk; only the account entry goes.
                let id = *id;
                let key = snapshot_key(&self.agent_accounts.selected);
                if let Some(snapshot) = self.agent_accounts.snapshots.get_mut(&key) {
                    snapshot.profiles.retain(|p| p.id != id);
                }
                self.agent_accounts.open = None;
                self.agent_accounts.filled_for = None;
                self.send_change(AccountsRequest::Remove { id }, ctx);
                ctx.notify();
            }
            AccountAction::Reset(provider) => {
                self.send_change(
                    AccountsRequest::ResetSystem {
                        provider: provider.clone(),
                    },
                    ctx,
                );
            }
            AccountAction::MakeDefault {
                provider,
                selection,
            } => {
                let key = snapshot_key(&self.agent_accounts.selected);
                if let Some(snapshot) = self.agent_accounts.snapshots.get_mut(&key) {
                    snapshot
                        .defaults
                        .insert(provider.clone(), selection.clone());
                }
                self.send_change(
                    AccountsRequest::SetDefault {
                        provider: provider.clone(),
                        selection: selection.clone(),
                    },
                    ctx,
                );
            }
            AccountAction::NewChatDefault {
                provider,
                selection,
            } => {
                self.open_picker = None;
                self.handle_action(
                    &SettingsAction::SelectDefaultAgent(Some(provider.clone())),
                    ctx,
                );
                if let Some(snapshot) = self.agent_accounts.snapshots.get_mut("") {
                    snapshot
                        .defaults
                        .insert(provider.clone(), selection.clone());
                }
                let request = AccountsRequest::SetDefault {
                    provider: provider.clone(),
                    selection: selection.clone(),
                };
                self.send_host_accounts(None, request, ctx, |view, result, ctx| {
                    if let Err(error) = result {
                        ctx.emit(SettingsEvent::AgentAccountError(error));
                    }
                    view.refresh_local_accounts(ctx);
                });
                ctx.notify();
            }
            AccountAction::DismissNotice => {
                self.agent_accounts.notice = None;
                ctx.notify();
            }
        }
    }

    /// Read every account's latest limits (files only). Local only.
    fn load_account_usage(&mut self, ctx: &mut ViewContext<Self>) {
        if self.agent_accounts.selected.is_some() {
            return;
        }
        ctx.spawn(
            async move { dragent_host::agent_usage::accounts() },
            |view, usage, ctx| {
                view.agent_accounts.usage = usage;
                ctx.notify();
            },
        );
    }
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
                "Provider accounts",
                "Sign in to each agent with as many accounts as you need. Every account keeps its own login, usage and terminal command.",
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
            Container::new(mui::text(font, error, 12.5, theme.sub_text()))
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
            .with_child(empty_block(theme, font, "Checking accounts…", false))
            .finish();
    }
    let listed = snapshot.listed();
    if listed.is_empty() {
        return page
            .with_child(empty_block(
                theme,
                font,
                "Turn on an agent under Providers before adding accounts for it.",
                true,
            ))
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
            format!(
                "Missing: {}. Install them under Providers to start adding accounts.",
                missing.join(", ")
            ),
            12.0,
            theme.sub_text(),
        ));
    }
    notes = notes.with_child(mui::text(
        font,
        "Each chat keeps the account it began with. Choose the account for a fresh chat in the model picker. Providers is where CLI versions, updates and executable paths are managed.",
        12.0,
        theme.sub_text(),
    ));
    page.with_child(
        Container::new(notes.finish())
            .with_padding_top(16.0)
            .with_padding_left(8.0)
            .with_padding_right(8.0)
            .finish(),
    )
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
    let label = current.unwrap_or_else(|| "Choose an enabled account".to_string());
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
        "Agent and account",
        Some("Fresh chats begin on this account until you choose a different one in the model picker; from then on your latest pick is used."),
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
                    warpui::elements::Align::new(mui::text(font, message, 13.0, theme.sub_text()))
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
        None => "This computer".to_string(),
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
        label: "This computer".to_string(),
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
        .with_child(mui::text(font, "Machine", 13.0, theme.sub_text()))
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
        Container::new(mui::medium(font, "Default", 10.0, theme.sub_text()))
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
            format!(
                "Turn a {} folder you already have into an account, leaving it where it is.",
                pa::provider_name(provider)
            )
        } else {
            "Directory import is available for this computer's accounts.".to_string()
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
                    "Import directory",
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
        "Add account",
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
                Container::new(mui::text(
                    font,
                    pa::provider_name(provider),
                    13.0,
                    theme.sub_text(),
                ))
                .with_padding_left(8.0)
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
            "Sign in",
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

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> MachineSnapshot {
        let work = uuid::Uuid::from_u128(2);
        MachineSnapshot {
            profiles: vec![AccountProfileView {
                id: work,
                provider: "claude".into(),
                label: "Work".into(),
                instance_id: "claude_work".into(),
                ..AccountProfileView::default()
            }],
            installed: vec!["claude".into(), "codex".into()],
            identities: vec![
                AccountIdentityView {
                    target: Some(work),
                    provider: "claude".into(),
                    signed_in: true,
                    email: Some("me@example.com".into()),
                    plan: Some("max".into()),
                    ..AccountIdentityView::default()
                },
                AccountIdentityView {
                    provider: "claude".into(),
                    ..AccountIdentityView::default()
                },
                AccountIdentityView {
                    provider: "codex".into(),
                    error: Some(dragent_host::development::CLI_UNAVAILABLE.into()),
                    ..AccountIdentityView::default()
                },
            ],
            ..MachineSnapshot::default()
        }
    }

    #[test]
    fn status_headlines_follow_the_account() {
        let mut s = snapshot();
        let work = AccountRef::Profile(uuid::Uuid::from_u128(2));
        assert_eq!(
            account_status(&s, &work, None),
            (Tone::Ready, "Signed in locally".into())
        );
        let system = AccountRef::System("claude".into());
        assert_eq!(
            account_status(&s, &system, None),
            (Tone::Warning, "Not authenticated".into())
        );
        assert!(needs_sign_in(&s, &system));
        assert!(!needs_sign_in(&s, &work));
        let codex = AccountRef::System("codex".into());
        assert_eq!(account_status(&s, &codex, None).1, "Unavailable");
        // Not installed here: unavailable; while the list loads: checking.
        assert_eq!(
            account_status(&s, &AccountRef::System("grok".into()), None).1,
            "Unavailable"
        );
        s.loading = true;
        assert_eq!(
            account_status(&s, &AccountRef::System("grok".into()), None).1,
            "Checking account status"
        );
        s.loading = false;
        s.profiles[0].enabled = false;
        assert_eq!(
            account_status(&s, &work, None),
            (Tone::Idle, "Disabled".into())
        );
        assert!(!needs_sign_in(&s, &work));
    }

    #[test]
    fn providers_list_default_first_then_by_name() {
        let mut s = snapshot();
        s.profiles.push(AccountProfileView {
            id: uuid::Uuid::from_u128(3),
            provider: "claude".into(),
            label: "Alpha".into(),
            instance_id: "claude_alpha".into(),
            ..AccountProfileView::default()
        });
        assert_eq!(s.listed(), vec!["claude", "codex"]);
        let accounts = s.accounts_of("claude");
        assert_eq!(accounts[0], AccountRef::System("claude".into()));
        assert_eq!(accounts[1], AccountRef::Profile(uuid::Uuid::from_u128(3)));
        assert_eq!(s.label_of(&accounts[0]), "Claude");
        assert_eq!(s.command_of(&accounts[2]), "claude-work");
        assert!(s.id_taken("claude_work") && s.id_taken("codex") && !s.id_taken("claude_home"));
    }

    #[test]
    fn usage_summary_counts_what_is_left() {
        let usage = dragent_host::agent_usage::Usage {
            provider: "claude".into(),
            account: "system".into(),
            windows: vec![
                dragent_host::agent_usage::Window {
                    label: "5h".into(),
                    used_percent: 42.0,
                    resets_at: None,
                },
                dragent_host::agent_usage::Window {
                    label: "Weekly".into(),
                    used_percent: 61.0,
                    resets_at: Some(10),
                },
                dragent_host::agent_usage::Window {
                    label: "Old".into(),
                    used_percent: 61.0,
                    resets_at: Some(1),
                },
            ],
            plan: None,
            updated_at: 0,
            note: None,
            lines: Vec::new(),
        };
        assert_eq!(
            usage_summary(&usage, 5).as_deref(),
            Some("5h 58% left · Weekly 39% left")
        );
    }
}
