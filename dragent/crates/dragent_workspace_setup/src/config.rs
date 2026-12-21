//! `.dragent/workspace.json` (version 1) plus the user-local override
//! `.dragent/workspace.local.json`, merged key by key over the shared file.
//!
//! The schema is deliberately small: steps (`run` or `shell`), per-step
//! `cwd`/`platforms`/`timeout_secs`/`env`, the `init`/`launch`/`cleanup`
//! sections, `env_required` (names only) and `copy` (explicit files only).

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Config file inside the repository, relative to its root.
pub const CONFIG_REL: &str = ".dragent/workspace.json";
/// User-local override, same schema, merged over the shared file.
pub const LOCAL_REL: &str = ".dragent/workspace.local.json";
/// The only version this build reads.
pub const VERSION: u32 = 1;
/// When a step omits `timeout_secs`.
pub const DEFAULT_TIMEOUT_SECS: u64 = 600;
/// When a ready check omits `timeout_secs`.
pub const DEFAULT_READY_TIMEOUT_SECS: u64 = 30;
/// How much process output travels with a failure.
pub const OUTPUT_TAIL_CHARS: usize = 4000;

/// One validation problem, with the JSON path of the offending value
/// (e.g. `init[0].run`, `launch.dev.steps[1].shell`, `copy[0].to`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigError {
    pub path: String,
    pub message: String,
}

impl ConfigError {
    pub(crate) fn at(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

impl std::error::Error for ConfigError {}

/// An executable step or an explicit shell string.
///
/// `{"run": ["npm", "ci"]}` runs the executable directly (no shell).
/// `{"shell": "npm ci && npm run build"}` runs through `sh -c` on
/// macOS/Linux and PowerShell (`-NoProfile -Command`) on Windows.
/// Exactly one of the two must be present.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell: Option<String>,
    /// Repository-relative directory the step runs in. Must stay inside
    /// the worktree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// `macos`, `linux`, `windows`. Omitted means all platforms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platforms: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
    /// Literal non-secret values. Secrets stay out of the file: list
    /// their names in `env_required` and keep values in the environment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<BTreeMap<String, String>>,
}

/// What a launch profile waits for after starting its steps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadyCheck {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
}

/// A named launch profile: steps whose last process keeps running,
/// with an optional readiness probe.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchProfile {
    #[serde(default)]
    pub steps: Vec<Step>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ready: Option<ReadyCheck>,
}

/// Theme colour roles a default tab may take. The app maps each name
/// to a colour from the active theme, so a config can never smuggle
/// in arbitrary colours.
pub const TAB_COLOR_ROLES: [&str; 8] = [
    "accent",
    "foreground",
    "red",
    "green",
    "yellow",
    "blue",
    "magenta",
    "cyan",
];

/// One terminal tab to open when a new workspace is first activated.
///
/// `command` runs only when the setup content is trusted; untrusted
/// content still gets the tab, without its command.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefaultTab {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// A [`TAB_COLOR_ROLES`] name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

impl DefaultTab {
    fn validate(&self, path: &str) -> Result<(), ConfigError> {
        if let Some(title) = &self.title {
            if title.trim().is_empty() {
                return Err(ConfigError::at(
                    format!("{path}.title"),
                    "title must not be empty (omit it for a plain terminal tab)",
                ));
            }
        }
        if let Some(color) = &self.color {
            if !TAB_COLOR_ROLES.contains(&color.as_str()) {
                return Err(ConfigError::at(
                    format!("{path}.color"),
                    format!(
                        "unknown colour role \"{color}\" ({})",
                        TAB_COLOR_ROLES.join(", ")
                    ),
                ));
            }
        }
        if let Some(command) = &self.command {
            if command.trim().is_empty() {
                return Err(ConfigError::at(
                    format!("{path}.command"),
                    "command must not be empty (omit it to open an idle tab)",
                ));
            }
        }
        Ok(())
    }
}

/// Icons a named project action may take. The app maps each name to
/// one of its own glyphs, so a config can never smuggle in arbitrary
/// artwork.
pub const ACTION_ICONS: [&str; 6] = ["play", "test", "lint", "configure", "build", "debug"];
/// At most this many named actions per merged config.
pub const MAX_ACTIONS: usize = 50;

/// One named, on-demand project action: a shell command the person
/// runs from the sidebar Scripts section (or a keybinding), as opposed
/// to a launch profile, which starts a long-running service.
///
/// Merge rule (local override over the shared file, by `id`): a local
/// entry with the same `id` replaces the shared action wholesale; a
/// local entry with `"removed": true` deletes the shared action with
/// that id (the marker itself never survives into the merged config);
/// a local entry with a new `id` is appended. `removed` entries need
/// only an `id` — name/command may be absent.
///
/// At most one action may claim `run_on_create` and at most one may
/// claim `run_on_settle`: saving an action with either flag releases
/// the others' claim (see [`WorkspaceConfig::upsert_action`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectAction {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub command: String,
    /// One of [`ACTION_ICONS`]; absent means `play`.
    #[serde(default = "default_action_icon", skip_serializing_if = "is_play_icon")]
    pub icon: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_url: Option<String>,
    #[serde(default, skip_serializing_if = "crate::config::bool_is_false")]
    pub auto_open_preview: bool,
    #[serde(default, skip_serializing_if = "crate::config::bool_is_false")]
    pub run_on_create: bool,
    /// Only meaningful with `run_on_create`: the creation flow waits
    /// for this action before the first agent starts.
    #[serde(default, skip_serializing_if = "crate::config::bool_is_false")]
    pub wait_for_create: bool,
    #[serde(default, skip_serializing_if = "crate::config::bool_is_false")]
    pub run_on_settle: bool,
    #[serde(default, skip_serializing_if = "crate::config::bool_is_false")]
    pub stop_on_settle: bool,
    /// Local-override deletion marker (see the merge rule above).
    #[serde(default, skip_serializing_if = "crate::config::bool_is_false")]
    pub removed: bool,
}

