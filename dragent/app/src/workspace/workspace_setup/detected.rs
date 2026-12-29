//! Moved verbatim from `workspace_setup.rs` (pure-move split for the
//! 1500-line limit; private items raised to `pub(super)`, `super::`
//! paths repointed one level up). No behaviour change.

use super::{
    auto_init::*, card::*, lifecycle::*, project_actions::*, recipes::*, setup_run::*, trust::*,
};
use std::path::{Path, PathBuf};

// ── Detected setups ──────────────────────────────────────────────────

/// A setup command detectable in a worktree that has none configured:
/// another tool's config to import, or a package manager's install
/// command guessed from `package.json` and its lockfile.
#[derive(Clone, Debug)]
pub(crate) struct SetupCandidate {
    pub setup: String,
    pub archive: Option<String>,
    /// Where it was detected, shown beside the command.
    pub source_label: String,
    /// A guess the person may edit before saving (package manager);
    /// an imported config is shown as-is.
    pub editable: bool,
}

/// The detectable setup for a worktree, if any: an existing workspace
/// config's setup/teardown first, then the package-manager guess.
pub(crate) fn detect_setup_candidate(worktree: &Path) -> Option<SetupCandidate> {
    detect_workspace_config_candidate(worktree)
        .or_else(|| detect_package_candidate(worktree))
        .or_else(|| detect_devcontainer_candidate(worktree))
}

/// A devcontainer's `postCreateCommand` (string, list, or named
/// commands object) as one shell script.
pub(super) fn detect_devcontainer_candidate(worktree: &Path) -> Option<SetupCandidate> {
    let text = read_capped(&worktree.join(".devcontainer/devcontainer.json"))?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let setup = match value.get("postCreateCommand") {
        Some(serde_json::Value::String(command)) => command.trim().to_string(),
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .filter_map(|item| item.as_str().map(str::trim).filter(|part| !part.is_empty()))
            .collect::<Vec<_>>()
            .join("\n"),
        Some(serde_json::Value::Object(map)) => {
            let mut parts = Vec::new();
            for command in map.values() {
                match command {
                    serde_json::Value::String(text) if !text.trim().is_empty() => {
                        parts.push(text.trim().to_string())
                    }
                    serde_json::Value::Array(items) => {
                        for item in items {
                            if let Some(part) =
                                item.as_str().map(str::trim).filter(|p| !p.is_empty())
                            {
                                parts.push(part.to_string());
                            }
                        }
                    }
                    _ => {}
                }
            }
            parts.join("\n")
        }
        _ => String::new(),
    };
    if setup.is_empty() {
        return None;
    }
    Some(SetupCandidate {
        setup,
        archive: None,
        source_label: ".devcontainer/devcontainer.json".to_string(),
        editable: false,
    })
}

pub(super) fn read_capped(path: &Path) -> Option<String> {
    // Remote-aware: a stand-in path reads on its machine, a local
    // path from disk (`remote_fs::read_to_string` is both).
    let text = crate::remote_fs::read_to_string(path)?;
    (text.len() <= 256 * 1024).then_some(text)
}

/// A workspace-config script value (string, list of strings, or an object with
/// a `command`) as one shell string; anything else is unsupported.
pub(super) fn script_value(value: Option<&serde_json::Value>) -> String {
    match value {
        Some(serde_json::Value::String(text)) => text.trim().to_string(),
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .filter_map(|item| item.as_str().map(str::trim).filter(|text| !text.is_empty()))
            .collect::<Vec<_>>()
            .join("\n"),
        Some(serde_json::Value::Object(map)) => match map.get("command") {
            Some(command) => script_value(Some(command)),
            None => String::new(),
        },
        _ => String::new(),
    }
}

pub(super) fn detect_workspace_config_candidate(worktree: &Path) -> Option<SetupCandidate> {
    let base: serde_json::Value =
        serde_json::from_str(&read_capped(&worktree.join(".superset/config.json"))?).ok()?;
    if !base.is_object() {
        return None;
    }
    let local = read_capped(&worktree.join(".superset/config.local.json"))
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .filter(|value| value.is_object());
    let pick = |key: &str| -> String {
        let from_local = script_value(local.as_ref().and_then(|value| value.get(key)));
        if !from_local.is_empty() {
            from_local
        } else {
            script_value(base.get(key))
        }
    };
    let setup = pick("setup");
    if setup.is_empty() {
        return None;
    }
    let archive = pick("teardown");
    Some(SetupCandidate {
        setup,
        archive: (!archive.is_empty()).then_some(archive),
        source_label: if local.is_some() {
            ".superset/config.json + config.local.json".to_string()
        } else {
            ".superset/config.json".to_string()
        },
        editable: false,
    })
}

