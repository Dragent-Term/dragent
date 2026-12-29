//! Shortcuts, developer permissions, and computer-use settings.
//!
//! Persistence for three preference groups that live on [`AppSettings`]:
//!
//! * [`ShortcutSettings`] — user keybinding overrides (`action-id -> chord`),
//!   the terminal shortcut policy (`app-first` | `terminal-first`), and the
//!   Ctrl+Tab traversal order (MRU | creation). Optionally mirrored to
//!   `~/.dragent/keybindings.json` with load-merge.
//! * [`DevPermissionsSettings`] — keep-awake behaviour while agents run.
//! * [`ComputerUseSettings`] — the master switch, confirmation policy, and
//!   allowlist gating the [`ComputerUseGate`] executor.
//!
//! The OS-facing helpers in this module are deliberately honest: where the
//! platform offers no query API the permission state reports `Unknown`
//! instead of guessing, and the wake lock is a no-op (with a log line) on
//! platforms without an implementation.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

// ── Enums ────────────────────────────────────────────────────────────────────

/// Who wins when a keystroke could be both an app chord and terminal input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TerminalShortcutPolicy {
    /// While a command runs, bytes go to the PTY first.
    TerminalFirst,
    /// App chords win (default, current behaviour). Values this version
    /// doesn't know, such as a retired name, read as this rather than
    /// failing the whole settings file.
    #[default]
    #[serde(other)]
    AppFirst,
}

impl TerminalShortcutPolicy {
    pub fn label(self) -> String {
        match self {
            Self::AppFirst => crate::i18n::translate("settings.shortcuts.policy-app-first", "App first"),
            Self::TerminalFirst => crate::i18n::translate("settings.shortcuts.policy-terminal-first", "Terminal first"),
        }
    }

    pub fn description(self) -> String {
        match self {
            Self::AppFirst => crate::i18n::translate("settings.shortcuts.policy-app-desc", "App shortcuts win over terminal input"),
            Self::TerminalFirst => crate::i18n::translate("settings.shortcuts.policy-terminal-desc", "Running commands receive keys first"),
        }
    }

    pub fn app_chords_win(self) -> bool {
        matches!(self, Self::AppFirst)
    }
}

/// Traversal order for Ctrl+Tab / Next-tab / Previous-tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CtrlTabOrder {
    /// Most-recently-used first. Each press re-orders the list, so repeated
    /// presses alternate between the two latest tabs.
    Mru,
    /// Left-to-right strip order: what Next/Previous tab always did.
    #[default]
    Creation,
}

impl CtrlTabOrder {
    pub fn label(self) -> String {
        match self {
            Self::Mru => crate::i18n::translate("settings.shortcuts.order-mru", "Recently used"),
            Self::Creation => crate::i18n::translate("settings.shortcuts.order-creation", "Creation order"),
        }
    }
}

/// Keep-awake behaviour for long agent runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AwakeMode {
    /// Always hold a wake lock while the app runs.
    On,
    /// Never hold a wake lock.
    #[default]
    Off,
    /// Hold a wake lock only while agents run (and the keep-awake toggle is on).
    Auto,
    /// Hold a wake lock until `awake_until` (unix seconds), then let go.
    Timed,
}

impl AwakeMode {
    pub fn label(self) -> String {
        match self {
            Self::On => crate::i18n::translate("settings.shortcuts.awake-on", "On"),
            Self::Off => crate::i18n::translate("settings.shortcuts.awake-off", "Off"),
            Self::Auto => crate::i18n::translate("settings.shortcuts.awake-auto", "Auto"),
            Self::Timed => crate::i18n::translate("settings.shortcuts.awake-timed", "For a while"),
        }
    }

    pub fn description(self) -> String {
        match self {
            Self::On => crate::i18n::translate("settings.shortcuts.awake-on-desc", "Keep the machine awake while Dragent runs"),
            Self::Off => crate::i18n::translate("settings.shortcuts.awake-off-desc", "Let the machine sleep normally"),
            Self::Auto => crate::i18n::translate("settings.shortcuts.awake-auto-desc", "Keep awake only while agents are running"),
            Self::Timed => crate::i18n::translate("settings.shortcuts.awake-timed-desc", "Keep awake for a set time, then sleep normally"),
        }
    }
}

// ── Shortcut settings ────────────────────────────────────────────────────────

