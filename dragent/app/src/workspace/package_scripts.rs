//! A "Run dev" suggestion for projects with no saved launch profiles
//! or named actions yet: the package.json script the project itself
//! advertises (`dev`, else `start`), spelled with the package manager
//! its lockfile implies. Clicking the sidebar row saves it as a real
//! project action (see `project_config::save_local_action`) and runs it.

use std::path::{Path, PathBuf};

/// The suggested action: which script, and the full command to save.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DevScriptSuggestion {
    pub root: PathBuf,
    pub script: String,
    pub command: String,
}

/// The script to offer: `dev` when the project has one, else `start`.
pub(crate) fn pick_dev_script(names: &[String]) -> Option<String> {
    ["dev", "start"]
        .into_iter()
        .find(|name| names.iter().any(|script| script == name))
        .map(str::to_string)
}

/// The package manager a project's lockfiles imply, most specific
/// first: pnpm, then yarn, then bun, else npm.
pub(crate) fn package_manager(has_pnpm: bool, has_yarn: bool, has_bun: bool) -> &'static str {
    if has_pnpm {
        "pnpm"
    } else if has_yarn {
        "yarn"
    } else if has_bun {
        "bun"
    } else {
        "npm"
    }
}

/// The shell command running `script` under `manager`. Yarn spells its
/// script runner without `run` (`yarn dev`); the others take `run`.
pub(crate) fn dev_command(manager: &str, script: &str) -> String {
    if manager == "yarn" {
        format!("yarn {script}")
    } else {
        format!("{manager} run {script}")
    }
}

/// Memo for [`suggest_dev_script`]: the sidebar sync asks on every
/// refresh, and re-reading package.json plus four lockfile stats
/// each time is wasted motion between edits. Keyed by the root and
/// the mtimes of package.json and each lockfile, so any edit (or a
/// lockfile appearing/vanishing) recomputes.
#[derive(Clone, PartialEq)]
struct SuggestionMemo {
    /// (root, package.json mtime, [pnpm, yarn, bun.lockb, bun.lock] mtimes)
    key: (PathBuf, i64, [i64; 4]),
    value: Option<DevScriptSuggestion>,
}

impl SuggestionMemo {
    fn fresh_for(&self, key: &(PathBuf, i64, [i64; 4])) -> bool {
        &self.key == key
    }
}