fn default_action_icon() -> String {
    "play".to_string()
}

fn is_play_icon(icon: &str) -> bool {
    icon == "play" || icon.is_empty()
}

impl ProjectAction {
    /// A deletion marker for `id`, for the local override file.
    pub fn removal(id: &str) -> Self {
        Self {
            id: id.to_string(),
            removed: true,
            ..Self::default()
        }
    }

    fn validate(&self, path: &str) -> Result<(), ConfigError> {
        if !valid_action_id(&self.id) {
            return Err(ConfigError::at(
                format!("{path}.id"),
                "id must start with a letter or digit and use only letters, digits, '-' and '_'",
            ));
        }
        if self.removed {
            return Ok(());
        }
        if self.name.trim().is_empty() {
            return Err(ConfigError::at(
                format!("{path}.name"),
                "name must not be blank",
            ));
        }
        if self.command.trim().is_empty() {
            return Err(ConfigError::at(
                format!("{path}.command"),
                "command must not be blank",
            ));
        }
        if !ACTION_ICONS.contains(&self.icon.as_str()) {
            return Err(ConfigError::at(
                format!("{path}.icon"),
                format!(
                    "unknown icon \"{}\" ({})",
                    self.icon,
                    ACTION_ICONS.join(", ")
                ),
            ));
        }
        if let Some(url) = &self.preview_url {
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return Err(ConfigError::at(
                    format!("{path}.preview_url"),
                    "preview_url must start with http:// or https://",
                ));
            }
        }
        if self.wait_for_create && !self.run_on_create {
            return Err(ConfigError::at(
                format!("{path}.wait_for_create"),
                "wait_for_create only makes sense with run_on_create",
            ));
        }
        Ok(())
    }
}

/// Whether `id` can name an action (and therefore a
/// `script.<id>.run` keybinding command).
pub fn valid_action_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 48
        && id.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// One explicit file to bring from the project's main checkout into a
/// new worktree, or to create from a committed example when missing.
///
/// `{"from": ".env", "to": ".env"}` copies an ignored local file;
/// `{"from_example": ".env.example", "to": ".env"}` creates it from the
/// example. `if_missing` defaults to true and never overwrites: an
/// existing destination is always preserved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopyEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_example: Option<String>,
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub if_missing: Option<bool>,
}

/// The whole repository configuration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceConfig {
    pub version: u32,
    #[serde(default)]
    pub init: Vec<Step>,
    #[serde(default)]
    pub launch: BTreeMap<String, LaunchProfile>,
    #[serde(default)]
    pub cleanup: Vec<Step>,
    /// When setup runs without being asked: `"ask"` (the default —
    /// only trusted content runs), `"run-by-default"` (always runs on
    /// workspace creation), or `"skip-by-default"` (never automatic;
    /// still runnable by hand after review).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup_policy: Option<String>,
    #[serde(default)]
    pub env_required: Vec<String>,
    #[serde(default)]
    pub copy: Vec<CopyEntry>,
    /// When true and setup will run on a new workspace, the first
    /// agent launched there starts only after setup completes. The
    /// creation flow awaits the (recorded) background init before
    /// opening the agent terminal; false keeps today's parallel start.
    #[serde(default, skip_serializing_if = "crate::config::bool_is_false")]
    pub wait_for_setup: bool,
    /// Steps run when an existing workspace's branch or commit
    /// changes (the post-checkout equivalent), gated by the same
    /// setup trust as `init`. Skipped when nothing changed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refresh: Vec<Step>,
    /// Terminal tabs opened on first activation of a new workspace.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub default_tabs: Vec<DefaultTab>,
    /// Per-workspace environment lifecycle recipes (`create` at workspace
    /// creation, `destroy` before removal; `suspend`/`resume` for
    /// archive/restore points when they exist). Recipe bytes are part of
    /// the config hash, so they share the setup content-trust gate.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub environment_recipes: Vec<crate::environments::EnvironmentRecipe>,
    /// Id of the recipe used by default when none is requested at
    /// creation time (otherwise the first recipe wins).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_environment_recipe: Option<String>,
    /// Named on-demand actions (sidebar Scripts section, keybindings).
    /// Merged by `id` between the shared and local files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<ProjectAction>,
}

/// `skip_serializing_if` helper: the default (`false`) serializes to
/// nothing, so older configs hash identically to their new form.
pub fn bool_is_false(value: &bool) -> bool {
    !*value
}