/// Also works in other apps once the person turns that on, so it is one
/// hardly any app uses.
pub const SNAP_WINDOW_CHORD: &str = "ctrl-alt-w";
pub const DICTATE_CHORD: &str = "cmdorctrl-shift-E";
// Cmd+[ / Cmd+] on the Mac; Ctrl+[ is Escape in a terminal, so elsewhere the
// browser-style Alt+arrows. Ctrl+B and Ctrl+K are tmux / readline keys.
#[cfg(target_os = "macos")]
pub const NAV_BACK_CHORD: &str = "cmd-[";
#[cfg(target_os = "macos")]
pub const NAV_FORWARD_CHORD: &str = "cmd-]";
#[cfg(target_os = "macos")]
pub const TOGGLE_LEFT_PANEL_CHORD: &str = "cmd-b";
#[cfg(target_os = "macos")]
pub const OPEN_SEARCH_CHORD: &str = "cmd-k";
#[cfg(not(target_os = "macos"))]
pub const NAV_BACK_CHORD: &str = "alt-left";
#[cfg(not(target_os = "macos"))]
pub const NAV_FORWARD_CHORD: &str = "alt-right";
#[cfg(not(target_os = "macos"))]
pub const TOGGLE_LEFT_PANEL_CHORD: &str = "ctrl-shift-B";
#[cfg(not(target_os = "macos"))]
pub const OPEN_SEARCH_CHORD: &str = "ctrl-shift-K";

/// Default keymap. `(action_id, default_chord, label, section)`.
///
/// Action ids are stable: they are the keys of `custom_bindings`, the names
/// of the editable keymap bindings in `workspace/bindings.rs`, and the keys
/// of `~/.dragent/keybindings.json`.
pub const DEFAULT_BINDINGS: &[(&str, &str, &str, &str)] = &[
    // Tabs & windows
    ("new-tab", "cmdorctrl-t", "New tab", "Tabs & windows"),
    ("new-window", "cmdorctrl-n", "New window", "Tabs & windows"),
    (
        "new-agent-tab",
        "cmdorctrl-shift-N",
        "New agent tab",
        "Tabs & windows",
    ),
    ("close-tab", "cmdorctrl-w", "Close tab", "Tabs & windows"),
    (
        "split-right",
        "cmdorctrl-d",
        "Split right",
        "Tabs & windows",
    ),
    (
        "split-down",
        "cmdorctrl-shift-D",
        "Split down",
        "Tabs & windows",
    ),
    (
        "prev-tab",
        "cmdorctrl-shift-[",
        "Previous tab",
        "Tabs & windows",
    ),
    (
        "next-tab",
        "cmdorctrl-shift-]",
        "Next tab",
        "Tabs & windows",
    ),
    (
        "open-settings",
        "cmdorctrl-,",
        "Open / close settings",
        "Tabs & windows",
    ),
    (
        "toggle-agents-panel",
        "cmdorctrl-shift-A",
        "Toggle agents panel",
        "Tabs & windows",
    ),
    ("nav-back", NAV_BACK_CHORD, "Back", "Tabs & windows"),
    (
        "nav-forward",
        NAV_FORWARD_CHORD,
        "Forward",
        "Tabs & windows",
    ),
    (
        "toggle-left-panel",
        TOGGLE_LEFT_PANEL_CHORD,
        "Show / hide sidebar",
        "Tabs & windows",
    ),
    (
        "open-search",
        OPEN_SEARCH_CHORD,
        "Search",
        "Search & palettes",
    ),
    // Terminal clipboard (keymap-registered on TerminalView).
    ("terminal-copy", "cmd-c", "Copy output", "Terminal"),
    ("terminal-paste", "cmdorctrl-v", "Paste", "Terminal"),
    // Terminal-embedded chords (handled in the terminal key handler, which
    // consults `custom_chord_matches` so overrides apply there too).
    (
        "history-search",
        "cmdorctrl-r",
        "Command history search",
        "Search & palettes",
    ),
    (
        "workflow-palette",
        "cmdorctrl-shift-P",
        "Workflow / command palette",
        "Search & palettes",
    ),
    (
        "cycle-input-type",
        "cmdorctrl-shift-I",
        "Cycle input type (shell / agent)",
        "Search & palettes",
    ),
    (
        "toggle-rich-input",
        "ctrl-g",
        "Toggle rich multiline input",
        "Agent input",
    ),
    ("dictate", DICTATE_CHORD, "Dictate", "Agent input"),
    (
        "snap-window",
        SNAP_WINDOW_CHORD,
        "Picture of the window in front",
        "Agent input",
    ),
];

/// Draw-time label for a binding. The English label in
/// [`DEFAULT_BINDINGS`] stays the source; the action id is the key.
pub fn binding_label(action_id: &str, english: &str) -> String {
    crate::i18n::translate(
        &format!("settings.shortcuts.binding-{action_id}"),
        english,
    )
}

/// Draw-time section heading for the binding list.
pub fn binding_section(section: &str) -> String {
    let slug = match section {
        "Tabs & windows" => "tabs-windows",
        "Search & palettes" => "search-palettes",
        "Terminal" => "terminal",
        "Agent input" => "agent-input",
        _ => return section.to_string(),
    };
    crate::i18n::translate(&format!("settings.shortcuts.section-{slug}"), section)
}

