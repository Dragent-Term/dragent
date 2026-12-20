//! Per-workspace environment lifecycle recipes.
//!
//! A project may declare `environment_recipes` in `.dragent/workspace.json`:
//! shell commands (`create`, `suspend`, `resume`, `destroy`) that run on the
//! machine hosting the workspace around its lifecycle. Dragent provisions no
//! VMs, so a recipe is honestly a lifecycle-command layer on top of the
//! local worktree: `create` runs after the worktree materializes, `destroy`
//! runs before it is removed, and `suspend`/`resume` map to the archive /
//! restore points where they exist (there is currently no workspace archive
//! flow separate from delete, so suspend/resume are executable through
//! [`run_recipe_mode`] but not yet wired to a UI action).
//!
//! Environment model (deliberate choice): the child starts from a **cleared**
//! environment containing only a safe base allowlist (`PATH`, `HOME`, ...,
//! see [`BASE_ENV_NAMES`]), the `DRAGENT_ROOT_PATH` /
//! `DRAGENT_WORKSPACE_PATH` / `DRAGENT_WORKSPACE_NAME` variables, and the
//! variables named in the recipe's `pass_env` allowlist, copied from the
//! process environment. `pass_env` names live in config; values never do.
//! Omitting `pass_env` therefore inherits nothing beyond the base set —
//! this is the allowlist model, not full inheritance.
//!
//! Execution choice: recipes run on the background runner (`run_step` with
//! its timeout/process-group enforcement and a registry record), not in a
//! visible terminal, because a terminal cannot enforce a timeout or report
//! an exit status back to the workspace lifecycle. [`visible_script`] builds
//! the equivalent visible-terminal script for manual runs. Recipe failures
//! are recorded and surface as workspace warnings; they never block
//! workspace creation or deletion (creation/deletion proceed).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::config::{ConfigError, Step, DEFAULT_TIMEOUT_SECS};
use crate::run::StepResult;

/// Variables every recipe child inherits, when present in the process env.
pub const BASE_ENV_NAMES: &[&str] = &[
    "PATH", "HOME", "SHELL", "TERM", "TMPDIR", "TMP", "TEMP", "USER", "LOGNAME", "LANG", "LC_ALL",
    "LC_CTYPE", "TZ",
];

#[cfg(windows)]
pub const BASE_ENV_NAMES_WINDOWS: &[&str] =
    &["PATH", "SYSTEMROOT", "WINDIR", "TEMP", "TMP", "USERPROFILE"];

/// The four lifecycle modes a recipe can phase into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecipeMode {
    Create,
    Suspend,
    Resume,
    Destroy,
}

impl RecipeMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            RecipeMode::Create => "create",
            RecipeMode::Suspend => "suspend",
            RecipeMode::Resume => "resume",
            RecipeMode::Destroy => "destroy",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "create" => Some(RecipeMode::Create),
            "suspend" => Some(RecipeMode::Suspend),
            "resume" => Some(RecipeMode::Resume),
            "destroy" => Some(RecipeMode::Destroy),
            _ => None,
        }
    }
}

/// Per-mode timeout bounds: 1 second to 24 hours, like a setup step.
pub const MIN_TIMEOUT_SECS: u64 = 1;
pub const MAX_TIMEOUT_SECS: u64 = 86_400;

/// `timeout_secs`: either one number for every mode, or a per-mode map
/// (`{"create": 600, "destroy": 60}`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RecipeTimeout {
    Seconds(u64),
    ByMode(BTreeMap<String, u64>),
}

impl RecipeTimeout {
    pub fn for_mode(&self, mode: RecipeMode) -> Option<u64> {
        match self {
            RecipeTimeout::Seconds(secs) => Some(*secs),
            RecipeTimeout::ByMode(map) => map.get(mode.as_str()).copied(),
        }
    }

