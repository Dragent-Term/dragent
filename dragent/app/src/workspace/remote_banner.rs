//! The workspace's remote-host banner: one slim strip above the content that
//! says why a remote workspace's machine can't be used, or that its runtime is
//! out of date, with the actions that fix it.
//!
//! Rendering reads the machine store's cached state only (no SSH, RPC or disk
//! work happens here). The actions go through the existing store entry points
//! ([`MachinesStore::recover`], [`MachinesStore::runtime_command`]) or open
//! Settings → Machines on the machine.

use crate::icons::{render_icon, AppIcon};
use crate::machine_ui::{self as mui, Size, Variant};
use crate::settings::machines_store::{
    MachineStatus, MachinesStore, RuntimeCommand, RuntimeState, SshState,
};
use crate::theme::Theme;
use crate::workspace::{remote_project::RemoteAction, WorkspaceAction};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use warpui::elements::{
    Container, CrossAxisAlignment, Element, Expanded, Flex, MainAxisSize, ParentElement,
};
use warpui::fonts::FamilyId;
use warpui::{AppContext, EntityId, SingletonEntity};
use warpui_core::elements::MouseStateHandle;
use warpui_core::scene::Border;

/// The workspace-runtime version this app speaks.
pub(crate) const APP_RUNTIME_VERSION: u32 = dragent_host::protocol::PROTOCOL_VERSION;