/// Validates a user-entered chord such as `cmdorctrl-shift-P` or `ctrl-g`.
/// Whitespace separates sequence steps; every step must parse as a
/// [`warpui::keymap::Keystroke`].
pub fn validate_chord(chord: &str) -> Result<(), String> {
    let chord = chord.trim();
    if chord.is_empty() {
        return Err(crate::i18n::translate("settings.shortcuts.enter-a-shortcut-like-cmdorctrl-t", "Enter a shortcut like cmdorctrl-t").to_string());
    }
    for step in chord.split_whitespace() {
        warpui::keymap::Keystroke::parse(step)
            .map(|_| ())
            .map_err(|_| {
                crate::i18n::translate_fmt("settings.shortcuts.unknown-shortcut-step-use-forms-like-cmdorctrl-t", "Unknown shortcut “{step}” — use forms like cmdorctrl-t, ctrl-g, shift-tab", &[("step", step.to_string().as_str())])
            })?;
    }
    Ok(())
}

/// True when `ks` matches the user's override chord for `action_id`.
/// Pure helper (no settings access) so terminal handlers and tests share it.
pub fn chord_text_matches(chord: &str, ks: &warpui::keymap::Keystroke) -> bool {
    // Single-step fast path: compare normalized forms, which also folds
    // `cmdorctrl` to the platform's real modifier.
    match warpui::keymap::Keystroke::parse(chord.trim()) {
        Ok(want) => want.normalized() == ks.normalized(),
        Err(_) => {
            // Multi-step sequences never match a single keystroke here; the
            // keymap matcher owns those. Report no match honestly.
            false
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShortcutSettings {
    /// Action-id → chord overrides. Empty = all defaults.
    #[serde(default)]
    pub custom_bindings: HashMap<String, String>,
    #[serde(default)]
    pub terminal_shortcut_policy: TerminalShortcutPolicy,
    #[serde(default)]
    pub ctrl_tab_order: CtrlTabOrder,
}

impl Default for ShortcutSettings {
    fn default() -> Self {
        Self {
            custom_bindings: HashMap::new(),
            terminal_shortcut_policy: TerminalShortcutPolicy::AppFirst,
            ctrl_tab_order: CtrlTabOrder::Creation,
        }
    }
}

impl ShortcutSettings {
    pub fn default_chord(action_id: &str) -> Option<&'static str> {
        DEFAULT_BINDINGS
            .iter()
            .find(|(id, _, _, _)| *id == action_id)
            .map(|(_, chord, _, _)| *chord)
    }

    /// Chord actually in effect for `action_id` (override or default).
    pub fn effective_chord(&self, action_id: &str) -> Option<String> {
        if let Some(custom) = self.custom_bindings.get(action_id) {
            return Some(custom.clone());
        }
        Self::default_chord(action_id).map(str::to_string)
    }

    pub fn set_binding(&mut self, action_id: &str, chord: &str) -> Result<(), String> {
        validate_chord(chord)?;
        let chord = chord.trim().to_string();
        // A chord identical to the default is stored as "no override" so
        // Reset semantics stay exact and the mirror file stays small.
        if Self::default_chord(action_id).is_some_and(|d| d == chord) {
            self.custom_bindings.remove(action_id);
        } else {
            self.custom_bindings.insert(action_id.to_string(), chord);
        }
        Ok(())
    }

    /// Forget one override. Returns true when one existed.
    pub fn reset_binding(&mut self, action_id: &str) -> bool {
        self.custom_bindings.remove(action_id).is_some()
    }

    pub fn reset_all_bindings(&mut self) {
        self.custom_bindings.clear();
    }

    /// Mirror file: `~/.dragent/keybindings.json`, a plain action-id → chord
    /// map.
    pub fn mirror_path() -> PathBuf {
        dragent_paths::home().join("keybindings.json")
    }

    /// Merge the mirror file into these settings (mirror wins). Unknown ids
    /// are kept — forward-compatible with hand-edited files.
    pub fn load_mirror_merge(&mut self) {
        let raw = std::fs::read_to_string(Self::mirror_path()).unwrap_or_default();
        if raw.trim().is_empty() {
            return;
        }
        if let Ok(map) = serde_json::from_str::<HashMap<String, String>>(&raw) {
            for (id, chord) in map {
                if validate_chord(&chord).is_ok() {
                    self.custom_bindings.insert(id, chord.trim().to_string());
                } else {
                    log::warn!("[shortcuts] ignoring invalid chord in keybindings.json");
                }
            }
        }
    }

    pub fn save_mirror(&self) {
        let path = Self::mirror_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&self.custom_bindings) {
            let _ = fs::write(path, json);
        }
    }
}

// ── Developer permissions ────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DevPermissionsSettings {
    #[serde(default)]
    pub keep_awake_while_agents_run: bool,
    #[serde(default)]
    pub awake_mode: AwakeMode,
    /// With `AwakeMode::Timed`: when to let go (unix seconds).
    #[serde(default)]
    pub awake_until: Option<u64>,
}