    fn validate(&self, path: &str) -> Result<(), ConfigError> {
        let check = |secs: u64, at: String| -> Result<(), ConfigError> {
            if !(MIN_TIMEOUT_SECS..=MAX_TIMEOUT_SECS).contains(&secs) {
                return Err(ConfigError::at(
                    at,
                    format!("timeout must be {MIN_TIMEOUT_SECS} to {MAX_TIMEOUT_SECS} seconds"),
                ));
            }
            Ok(())
        };
        match self {
            RecipeTimeout::Seconds(secs) => check(*secs, format!("{path}.timeout_secs")),
            RecipeTimeout::ByMode(map) => {
                if map.is_empty() {
                    return Err(ConfigError::at(
                        format!("{path}.timeout_secs"),
                        "timeout map must name at least one mode",
                    ));
                }
                for (mode, secs) in map {
                    if RecipeMode::parse(mode).is_none() {
                        return Err(ConfigError::at(
                            format!("{path}.timeout_secs.{mode}"),
                            format!("unknown mode \"{mode}\" (create, suspend, resume, destroy)"),
                        ));
                    }
                    check(*secs, format!("{path}.timeout_secs.{mode}"))?;
                }
                Ok(())
            }
        }
    }
}

/// One environment lifecycle recipe. Commands are shell strings run through
/// `sh -c` (PowerShell on Windows), in the workspace root.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvironmentRecipe {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub create: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suspend: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destroy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<RecipeTimeout>,
    /// Variable NAMES to copy from the process environment (never values).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pass_env: Vec<String>,
    /// How the checkout is obtained/provisioned (e.g. `worktree`, `clone`,
    /// `existing`). Validated and carried through; this build's local runner
    /// does not provision checkouts itself, so the value is informational.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkout_mode: Option<String>,
}

fn valid_recipe_id(id: &str) -> bool {
    // Lowercase letters, digits, '.', '_', '-' — ≤64 chars, and not a pure
    // dot-name (which would read as a path).
    !id.is_empty()
        && id.len() <= 64
        && id != "."
        && id != ".."
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

pub fn valid_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => {
            (first.is_ascii_alphabetic() || first == '_')
                && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        }
        None => false,
    }
}

impl EnvironmentRecipe {
    pub fn validate(&self, path: &str) -> Result<(), ConfigError> {
        if !valid_recipe_id(&self.id) {
            return Err(ConfigError::at(
                format!("{path}.id"),
                "id must be 1-64 chars of lowercase letters, digits, '.', '_' or '-'",
            ));
        }
        if self.name.trim().is_empty() {
            return Err(ConfigError::at(
                format!("{path}.name"),
                "name must not be empty",
            ));
        }
        let fields = [
            ("create", Some(&self.create)),
            ("suspend", self.suspend.as_ref()),
            ("resume", self.resume.as_ref()),
            ("destroy", self.destroy.as_ref()),
        ];
        for (field, value) in fields {
            match (field, value) {
                ("create", Some(command)) if command.trim().is_empty() => {
                    return Err(ConfigError::at(
                        format!("{path}.create"),
                        "create must not be empty",
                    ));
                }
                (_, Some(command)) if command.trim().is_empty() => {
                    return Err(ConfigError::at(
                        format!("{path}.{field}"),
                        format!("{field} must not be empty (omit it for no command)"),
                    ));
                }
                _ => {}
            }
        }
        if let Some(timeout) = &self.timeout_secs {
            timeout.validate(path)?;
        }
        let mut seen = BTreeSet::new();
        for (index, name) in self.pass_env.iter().enumerate() {
            if !valid_env_name(name) {
                return Err(ConfigError::at(
                    format!("{path}.pass_env[{index}]"),
                    format!(
                        "bad variable name \"{name}\" (names only; values stay in the environment)"
                    ),
                ));
            }
            if !seen.insert(name.clone()) {
                return Err(ConfigError::at(
                    format!("{path}.pass_env[{index}]"),
                    format!("duplicate pass_env name \"{name}\""),
                ));
            }
        }
        if let Some(mode) = &self.checkout_mode {
            let ok = !mode.is_empty()
                && mode.len() <= 32
                && mode.chars().all(|c| {
                    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-')
                });
            if !ok {
                return Err(ConfigError::at(
                    format!("{path}.checkout_mode"),
                    "checkout_mode must be 1-32 chars of lowercase letters, digits, '_' or '-'",
                ));
            }
        }
        Ok(())
    }