fn file_mtime_ms(path: &Path) -> i64 {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

/// The suggestion for `root`, when its package.json offers a dev/start
/// script. Remote roots get none: named actions run locally only, and
/// saving one writes the local override file.
pub(crate) fn suggest_dev_script(root: &Path) -> Option<DevScriptSuggestion> {
    if crate::remote_fs::is_remote(root) {
        return None;
    }
    use std::sync::{Mutex, OnceLock};
    let lockfiles = ["pnpm-lock.yaml", "yarn.lock", "bun.lockb", "bun.lock"];
    let key = (
        root.to_path_buf(),
        file_mtime_ms(&root.join("package.json")),
        [
            file_mtime_ms(&root.join(lockfiles[0])),
            file_mtime_ms(&root.join(lockfiles[1])),
            file_mtime_ms(&root.join(lockfiles[2])),
            file_mtime_ms(&root.join(lockfiles[3])),
        ],
    );
    static MEMO: OnceLock<Mutex<Option<SuggestionMemo>>> = OnceLock::new();
    let memo = MEMO.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = memo.lock() {
        if let Some(entry) = guard.as_ref() {
            if entry.fresh_for(&key) {
                return entry.value.clone();
            }
        }
    }
    let names = super::project_sidebar::detect::package_script_names(root);
    let suggestion = pick_dev_script(&names).map(|script| {
        let manager = package_manager(
            root.join("pnpm-lock.yaml").exists(),
            root.join("yarn.lock").exists(),
            root.join("bun.lockb").exists() || root.join("bun.lock").exists(),
        );
        DevScriptSuggestion {
            root: root.to_path_buf(),
            script: script.clone(),
            command: dev_command(manager, &script),
        }
    });
    if let Ok(mut guard) = memo.lock() {
        *guard = Some(SuggestionMemo {
            key,
            value: suggestion.clone(),
        });
    }
    suggestion
}

/// The saved project action the suggestion becomes on click: always
/// the `dev` id, named `Dev`, with the play glyph.
pub(crate) fn dev_project_action(
    suggestion: &DevScriptSuggestion,
) -> dragent_workspace_setup::ProjectAction {
    dragent_workspace_setup::ProjectAction {
        id: "dev".to_string(),
        name: "Dev".to_string(),
        command: suggestion.command.clone(),
        icon: "play".to_string(),
        description: None,
        preview_url: None,
        auto_open_preview: false,
        run_on_create: false,
        wait_for_create: false,
        run_on_settle: false,
        stop_on_settle: false,
        removed: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn dev_wins_over_start() {
        assert_eq!(
            pick_dev_script(&names(&["start", "dev"])).as_deref(),
            Some("dev")
        );
        assert_eq!(pick_dev_script(&names(&["dev"])).as_deref(), Some("dev"));
    }

    #[test]
    fn start_is_the_fallback_and_other_scripts_do_not_qualify() {
        assert_eq!(
            pick_dev_script(&names(&["build", "start"])).as_deref(),
            Some("start")
        );
        assert_eq!(pick_dev_script(&names(&["build", "test"])), None);
        assert_eq!(pick_dev_script(&names(&[])), None);
    }

    #[test]
    fn lockfiles_pick_the_manager_in_precedence_order() {
        assert_eq!(package_manager(true, true, true), "pnpm");
        assert_eq!(package_manager(false, true, true), "yarn");
        assert_eq!(package_manager(false, false, true), "bun");
        assert_eq!(package_manager(false, false, false), "npm");
    }

    #[test]
    fn commands_are_spelled_per_manager() {
        assert_eq!(dev_command("pnpm", "dev"), "pnpm run dev");
        assert_eq!(dev_command("yarn", "start"), "yarn start");
        assert_eq!(dev_command("bun", "dev"), "bun run dev");
        assert_eq!(dev_command("npm", "dev"), "npm run dev");
    }

    #[test]
    fn the_saved_action_is_the_dev_action() {
        let suggestion = DevScriptSuggestion {
            root: PathBuf::from("/tmp/project"),
            script: "start".to_string(),
            command: "npm run start".to_string(),
        };
        let action = dev_project_action(&suggestion);
        assert_eq!(action.id, "dev");
        assert_eq!(action.name, "Dev");
        assert_eq!(action.command, "npm run start");
        assert_eq!(action.icon, "play");
        assert!(!action.removed);
    }

    #[test]
    fn suggestion_memo_is_fresh_only_for_the_same_key() {
        let key = (PathBuf::from("/tmp/project"), 42, [1, 0, 0, 0]);
        let entry = SuggestionMemo {
            key: key.clone(),
            value: None,
        };
        assert!(entry.fresh_for(&key));
        assert!(!entry.fresh_for(&(PathBuf::from("/tmp/other"), 42, [1, 0, 0, 0])));
        assert!(
            !entry.fresh_for(&(key.0.clone(), 43, [1, 0, 0, 0])),
            "package.json edit"
        );
        assert!(
            !entry.fresh_for(&(key.0.clone(), 42, [0, 0, 0, 0])),
            "lockfile gone"
        );
        assert!(
            !entry.fresh_for(&(key.0.clone(), 42, [2, 0, 0, 0])),
            "lockfile edit"
        );
    }

    #[test]
    fn a_project_directory_suggests_its_dev_script() {
        let dir = std::env::temp_dir().join(format!(
            "dragent-package-scripts-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("package.json"),
            r#"{ "scripts": { "start": "serve", "dev": "vite" } }"#,
        )
        .unwrap();
        std::fs::write(dir.join("pnpm-lock.yaml"), "").unwrap();
        let suggestion = suggest_dev_script(&dir).expect("a dev script is offered");
        assert_eq!(suggestion.script, "dev");
        assert_eq!(suggestion.command, "pnpm run dev");
        assert_eq!(suggestion.root, dir);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
