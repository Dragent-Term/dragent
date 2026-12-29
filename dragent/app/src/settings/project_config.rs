//! What the project settings page edits in the repository itself:
//! `.dragent/workspace.json` (setup, dev and cleanup commands, files to
//! copy, required environment names), plus small pure checks the page's
//! fields use.
//!
//! The file is edited as JSON values, never re-serialised from the typed
//! config, so keys this page doesn't know about (a step's `cwd`, a profile's
//! `ready` probe, anything a newer version added) survive a save.
use dragent_workspace_setup::{WorkspaceConfig, CONFIG_REL, LOCAL_REL, VERSION};
use serde_json::{json, Map, Value};
use std::path::Path;

/// The launch profile the page's Dev editor stands for.
pub const DEV_PROFILE: &str = "dev";

/// One file brought into every new workspace.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CopyRow {
    pub from: String,
    pub to: String,
    /// `from` is a committed example the destination is created from.
    pub example: bool,
}

/// The file's editable content: one command per line for the three command
/// editors, then the copy rows and required names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectFiles {
    pub setup: String,
    pub dev: String,
    pub cleanup: String,
    pub copy: Vec<CopyRow>,
    pub env: Vec<String>,
    /// The dev profile's readiness address, shown read-only.
    pub ready: Option<String>,
}

/// What reading the file found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Loaded {
    Missing,
    Found(ProjectFiles),
    /// The file exists but isn't valid JSON, so the page refuses to edit it.
    Broken(String),
}