impl Default for DevPermissionsSettings {
    fn default() -> Self {
        Self {
            keep_awake_while_agents_run: false,
            awake_mode: AwakeMode::Off,
            awake_until: None,
        }
    }
}

/// Readable state of one macOS permission row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionState {
    Granted,
    Denied,
    Unknown,
}

impl PermissionState {
    pub fn label(self) -> String {
        match self {
            Self::Granted => crate::i18n::translate("settings.shortcuts.permission-granted", "Granted"),
            Self::Denied => crate::i18n::translate("settings.shortcuts.permission-denied", "Not granted"),
            Self::Unknown => crate::i18n::translate("settings.shortcuts.permission-unknown", "Unknown"),
        }
    }

    pub fn granted(self) -> bool {
        matches!(self, Self::Granted)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PermissionReport {
    pub accessibility: PermissionState,
    pub full_disk_access: PermissionState,
}

#[cfg(target_os = "macos")]
#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> bool;
}

/// Query macOS Accessibility trust. Real check on macOS (no prompt — a pure
/// query); `Unknown` everywhere else, honestly reported in the UI.
pub fn query_accessibility() -> PermissionState {
    #[cfg(target_os = "macos")]
    {
        // SAFETY: AXIsProcessTrusted is a pure C query with no arguments.
        let trusted = unsafe { AXIsProcessTrusted() };
        return if trusted {
            PermissionState::Granted
        } else {
            PermissionState::Denied
        };
    }
    #[cfg(not(target_os = "macos"))]
    {
        PermissionState::Unknown
    }
}

/// Probe Full Disk Access by attempting to list a TCC-guarded directory.
/// Readable → Granted, permission-denied → Denied, anything else → Unknown.
pub fn query_full_disk_access() -> PermissionState {
    #[cfg(target_os = "macos")]
    {
        match fs::read_dir("/Library/Application Support/com.apple.TCC") {
            Ok(_) => PermissionState::Granted,
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => PermissionState::Denied,
            Err(_) => PermissionState::Unknown,
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = fs::read_dir(".").map(|_| ());
        PermissionState::Unknown
    }
}

pub fn query_permission_report() -> PermissionReport {
    PermissionReport {
        accessibility: query_accessibility(),
        full_disk_access: query_full_disk_access(),
    }
}

// ── Wake lock ────────────────────────────────────────────────────────────────
//
// One lock for the whole app, held through the OS's own mechanism:
//   macOS   `caffeinate -ims -w <our pid>`: system and disk stay awake (the
//           display may still dim and sleep); it ends with us if we crash.
//   Linux   `systemd-inhibit --what=idle:sleep` around a tiny shell loop that
//           exits when we do.
//   Windows a parked thread holding `SetThreadExecutionState(ES_CONTINUOUS |
//           ES_SYSTEM_REQUIRED)`; Windows drops it with the thread.

/// Automation runs in progress. Set by the automations runtime.
static AGENTS_RUNNING: AtomicBool = AtomicBool::new(false);

pub fn set_agents_running(running: bool) {
    AGENTS_RUNNING.store(running, Ordering::Relaxed);
}

/// Agents working in each window's tabs (window key → count), as their
/// sidebars report them.
fn working_by_window() -> &'static Mutex<std::collections::HashMap<String, usize>> {
    static MAP: OnceLock<Mutex<std::collections::HashMap<String, usize>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

/// Report how many agents work in a window's tabs. Re-checks the lock
/// when the total changes.
pub fn set_window_agents_working(window: &str, count: usize) {
    let changed = {
        let Ok(mut map) = working_by_window().lock() else {
            return;
        };
        let before: usize = map.values().sum();
        if count == 0 {
            map.remove(window);
        } else {
            map.insert(window.to_string(), count);
        }
        before != map.values().sum::<usize>()
    };
    if changed {
        sync_wake_lock(&crate::settings::AppSettings::global().dev_permissions);
    }
}

/// Agents working in every window's tabs.
pub fn agents_working() -> usize {
    working_by_window()
        .lock()
        .map(|m| m.values().sum())
        .unwrap_or(0)
}

/// Anything at work: an agent in a tab or an automation run.
pub fn agents_running() -> bool {
    AGENTS_RUNNING.load(Ordering::Relaxed) || agents_working() > 0
}

pub fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Pure decision function (tested): should a wake lock be held right now?
pub fn should_hold_wake(mode: AwakeMode, keep_awake: bool, running: bool) -> bool {
    should_hold_wake_at(mode, keep_awake, running, None, 0)
}

/// As [`should_hold_wake`], with a timed hold's end and the time now.
pub fn should_hold_wake_at(
    mode: AwakeMode,
    keep_awake: bool,
    running: bool,
    until: Option<u64>,
    now: u64,
) -> bool {
    match mode {
        AwakeMode::On => true,
        AwakeMode::Off => false,
        AwakeMode::Auto => keep_awake && running,
        AwakeMode::Timed => until.is_some_and(|until| now < until),
    }
}

/// What the lock is doing and why, for the status bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AwakeStatus {
    /// Sleep as usual.
    MaySleep,
    /// Following agents: none at work, so the computer may sleep.
    Watching,
    /// Following agents: this many at work, so awake.
    ForAgents(usize),
    /// Awake for this many more seconds.
    ForTime(u64),
    /// Awake until changed.
    Always,
}

pub fn awake_status(dev: &DevPermissionsSettings) -> AwakeStatus {
    let now = now_unix();
    match dev.awake_mode {
        AwakeMode::Off => AwakeStatus::MaySleep,
        AwakeMode::On => AwakeStatus::Always,
        AwakeMode::Auto if !dev.keep_awake_while_agents_run => AwakeStatus::MaySleep,
        AwakeMode::Auto => match agents_working() {
            0 if AGENTS_RUNNING.load(Ordering::Relaxed) => AwakeStatus::ForAgents(1),
            0 => AwakeStatus::Watching,
            n => AwakeStatus::ForAgents(n),
        },
        AwakeMode::Timed => match dev.awake_until {
            Some(until) if until > now => AwakeStatus::ForTime(until - now),
            _ => AwakeStatus::MaySleep,
        },
    }
}

impl AwakeStatus {
    pub fn held(self) -> bool {
        matches!(
            self,
            AwakeStatus::ForAgents(_) | AwakeStatus::ForTime(_) | AwakeStatus::Always
        )
    }
}

/// Whether this computer has a way to stay awake we can use.
pub fn wake_lock_supported() -> bool {
    #[cfg(any(target_os = "macos", windows))]
    {
        true
    }
    #[cfg(target_os = "linux")]
    {
        static FOUND: OnceLock<bool> = OnceLock::new();
        *FOUND.get_or_init(|| {
            dragent_host::host_tools::command("systemd-inhibit")
                .arg("--version")
                .output()
                .is_ok_and(|o| o.status.success())
        })
    }
    #[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
    {
        false
    }
}

enum Holder {
    #[allow(dead_code)]
    Child(std::process::Child),
    #[allow(dead_code)]
    Thread(std::sync::mpsc::Sender<()>),
}

fn holder() -> &'static Mutex<Option<Holder>> {
    static HOLDER: OnceLock<Mutex<Option<Holder>>> = OnceLock::new();
    HOLDER.get_or_init(|| Mutex::new(None))
}