    pub fn command_for(&self, mode: RecipeMode) -> Option<&str> {
        match mode {
            RecipeMode::Create => Some(self.create.as_str()),
            RecipeMode::Suspend => self.suspend.as_deref(),
            RecipeMode::Resume => self.resume.as_deref(),
            RecipeMode::Destroy => self.destroy.as_deref(),
        }
    }

    pub fn timeout_for(&self, mode: RecipeMode) -> u64 {
        self.timeout_secs
            .as_ref()
            .and_then(|timeout| timeout.for_mode(mode))
            .unwrap_or(DEFAULT_TIMEOUT_SECS)
    }

    pub fn step_for(&self, mode: RecipeMode) -> Option<Step> {
        self.command_for(mode).map(|command| Step {
            run: None,
            shell: Some(command.to_string()),
            cwd: None,
            platforms: None,
            timeout_secs: Some(self.timeout_for(mode)),
            env: None,
        })
    }
}

/// Validate the recipe list as a whole: each recipe, plus unique ids.
pub fn validate_recipes(recipes: &[EnvironmentRecipe], path: &str) -> Result<(), ConfigError> {
    let mut seen = BTreeSet::new();
    for (index, recipe) in recipes.iter().enumerate() {
        recipe.validate(&format!("{path}[{index}]"))?;
        if !seen.insert(recipe.id.clone()) {
            return Err(ConfigError::at(
                format!("{path}[{index}].id"),
                format!("duplicate environment recipe id \"{}\"", recipe.id),
            ));
        }
    }
    Ok(())
}

/// Pick the recipe for a workspace: the explicitly requested id when it
/// exists, else the config's `default_environment_recipe`, else the first
/// recipe. (There is no creation-time picker UI in this build; the default
/// is set in `.dragent/workspace.json`.) Returns `None` when none match.
pub fn select_recipe<'a>(
    recipes: &'a [EnvironmentRecipe],
    default_id: Option<&str>,
    requested_id: Option<&str>,
) -> Option<&'a EnvironmentRecipe> {
    if let Some(id) = requested_id {
        if let Some(recipe) = recipes.iter().find(|recipe| recipe.id == id) {
            return Some(recipe);
        }
        return None;
    }
    if let Some(id) = default_id {
        if let Some(recipe) = recipes.iter().find(|recipe| recipe.id == id) {
            return Some(recipe);
        }
    }
    recipes.first()
}

/// The safe base environment: base names present in the source environment.
pub fn base_env_from(lookup: &dyn Fn(&str) -> Option<String>) -> BTreeMap<String, String> {
    let mut names: Vec<&str> = BASE_ENV_NAMES.to_vec();
    #[cfg(windows)]
    names.extend(BASE_ENV_NAMES_WINDOWS.iter().copied());
    names.retain(|name| lookup(name).is_some());
    names
        .into_iter()
        .map(|name| (name.to_string(), lookup(name).expect("retained")))
        .collect()
}

/// Copied pass-through values for `pass_env` names present in the source.
/// Names not present are skipped (never injected empty).
pub fn filtered_pass_env_from(
    names: &[String],
    lookup: &dyn Fn(&str) -> Option<String>,
) -> BTreeMap<String, String> {
    names
        .iter()
        .filter_map(|name| lookup(name).map(|value| (name.clone(), value)))
        .collect()
}