pub(super) fn detect_package_candidate(worktree: &Path) -> Option<SetupCandidate> {
    let package: serde_json::Value =
        serde_json::from_str(&read_capped(&worktree.join("package.json"))?).ok()?;
    if !package.is_object() {
        return None;
    }
    let named = package
        .get("packageManager")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .and_then(|value| {
            let lower = value.to_lowercase();
            ["pnpm", "bun", "yarn", "npm"]
                .into_iter()
                .find(|manager| lower.starts_with(&format!("{manager}@")))
        });
    if let Some(manager) = named {
        return Some(SetupCandidate {
            setup: format!("{manager} install"),
            archive: None,
            source_label: "package.json".to_string(),
            editable: true,
        });
    }
    const LOCKFILES: [(&str, &str); 6] = [
        ("pnpm-lock.yaml", "pnpm"),
        ("bun.lock", "bun"),
        ("bun.lockb", "bun"),
        ("yarn.lock", "yarn"),
        ("package-lock.json", "npm"),
        ("npm-shrinkwrap.json", "npm"),
    ];
    let present: Vec<(&str, &str)> = LOCKFILES
        .iter()
        .copied()
        .filter(|(path, _)| crate::remote_fs::path_exists(&worktree.join(path)))
        .collect();
    let mut managers: Vec<&str> = present.iter().map(|(_, manager)| *manager).collect();
    managers.sort();
    managers.dedup();
    if managers.len() > 1 {
        // Conflicting lockfiles: guessing would pick a side.
        return None;
    }
    match present.first() {
        Some((path, manager)) => Some(SetupCandidate {
            setup: format!("{manager} install"),
            archive: None,
            source_label: (*path).to_string(),
            editable: true,
        }),
        None => Some(SetupCandidate {
            setup: "npm install".to_string(),
            archive: None,
            source_label: "package.json".to_string(),
            editable: true,
        }),
    }
}

/// Save a detected setup into the user-local config override
/// (`.dragent/workspace.local.json`), leaving the shared file and any
/// existing local settings (launch profiles, copies) untouched apart
/// from the new init (and cleanup, when none is configured yet).
/// Refuses to overwrite an existing local file that does not parse.
pub(super) fn write_detected_setup(
    worktree: &Path,
    setup: &str,
    archive: Option<&str>,
    policy: Option<&str>,
) -> Result<(), String> {
    if crate::remote_fs::is_remote(worktree) {
        return write_detected_setup_remote(worktree, setup, archive, policy);
    }
    use dragent_workspace_setup::{Step, WorkspaceConfig, LOCAL_REL, VERSION};
    let local_path = worktree.join(LOCAL_REL);
    let mut local: WorkspaceConfig = match std::fs::read(&local_path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|error| crate::i18n::translate_fmt("workspace.workspace_setup.config-not-valid", "{path} is not valid: {error}", &[("path", LOCAL_REL), ("error", &error.to_string())]))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => WorkspaceConfig {
            version: VERSION,
            init: Vec::new(),
            launch: Default::default(),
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
        },
        Err(error) => return Err(format!("couldn't read {LOCAL_REL}: {error}")),
    };
    let shell_step = |command: &str| Step {
        run: None,
        shell: Some(command.to_string()),
        cwd: None,
        platforms: None,
        timeout_secs: None,
        env: None,
    };
    local.init = vec![shell_step(setup)];
    // A cleanup command from the dialog replaces any existing local
    // cleanup; leaving the field empty keeps what is there.
    if let Some(teardown) = archive.filter(|command| !command.trim().is_empty()) {
        local.cleanup = vec![shell_step(teardown)];
    }
    local.setup_policy = policy.map(str::to_string);
    local.validate().map_err(|error| error.to_string())?;
    let text = serde_json::to_string_pretty(&local).map_err(|error| error.to_string())?;
    if let Some(parent) = local_path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let part = local_path.with_extension("json.part");
    std::fs::write(&part, text).map_err(|error| error.to_string())?;
    std::fs::rename(&part, &local_path).map_err(|error| error.to_string())
}

/// The remote twin of [`write_detected_setup`]: the override is
/// read, written, and renamed on the workspace's own machine.
/// A read failure is treated as "no override yet" — a disconnected
/// machine then fails the write below with its own error, and an
/// existing unparseable override still refuses (never clobbered).
fn write_detected_setup_remote(
    worktree: &Path,
    setup: &str,
    archive: Option<&str>,
    policy: Option<&str>,
) -> Result<(), String> {
    use dragent_workspace_setup::{Step, WorkspaceConfig, LOCAL_REL, VERSION};
    let local_path = worktree.join(LOCAL_REL);
    let mut local: WorkspaceConfig = match crate::remote_fs::read(&local_path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|error| crate::i18n::translate_fmt("workspace.workspace_setup.config-not-valid", "{path} is not valid: {error}", &[("path", LOCAL_REL), ("error", &error.to_string())]))?,
        Err(_) => WorkspaceConfig {
            version: VERSION,
            init: Vec::new(),
            launch: Default::default(),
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
        },
    };
    let shell_step = |command: &str| Step {
        run: None,
        shell: Some(command.to_string()),
        cwd: None,
        platforms: None,
        timeout_secs: None,
        env: None,
    };
    local.init = vec![shell_step(setup)];
    if let Some(teardown) = archive.filter(|command| !command.trim().is_empty()) {
        local.cleanup = vec![shell_step(teardown)];
    }
    local.setup_policy = policy.map(str::to_string);
    local.validate().map_err(|error| error.to_string())?;
    let text = serde_json::to_string_pretty(&local).map_err(|error| error.to_string())?;
    if let Some(parent) = local_path.parent() {
        crate::remote_fs::create_dir_all(parent)?;
    }
    let part = local_path.with_extension("json.part");
    crate::remote_fs::write(&part, text.as_bytes())?;
    crate::remote_fs::rename(&part, &local_path)
}