fn read_value(root: &Path) -> Result<Option<Value>, String> {
    match std::fs::read_to_string(root.join(CONFIG_REL)) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .map(Some)
            .map_err(|error| format!("{CONFIG_REL} isn't valid JSON: {error}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(crate::i18n::translate_fmt("settings.project_config.couldn-t-read-config-rel-error", "Couldn't read {CONFIG_REL}: {error}", &[("CONFIG_REL", CONFIG_REL.to_string().as_str()), ("error", error.to_string().as_str())])),
    }
}

/// How a step reads on one line of an editor.
fn step_line(step: &Value) -> Option<String> {
    if let Some(shell) = step.get("shell").and_then(Value::as_str) {
        return Some(shell.to_string());
    }
    let run = step.get("run")?.as_array()?;
    let parts: Vec<&str> = run.iter().filter_map(Value::as_str).collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

fn lines_of(steps: Option<&Value>) -> String {
    steps
        .and_then(Value::as_array)
        .map(|steps| {
            steps
                .iter()
                .filter_map(step_line)
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

pub fn load(root: &Path) -> Loaded {
    let value = match read_value(root) {
        Ok(Some(value)) => value,
        Ok(None) => return Loaded::Missing,
        Err(error) => return Loaded::Broken(error),
    };
    let dev = value
        .get("launch")
        .and_then(|launch| launch.get(DEV_PROFILE));
    let ready = dev
        .and_then(|profile| profile.get("ready"))
        .and_then(|ready| {
            ready
                .get("url")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| {
                    ready
                        .get("port")
                        .and_then(Value::as_u64)
                        .map(|port| format!("port {port}"))
                })
        });
    let copy = value
        .get("copy")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| {
                    let to = entry.get("to")?.as_str()?.to_string();
                    let (from, example) = match entry.get("from").and_then(Value::as_str) {
                        Some(from) => (from, false),
                        None => (entry.get("from_example")?.as_str()?, true),
                    };
                    Some(CopyRow {
                        from: from.to_string(),
                        to,
                        example,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let env = value
        .get("env_required")
        .and_then(Value::as_array)
        .map(|names| {
            names
                .iter()
                .filter_map(|n| n.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    Loaded::Found(ProjectFiles {
        setup: lines_of(value.get("init")),
        dev: lines_of(dev.and_then(|profile| profile.get("steps"))),
        cleanup: lines_of(value.get("cleanup")),
        copy,
        env,
        ready,
    })
}

/// The non-empty trimmed lines of an editor.
fn command_lines(text: &str) -> Vec<&str> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect()
}

/// The steps for `text`: a line that still matches an existing step keeps
/// that step whole (its `cwd`, `env`, `run` form…); new lines become shell
/// steps.
fn steps_for(text: &str, existing: Option<&Value>) -> Vec<Value> {
    let old: Vec<&Value> = existing
        .and_then(Value::as_array)
        .map(|steps| steps.iter().collect())
        .unwrap_or_default();
    let mut used = vec![false; old.len()];
    command_lines(text)
        .into_iter()
        .map(|line| {
            let hit = old
                .iter()
                .enumerate()
                .find(|(index, step)| !used[*index] && step_line(step).as_deref() == Some(line));
            match hit {
                Some((index, step)) => {
                    used[index] = true;
                    (*step).clone()
                }
                None => json!({ "shell": line }),
            }
        })
        .collect()
}

/// Apply `files` to a copy of the file's JSON (or a fresh one).
fn apply(existing: Option<Value>, files: &ProjectFiles) -> Value {
    let mut root = match existing {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    };
    root.entry("version").or_insert_with(|| json!(VERSION));
    let init = steps_for(&files.setup, root.get("init"));
    root.insert("init".into(), Value::Array(init));
    let cleanup = steps_for(&files.cleanup, root.get("cleanup"));
    root.insert("cleanup".into(), Value::Array(cleanup));

    let launch = root
        .entry("launch")
        .and_modify(|launch| {
            if !launch.is_object() {
                *launch = json!({});
            }
        })
        .or_insert_with(|| json!({}));
    if let Some(launch) = launch.as_object_mut() {
        if command_lines(&files.dev).is_empty() {
            launch.remove(DEV_PROFILE);
        } else {
            let old = launch.get(DEV_PROFILE).cloned();
            let steps = steps_for(
                &files.dev,
                old.as_ref().and_then(|profile| profile.get("steps")),
            );
            let mut profile = match old {
                Some(Value::Object(map)) => map,
                _ => Map::new(),
            };
            profile.insert("steps".into(), Value::Array(steps));
            launch.insert(DEV_PROFILE.into(), Value::Object(profile));
        }
    }

    let old_copy: Vec<Value> = root
        .get("copy")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let copy: Vec<Value> = files
        .copy
        .iter()
        .map(|row| {
            let key = if row.example { "from_example" } else { "from" };
            old_copy
                .iter()
                .find(|entry| {
                    entry.get(key).and_then(Value::as_str) == Some(row.from.as_str())
                        && entry.get("to").and_then(Value::as_str) == Some(row.to.as_str())
                })
                .cloned()
                .unwrap_or_else(|| json!({ key: row.from, "to": row.to }))
        })
        .collect();
    root.insert("copy".into(), Value::Array(copy));
    root.insert("env_required".into(), json!(files.env));
    Value::Object(root)
}

/// Write `files` into `.dragent/workspace.json`, or say what is wrong with
/// the result (the JSON path first, as the CLI reports it).
pub fn save(root: &Path, files: &ProjectFiles) -> Result<(), Vec<String>> {
    let existing = read_value(root).map_err(|error| vec![error])?;
    let value = apply(existing, files);
    let config: WorkspaceConfig =
        serde_json::from_value(value.clone()).map_err(|error| vec![format!("(root): {error}")])?;
    config.validate().map_err(|error| vec![error.to_string()])?;
    let path = root.join(CONFIG_REL);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| vec![crate::i18n::translate_fmt("settings.project_config.couldn-t-create-error", "Couldn't create {value}: {error}", &[("error", error.to_string().as_str()), ("value", &(parent.display()).to_string())])])?;
    }
    let mut text = serde_json::to_string_pretty(&value).map_err(|error| vec![error.to_string()])?;
    text.push('\n');
    std::fs::write(&path, text)
        .map_err(|error| vec![crate::i18n::translate_fmt("settings.project_config.couldn-t-write-config-rel-error", "Couldn't write {CONFIG_REL}: {error}", &[("CONFIG_REL", CONFIG_REL.to_string().as_str()), ("error", error.to_string().as_str())])])
}

/// Start the file empty, so the editors have something to write into.
pub fn create_file(root: &Path) -> Result<(), String> {
    if root.join(CONFIG_REL).exists() {
        return Ok(());
    }
    save(root, &ProjectFiles::default()).map_err(|errors| errors.join("; "))
}

/// Whether a local override file sits beside the shared one.
pub fn has_local_override(root: &Path) -> bool {
    root.join(LOCAL_REL).exists()
}

// ── Named project actions (saved to the local override) ──────────────

/// The merged actions for `root` (shared file, local override merged
/// by id), as the sidebar and the editor show them.
pub fn merged_actions(root: &Path) -> Vec<dragent_workspace_setup::ProjectAction> {
    dragent_workspace_setup::config::load_merged(root)
        .ok()
        .flatten()
        .map(|config| config.actions)
        .unwrap_or_default()
}

/// A slug usable as a new action's id, derived from its name:
/// lowercased, runs of other characters collapsed to `-`, suffixed
/// `-2`, `-3`, … until unused among `existing`.
pub fn action_id_for_name(
    name: &str,
    existing: &[dragent_workspace_setup::ProjectAction],
) -> String {
    let mut slug = String::new();
    let mut last_dash = true; // trims leading separators
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            slug.push('-');
            last_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        slug = "action".to_string();
    }
    let base = slug.clone();
    let mut candidate = base.clone();
    let mut suffix = 2;
    while existing.iter().any(|action| action.id == candidate) {
        candidate = format!("{base}-{suffix}");
        suffix += 1;
    }
    candidate
}

fn read_local_value(root: &Path) -> Result<Value, String> {
    match std::fs::read_to_string(root.join(LOCAL_REL)) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .map_err(|error| format!("{LOCAL_REL} isn't valid JSON: {error}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(json!({ "version": VERSION }))
        }
        Err(error) => Err(crate::i18n::translate_fmt("settings.project_config.couldn-t-read-local-rel-error", "Couldn't read {LOCAL_REL}: {error}", &[("LOCAL_REL", LOCAL_REL.to_string().as_str()), ("error", error.to_string().as_str())])),
    }
}

fn write_local_value(root: &Path, value: &Value) -> Result<(), String> {
    let path = root.join(LOCAL_REL);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| crate::i18n::translate_fmt("settings.project_config.couldn-t-create-error", "Couldn't create {value}: {error}", &[("error", error.to_string().as_str()), ("value", &(parent.display()).to_string())]))?;
    }
    let mut text = serde_json::to_string_pretty(value).map_err(|error| error.to_string())?;
    text.push('\n');
    let part = path.with_extension("json.part");
    std::fs::write(&part, text).map_err(|error| crate::i18n::translate_fmt("settings.project_config.couldn-t-write-local-rel-error", "Couldn't write {LOCAL_REL}: {error}", &[("LOCAL_REL", LOCAL_REL.to_string().as_str()), ("error", error.to_string().as_str())]))?;
    std::fs::rename(&part, &path).map_err(|error| crate::i18n::translate_fmt("settings.project_config.couldn-t-write-local-rel-error", "Couldn't write {LOCAL_REL}: {error}", &[("LOCAL_REL", LOCAL_REL.to_string().as_str()), ("error", error.to_string().as_str())]))
}

/// Upsert one JSON action into the local value's `actions` array by id.
fn upsert_json_action(value: &mut Value, action: &dragent_workspace_setup::ProjectAction) {
    let json = serde_json::to_value(action).unwrap_or(Value::Null);
    let obj = value.as_object_mut().expect("local config root");
    obj.entry("version").or_insert_with(|| json!(VERSION));
    let actions = obj
        .entry("actions")
        .or_insert_with(|| Value::Array(Vec::new()));
    if !actions.is_array() {
        *actions = Value::Array(Vec::new());
    }
    if let Some(list) = actions.as_array_mut() {
        match list
            .iter_mut()
            .find(|entry| entry.get("id").and_then(Value::as_str) == Some(action.id.as_str()))
        {
            Some(slot) => *slot = json,
            None => list.push(json),
        }
    }
}

/// Save `action` into `.dragent/workspace.local.json` (the per-user
/// override; shared actions stay in the shared file). Claiming
/// `run_on_create`/`run_on_settle` releases the other claimants':
/// their updated entries are written alongside, so the merged view
/// keeps exactly one claimant per slot. Other keys/files are
/// preserved (the local file is edited as JSON, never re-serialised
/// from the typed config).
pub fn save_local_action(
    root: &Path,
    action: &dragent_workspace_setup::ProjectAction,
) -> Result<(), String> {
    use dragent_workspace_setup::ProjectAction;
    let before: Vec<ProjectAction> = merged_actions(root);
    let mut merged_after = dragent_workspace_setup::WorkspaceConfig {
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
        actions: before.clone(),
    };
    merged_after.upsert_action(action.clone());
    merged_after.validate().map_err(|error| error.to_string())?;

    let mut value = read_local_value(root)?;
    if !value.is_object() {
        value = json!({ "version": VERSION });
    }
    upsert_json_action(&mut value, action);
    // Claim release: write any other action whose claim flags changed.
    for after in &merged_after.actions {
        if let Some(old) = before.iter().find(|old| old.id == after.id) {
            if (old.run_on_create, old.wait_for_create, old.run_on_settle)
                != (
                    after.run_on_create,
                    after.wait_for_create,
                    after.run_on_settle,
                )
            {
                upsert_json_action(&mut value, after);
            }
        }
    }
    write_local_value(root, &value)
}

/// Delete the action `id`: when it comes from the shared file, write
/// a `"removed": true` marker into the local override; when it exists
/// only locally, drop its local entry.
pub fn delete_local_action(root: &Path, id: &str) -> Result<(), String> {
    let shared_ids: Vec<String> = match std::fs::read_to_string(root.join(CONFIG_REL)) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|value| value.get("actions")?.as_array().cloned())
            .map(|list| {
                list.iter()
                    .filter_map(|entry| entry.get("id").and_then(Value::as_str).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    let mut value = read_local_value(root)?;
    if !value.is_object() {
        value = json!({ "version": VERSION });
    }
    if shared_ids.iter().any(|shared| shared == id) {
        upsert_json_action(
            &mut value,
            &dragent_workspace_setup::ProjectAction::removal(id),
        );
    } else if let Some(list) = value.get_mut("actions").and_then(Value::as_array_mut) {
        list.retain(|entry| entry.get("id").and_then(Value::as_str) != Some(id));
    }
    write_local_value(root, &value)
}

/// Whether `name` is a usable environment variable name.
pub fn valid_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Whether `path` stays inside the repository (relative, no `..`).
pub fn valid_repo_path(path: &str) -> bool {
    let path = path.trim();
    !path.is_empty()
        && !path.starts_with('/')
        && !path.starts_with('~')
        && !path.contains(':')
        && !path.split(['/', '\\']).any(|part| part == "..")
}

/// The colour saved for `root`, as the page's swatches store it
/// (`#rrggbb`).
/// Project initials sit on one of these, picked by name, so a project
/// keeps its colour everywhere it shows (Settings, the sidebar, menus)
/// and projects that share an initial still tell apart.
const AVATAR_COLORS: [warpui::color::ColorU; 6] = [
    warpui::color::ColorU {
        r: 0x60,
        g: 0xa5,
        b: 0xfa,
        a: 0xff,
    },
    warpui::color::ColorU {
        r: 0xa7,
        g: 0x8b,
        b: 0xfa,
        a: 0xff,
    },
    warpui::color::ColorU {
        r: 0x34,
        g: 0xd3,
        b: 0x99,
        a: 0xff,
    },
    warpui::color::ColorU {
        r: 0xfb,
        g: 0xbf,
        b: 0x24,
        a: 0xff,
    },
    warpui::color::ColorU {
        r: 0xf4,
        g: 0x72,
        b: 0xb6,
        a: 0xff,
    },
    warpui::color::ColorU {
        r: 0x22,
        g: 0xd3,
        b: 0xee,
        a: 0xff,
    },
];

/// The initial's colour for a project named `name`.
pub fn avatar_color(name: &str) -> warpui::color::ColorU {
    let hash = name.bytes().fold(0usize, |hash, byte| {
        hash.wrapping_mul(31).wrapping_add(byte as usize)
    });
    AVATAR_COLORS[hash % AVATAR_COLORS.len()]
}

/// The tint a project's badge wears: the colour chosen for it in its
/// settings; else, when it shows its initial (no picture), its name's
/// avatar colour.
pub fn badge_tint(root: &Path, name: &str, has_picture: bool) -> Option<warpui::color::ColorU> {
    project_color(root).or_else(|| (!has_picture).then(|| avatar_color(name)))
}

pub fn project_color(root: &Path) -> Option<warpui::color::ColorU> {
    let stored = super::RepoSettingsStore::get(root)?.color?;
    parse_color(&stored)
}

pub fn parse_color(hex: &str) -> Option<warpui::color::ColorU> {
    let hex = hex.trim().strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let channel = |range: std::ops::Range<usize>| u8::from_str_radix(hex.get(range)?, 16).ok();
    Some(warpui::color::ColorU::new(
        channel(0..2)?,
        channel(2..4)?,
        channel(4..6)?,
        0xff,
    ))
}

// ── field checks (None = fine) ───────────────────────────────────────────────

pub fn check_display_name(value: &str) -> Option<String> {
    (value.trim().chars().count() > 60).then(|| crate::i18n::translate("settings.project_config.keep-the-name-under-60-characters", "Keep the name under 60 characters.").to_string())
}

pub fn check_base_ref(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    if value.chars().any(char::is_whitespace) {
        return Some(crate::i18n::translate("settings.project_config.a-branch-name-can-t-contain-spaces", "A branch name can't contain spaces.").into());
    }
    if value.starts_with('-')
        || value.contains("..")
        || value.ends_with('/')
        || value.ends_with(".lock")
    {
        return Some(crate::i18n::translate("settings.project_config.that-isn-t-a-valid-branch-name", "That isn't a valid branch name.").into());
    }
    None
}

pub fn check_base_path(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let absolute = value.starts_with('/')
        || value.starts_with('~')
        || value.starts_with("\\\\")
        || value.chars().nth(1) == Some(':');
    (!absolute).then(|| crate::i18n::translate("settings.project_config.use-a-full-path-like-worktrees", "Use a full path, like ~/worktrees.").to_string())
}

pub fn check_identity(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let ok = value.rsplit_once('<').is_some_and(|(name, email)| {
        !name.trim().is_empty() && email.trim_end().ends_with('>') && email.contains('@')
    });
    (!ok).then(|| crate::i18n::translate("settings.project_config.use-the-form-name-email-example-com", "Use the form Name <email@example.com>.").to_string())
}

/// A problem with a chosen project icon path, if any: it must stay
/// inside the project and name a usable picture.
pub fn check_icon_path(root: &Path, value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    if !valid_repo_path(value) {
        return Some(crate::i18n::translate("settings.project_config.use-a-path-inside-this-project-like-assets-icon", "Use a path inside this project, like assets/icon.png.").into());
    }
    match crate::workspace::project_icons::user_icon(root, value) {
        Some(_) => None,
        None => Some(crate::i18n::translate("settings.project_config.no-usable-png-jpg-or-svg-image-at-that-path", "No usable PNG, JPG or SVG image at that path.").into()),
    }
}

pub fn check_dev_command(value: &str) -> Option<String> {
    value
        .contains('\n')
        .then(|| crate::i18n::translate("settings.project_config.use-one-line-put-several-commands-in-the-dev-edi", "Use one line. Put several commands in the Dev editor.").to_string())
}

// ── linked repository ────────────────────────────────────────────────────────

/// The `origin` remote of the checkout at `root`, read from `.git/config`
/// (no process is started: the page asks for every project at once).
pub fn origin_url(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(root.join(".git").join("config")).ok()?;
    let mut in_origin = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_origin = line.replace(' ', "") == "[remote\"origin\"]";
        } else if in_origin {
            if let Some(url) = line.strip_prefix("url") {
                let url = url.trim_start().strip_prefix('=')?.trim();
                return (!url.is_empty()).then(|| url.to_string());
            }
        }
    }
    None
}

/// `owner/name` and the page's address for a GitHub remote.
pub fn github_repo(remote: &str) -> Option<(String, String)> {
    let rest = remote
        .strip_prefix("git@github.com:")
        .or_else(|| remote.strip_prefix("ssh://git@github.com/"))
        .or_else(|| remote.strip_prefix("https://github.com/"))
        .or_else(|| remote.strip_prefix("http://github.com/"))?;
    let rest = rest.trim_end_matches('/').trim_end_matches(".git");
    let mut parts = rest.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    (parts.next().is_none() && !owner.is_empty() && !name.is_empty()).then(|| {
        (
            format!("{owner}/{name}"),
            format!("https://github.com/{owner}/{name}"),
        )
    })
}

/// Link each of `paths` (relative to the main checkout) into a new worktree
/// when it exists there and the worktree doesn't have it yet. Returns how
/// many were linked.
pub fn link_shared_paths(main: &Path, worktree: &Path, paths: &[String]) -> usize {
    let mut linked = 0;
    for relative in paths {
        let relative = relative.trim();
        if !valid_repo_path(relative) {
            continue;
        }
        let (source, target) = (main.join(relative), worktree.join(relative));
        if !source.exists() || target.symlink_metadata().is_ok() {
            continue;
        }
        if let Some(parent) = target.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&source, &target).is_ok();
        #[cfg(windows)]
        let made = if source.is_dir() {
            std::os::windows::fs::symlink_dir(&source, &target).is_ok()
        } else {
            std::os::windows::fs::symlink_file(&source, &target).is_ok()
        };
        #[cfg(not(any(unix, windows)))]
        let made = false;
        if made {
            linked += 1;
        }
    }
    linked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "dragent-project-config-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn missing_file_is_reported() {
        let dir = temp("missing");
        assert_eq!(load(&dir), Loaded::Missing);
    }

    #[test]
    fn saving_keeps_keys_and_steps_the_page_does_not_know() {
        let dir = temp("roundtrip");
        std::fs::create_dir_all(dir.join(".dragent")).unwrap();
        std::fs::write(
            dir.join(CONFIG_REL),
            r#"{"version":1,"future":{"keep":true},
                "init":[{"run":["npm","ci"],"cwd":"web"},{"shell":"make seed"}],
                "launch":{"dev":{"steps":[{"shell":"npm run dev"}],"ready":{"port":3000}},"docs":{"steps":[{"shell":"mkdocs serve"}]}},
                "cleanup":[],"env_required":[],"copy":[]}"#,
        )
        .unwrap();
        let Loaded::Found(mut files) = load(&dir) else {
            panic!("not found")
        };
        assert_eq!(files.setup, "npm ci\nmake seed");
        assert_eq!(files.ready.as_deref(), Some("port 3000"));
        files.setup.push_str("\nnpm run build");
        files.env.push("API_KEY".into());
        files.copy.push(CopyRow {
            from: ".env.example".into(),
            to: ".env".into(),
            example: true,
        });
        save(&dir, &files).unwrap();

        let value: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join(CONFIG_REL)).unwrap()).unwrap();
        assert_eq!(value["future"]["keep"], json!(true));
        assert_eq!(
            value["init"][0]["cwd"],
            json!("web"),
            "the matching step stays whole"
        );
        assert_eq!(value["init"][0]["run"], json!(["npm", "ci"]));
        assert_eq!(value["init"][2]["shell"], json!("npm run build"));
        assert_eq!(value["launch"]["dev"]["ready"]["port"], json!(3000));
        assert!(value["launch"]["docs"].is_object(), "other profiles stay");
        assert_eq!(value["env_required"], json!(["API_KEY"]));
        assert_eq!(
            value["copy"][0],
            json!({"from_example": ".env.example", "to": ".env"})
        );
    }

    #[test]
    fn emptying_dev_drops_only_the_dev_profile() {
        let dir = temp("dev");
        std::fs::create_dir_all(dir.join(".dragent")).unwrap();
        std::fs::write(
            dir.join(CONFIG_REL),
            r#"{"version":1,"launch":{"dev":{"steps":[{"shell":"x"}]},"other":{"steps":[{"shell":"y"}]}}}"#,
        )
        .unwrap();
        let Loaded::Found(mut files) = load(&dir) else {
            panic!()
        };
        files.dev.clear();
        save(&dir, &files).unwrap();
        let value: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join(CONFIG_REL)).unwrap()).unwrap();
        assert!(value["launch"].get("dev").is_none());
        assert!(value["launch"]["other"].is_object());
    }

    #[test]
    fn invalid_content_is_refused_with_its_path() {
        let dir = temp("invalid");
        create_file(&dir).unwrap();
        let Loaded::Found(mut files) = load(&dir) else {
            panic!()
        };
        files.copy.push(CopyRow {
            from: "a".into(),
            to: "../escape".into(),
            example: false,
        });
        let errors = save(&dir, &files).unwrap_err();
        assert!(errors[0].starts_with("copy[0]"), "{errors:?}");
        let Loaded::Found(after) = load(&dir) else {
            panic!()
        };
        assert!(after.copy.is_empty(), "nothing is written when invalid");
    }

    #[test]
    fn a_broken_file_is_not_overwritten() {
        let dir = temp("broken");
        std::fs::create_dir_all(dir.join(".dragent")).unwrap();
        std::fs::write(dir.join(CONFIG_REL), "{ nope").unwrap();
        assert!(matches!(load(&dir), Loaded::Broken(_)));
        assert!(save(&dir, &ProjectFiles::default()).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.join(CONFIG_REL)).unwrap(),
            "{ nope"
        );
    }

    #[test]
    fn field_checks() {
        assert!(check_base_ref("feature x").is_some());
        assert!(check_base_ref("main").is_none());
        assert!(check_base_path("worktrees").is_some());
        assert!(check_base_path("~/worktrees").is_none());
        assert!(check_identity("Ada").is_some());
        assert!(check_identity("Ada <ada@example.com>").is_none());
        assert!(valid_env_name("API_KEY") && !valid_env_name("1KEY") && !valid_env_name("A-B"));
        assert!(
            valid_repo_path("node_modules") && !valid_repo_path("../x") && !valid_repo_path("/etc")
        );
    }

    #[test]
    fn remotes_are_read_and_parsed() {
        let dir = temp("remote");
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(
            dir.join(".git/config"),
            "[core]\n\tbare = false\n[remote \"origin\"]\n\turl = git@github.com:ada/engine.git\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n",
        )
        .unwrap();
        let url = origin_url(&dir).unwrap();
        assert_eq!(
            github_repo(&url),
            Some(("ada/engine".into(), "https://github.com/ada/engine".into()))
        );
        assert_eq!(github_repo("https://gitlab.com/a/b"), None);
    }

    #[test]
    fn saving_an_action_releases_the_other_create_claim() {
        let dir = temp("actions");
        std::fs::create_dir_all(dir.join(".dragent")).unwrap();
        std::fs::write(
            dir.join(CONFIG_REL),
            r#"{"version":1,"actions":[{"id":"boot","name":"Boot","command":"make boot","run_on_create":true,"wait_for_create":true}]}"#,
        )
        .unwrap();
        let next = dragent_workspace_setup::ProjectAction {
            id: "setup-app".into(),
            name: crate::i18n::translate("settings.project_config.set-up-app", "Set up app").into(),
            command: "make setup".into(),
            icon: "build".into(),
            run_on_create: true,
            ..Default::default()
        };
        save_local_action(&dir, &next).unwrap();
        let merged = merged_actions(&dir);
        let boot = merged.iter().find(|a| a.id == "boot").unwrap();
        assert!(
            !boot.run_on_create && !boot.wait_for_create,
            "shared claimant released: {boot:?}"
        );
        assert!(
            merged
                .iter()
                .find(|a| a.id == "setup-app")
                .unwrap()
                .run_on_create
        );
        // The shared file is untouched; the local one carries both entries.
        let local: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join(LOCAL_REL)).unwrap()).unwrap();
        assert_eq!(local["actions"].as_array().unwrap().len(), 2);

        // Deleting the shared action writes a removal marker locally.
        delete_local_action(&dir, "boot").unwrap();
        let merged = merged_actions(&dir);
        assert!(!merged.iter().any(|a| a.id == "boot"));
        assert!(merged.iter().any(|a| a.id == "setup-app"));
        let local: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join(LOCAL_REL)).unwrap()).unwrap();
        assert!(local["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["id"] == "boot" && e["removed"] == json!(true)));

        // Deleting a local-only action simply drops its entry.
        delete_local_action(&dir, "setup-app").unwrap();
        assert!(merged_actions(&dir).is_empty());
        assert_eq!(action_id_for_name("Set up app!", &[]), "set-up-app");
        assert_eq!(action_id_for_name("!!!", &[]), "action");
    }

    #[cfg(unix)]
    #[test]
    fn shared_paths_are_linked_once() {
        let main = temp("main");
        let tree = temp("tree");
        std::fs::create_dir_all(main.join("node_modules")).unwrap();
        let paths = vec![
            "node_modules".to_string(),
            "absent".to_string(),
            "../x".to_string(),
        ];
        assert_eq!(link_shared_paths(&main, &tree, &paths), 1);
        assert!(tree
            .join("node_modules")
            .symlink_metadata()
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(link_shared_paths(&main, &tree, &paths), 0);
    }
}