pub fn wake_lock_held() -> bool {
    let Ok(mut guard) = holder().lock() else {
        return false;
    };
    match guard.as_mut() {
        Some(Holder::Child(child)) => match child.try_wait() {
            // Ended on its own (killed outside): forget it.
            Ok(Some(_)) => {
                *guard = None;
                false
            }
            _ => true,
        },
        Some(Holder::Thread(_)) => true,
        None => false,
    }
}

/// Acquire the OS wake lock (see the section notes for how, per OS).
pub fn acquire_wake_lock(reason: &str) {
    if wake_lock_held() {
        return;
    }
    let pid = std::process::id().to_string();
    #[cfg(target_os = "macos")]
    let held = std::process::Command::new("caffeinate")
        .args(["-ims", "-w", &pid])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(Holder::Child);
    #[cfg(target_os = "linux")]
    let held = dragent_host::host_tools::command("systemd-inhibit")
        .args([
            "--what=idle:sleep",
            "--who=Dragent",
            "--why=Agents are working",
            "--mode=block",
            "sh",
            "-c",
        ])
        .arg(format!(
            "while kill -0 {pid} 2>/dev/null; do sleep 20; done"
        ))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(Holder::Child);
    #[cfg(windows)]
    let held: std::io::Result<Holder> = {
        let _ = &pid;
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        std::thread::Builder::new()
            .name("wake-lock".into())
            .spawn(move || {
                use windows::Win32::System::Power::{
                    SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED,
                };
                // SAFETY: plain Win32 call on this thread; undone below before it ends.
                unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
                // Wait for release (or the sender dropping with the app).
                let _ = rx.recv();
                // SAFETY: as above.
                unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
            })
            .map(|_| Holder::Thread(tx))
    };
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    let held: std::io::Result<Holder> = {
        let _ = &pid;
        Err(std::io::Error::other("no wake lock on this platform"))
    };
    match held {
        Ok(h) => {
            if let Ok(mut guard) = holder().lock() {
                *guard = Some(h);
            }
            log::info!("[wake] acquired ({reason})");
        }
        Err(e) => log::warn!("[wake] couldn't keep the computer awake: {e}"),
    }
}