/// Cached machine state the banner reads, gathered once per render.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MachineSnapshot {
    pub name: String,
    pub status: MachineStatus,
    pub ssh: SshState,
    pub runtime: RuntimeState,
    /// A runtime command already running from another surface.
    pub pending: Option<RuntimeCommand>,
    pub error: Option<String>,
    /// Version the machine's runtime reported, from Settings → Machines'
    /// same `connection.version`.
    pub runtime_version: Option<u32>,
    /// This app's runtime version.
    pub app_version: u32,
    /// "Later" was chosen for this machine's update warning this session.
    pub update_dismissed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BannerKind {
    Connecting,
    Reconnecting,
    Unreachable,
    NotConnected,
    RuntimeStopped,
    RuntimeUpdate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VersionGap {
    /// The machine's runtime is older than this app's.
    Behind,
    /// The machine's runtime is newer than this app's.
    Ahead,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BannerState {
    pub kind: BannerKind,
    pub title: String,
    pub detail: Option<String>,
    /// A runtime command is in flight, so its action waits.
    pub busy: bool,
}

/// The app's current runtime version from a machine's reported one: none when
/// they match or the machine hasn't reported a version.
pub(crate) fn runtime_version_gap(runtime: Option<u32>, app: u32) -> Option<VersionGap> {
    match runtime? {
        version if version < app => Some(VersionGap::Behind),
        version if version > app => Some(VersionGap::Ahead),
        _ => None,
    }
}

/// What the banner says for a machine, in plain words. `None` hides it.
pub(crate) fn banner_state(snapshot: &MachineSnapshot) -> Option<BannerState> {
    let name = &snapshot.name;
    // SSH is up but the workspace runtime stopped or died: the terminal
    // service, not the connection, is what needs attention.
    let runtime_down = snapshot.ssh == SshState::Connected
        && matches!(
            snapshot.runtime,
            RuntimeState::Stopped | RuntimeState::Failed
        );
    if snapshot.status == MachineStatus::Reconnecting {
        return Some(BannerState {
            kind: BannerKind::Reconnecting,
            title: crate::i18n::translate_fmt("workspace.add_project.reconnecting-to", "Reconnecting to {name}…", &[("name", name.as_str())]),
            detail: Some(crate::i18n::translate("workspace.remote_banner.retrying-on-its-own", "Dragent is retrying on its own.")),
            busy: false,
        });
    }
    if runtime_down {
        return Some(BannerState {
            kind: BannerKind::RuntimeStopped,
            title: crate::i18n::translate_fmt("workspace.project_prompt.dragent-stopped-on-machine", "Dragent stopped running on {machine}", &[("machine", name.as_str())]),
            detail: snapshot
                .error
                .clone()
                .or_else(|| Some(crate::i18n::translate("workspace.remote_banner.restart-to-use", "Restart it to use this project's terminals and agents."))),
            busy: snapshot.pending.is_some(),
        });
    }
    // A runtime command in flight reads as progress, never as "Connecting".
    if let Some(pending) = snapshot.pending {
        let (kind, title, detail) = match pending {
            RuntimeCommand::Update => (
                BannerKind::RuntimeUpdate,
                crate::i18n::translate_fmt("workspace.remote_banner.updating-dragent-on", "Updating Dragent on {name}…", &[("name", name.as_str())]),
                Some(crate::i18n::translate("workspace.remote_banner.runtime-being-installed", "This app's runtime is being installed on the machine.")),
            ),
            RuntimeCommand::Restart => (
                BannerKind::Connecting,
                crate::i18n::translate_fmt("workspace.remote_banner.restarting-dragent-on", "Restarting Dragent on {name}…", &[("name", name.as_str())]),
                None,
            ),
            RuntimeCommand::Start => (
                BannerKind::Connecting,
                crate::i18n::translate_fmt("workspace.remote_banner.starting-dragent-on", "Starting Dragent on {name}…", &[("name", name.as_str())]),
                None,
            ),
            RuntimeCommand::Shutdown => (
                BannerKind::Connecting,
                crate::i18n::translate_fmt("workspace.remote_banner.stopping-dragent-on", "Stopping Dragent on {name}…", &[("name", name.as_str())]),
                None,
            ),
        };
        return Some(BannerState {
            kind,
            title,
            detail,
            busy: true,
        });
    }
    match snapshot.status {
        MachineStatus::Connected => {
            let gap = runtime_version_gap(snapshot.runtime_version, snapshot.app_version)?;
            if snapshot.update_dismissed {
                return None;
            }
            let runtime = snapshot.runtime_version.unwrap_or_default();
            let detail = match gap {
                VersionGap::Behind => crate::i18n::translate_fmt("workspace.remote_banner.runtime-version-behind", "Its workspace runtime is version {runtime}; this app uses {app}.", &[("runtime", &runtime.to_string()), ("app", &snapshot.app_version.to_string())]),
                VersionGap::Ahead => crate::i18n::translate_fmt("workspace.remote_banner.runtime-version-ahead", "Its workspace runtime is version {runtime}, newer than this app's {app}.", &[("runtime", &runtime.to_string()), ("app", &snapshot.app_version.to_string())]),
            };
            Some(BannerState {
                kind: BannerKind::RuntimeUpdate,
                title: crate::i18n::translate_fmt("workspace.remote_banner.needs-an-update", "Dragent on {name} needs an update", &[("name", name.as_str())]),
                detail: Some(detail),
                busy: snapshot.pending == Some(RuntimeCommand::Update),
            })
        }
        MachineStatus::Connecting => Some(BannerState {
            kind: BannerKind::Connecting,
            title: crate::i18n::translate_fmt("workspace.add_project.connecting-to", "Connecting to {name}…", &[("name", &format!("{name}"))]),
            detail: Some(crate::i18n::translate("workspace.project_prompt.this-project-s-files-git-and-terminals-are-on-th", "This project's files, Git and terminals are on the machine.")),
            busy: false,
        }),
        MachineStatus::Error => Some(BannerState {
            kind: BannerKind::Unreachable,
            title: crate::i18n::translate_fmt("workspace.remote_banner.cant-reach", "Can't reach {name}", &[("name", name.as_str())]),
            detail: snapshot.error.clone(),
            busy: false,
        }),
        MachineStatus::Idle | MachineStatus::Reconnecting => Some(BannerState {
            kind: BannerKind::NotConnected,
            title: crate::i18n::translate_fmt("workspace.add_project.not-connected", "{name} isn't connected", &[("name", &format!("{name}"))]),
            detail: Some(crate::i18n::translate("workspace.remote_banner.connect-to-use-project", "Connect to use this project. Its files stay on the machine.")),
            busy: false,
        }),
    }
}

/// The snapshot for one machine, read from the store's cached state.
pub(crate) fn machine_snapshot(
    app: &AppContext,
    machine_id: &str,
    update_dismissed: bool,
) -> MachineSnapshot {
    let handle = MachinesStore::handle(app);
    handle.read(app, |store, _| {
        let connection = store.connection(machine_id);
        MachineSnapshot {
            name: store
                .machine(machine_id)
                .map(|machine| machine.name())
                .unwrap_or_else(|| machine_id.to_string()),
            status: store.status(machine_id),
            ssh: connection.map(|c| c.ssh).unwrap_or(SshState::Disconnected),
            runtime: connection
                .map(|c| c.runtime)
                .unwrap_or(RuntimeState::Unknown),
            pending: connection.and_then(|c| c.pending),
            error: connection.and_then(|c| c.error.clone()),
            runtime_version: connection.and_then(|c| c.version),
            app_version: APP_RUNTIME_VERSION,
            update_dismissed,
        }
    })
}

/// The banner for `root`'s machine, when it has something to say. `root` is
/// the active workspace's project root (a machine stand-in path for remote
/// projects); local projects get no banner.
pub(crate) fn render(
    app: &AppContext,
    theme: &Theme,
    ui: FamilyId,
    view_id: EntityId,
    root: &Path,
    update_dismissed: &HashSet<String>,
    mouse_states: &RefCell<HashMap<String, MouseStateHandle>>,
) -> Option<Box<dyn Element>> {
    let remote = crate::remote_fs::resolve(root)?;
    let snapshot = machine_snapshot(
        app,
        &remote.machine_id,
        update_dismissed.contains(&remote.machine_id),
    );
    let state = banner_state(&snapshot)?;
    Some(render_banner(
        theme,
        ui,
        view_id,
        &remote.machine_id,
        &state,
        mouse_states,
    ))
}

fn hover(mouse_states: &RefCell<HashMap<String, MouseStateHandle>>, key: &str) -> MouseStateHandle {
    mouse_states
        .borrow_mut()
        .entry(key.to_string())
        .or_default()
        .clone()
}

fn render_banner(
    theme: &Theme,
    ui: FamilyId,
    view_id: EntityId,
    machine_id: &str,
    state: &BannerState,
    mouse_states: &RefCell<HashMap<String, MouseStateHandle>>,
) -> Box<dyn Element> {
    let (color, icon) = match state.kind {
        BannerKind::Connecting | BannerKind::Reconnecting => (theme.accent, AppIcon::RefreshCw),
        BannerKind::Unreachable => (theme.ui_red(), AppIcon::CircleX),
        BannerKind::NotConnected => (theme.sub_text(), AppIcon::Plug),
        BannerKind::RuntimeStopped => (theme.ui_yellow(), AppIcon::TriangleAlert),
        BannerKind::RuntimeUpdate => (theme.ui_yellow(), AppIcon::Download),
    };
    let mut labels = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(1.0)
        .with_child(mui::medium(
            ui,
            state.title.clone(),
            13.0,
            theme.main_text(),
        ));
    if let Some(detail) = state
        .detail
        .clone()
        .filter(|detail| !detail.trim().is_empty())
    {
        labels = labels.with_child(mui::line(ui, detail, 12.0, theme.sub_text()));
    }
    Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(10.0)
            .with_child(render_icon(icon, color, 15.0))
            .with_child(Expanded::new(1.0, labels.finish()).finish())
            .with_child(render_actions(
                theme,
                ui,
                view_id,
                machine_id,
                state,
                mouse_states,
            ))
            .finish(),
    )
    .with_background_color(mui::alpha(color, 16))
    .with_border(Border::bottom(1.0).with_border_color(mui::alpha(color, 60)))
    .with_padding_left(14.0)
    .with_padding_right(12.0)
    .with_padding_top(7.0)
    .with_padding_bottom(7.0)
    .finish()
}

fn render_actions(
    theme: &Theme,
    ui: FamilyId,
    view_id: EntityId,
    machine_id: &str,
    state: &BannerState,
    mouse_states: &RefCell<HashMap<String, MouseStateHandle>>,
) -> Box<dyn Element> {
    let enabled = !state.busy;
    let mut row = Flex::row()
        .with_main_axis_size(MainAxisSize::Min)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.0);
    let mut button = |key: &str,
                      icon: AppIcon,
                      label: &str,
                      variant: Variant,
                      enabled: bool,
                      action: RemoteAction| {
        mui::button(
            theme,
            ui,
            view_id,
            hover(mouse_states, key),
            Some(icon),
            label,
            variant,
            Size::Xs,
            enabled,
            WorkspaceAction::Remote(action),
        )
    };
    match state.kind {
        BannerKind::Connecting | BannerKind::Reconnecting | BannerKind::Unreachable => {
            row = row.with_child(button(
                "remote_banner:retry",
                AppIcon::Plug,
                &crate::i18n::translate("reviews.empty.retry", "Try again"),
                Variant::Secondary,
                enabled,
                RemoteAction::Connect(machine_id.to_string()),
            ));
        }
        BannerKind::NotConnected => {
            row = row.with_child(button(
                "remote_banner:connect",
                AppIcon::Plug,
                crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.connect", "Connect")),
                Variant::Secondary,
                enabled,
                RemoteAction::Connect(machine_id.to_string()),
            ));
        }
        BannerKind::RuntimeStopped => {
            row = row.with_child(button(
                "remote_banner:restart",
                AppIcon::RotateCcw,
                crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.restart", "Restart")),
                Variant::Secondary,
                enabled,
                RemoteAction::RestartRuntime(machine_id.to_string()),
            ));
        }
        BannerKind::RuntimeUpdate => {
            row = row.with_child(button(
                "remote_banner:update",
                AppIcon::Download,
                &crate::i18n::translate("workspace.status_updates.update", "Update"),
                Variant::Primary,
                enabled,
                RemoteAction::UpdateRuntime(machine_id.to_string()),
            ));
            row = row.with_child(button(
                "remote_banner:later",
                AppIcon::XClose,
                crate::i18n::intern_label(crate::i18n::translate("workspace.project_context.later", "Later")),
                Variant::Ghost,
                enabled,
                RemoteAction::DismissRuntimeUpdate(machine_id.to_string()),
            ));
        }
    }
    if state.kind != BannerKind::RuntimeUpdate {
        row = row.with_child(button(
            "remote_banner:settings",
            AppIcon::Settings,
            crate::i18n::intern_label(crate::i18n::translate("workspace.remote_banner.machine-settings", "Machine settings")),
            Variant::Ghost,
            true,
            RemoteAction::MachineSettings(machine_id.to_string()),
        ));
    }
    row.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(name: &str, status: MachineStatus) -> MachineSnapshot {
        MachineSnapshot {
            name: name.into(),
            status,
            ssh: SshState::Disconnected,
            runtime: RuntimeState::Unknown,
            pending: None,
            error: None,
            runtime_version: None,
            app_version: 17,
            update_dismissed: false,
        }
    }

    fn state(name: &str, status: MachineStatus) -> BannerState {
        banner_state(&snapshot(name, status)).expect("a banner")
    }

    #[test]
    fn a_connected_current_machine_has_no_banner() {
        let mut machine = snapshot("Build box", MachineStatus::Connected);
        machine.ssh = SshState::Connected;
        machine.runtime = RuntimeState::Running;
        machine.runtime_version = Some(17);
        assert_eq!(banner_state(&machine), None);
    }

    #[test]
    fn each_connection_state_reads_in_plain_words() {
        let reconnecting = state("Build box", MachineStatus::Reconnecting);
        assert_eq!(reconnecting.kind, BannerKind::Reconnecting);
        assert_eq!(reconnecting.title, "Reconnecting to Build box…");
        assert_eq!(
            reconnecting.detail.as_deref(),
            Some("Dragent is retrying on its own.")
        );

        let mut unreachable = snapshot("Build box", MachineStatus::Error);
        unreachable.error = Some("Connection refused.".into());
        let unreachable_state = banner_state(&unreachable).expect("a banner");
        assert_eq!(unreachable_state.kind, BannerKind::Unreachable);
        assert_eq!(unreachable_state.title, "Can't reach Build box");
        assert_eq!(
            unreachable_state.detail.as_deref(),
            Some("Connection refused.")
        );

        let idle = state("Build box", MachineStatus::Idle);
        assert_eq!(idle.kind, BannerKind::NotConnected);
        assert_eq!(idle.title, "Build box isn't connected");

        let connecting = state("Build box", MachineStatus::Connecting);
        assert_eq!(connecting.kind, BannerKind::Connecting);
        assert_eq!(connecting.title, "Connecting to Build box…");
    }

    #[test]
    fn a_stopped_runtime_is_its_own_state_even_without_an_error() {
        let mut machine = snapshot("Build box", MachineStatus::Idle);
        machine.ssh = SshState::Connected;
        machine.runtime = RuntimeState::Stopped;
        let stopped = banner_state(&machine).expect("a banner");
        assert_eq!(stopped.kind, BannerKind::RuntimeStopped);
        assert_eq!(stopped.title, "Dragent stopped running on Build box");
        assert!(stopped.detail.is_some());
    }

    #[test]
    fn an_out_of_date_runtime_warns_and_can_be_dismissed() {
        let mut machine = snapshot("Build box", MachineStatus::Connected);
        machine.ssh = SshState::Connected;
        machine.runtime = RuntimeState::Running;
        machine.runtime_version = Some(16);
        let update = banner_state(&machine).expect("a banner");
        assert_eq!(update.kind, BannerKind::RuntimeUpdate);
        assert_eq!(update.title, "Dragent on Build box needs an update");
        assert!(update.detail.as_deref().unwrap_or_default().contains("16"));

        // A newer runtime is incompatible too.
        machine.runtime_version = Some(18);
        let ahead = banner_state(&machine).expect("a banner");
        assert_eq!(ahead.kind, BannerKind::RuntimeUpdate);
        assert!(ahead.detail.as_deref().unwrap_or_default().contains("18"));

        // "Later" hides it for the session.
        machine.runtime_version = Some(16);
        machine.update_dismissed = true;
        assert_eq!(banner_state(&machine), None);
    }

    #[test]
    fn version_gaps_compare_both_ways() {
        assert_eq!(runtime_version_gap(Some(16), 17), Some(VersionGap::Behind));
        assert_eq!(runtime_version_gap(Some(18), 17), Some(VersionGap::Ahead));
        assert_eq!(runtime_version_gap(Some(17), 17), None);
        assert_eq!(runtime_version_gap(None, 17), None);
    }

    #[test]
    fn a_pending_update_marks_the_banner_busy() {
        let mut machine = snapshot("Build box", MachineStatus::Connected);
        machine.ssh = SshState::Connected;
        machine.runtime = RuntimeState::Running;
        machine.runtime_version = Some(16);
        machine.pending = Some(RuntimeCommand::Update);
        assert!(banner_state(&machine).expect("a banner").busy);
    }
}