/// The full scoped env for a recipe run: cleared base allowlist +
/// `pass_env` copies + the `DRAGENT_*` variables (which always win).
pub fn recipe_env_from(
    recipe: &EnvironmentRecipe,
    worktree: &Path,
    root_override: Option<&Path>,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> BTreeMap<String, String> {
    let mut env = base_env_from(lookup);
    env.extend(filtered_pass_env_from(&recipe.pass_env, lookup));
    env.extend(runtime_vars(worktree, root_override));
    env
}

fn runtime_vars(worktree: &Path, root_override: Option<&Path>) -> BTreeMap<String, String> {
    let root = root_override
        .map(Path::to_path_buf)
        .or_else(|| crate::paths::main_checkout_of(worktree))
        .unwrap_or_else(|| worktree.to_path_buf());
    let name = worktree
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    BTreeMap::from([
        (
            "DRAGENT_ROOT_PATH".to_string(),
            root.to_string_lossy().into_owned(),
        ),
        (
            "DRAGENT_WORKSPACE_PATH".to_string(),
            worktree.to_string_lossy().into_owned(),
        ),
        ("DRAGENT_WORKSPACE_NAME".to_string(), name),
    ])
}

/// One recorded recipe run, in `environments.json` under the state dir.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecipeRecord {
    pub recipe_id: String,
    pub mode: String,
    pub worktree: String,
    pub ok: bool,
    pub timed_out: bool,
    pub exit_code: Option<i32>,
    pub output_tail: String,
    pub at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_hash: Option<String>,
    /// True when the mode had no command configured (nothing ran).
    #[serde(default)]
    pub skipped_no_command: bool,
}

fn environments_file(state_dir: &Path) -> std::path::PathBuf {
    state_dir.join("environments.json")
}

fn record_key(worktree: &Path, recipe_id: &str, mode: RecipeMode) -> String {
    format!("{}|{}|{}", worktree.display(), recipe_id, mode.as_str())
}

/// Record one recipe run. Best-effort: recording never fails a lifecycle.
pub fn record_recipe(state_dir: &Path, record: &RecipeRecord) {
    let path = environments_file(state_dir);
    let mut map: BTreeMap<String, RecipeRecord> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let mode = RecipeMode::parse(&record.mode).unwrap_or(RecipeMode::Create);
    map.insert(
        record_key(Path::new(&record.worktree), &record.recipe_id, mode),
        record.clone(),
    );
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let part = path.with_extension("json.part");
    if let Ok(text) = serde_json::to_string_pretty(&map) {
        let _ = std::fs::write(&part, text);
        let _ = std::fs::rename(&part, &path);
    }
}

/// The last recorded run of `recipe_id`/`mode` for `worktree`. Read-only.
pub fn load_recipe_record(
    state_dir: &Path,
    worktree: &Path,
    recipe_id: &str,
    mode: RecipeMode,
) -> Option<RecipeRecord> {
    let path = environments_file(state_dir);
    let map: BTreeMap<String, RecipeRecord> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())?;
    map.get(&record_key(worktree, recipe_id, mode)).cloned()
}

/// Whether a mode has any command configured (for callers deciding the
/// gate: no command means there is nothing to run).
pub fn has_command(recipe: &EnvironmentRecipe, mode: RecipeMode) -> bool {
    recipe
        .command_for(mode)
        .is_some_and(|command| !command.trim().is_empty())
}

/// What one recipe lifecycle call produced.
#[derive(Clone, Debug)]
pub struct RecipeOutcome {
    pub recipe_id: String,
    pub mode: RecipeMode,
    /// `None` when nothing ran (mode not configured).
    pub result: Option<StepResult>,
    /// One-line human warning when the run failed or timed out.
    pub warning: Option<String>,
}