pub fn release_wake_lock() {
    let taken = holder().lock().ok().and_then(|mut h| h.take());
    match taken {
        Some(Holder::Child(mut child)) => {
            // Killing and reaping the helper can wait on the OS; the lock
            // is already let go of, so finish it off the UI thread.
            crate::bg::detach(move || {
                let _ = child.kill();
                let _ = child.wait();
            });
            log::info!("[wake] released");
        }
        Some(Holder::Thread(stop)) => {
            let _ = stop.send(());
            log::info!("[wake] released");
        }
        None => {}
    }
}

/// Reconcile the OS wake lock with the current settings. Call after every
/// settings save, on `AppSettingsChanged`, and when agent activity changes.
/// The first call also starts a quiet check every 20 s, so a timed hold
/// ends on time even when nothing else happens.
pub fn sync_wake_lock(dev: &DevPermissionsSettings) {
    static TICKER: std::sync::Once = std::sync::Once::new();
    TICKER.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("wake-check".into())
            .spawn(|| loop {
                std::thread::sleep(std::time::Duration::from_secs(20));
                let dev = crate::settings::AppSettings::global()
                    .dev_permissions
                    .clone();
                apply_wake(&dev);
            });
    });
    apply_wake(dev);
}

fn apply_wake(dev: &DevPermissionsSettings) {
    let want = should_hold_wake_at(
        dev.awake_mode,
        dev.keep_awake_while_agents_run,
        agents_running(),
        dev.awake_until,
        now_unix(),
    );
    if want {
        acquire_wake_lock("stay awake");
    } else {
        release_wake_lock();
    }
}

/// The ways to stay awake the status bar offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AwakeChoice {
    Sleep,
    WhileAgentsWork,
    ForHours(u64),
    Always,
}

/// Apply a choice from the status bar: save it and re-check the lock.
pub fn choose_awake(choice: AwakeChoice) {
    let mut settings = (*crate::settings::AppSettings::global()).clone();
    let dev = &mut settings.dev_permissions;
    match choice {
        AwakeChoice::Sleep => {
            dev.awake_mode = AwakeMode::Off;
            dev.awake_until = None;
        }
        AwakeChoice::WhileAgentsWork => {
            dev.awake_mode = AwakeMode::Auto;
            dev.keep_awake_while_agents_run = true;
            dev.awake_until = None;
        }
        AwakeChoice::ForHours(hours) => {
            dev.awake_mode = AwakeMode::Timed;
            dev.awake_until = Some(now_unix() + hours * 3600);
        }
        AwakeChoice::Always => {
            dev.awake_mode = AwakeMode::On;
            dev.awake_until = None;
        }
    }
    let dev = dev.clone();
    settings.save();
    sync_wake_lock(&dev);
}

/// The choice the current settings amount to (a timed hold that ended
/// reads as sleep).
pub fn current_awake_choice(dev: &DevPermissionsSettings) -> AwakeChoice {
    match dev.awake_mode {
        AwakeMode::Off => AwakeChoice::Sleep,
        AwakeMode::On => AwakeChoice::Always,
        AwakeMode::Auto if dev.keep_awake_while_agents_run => AwakeChoice::WhileAgentsWork,
        AwakeMode::Auto => AwakeChoice::Sleep,
        AwakeMode::Timed => match dev.awake_until {
            Some(until) if until > now_unix() => AwakeChoice::ForHours(0),
            _ => AwakeChoice::Sleep,
        },
    }
}

// ── Computer use ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComputerUseSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub require_confirmation: bool,
    #[serde(default)]
    pub allowed_apps: Vec<String>,
    /// The person's own: a shortcut that works in every app puts a picture
    /// of the window in front into the chat last used.
    #[serde(default)]
    pub window_shortcut: bool,
    /// A message about the page in the browser goes with a picture of it.
    #[serde(default = "default_true")]
    pub page_with_message: bool,
}

fn default_true() -> bool {
    true
}

impl Default for ComputerUseSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            require_confirmation: true,
            allowed_apps: Vec::new(),
            window_shortcut: false,
            page_with_message: true,
        }
    }
}

impl ComputerUseSettings {
    pub fn allow_app(&mut self, app: &str) {
        let app = app.trim().to_string();
        if app.is_empty() {
            return;
        }
        if !self
            .allowed_apps
            .iter()
            .any(|a| a.eq_ignore_ascii_case(&app))
        {
            self.allowed_apps.push(app);
        }
    }

    pub fn remove_app(&mut self, app: &str) -> bool {
        let before = self.allowed_apps.len();
        self.allowed_apps.retain(|a| !a.eq_ignore_ascii_case(app));
        self.allowed_apps.len() != before
    }

    pub fn is_app_allowed(&self, app: &str) -> bool {
        // Empty allowlist = every app is permitted (once the master switch
        // and confirmation gates pass). A non-empty list restricts to members.
        self.allowed_apps.is_empty()
            || self
                .allowed_apps
                .iter()
                .any(|a| a.eq_ignore_ascii_case(app))
    }
}