impl WorkspaceConfig {
    /// Validate field values, naming each problem's JSON path.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.version != VERSION {
            return Err(ConfigError::at(
                "version",
                format!("unsupported version {}, expected {}", self.version, VERSION),
            ));
        }
        for (index, step) in self.init.iter().enumerate() {
            step.validate(&format!("init[{index}]"))?;
        }
        let mut profiles: Vec<&String> = self.launch.keys().collect();
        profiles.sort();
        for name in profiles {
            let profile = &self.launch[name];
            validate_profile_name(name)?;
            if profile.steps.is_empty() {
                return Err(ConfigError::at(
                    format!("launch.{name}.steps"),
                    "a launch profile needs at least one step",
                ));
            }
            for (index, step) in profile.steps.iter().enumerate() {
                step.validate(&format!("launch.{name}.steps[{index}]"))?;
            }
            if let Some(ready) = &profile.ready {
                ready.validate(&format!("launch.{name}.ready"))?;
            }
        }
        for (index, step) in self.cleanup.iter().enumerate() {
            step.validate(&format!("cleanup[{index}]"))?;
        }
        if let Some(policy) = &self.setup_policy {
            if !matches!(
                policy.as_str(),
                "ask" | "run-by-default" | "skip-by-default"
            ) {
                return Err(ConfigError::at(
                    "setup_policy",
                    format!("unknown policy \"{policy}\" (ask, run-by-default or skip-by-default)"),
                ));
            }
        }
        for (index, name) in self.env_required.iter().enumerate() {
            if name.trim().is_empty() || name.contains('=') || name.contains(char::is_whitespace) {
                return Err(ConfigError::at(
                    format!("env_required[{index}]"),
                    "must be a variable NAME, e.g. DATABASE_URL (never a value)",
                ));
            }
        }
        for (index, entry) in self.copy.iter().enumerate() {
            entry.validate(&format!("copy[{index}]"))?;
        }
        for (index, step) in self.refresh.iter().enumerate() {
            step.validate(&format!("refresh[{index}]"))?;
        }
        for (index, tab) in self.default_tabs.iter().enumerate() {
            tab.validate(&format!("default_tabs[{index}]"))?;
        }
        crate::environments::validate_recipes(&self.environment_recipes, "environment_recipes")?;
        if let Some(default) = &self.default_environment_recipe {
            if !self
                .environment_recipes
                .iter()
                .any(|recipe| &recipe.id == default)
            {
                return Err(ConfigError::at(
                    "default_environment_recipe",
                    format!(
                        "no environment recipe with id \"{default}\" (default must name a declared recipe)"
                    ),
                ));
            }
        }
        self.validate_actions()?;
        Ok(())
    }

    fn validate_actions(&self) -> Result<(), ConfigError> {
        if self.actions.len() > MAX_ACTIONS {
            return Err(ConfigError::at(
                "actions",
                format!(
                    "at most {MAX_ACTIONS} actions (found {})",
                    self.actions.len()
                ),
            ));
        }
        let mut seen: Vec<&str> = Vec::new();
        let mut create_claims = 0usize;
        let mut settle_claims = 0usize;
        for (index, action) in self.actions.iter().enumerate() {
            let path = format!("actions[{index}]");
            action.validate(&path)?;
            if seen.contains(&action.id.as_str()) {
                return Err(ConfigError::at(
                    format!("{path}.id"),
                    format!("duplicate action id \"{}\"", action.id),
                ));
            }
            seen.push(action.id.as_str());
            if !action.removed {
                create_claims += usize::from(action.run_on_create);
                settle_claims += usize::from(action.run_on_settle);
            }
        }
        if create_claims > 1 {
            return Err(ConfigError::at(
                "actions",
                "at most one action may run on creation (run_on_create)",
            ));
        }
        if settle_claims > 1 {
            return Err(ConfigError::at(
                "actions",
                "at most one action may run when the agent finishes (run_on_settle)",
            ));
        }
        Ok(())
    }

    /// Insert or replace one action by id — the editor's save path.
    /// Saving an action that claims `run_on_create` (or `run_on_settle`)
    /// releases every other action's claim to the same slot, so the
    /// one-claim invariant above always holds after a save. An action
    /// with `removed` set deletes its id instead.
    pub fn upsert_action(&mut self, action: ProjectAction) {
        if action.removed {
            self.actions.retain(|existing| existing.id != action.id);
            return;
        }
        if action.run_on_create {
            for other in self
                .actions
                .iter_mut()
                .filter(|other| other.id != action.id)
            {
                other.run_on_create = false;
                other.wait_for_create = false;
            }
        }
        if action.run_on_settle {
            for other in self
                .actions
                .iter_mut()
                .filter(|other| other.id != action.id)
            {
                other.run_on_settle = false;
            }
        }
        match self
            .actions
            .iter_mut()
            .find(|existing| existing.id == action.id)
        {
            Some(slot) => *slot = action,
            None => self.actions.push(action),
        }
    }

    /// The action claiming automatic creation (at most one when valid).
    pub fn create_action(&self) -> Option<&ProjectAction> {
        self.actions
            .iter()
            .find(|action| action.run_on_create && !action.removed)
    }

    /// The action claiming automatic settle runs (at most one when valid).
    pub fn settle_action(&self) -> Option<&ProjectAction> {
        self.actions
            .iter()
            .find(|action| action.run_on_settle && !action.removed)
    }

    /// Actions to stop when an agent turn settles in this workspace.
    pub fn stop_on_settle_actions(&self) -> Vec<&ProjectAction> {
        self.actions
            .iter()
            .filter(|action| action.stop_on_settle && !action.removed)
            .collect()
    }

    /// Steps of `init` that run on this platform.
    pub fn init_plan(&self) -> Vec<(usize, &Step)> {
        self.init
            .iter()
            .enumerate()
            .filter(|(_, step)| step.applies_to_current())
            .collect()
    }

    /// Steps of `refresh` that run on this platform.
    pub fn refresh_plan(&self) -> Vec<(usize, &Step)> {
        self.refresh
            .iter()
            .enumerate()
            .filter(|(_, step)| step.applies_to_current())
            .collect()
    }
}

/// A stable fingerprint of the whole merged config (`sha256:…` of its
/// canonical JSON). Trust decisions key on this: editing any step, copy
/// entry or profile in either file changes it and asks again.
pub fn config_hash(config: &WorkspaceConfig) -> String {
    use sha2::{Digest, Sha256};
    let canonical = serde_json::to_string(config).unwrap_or_default();
    format!("sha256:{:x}", Sha256::digest(canonical.as_bytes()))
}

/// Fingerprint of the setup-executed content: everything except
/// `cleanup`, plus only the actions that run without a click
/// (`run_on_create` / `run_on_settle`). Actions run on demand are
/// trusted by the click itself, so editing one never re-asks for
/// setup; editing an automatic action does. Editing only cleanup
/// steps leaves this unchanged, so cleanup edits never re-ask for
/// setup.
pub fn setup_hash(config: &WorkspaceConfig) -> String {
    let mut without_cleanup = config.clone();
    without_cleanup.cleanup = Vec::new();
    without_cleanup
        .actions
        .retain(|action| !action.removed && (action.run_on_create || action.run_on_settle));
    config_hash(&without_cleanup)
}

