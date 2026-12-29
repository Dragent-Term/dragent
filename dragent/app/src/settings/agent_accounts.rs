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
pub(super) fn snapshot_key(machine_id: &Option<String>) -> String {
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
    pub(super) fn target(&self) -> Option<uuid::Uuid> {
        match self {
            Self::System(_) => None,
            Self::Profile(id) => Some(*id),
        }
    }

    pub(super) fn key(&self) -> String {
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
    /// Whether an agent takes the whole terminal, in its own settings.
    FullScreen {
        agent: String,
        on: bool,
    },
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
    /// The agents there with a full screen setting, and whether it is on.
    pub full_screen: Vec<(&'static str, bool)>,
    pub full_screen_error: Option<String>,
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
            add_name: make(&crate::i18n::translate("settings.agent_accounts.e-g-work", "e.g. Work"), "add_name", false),
            add_id: make("claude_work", "add_id", true),
            add_dir: make("~/.claude-work", "add_dir", false),
            label: make(&crate::i18n::translate("settings.agent_accounts.work", "Work"), "label", false),
            dir: make("~/.claude-work", "dir", false),
            alias: make("claude-work", "alias", true),
            binary: make("claude", "binary", false),
            secure: make(&crate::i18n::translate("settings.agent_accounts.optional-shared-credential-directory", "Optional shared credential directory"), "secure", false),
            env_name: make("NAME", "env_name", true),
            env_value: make("value", "env_value", true),
        };
        // The Add dialog's ID follows its name until the person types one.
        ctx.subscribe_to_view(&editors.add_name, |view, _, event, ctx| {
            if let InputEditorEvent::Changed { text, .. } = event {
                view.add_name_changed(text.to_string(), ctx);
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
        .windows_at(now)
        .iter()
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
            None => {
                crate::i18n::translate("settings.agent-accounts.this-computer-2", "This computer")
            }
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
                    snapshot.error = Some(crate::i18n::translate_fmt("settings.agent-accounts.not-connected-machines", "{label} is not connected. Connect it in Settings → Machines.", &[("label", label.to_string().as_str())]));
                }
                ctx.notify();
                return;
            }
        }
        self.read_full_screen(ctx);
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
            Ok(_) => snapshot.error = Some(crate::i18n::translate("settings.agent-accounts.the-machine-returned-an-invalid-answer", "The machine returned an invalid answer.").into()),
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
                        Err(crate::i18n::translate_fmt(
                            "settings.agent-accounts.label-is-not-connected-connect-it-in-settings-ma",
                            "{label} is not connected. Connect it in Settings → Machines.",
                            &[("label", label.to_string().as_str())],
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
                        Some(crate::i18n::translate("settings.agent-accounts.the-machine-returned-an-invalid-answer-2", "The machine returned an invalid answer.").into())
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
            AccountRef::Profile(_) => crate::i18n::translate("settings.agent_accounts.work", "Work").to_string(),
        };
        let dir_placeholder = match provider.as_str() {
            "codex" => "~/.codex_work",
            "claude" => "~/.claude-work",
            _ => crate::i18n::intern_label(crate::i18n::translate("settings.agent_accounts.provider-account-directory", "Provider account directory")),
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
            _ => crate::i18n::intern_label(crate::i18n::translate("settings.agent_accounts.provider-account-directory", "Provider account directory")),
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
            (editors.add_name.clone(), crate::i18n::translate("settings.agent_accounts.e-g-work-2", "e.g. Work").to_string()),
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
                            crate::i18n::translate("settings.agent_accounts.account-added", "Account added").into(),
                            crate::i18n::translate_fmt(
                                "settings.agent_accounts.account-was-added",
                                "{provider} account '{label}' was added.",
                                &[("provider", pa::provider_name(&provider).as_str()), ("label", profile.label.as_str())],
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
                                _ => crate::i18n::translate("settings.agent-accounts.the-machine-returned-an-invalid-answer-3", "The machine returned an invalid answer.").into(),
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
                                chat: None,
                            },
                        ));
                    }
                    Ok(_) => ctx.emit(SettingsEvent::AgentAccountError(
                        crate::i18n::translate("settings.agent_accounts.unable-to-start-sign-in-the-machine-returned-an", "Unable to start sign-in: the machine returned an invalid answer.").into(),
                    )),
                    Err(error) => ctx.emit(SettingsEvent::AgentAccountError(
                        crate::i18n::translate_fmt(
                            "settings.agent_accounts.unable-to-start-sign-in-error",
                            "Unable to start sign-in. {error}",
                            &[("error", error.to_string().as_str())],
                        ),
                    )),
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
                                crate::i18n::translate_fmt("settings.agent_accounts.account-imported", "{provider} account imported", &[("provider", pa::provider_name(&provider).as_str())]),
                                crate::i18n::translate("settings.agent_accounts.dragent-just-points-at-the-folder-you-chose-noth", "Dragent just points at the folder you chose; nothing is moved or copied.").into(),
                            ));
                            view.dismiss_notice_later(ctx);
                        }
                        Ok(_) => ctx.emit(SettingsEvent::AgentAccountError(crate::i18n::translate("settings.agent-accounts.the-machine-returned-an-invalid-answer-4", "The machine returned an invalid answer.").into())),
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
                            let shown_name = if name.is_empty() {
                                crate::i18n::translate("settings.agent_accounts.an-empty-name", "An empty name")
                            } else {
                                name.clone()
                            };
                            self.agent_accounts.editor_error = Some(crate::i18n::translate_fmt(
                                "settings.agent_accounts.not-a-variable-name",
                                "{name} isn't a variable name. Use letters, digits and _, starting with a letter or _.",
                                &[("name", shown_name.as_str())],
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
            AccountAction::FullScreen { agent, on } => self.switch_full_screen(agent.clone(), *on, ctx),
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

pub(crate) use super::agent_accounts_page::*;

#[cfg(test)]
#[path = "agent_accounts_tests.rs"]
mod tests;