/// One computer-use (synthetic input / automation) request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComputerUseRequest {
    /// Target application name, e.g. "Terminal" or "Safari".
    pub app: String,
    /// Human-readable description shown in the confirmation prompt.
    pub detail: String,
}

/// Gate every computer-use execution path through this. `confirmed` must be
/// true when the settings require confirmation (the caller shows the prompt
/// and passes the user's answer back in).
pub fn check_computer_use(
    settings: &ComputerUseSettings,
    req: &ComputerUseRequest,
    confirmed: bool,
) -> Result<(), String> {
    if !settings.enabled {
        return Err(crate::i18n::translate("settings.shortcuts.computer-use-is-disabled-enable-it-in-settings-c", "Computer use is disabled — enable it in Settings → Computer use.").to_string());
    }
    if !settings.is_app_allowed(&req.app) {
        return Err(crate::i18n::translate_fmt(
            "settings.shortcuts.not-in-allowlist",
            "“{app}” is not in the computer-use allowlist.",
            &[("app", req.app.as_str())],
        ));
    }
    if settings.require_confirmation && !confirmed {
        return Err(crate::i18n::translate("settings.shortcuts.this-computer-action-needs-explicit-confirmation", "This computer action needs explicit confirmation.").to_string());
    }
    Ok(())
}