/// Fingerprint of the cleanup steps only. Editing only setup steps
/// leaves this unchanged, so setup edits never re-ask for cleanup.
pub fn cleanup_hash(config: &WorkspaceConfig) -> String {
    use sha2::{Digest, Sha256};
    let canonical = serde_json::to_string(&config.cleanup).unwrap_or_default();
    format!("sha256:{:x}", Sha256::digest(canonical.as_bytes()))
}

fn validate_profile_name(name: &str) -> Result<(), ConfigError> {
    if name.trim().is_empty() {
        return Err(ConfigError::at("launch", "profile names must not be empty"));
    }
    if name.contains('/') || name.contains('\\') || name.contains('.') {
        return Err(ConfigError::at(
            format!("launch.{name}"),
            "profile names must not contain /, \\ or .",
        ));
    }
    Ok(())
}

impl Step {
    pub fn validate(&self, path: &str) -> Result<(), ConfigError> {
        match (&self.run, &self.shell) {
            (Some(run), None) => {
                if run.is_empty() || run.iter().any(|arg| arg.is_empty()) {
                    return Err(ConfigError::at(
                        format!("{path}.run"),
                        "run needs a program and its arguments, e.g. [\"npm\", \"ci\"]",
                    ));
                }
            }
            (None, Some(shell)) => {
                if shell.trim().is_empty() {
                    return Err(ConfigError::at(
                        format!("{path}.shell"),
                        "shell must not be empty",
                    ));
                }
            }
            (Some(_), Some(_)) => {
                return Err(ConfigError::at(path, "use run or shell, not both"));
            }
            (None, None) => {
                return Err(ConfigError::at(path, "a step needs run or shell"));
            }
        }
        if let Some(cwd) = &self.cwd {
            crate::paths::check_relative_inside(cwd)
                .map_err(|message| ConfigError::at(format!("{path}.cwd"), message))?;
        }
        if let Some(platforms) = &self.platforms {
            if platforms.is_empty() {
                return Err(ConfigError::at(
                    format!("{path}.platforms"),
                    "platforms must not be empty (omit it for all platforms)",
                ));
            }
            for platform in platforms {
                if !matches!(platform.as_str(), "macos" | "linux" | "windows") {
                    return Err(ConfigError::at(
                        format!("{path}.platforms"),
                        format!("unknown platform \"{platform}\" (macos, linux, windows)"),
                    ));
                }
            }
        }
        if let Some(timeout) = self.timeout_secs {
            if timeout == 0 || timeout > 86_400 {
                return Err(ConfigError::at(
                    format!("{path}.timeout_secs"),
                    "timeout_secs must be 1 to 86400",
                ));
            }
        }
        if let Some(env) = &self.env {
            for key in env.keys() {
                if key.trim().is_empty() || key.contains('=') || key.contains(char::is_whitespace) {
                    return Err(ConfigError::at(
                        format!("{path}.env"),
                        format!("bad variable name \"{key}\""),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Whether this step runs on the current platform.
    pub fn applies_to_current(&self) -> bool {
        match &self.platforms {
            None => true,
            Some(platforms) => platforms.iter().any(|p| p == crate::platform::current()),
        }
    }

    pub fn timeout_secs_or_default(&self) -> u64 {
        self.timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS)
    }

    /// Human-readable summary for plans and records.
    pub fn describe(&self) -> String {
        if let Some(run) = &self.run {
            return shell_join(run);
        }
        self.shell.clone().unwrap_or_default()
    }
}

impl ReadyCheck {
    fn validate(&self, path: &str) -> Result<(), ConfigError> {
        match (&self.port, &self.url) {
            (Some(_), None) | (None, Some(_)) => {}
            (Some(_), Some(_)) => {
                return Err(ConfigError::at(path, "use port or url, not both"));
            }
            (None, None) => {
                return Err(ConfigError::at(path, "ready needs port or url"));
            }
        }
        if let Some(port) = self.port {
            if port == 0 {
                return Err(ConfigError::at(
                    format!("{path}.port"),
                    "port must be 1 to 65535",
                ));
            }
        }
        if let Some(url) = &self.url {
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return Err(ConfigError::at(
                    format!("{path}.url"),
                    "url must start with http:// or https://",
                ));
            }
        }
        if let Some(timeout) = self.timeout_secs {
            if timeout == 0 || timeout > 3600 {
                return Err(ConfigError::at(
                    format!("{path}.timeout_secs"),
                    "timeout_secs must be 1 to 3600",
                ));
            }
        }
        Ok(())
    }

    pub fn timeout_secs_or_default(&self) -> u64 {
        self.timeout_secs.unwrap_or(DEFAULT_READY_TIMEOUT_SECS)
    }
}

impl CopyEntry {
    fn validate(&self, path: &str) -> Result<(), ConfigError> {
        match (&self.from, &self.from_example) {
            (Some(_), None) | (None, Some(_)) => {}
            (Some(_), Some(_)) => {
                return Err(ConfigError::at(path, "use from or from_example, not both"));
            }
            (None, None) => {
                return Err(ConfigError::at(
                    path,
                    "copy needs from (an ignored file) or from_example (a committed example)",
                ));
            }
        }
        if let Some(from) = &self.from {
            crate::paths::check_relative_inside(from)
                .map_err(|message| ConfigError::at(format!("{path}.from"), message))?;
        }
        if let Some(example) = &self.from_example {
            crate::paths::check_relative_inside(example)
                .map_err(|message| ConfigError::at(format!("{path}.from_example"), message))?;
        }
        crate::paths::check_relative_inside(&self.to)
            .map_err(|message| ConfigError::at(format!("{path}.to"), message))?;
        Ok(())
    }

    pub fn if_missing_or_default(&self) -> bool {
        self.if_missing.unwrap_or(true)
    }
}

fn shell_join(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            if arg.is_empty() || arg.contains(' ') || arg.contains('"') || arg.contains('\'') {
                format!("\"{}\"", arg.replace('"', "\\\""))
            } else {
                arg.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Parse and validate one config file's bytes.
pub fn parse_bytes(bytes: &[u8]) -> Result<WorkspaceConfig, ConfigError> {
    let config: WorkspaceConfig = serde_json::from_slice(bytes)
        .map_err(|error| ConfigError::at("(root)", format!("invalid JSON: {error}")))?;
    config.validate()?;
    Ok(config)
}

/// Read the shared config plus the local override (when present) and merge
/// them key by key: scalar sections and maps replace per key, step lists
/// replace wholesale when the override sets them.
pub fn load_merged(worktree: &Path) -> Result<Option<WorkspaceConfig>, ConfigError> {
    let shared_path = worktree.join(CONFIG_REL);
    let shared_bytes = match std::fs::read(&shared_path) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(ConfigError::at(
                CONFIG_REL,
                format!("could not read: {error}"),
            ))
        }
    };
    let local_path = worktree.join(LOCAL_REL);
    let local_bytes = match std::fs::read(&local_path) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(ConfigError::at(
                LOCAL_REL,
                format!("could not read: {error}"),
            ))
        }
    };
    match (shared_bytes, local_bytes) {
        (None, None) => Ok(None),
        (shared, local) => {
            let mut merged =
                shared
                    .as_deref()
                    .map(parse_bytes)
                    .transpose()?
                    .unwrap_or(WorkspaceConfig {
                        version: VERSION,
                        init: Vec::new(),
                        launch: BTreeMap::new(),
                        cleanup: Vec::new(),
                        setup_policy: None,
                        env_required: Vec::new(),
                        copy: Vec::new(),
                        wait_for_setup: false,
                        refresh: Vec::new(),
                        default_tabs: Vec::new(),
                        environment_recipes: Vec::new(),
                        default_environment_recipe: None,
                        actions: Vec::new(),
                    });
            if let Some(local) = local.as_deref() {
                let overlay: WorkspaceConfig = parse_bytes(local).map_err(|error| ConfigError {
                    path: format!("{LOCAL_REL}:{}", error.path),
                    message: error.message,
                })?;
                merged.merge_overlay(overlay);
                merged.validate()?;
            }
            Ok(Some(merged))
        }
    }
}

impl WorkspaceConfig {
    /// Merge the local override over the shared config, key by key.
    pub fn merge_overlay(&mut self, overlay: WorkspaceConfig) {
        // `version` always matches after validation; keep the shared one.
        if !overlay.init.is_empty() {
            self.init = overlay.init;
        }
        for (name, profile) in overlay.launch {
            self.launch.insert(name, profile);
        }
        if !overlay.cleanup.is_empty() {
            self.cleanup = overlay.cleanup;
        }
        if overlay.setup_policy.is_some() {
            self.setup_policy = overlay.setup_policy;
        }
        if !overlay.env_required.is_empty() {
            self.env_required = overlay.env_required;
        }
        if !overlay.copy.is_empty() {
            self.copy = overlay.copy;
        }
        // A boolean cannot be unset by an overlay (same rule as the
        // list sections above): only `true` replaces.
        if overlay.wait_for_setup {
            self.wait_for_setup = true;
        }
        if !overlay.refresh.is_empty() {
            self.refresh = overlay.refresh;
        }
        if !overlay.default_tabs.is_empty() {
            self.default_tabs = overlay.default_tabs;
        }
        // Recipes merge by id: an overlay recipe replaces the shared one
        // with the same id in place; new ids append. An empty overlay
        // list leaves the shared recipes alone (same rule as other lists).
        for recipe in overlay.environment_recipes {
            if let Some(existing) = self
                .environment_recipes
                .iter_mut()
                .find(|known| known.id == recipe.id)
            {
                *existing = recipe;
            } else {
                self.environment_recipes.push(recipe);
            }
        }
        if overlay.default_environment_recipe.is_some() {
            self.default_environment_recipe = overlay.default_environment_recipe;
        }
        // Actions merge by id (unlike the list sections above, which
        // replace wholesale): same id replaces, `removed` deletes, a
        // new id appends. Deletion markers never survive the merge, so
        // a merged config has no `removed` entries.
        for entry in overlay.actions {
            if entry.removed {
                self.actions.retain(|existing| existing.id != entry.id);
                continue;
            }
            // Same one-claim rule as saving: an overlay action that
            // claims a slot releases the shared claimants.
            if entry.run_on_create {
                for other in self.actions.iter_mut().filter(|o| o.id != entry.id) {
                    other.run_on_create = false;
                    other.wait_for_create = false;
                }
            }
            if entry.run_on_settle {
                for other in self.actions.iter_mut().filter(|o| o.id != entry.id) {
                    other.run_on_settle = false;
                }
            }
            match self
                .actions
                .iter_mut()
                .find(|existing| existing.id == entry.id)
            {
                Some(slot) => *slot = entry,
                None => self.actions.push(entry),
            }
        }
        self.actions.retain(|action| !action.removed);
    }
}

/// Names of required variables that are missing or empty.
pub fn missing_env(names: &[String]) -> Vec<String> {
    names
        .iter()
        .filter(|name| std::env::var_os(name.as_str()).is_none_or(|value| value.is_empty()))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step_run(program: &str) -> Step {
        Step {
            run: Some(vec![program.to_string()]),
            shell: None,
            cwd: None,
            platforms: None,
            timeout_secs: None,
            env: None,
        }
    }

    #[test]
    fn schema_errors_name_the_field() {
        let bad = serde_json::json!({
            "version": 1,
            "init": [{"run": ["echo"], "cwd": "../escape"}],
        });
        let error = parse_bytes(serde_json::to_vec(&bad).unwrap().as_slice()).unwrap_err();
        assert_eq!(error.path, "init[0].cwd");

        let both = serde_json::json!({
            "version": 1,
            "init": [{"run": ["echo"], "shell": "echo"}],
        });
        let error = parse_bytes(serde_json::to_vec(&both).unwrap().as_slice()).unwrap_err();
        assert_eq!(error.path, "init[0]");

        let ready = serde_json::json!({
            "version": 1,
            "launch": {"dev": {"steps": [{"run": ["npm", "start"]}], "ready": {}}},
        });
        let error = parse_bytes(serde_json::to_vec(&ready).unwrap().as_slice()).unwrap_err();
        assert_eq!(error.path, "launch.dev.ready");

        let copy = serde_json::json!({
            "version": 1,
            "copy": [{"from": "/abs", "to": ".env"}],
        });
        let error = parse_bytes(serde_json::to_vec(&copy).unwrap().as_slice()).unwrap_err();
        assert_eq!(error.path, "copy[0].from");

        let version = serde_json::json!({"version": 2});
        let error = parse_bytes(serde_json::to_vec(&version).unwrap().as_slice()).unwrap_err();
        assert_eq!(error.path, "version");
    }

    #[test]
    fn platforms_reject_unknown_values() {
        let mut step = step_run("echo");
        step.platforms = Some(vec!["plan9".into()]);
        assert_eq!(
            step.validate("init[0]").unwrap_err().path,
            "init[0].platforms"
        );
    }

    #[test]
    fn overlay_replaces_lists_and_merges_profiles() {
        let mut base = WorkspaceConfig {
            version: VERSION,
            init: vec![step_run("a")],
            launch: BTreeMap::from([(
                "dev".to_string(),
                LaunchProfile {
                    steps: vec![step_run("old")],
                    ready: None,
                },
            )]),
            cleanup: Vec::new(),
            setup_policy: None,
            env_required: vec!["A".into()],
            copy: Vec::new(),
            wait_for_setup: false,
            refresh: Vec::new(),
            default_tabs: Vec::new(),
            environment_recipes: Vec::new(),
            default_environment_recipe: None,
            actions: Vec::new(),
        };
        let overlay = WorkspaceConfig {
            version: VERSION,
            init: vec![step_run("b")],
            launch: BTreeMap::from([(
                "web".to_string(),
                LaunchProfile {
                    steps: vec![step_run("new")],
                    ready: None,
                },
            )]),
            cleanup: Vec::new(),
            setup_policy: None,
            env_required: Vec::new(),
            copy: Vec::new(),
            wait_for_setup: false,
            refresh: Vec::new(),
            default_tabs: Vec::new(),
            environment_recipes: Vec::new(),
            default_environment_recipe: None,
            actions: Vec::new(),
        };
        base.merge_overlay(overlay);
        assert_eq!(base.init.len(), 1);
        assert_eq!(base.init[0].describe(), "b");
        assert!(base.launch.contains_key("dev"));
        assert!(base.launch.contains_key("web"));
        // Empty overlay lists leave the base alone.
        assert_eq!(base.env_required, vec!["A".to_string()]);
    }

    #[test]
    fn recipes_merge_by_id_and_default_is_validated() {
        let base: WorkspaceConfig = serde_json::from_str(
            r#"{"version":1,"environment_recipes":[
                {"id":"base","name":"Base","create":"old"},
                {"id":"keep","name":"Keep","create":"keepme"}]}"#,
        )
        .unwrap();
        let overlay: WorkspaceConfig = serde_json::from_str(
            r#"{"version":1,"environment_recipes":[
                {"id":"base","name":"Local base","create":"new"},
                {"id":"extra","name":"Extra","create":"added"}],
               "default_environment_recipe":"extra"}"#,
        )
        .unwrap();
        let mut merged = base;
        merged.merge_overlay(overlay);
        let ids: Vec<&str> = merged
            .environment_recipes
            .iter()
            .map(|r| r.id.as_str())
            .collect();
        assert_eq!(ids, vec!["base", "keep", "extra"]);
        assert_eq!(merged.environment_recipes[0].create, "new");
        assert_eq!(merged.environment_recipes[1].create, "keepme");
        assert_eq!(merged.default_environment_recipe.as_deref(), Some("extra"));
        // Unknown default is an error.
        let bad_default: WorkspaceConfig =
            serde_json::from_str(r#"{"version":1,"default_environment_recipe":"ghost"}"#).unwrap();
        assert_eq!(
            bad_default.validate().unwrap_err().path,
            "default_environment_recipe"
        );
        // Recipe bytes change the trust hash (recipes share setup trust).
        let with_recipe: WorkspaceConfig = serde_json::from_str(
            r#"{"version":1,"environment_recipes":[{"id":"a","name":"A","create":"x"}]}"#,
        )
        .unwrap();
        let bare: WorkspaceConfig = serde_json::from_str(r#"{"version":1}"#).unwrap();
        assert_ne!(config_hash(&with_recipe), config_hash(&bare));
        with_recipe.validate().unwrap();
    }

    #[test]
    fn missing_env_lists_names_only() {
        std::env::remove_var("DRAGENT_WS_TEST_MISSING_XYZ");
        let missing = missing_env(&["DRAGENT_WS_TEST_MISSING_XYZ".into(), "PATH".into()]);
        assert_eq!(missing, vec!["DRAGENT_WS_TEST_MISSING_XYZ".to_string()]);
    }

    #[test]
    fn config_hash_is_stable_and_content_sensitive() {
        let base: WorkspaceConfig =
            serde_json::from_str(r#"{"version":1,"init":[{"shell":"npm ci"}]}"#).unwrap();
        let same: WorkspaceConfig =
            serde_json::from_str(r#"{"version":1,"init":[{"shell":"npm ci"}]}"#).unwrap();
        let changed: WorkspaceConfig =
            serde_json::from_str(r#"{"version":1,"init":[{"shell":"npm install"}]}"#).unwrap();
        let hash = config_hash(&base);
        assert!(
            hash.starts_with("sha256:") && hash.len() == 7 + 64,
            "{hash}"
        );
        assert_eq!(hash, config_hash(&same));
        assert_ne!(hash, config_hash(&changed));
    }

    #[test]
    fn split_hashes_are_independent() {
        let base: WorkspaceConfig = serde_json::from_str(
            r#"{"version":1,"init":[{"shell":"npm ci"}], "cleanup":[{"shell":"rm -rf node_modules"}]}"#,
        )
        .unwrap();
        let cleanup_edited: WorkspaceConfig = serde_json::from_str(
            r#"{"version":1,"init":[{"shell":"npm ci"}], "cleanup":[{"shell":"echo bye"}]}"#,
        )
        .unwrap();
        let setup_edited: WorkspaceConfig = serde_json::from_str(
            r#"{"version":1,"init":[{"shell":"npm install"}], "cleanup":[{"shell":"rm -rf node_modules"}]}"#,
        )
        .unwrap();
        // Editing only cleanup must not re-ask for setup, and vice versa.
        assert_eq!(setup_hash(&base), setup_hash(&cleanup_edited));
        assert_ne!(cleanup_hash(&base), cleanup_hash(&cleanup_edited));
        assert_eq!(cleanup_hash(&base), cleanup_hash(&setup_edited));
        assert_ne!(setup_hash(&base), setup_hash(&setup_edited));
        // The whole-config hash still changes for either edit.
        assert_ne!(config_hash(&base), config_hash(&cleanup_edited));
        assert_ne!(config_hash(&base), config_hash(&setup_edited));
    }

    #[test]
    fn wait_refresh_and_default_tabs_validate() {
        let ok: WorkspaceConfig = serde_json::from_str(
            r#"{"version":1,"wait_for_setup":true,
                "refresh":[{"shell":"npm install"}],
                "default_tabs":[{"title":"Dev","color":"green","command":"npm run dev"},{"command":"make logs"}]}"#,
        )
        .unwrap();
        assert!(ok.validate().is_ok(), "{:?}", ok.validate());
        assert!(ok.wait_for_setup);
        assert_eq!(ok.refresh_plan().len(), 1);
        assert_eq!(ok.default_tabs.len(), 2);

        // Defaults hash identically to their absent form (no re-trust
        // for configs that predate these fields).
        let absent: WorkspaceConfig = serde_json::from_str(r#"{"version":1}"#).unwrap();
        assert_eq!(config_hash(&absent), setup_hash(&absent));
        assert!(!absent.wait_for_setup);

        let bad_color: WorkspaceConfig =
            serde_json::from_str(r#"{"version":1,"default_tabs":[{"color":"orange"}]}"#).unwrap();
        assert_eq!(
            bad_color.validate().unwrap_err().path,
            "default_tabs[0].color"
        );
        let bad_refresh: WorkspaceConfig =
            serde_json::from_str(r#"{"version":1,"refresh":[{"run":["echo"],"shell":"echo"}]}"#)
                .unwrap();
        assert_eq!(bad_refresh.validate().unwrap_err().path, "refresh[0]");
        let empty_command: WorkspaceConfig =
            serde_json::from_str(r#"{"version":1,"default_tabs":[{"command":"  "}]}"#).unwrap();
        assert_eq!(
            empty_command.validate().unwrap_err().path,
            "default_tabs[0].command"
        );
    }

    fn action(id: &str) -> ProjectAction {
        ProjectAction {
            id: id.into(),
            name: format!("Run {id}"),
            command: format!("echo {id}"),
            icon: "play".into(),
            ..ProjectAction::default()
        }
    }

    #[test]
    fn actions_validate_and_claim_slots() {
        let ok: WorkspaceConfig = serde_json::from_str(
            r#"{"version":1,"actions":[
                {"id":"dev","name":"Dev","command":"npm run dev","icon":"test","run_on_create":true,"wait_for_create":true},
                {"id":"lint-fix","name":"Lint","command":"make lint\nmake fmt","preview_url":"http://127.0.0.1:5173","auto_open_preview":true},
                {"id":"gone","removed":true}]}"#,
        )
        .unwrap();
        assert!(ok.validate().is_ok(), "{:?}", ok.validate());
        assert_eq!(ok.create_action().map(|a| a.id.as_str()), Some("dev"));
        assert_eq!(ok.actions[0].icon, "test");
        assert_eq!(ok.actions[2].icon, "play", "absent icon defaults to play");

        let cases = [
            (
                r#"{"version":1,"actions":[{"id":"a b","name":"A","command":"x"}]}"#,
                "actions[0].id",
            ),
            (
                r#"{"version":1,"actions":[{"id":"a","name":" ","command":"x"}]}"#,
                "actions[0].name",
            ),
            (
                r#"{"version":1,"actions":[{"id":"a","name":"A","command":""}]}"#,
                "actions[0].command",
            ),
            (
                r#"{"version":1,"actions":[{"id":"a","name":"A","command":"x","icon":"rocket"}]}"#,
                "actions[0].icon",
            ),
            (
                r#"{"version":1,"actions":[{"id":"a","name":"A","command":"x","preview_url":"localhost:3000"}]}"#,
                "actions[0].preview_url",
            ),
            (
                r#"{"version":1,"actions":[{"id":"a","name":"A","command":"x","wait_for_create":true}]}"#,
                "actions[0].wait_for_create",
            ),
            (
                r#"{"version":1,"actions":[{"id":"a","name":"A","command":"x"},{"id":"a","name":"B","command":"y"}]}"#,
                "actions[1].id",
            ),
            (
                r#"{"version":1,"actions":[{"id":"a","name":"A","command":"x","run_on_create":true},{"id":"b","name":"B","command":"y","run_on_create":true}]}"#,
                "actions",
            ),
            (
                r#"{"version":1,"actions":[{"id":"a","name":"A","command":"x","run_on_settle":true},{"id":"b","name":"B","command":"y","run_on_settle":true}]}"#,
                "actions",
            ),
        ];
        for (json, path) in cases {
            let config: WorkspaceConfig = serde_json::from_str(json).unwrap();
            assert_eq!(config.validate().unwrap_err().path, path, "{json}");
        }

        // Over the 50-action cap.
        let mut many: WorkspaceConfig = serde_json::from_str(r#"{"version":1}"#).unwrap();
        for index in 0..=MAX_ACTIONS {
            many.actions.push(action(&format!("a{index}")));
        }
        assert_eq!(many.validate().unwrap_err().path, "actions");
    }

    #[test]
    fn action_merge_replaces_removes_and_releases_claims() {
        let mut base: WorkspaceConfig = serde_json::from_str(
            r#"{"version":1,"actions":[
                {"id":"dev","name":"Dev","command":"npm run dev","run_on_create":true,"wait_for_create":true},
                {"id":"test","name":"Test","command":"npm test","run_on_settle":true},
                {"id":"lint","name":"Lint","command":"make lint"}]}"#,
        )
        .unwrap();
        let overlay: WorkspaceConfig = serde_json::from_str(
            r#"{"version":1,"actions":[
                {"id":"test","removed":true},
                {"id":"check","name":"Check","command":"make check","run_on_settle":true},
                {"id":"lint","name":"Lint (fast)","command":"make lint-fast"}]}"#,
        )
        .unwrap();
        base.merge_overlay(overlay);
        assert!(base.validate().is_ok(), "{:?}", base.validate());
        // Removed gone, replaced in place, new appended in order.
        let ids: Vec<&str> = base.actions.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["dev", "lint", "check"]);
        assert_eq!(base.actions[1].command, "make lint-fast");
        // The new settle claimant is the only one.
        assert_eq!(base.settle_action().map(|a| a.id.as_str()), Some("check"));
        assert_eq!(base.create_action().map(|a| a.id.as_str()), Some("dev"));
        assert!(base.actions.iter().all(|a| !a.removed));

        // An overlay create claim releases the shared claimant (and its wait).
        let overlay: WorkspaceConfig = serde_json::from_str(
            r#"{"version":1,"actions":[{"id":"boot","name":"Boot","command":"make boot","run_on_create":true}]}"#,
        )
        .unwrap();
        base.merge_overlay(overlay);
        assert_eq!(base.create_action().map(|a| a.id.as_str()), Some("boot"));
        let dev = base.actions.iter().find(|a| a.id == "dev").unwrap();
        assert!(!dev.run_on_create && !dev.wait_for_create);
    }

    #[test]
    fn upsert_action_releases_claims_and_removes() {
        let mut config: WorkspaceConfig = serde_json::from_str(r#"{"version":1}"#).unwrap();
        let mut first = action("a");
        first.run_on_create = true;
        config.upsert_action(first);
        let mut second = action("b");
        second.run_on_create = true;
        second.run_on_settle = true;
        config.upsert_action(second);
        assert_eq!(config.create_action().map(|a| a.id.as_str()), Some("b"));
        assert!(
            !config.actions[0].run_on_create,
            "saving b released a's claim"
        );
        assert!(config.validate().is_ok());
        config.upsert_action(ProjectAction::removal("b"));
        assert_eq!(config.actions.len(), 1);
        assert!(config.validate().is_ok());
    }

    #[test]
    fn automatic_actions_are_in_the_setup_hash_manual_ones_are_not() {
        let manual: WorkspaceConfig = serde_json::from_str(
            r#"{"version":1,"actions":[{"id":"t","name":"Test","command":"npm test"}]}"#,
        )
        .unwrap();
        let absent: WorkspaceConfig = serde_json::from_str(r#"{"version":1}"#).unwrap();
        // A click-run action is trusted by the click: setup hash unchanged.
        assert_eq!(setup_hash(&manual), setup_hash(&absent));
        assert_ne!(
            config_hash(&manual),
            config_hash(&absent),
            "whole-config hash covers all actions"
        );

        let automatic: WorkspaceConfig = serde_json::from_str(
            r#"{"version":1,"actions":[{"id":"t","name":"Test","command":"npm test","run_on_create":true}]}"#,
        )
        .unwrap();
        assert_ne!(
            setup_hash(&automatic),
            setup_hash(&absent),
            "run_on_create belongs in the setup hash"
        );
        let edited: WorkspaceConfig = serde_json::from_str(
            r#"{"version":1,"actions":[{"id":"t","name":"Test","command":"npm run unit","run_on_create":true}]}"#,
        )
        .unwrap();
        assert_ne!(setup_hash(&automatic), setup_hash(&edited));
    }

    #[test]
    fn setup_policy_is_validated() {
        for policy in ["ask", "run-by-default", "skip-by-default"] {
            let config: WorkspaceConfig =
                serde_json::from_str(&format!(r#"{{"version":1,"setup_policy":"{policy}"}}"#))
                    .unwrap();
            assert!(config.validate().is_ok(), "{policy}");
        }
        let bogus: WorkspaceConfig =
            serde_json::from_str(r#"{"version":1,"setup_policy":"yolo"}"#).unwrap();
        assert_eq!(bogus.validate().unwrap_err().path, "setup_policy");
        // Absent policy hashes identically to no policy (no re-trust).
        let absent: WorkspaceConfig = serde_json::from_str(r#"{"version":1}"#).unwrap();
        assert_eq!(
            config_hash(&absent),
            config_hash(&WorkspaceConfig {
                setup_policy: None,
                ..absent
            })
        );
    }
}