impl RecipeOutcome {
    pub fn ok(&self) -> bool {
        self.result.as_ref().is_some_and(|result| result.ok)
    }
    pub fn ran(&self) -> bool {
        self.result.is_some()
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

/// Run one lifecycle mode of `recipe` in `worktree` on the background runner
/// with a scoped (cleared + allowlisted) environment and the recipe's
/// per-mode timeout. Failures are returned as `warning` (and recorded when
/// `state_dir` is given); the caller decides to proceed regardless — this
/// function's contract is that lifecycle failures surface, never abort
/// workspace create/delete silently.
pub fn run_recipe_mode(
    recipe: &EnvironmentRecipe,
    mode: RecipeMode,
    worktree: &Path,
    root_override: Option<&Path>,
    state_dir: Option<&Path>,
    config_hash: Option<&str>,
) -> RecipeOutcome {
    let Some(step) = recipe.step_for(mode) else {
        if let Some(state_dir) = state_dir {
            record_recipe(
                state_dir,
                &RecipeRecord {
                    recipe_id: recipe.id.clone(),
                    mode: mode.as_str().to_string(),
                    worktree: worktree.display().to_string(),
                    ok: true,
                    timed_out: false,
                    exit_code: None,
                    output_tail: String::new(),
                    at_ms: now_ms(),
                    config_hash: config_hash.map(str::to_string),
                    skipped_no_command: true,
                },
            );
        }
        return RecipeOutcome {
            recipe_id: recipe.id.clone(),
            mode,
            result: None,
            warning: None,
        };
    };
    let env = recipe_env_from(recipe, worktree, root_override, &|name| {
        std::env::var(name).ok()
    });
    let result = crate::run::run_step_with_base_env(&step, 0, worktree, &env);
    let warning = if result.ok {
        None
    } else if result.timed_out {
        Some(format!(
            "Environment recipe \"{}\" {} timed out",
            recipe.name,
            mode.as_str()
        ))
    } else {
        Some(format!(
            "Environment recipe \"{}\" {} failed",
            recipe.name,
            mode.as_str()
        ))
    };
    if let Some(state_dir) = state_dir {
        record_recipe(
            state_dir,
            &RecipeRecord {
                recipe_id: recipe.id.clone(),
                mode: mode.as_str().to_string(),
                worktree: worktree.display().to_string(),
                ok: result.ok,
                timed_out: result.timed_out,
                exit_code: result.exit_code,
                output_tail: result.output_tail.clone(),
                at_ms: now_ms(),
                config_hash: config_hash.map(str::to_string),
                skipped_no_command: false,
            },
        );
    }
    RecipeOutcome {
        recipe_id: recipe.id.clone(),
        mode,
        result: Some(result),
        warning,
    }
}

fn sh_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// The recipe mode as one shell script for a visible terminal: `DRAGENT_*`
/// exports, then allowlisted pass-through values exported from the current
/// process environment (in memory only; never persisted), then the command.
/// Returns `None` when the mode has no command.
pub fn visible_script(
    recipe: &EnvironmentRecipe,
    mode: RecipeMode,
    worktree: &Path,
    root_override: Option<&Path>,
) -> Option<String> {
    let command = recipe.command_for(mode)?.trim();
    if command.is_empty() {
        return None;
    }
    let mut lines: Vec<String> = runtime_vars(worktree, root_override)
        .into_iter()
        .map(|(key, value)| format!("export {key}={}", sh_quote(&value)))
        .collect();
    for (key, value) in filtered_pass_env_from(&recipe.pass_env, &|name| std::env::var(name).ok()) {
        lines.push(format!("export {key}={}", sh_quote(&value)));
    }
    lines.push(format!("printf '\\n$ %s\\n' {}", sh_quote(command)));
    lines.push(command.to_string());
    Some(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn recipe() -> EnvironmentRecipe {
        EnvironmentRecipe {
            id: "local-dev".into(),
            name: "Local dev".into(),
            create: "make env".into(),
            suspend: Some("make pause".into()),
            resume: Some("make unpause".into()),
            destroy: Some("make env-clean".into()),
            timeout_secs: Some(RecipeTimeout::Seconds(120)),
            pass_env: vec!["MY_TOKEN".into(), "PATH".into()],
            checkout_mode: Some("worktree".into()),
        }
    }

    #[test]
    fn valid_recipe_passes() {
        recipe().validate("r[0]").unwrap();
        let by_mode = EnvironmentRecipe {
            timeout_secs: Some(RecipeTimeout::ByMode(BTreeMap::from([
                ("create".into(), 60),
                ("destroy".into(), 30),
            ]))),
            ..recipe()
        };
        by_mode.validate("r[0]").unwrap();
        assert_eq!(by_mode.timeout_for(RecipeMode::Create), 60);
        assert_eq!(by_mode.timeout_for(RecipeMode::Destroy), 30);
        assert_eq!(
            by_mode.timeout_for(RecipeMode::Suspend),
            DEFAULT_TIMEOUT_SECS
        );
    }

    #[test]
    fn schema_validation_names_bad_fields() {
        let mut bad = recipe();
        bad.id = "Bad ID".into();
        assert_eq!(
            bad.validate("environment_recipes[0]").unwrap_err().path,
            "environment_recipes[0].id"
        );

        let mut bad = recipe();
        bad.id = "x".repeat(65);
        assert!(bad.validate("r").is_err());

        let mut bad = recipe();
        bad.name = "  ".into();
        assert_eq!(bad.validate("r").unwrap_err().path, "r.name");

        let mut bad = recipe();
        bad.create = "  ".into();
        assert_eq!(bad.validate("r").unwrap_err().path, "r.create");

        let mut bad = recipe();
        bad.destroy = Some(" ".into());
        assert_eq!(bad.validate("r").unwrap_err().path, "r.destroy");

        let mut bad = recipe();
        bad.timeout_secs = Some(RecipeTimeout::Seconds(0));
        assert_eq!(bad.validate("r").unwrap_err().path, "r.timeout_secs");

        let mut bad = recipe();
        bad.timeout_secs = Some(RecipeTimeout::ByMode(BTreeMap::from([(
            "explode".into(),
            5,
        )])));
        assert_eq!(
            bad.validate("r").unwrap_err().path,
            "r.timeout_secs.explode"
        );

        let mut bad = recipe();
        bad.timeout_secs = Some(RecipeTimeout::ByMode(BTreeMap::new()));
        assert_eq!(bad.validate("r").unwrap_err().path, "r.timeout_secs");

        let mut bad = recipe();
        bad.pass_env = vec!["MY_TOKEN=secret".into()];
        assert_eq!(bad.validate("r").unwrap_err().path, "r.pass_env[0]");

        let mut bad = recipe();
        bad.pass_env = vec!["A".into(), "A".into()];
        assert!(bad.validate("r").is_err());

        let dup = vec![recipe(), recipe()];
        assert_eq!(
            validate_recipes(&dup, "environment_recipes")
                .unwrap_err()
                .path,
            "environment_recipes[1].id"
        );
    }

    #[test]
    fn timeout_parsing_accepts_number_and_map() {
        let parsed: EnvironmentRecipe =
            serde_json::from_str(r#"{"id":"a","name":"A","create":"x","timeout_secs":45}"#)
                .unwrap();
        assert_eq!(parsed.timeout_for(RecipeMode::Create), 45);
        assert_eq!(parsed.timeout_for(RecipeMode::Destroy), 45);
        let parsed: EnvironmentRecipe = serde_json::from_str(
            r#"{"id":"a","name":"A","create":"x","timeout_secs":{"create":10,"destroy":20}}"#,
        )
        .unwrap();
        assert_eq!(parsed.timeout_for(RecipeMode::Create), 10);
        assert_eq!(parsed.timeout_for(RecipeMode::Destroy), 20);
        assert_eq!(parsed.timeout_for(RecipeMode::Resume), DEFAULT_TIMEOUT_SECS);
    }

    #[test]
    fn env_allowlist_filters_to_listed_names() {
        let source: BTreeMap<String, String> = BTreeMap::from([
            ("MY_TOKEN".into(), "secret".into()),
            ("PATH".into(), "/usr/bin".into()),
            ("OTHER_SECRET".into(), "nope".into()),
        ]);
        let lookup = |name: &str| source.get(name).cloned();
        let passed = filtered_pass_env_from(&recipe().pass_env, &lookup);
        assert_eq!(
            passed,
            BTreeMap::from([
                ("MY_TOKEN".into(), "secret".into()),
                ("PATH".into(), "/usr/bin".into()),
            ])
        );
        // Full scoped env: base + pass_env + DRAGENT vars; nothing else.
        let dir = tempfile::tempdir().unwrap();
        let env = recipe_env_from(&recipe(), dir.path(), None, &lookup);
        assert_eq!(env.get("MY_TOKEN").map(String::as_str), Some("secret"));
        assert!(!env.contains_key("OTHER_SECRET"));
        assert_eq!(
            env.get("DRAGENT_WORKSPACE_PATH").map(String::as_str),
            Some(dir.path().to_string_lossy().as_ref())
        );
        assert_eq!(
            env.get("DRAGENT_WORKSPACE_NAME").map(String::as_str),
            Some(dir.path().file_name().unwrap().to_string_lossy().as_ref())
        );
        // Omitted pass_env inherits nothing beyond the base.
        let mut bare = recipe();
        bare.pass_env = Vec::new();
        let env = recipe_env_from(&bare, dir.path(), None, &lookup);
        assert!(!env.contains_key("MY_TOKEN"));
    }

    #[test]
    fn selection_prefers_request_then_default_then_first() {
        let a = recipe();
        let mut b = recipe();
        b.id = "other".into();
        let recipes = vec![a, b];
        assert_eq!(
            select_recipe(&recipes, None, Some("other")).unwrap().id,
            "other"
        );
        assert!(select_recipe(&recipes, None, Some("missing")).is_none());
        assert_eq!(
            select_recipe(&recipes, Some("other"), None).unwrap().id,
            "other"
        );
        assert_eq!(
            select_recipe(&recipes, Some("missing"), None).unwrap().id,
            "local-dev"
        );
        assert_eq!(select_recipe(&recipes, None, None).unwrap().id, "local-dev");
        assert!(select_recipe(&[], None, None).is_none());
    }

    #[test]
    fn create_runs_with_scoped_env_and_destroy_records() {
        if cfg!(windows) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let mut envonly = recipe();
        envonly.pass_env = vec!["DRAGENT_TEST_TOKEN".into()];
        envonly.create =
            "printf %s \"$DRAGENT_TEST_TOKEN\" > token.txt; test -z \"$OTHER_SECRET\"".into();
        std::env::set_var("DRAGENT_TEST_TOKEN", "s3cr3t");
        std::env::set_var("OTHER_SECRET", "leak");
        let state = dir.path().join("state");
        let outcome = run_recipe_mode(
            &envonly,
            RecipeMode::Create,
            dir.path(),
            None,
            Some(&state),
            Some("sha256:x"),
        );
        std::env::remove_var("DRAGENT_TEST_TOKEN");
        std::env::remove_var("OTHER_SECRET");
        assert!(outcome.ok(), "{:?}", outcome.warning);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("token.txt")).unwrap(),
            "s3cr3t"
        );
        let record =
            load_recipe_record(&state, dir.path(), "local-dev", RecipeMode::Create).unwrap();
        assert!(record.ok);
        assert_eq!(record.config_hash.as_deref(), Some("sha256:x"));
        // A mode with no command records a skip, warning-free.
        let mut bare = recipe();
        bare.destroy = None;
        let outcome = run_recipe_mode(
            &bare,
            RecipeMode::Destroy,
            dir.path(),
            None,
            Some(&state),
            None,
        );
        assert!(!outcome.ran());
        assert!(outcome.warning.is_none());
    }

    #[test]
    fn timeout_enforced_per_mode() {
        if cfg!(windows) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let mut slow = recipe();
        slow.create = "sleep 30".into();
        slow.timeout_secs = Some(RecipeTimeout::ByMode(BTreeMap::from([(
            "create".into(),
            1,
        )])));
        let outcome = run_recipe_mode(&slow, RecipeMode::Create, dir.path(), None, None, None);
        assert!(!outcome.ok());
        assert!(outcome.result.unwrap().timed_out);
        assert!(outcome.warning.unwrap().contains("timed out"));
    }

    #[test]
    fn visible_script_exports_scoped_vars() {
        let dir = PathBuf::from("/tmp/ws");
        let mut bare = recipe();
        bare.pass_env = Vec::new();
        let script = visible_script(&bare, RecipeMode::Create, &dir, None).unwrap();
        assert!(script.contains("export DRAGENT_WORKSPACE_PATH='/tmp/ws'"));
        assert!(script.contains("make env"));
        assert!(visible_script(&bare, RecipeMode::Suspend, &dir, None).is_some());
        let mut no_resume = recipe();
        no_resume.resume = None;
        assert!(visible_script(&no_resume, RecipeMode::Resume, &dir, None).is_none());
    }
}