/// Minimal gated executor: the gate runs first; `run` only executes when the
/// gate passes. All current and future computer-use/automation entry points
/// must go through here.
pub fn execute_computer_action<T>(
    settings: &ComputerUseSettings,
    req: &ComputerUseRequest,
    confirmed: bool,
    run: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    check_computer_use(settings, req, confirmed)?;
    log::info!(
        "[computer-use] executing for app “{}” ({})",
        req.app,
        req.detail
    );
    run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_shortcut_policies_read_as_the_default() {
        let parse = |raw: &str| serde_json::from_str::<TerminalShortcutPolicy>(raw).unwrap();
        assert_eq!(
            parse("\"terminal_first\""),
            TerminalShortcutPolicy::TerminalFirst
        );
        assert_eq!(parse("\"app_first\""), TerminalShortcutPolicy::AppFirst);
        assert_eq!(
            parse("\"a_retired_name\""),
            TerminalShortcutPolicy::AppFirst
        );
        assert_eq!(
            serde_json::to_string(&TerminalShortcutPolicy::AppFirst).unwrap(),
            "\"app_first\""
        );
    }

    #[test]
    fn defaults_are_safe() {
        let s = ShortcutSettings::default();
        assert!(s.custom_bindings.is_empty());
        assert_eq!(s.terminal_shortcut_policy, TerminalShortcutPolicy::AppFirst);
        assert_eq!(s.ctrl_tab_order, CtrlTabOrder::Creation);

        let d = DevPermissionsSettings::default();
        assert!(!d.keep_awake_while_agents_run);
        assert_eq!(d.awake_mode, AwakeMode::Off);

        let c = ComputerUseSettings::default();
        assert!(!c.enabled);
        assert!(c.require_confirmation);
        assert!(c.allowed_apps.is_empty());
    }

    #[test]
    fn legacy_json_loads_with_safe_defaults() {
        let s: ShortcutSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(s.terminal_shortcut_policy, TerminalShortcutPolicy::AppFirst);
        assert_eq!(s.ctrl_tab_order, CtrlTabOrder::Creation);
        let d: DevPermissionsSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(d.awake_mode, AwakeMode::Off);
        let c: ComputerUseSettings = serde_json::from_str("{}").unwrap();
        assert!(!c.enabled);
        // require_confirmation defaults true even when absent.
        assert!(c.require_confirmation);
    }

    #[test]
    fn shortcut_round_trip() {
        let mut s = ShortcutSettings::default();
        s.set_binding("new-tab", "ctrl-t").unwrap();
        s.terminal_shortcut_policy = TerminalShortcutPolicy::TerminalFirst;
        s.ctrl_tab_order = CtrlTabOrder::Mru;
        let json = serde_json::to_string(&s).unwrap();
        let back: ShortcutSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(back, s);
        assert_eq!(back.effective_chord("new-tab").as_deref(), Some("ctrl-t"));
        assert_eq!(
            back.effective_chord("close-tab").as_deref(),
            Some("cmdorctrl-w")
        );
    }

    #[test]
    fn invalid_chords_rejected() {
        assert!(validate_chord("").is_err());
        assert!(validate_chord("   ").is_err());
        assert!(validate_chord("not a valid chord !!!").is_err());
        assert!(validate_chord("cmdorctrl-t").is_ok());
        assert!(validate_chord("ctrl-g").is_ok());
        assert!(validate_chord("cmdorctrl-shift-P").is_ok());
    }

    #[test]
    fn default_chord_rebind_collapses_to_no_override() {
        let mut s = ShortcutSettings::default();
        s.set_binding("new-tab", "cmdorctrl-t").unwrap();
        assert!(s.custom_bindings.is_empty());
    }

    #[test]
    fn reset_semantics() {
        let mut s = ShortcutSettings::default();
        assert!(!s.reset_binding("new-tab"));
        s.set_binding("new-tab", "ctrl-t").unwrap();
        assert!(s.reset_binding("new-tab"));
        assert!(s.custom_bindings.is_empty());
        s.set_binding("new-tab", "ctrl-t").unwrap();
        s.set_binding("close-tab", "ctrl-w").unwrap();
        s.reset_all_bindings();
        assert!(s.custom_bindings.is_empty());
    }

    #[test]
    fn every_default_binding_parses() {
        for (id, chord, _, _) in DEFAULT_BINDINGS {
            assert!(validate_chord(chord).is_ok(), "{id}: {chord}");
        }
        // Ids are unique.
        let mut ids: Vec<&str> = DEFAULT_BINDINGS.iter().map(|(id, _, _, _)| *id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), DEFAULT_BINDINGS.len());
    }

    #[test]
    fn chord_text_matches_folds_cmdorctrl() {
        let ks = warpui::keymap::Keystroke::parse("cmdorctrl-t").unwrap();
        // On macOS cmdrorctrl == cmd; elsewhere == ctrl. Either way one of
        // the two spellings matches the parsed keystroke.
        let cmd = warpui::keymap::Keystroke::parse("cmd-t").unwrap();
        let ctrl = warpui::keymap::Keystroke::parse("ctrl-t").unwrap();
        assert!(chord_text_matches("cmdorctrl-t", &ks));
        assert!(
            chord_text_matches("cmdorctrl-t", &cmd) || chord_text_matches("cmdorctrl-t", &ctrl)
        );
        assert!(!chord_text_matches(
            "cmdorctrl-t",
            &warpui::keymap::Keystroke::parse("cmd-w").unwrap()
        ));
    }

    #[test]
    fn wake_decision_matrix() {
        assert!(should_hold_wake(AwakeMode::On, false, false));
        assert!(!should_hold_wake(AwakeMode::Off, true, true));
        assert!(should_hold_wake(AwakeMode::Auto, true, true));
        assert!(!should_hold_wake(AwakeMode::Auto, true, false));
        assert!(!should_hold_wake(AwakeMode::Auto, false, true));
    }

    #[test]
    fn computer_gate_matrix() {
        let disabled = ComputerUseSettings::default();
        let req = ComputerUseRequest {
            app: "Terminal".into(),
            detail: "type ls".into(),
        };
        assert!(check_computer_use(&disabled, &req, true).is_err());

        let mut on = ComputerUseSettings {
            enabled: true,
            ..Default::default()
        };
        // Confirmation required by default.
        assert!(check_computer_use(&on, &req, false).is_err());
        assert!(check_computer_use(&on, &req, true).is_ok());

        on.require_confirmation = false;
        assert!(check_computer_use(&on, &req, false).is_ok());

        on.allowed_apps = vec!["Safari".into()];
        assert!(check_computer_use(&on, &req, true).is_err());
        let safari = ComputerUseRequest {
            app: "safari".into(),
            detail: "open page".into(),
        };
        assert!(check_computer_use(&on, &safari, true).is_ok());
    }

    #[test]
    fn gated_executor_blocks_without_running() {
        let off = ComputerUseSettings::default();
        let req = ComputerUseRequest {
            app: "Terminal".into(),
            detail: "x".into(),
        };
        let mut ran = false;
        let res: Result<(), String> = execute_computer_action(&off, &req, true, || {
            ran = true;
            Ok(())
        });
        assert!(res.is_err());
        assert!(!ran);

        let on = ComputerUseSettings {
            enabled: true,
            require_confirmation: false,
            allowed_apps: vec![],
            ..Default::default()
        };
        let res: Result<&str, String> = execute_computer_action(&on, &req, false, || Ok("did it"));
        assert_eq!(res.unwrap(), "did it");
    }

    #[test]
    fn allowlist_add_remove_is_case_insensitive() {
        let mut c = ComputerUseSettings::default();
        c.allow_app("Terminal");
        c.allow_app("terminal");
        assert_eq!(c.allowed_apps.len(), 1);
        assert!(c.remove_app("TERMINAL"));
        assert!(c.allowed_apps.is_empty());
        assert!(!c.remove_app("nope"));
    }

    #[test]
    fn permission_report_shape() {
        let r = query_permission_report();
        // Must always return *something* honest; on CI (Linux) both are Unknown.
        let _ = (r.accessibility.label(), r.full_disk_access.label());
    }
}
