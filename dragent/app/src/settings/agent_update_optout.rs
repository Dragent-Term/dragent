//! Agents told not to update themselves, in their own settings. Dragent's
//! automatic updates leave those alone (you can still update them yourself).

use std::path::Path;

use dragent_host::jsonc::parse as json;
use serde_json::Value;

fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

fn set(value: &str) -> bool {
    !matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "" | "0" | "false"
    )
}

const CLAUDE_SWITCHES: [&str; 3] = [
    "DISABLE_AUTOUPDATER",
    "DISABLE_UPDATES",
    "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC",
];

fn claude(settings: &Value) -> bool {
    // Claude Code writes `autoUpdates: false` itself when it moves to its own
    // installer, and marks it: only an unmarked one is the person's choice.
    let is = |name: &str, value: bool| settings.get(name) == Some(&Value::Bool(value));
    is("autoUpdates", false) && !is("autoUpdatesProtectedForNative", true)
        || CLAUDE_SWITCHES.iter().any(|name| {
            settings
                .pointer(&format!("/env/{name}"))
                .is_some_and(|value| value.as_str().map_or(value != &Value::Bool(false), set))
        })
}

fn opencode(settings: &Value) -> bool {
    // `"notify"` means: tell me, don't install.
    settings
        .get("autoupdate")
        .is_some_and(|value| value != &Value::Bool(true))
}

fn gemini(settings: &Value) -> bool {
    let at = |pointer| settings.pointer(pointer).and_then(Value::as_bool);
    at("/general/enableAutoUpdate") == Some(false)
        || at("/general/disableAutoUpdate") == Some(true)
        || at("/disableAutoUpdate") == Some(true)
}

fn codex(config: &str) -> bool {
    config
        .parse::<toml_edit::DocumentMut>()
        .ok()
        .and_then(|config| config.get("check_for_update_on_startup")?.as_bool())
        == Some(false)
}

/// Whether the person turned off `tool`'s own updates.
pub fn opted_out(tool: &str) -> bool {
    let Some(home) = dirs::home_dir() else {
        return false;
    };
    let any = |files: &[&str], off: fn(&Value) -> bool| {
        files
            .iter()
            .filter_map(|file| json(&read(&home.join(file))?))
            .any(|settings| off(&settings))
    };
    let switched = |name: &&str| std::env::var(name).is_ok_and(|value| set(&value));
    match tool {
        "claude" => {
            CLAUDE_SWITCHES.iter().any(switched)
                || any(
                    &[
                        ".claude/settings.json",
                        ".claude/settings.local.json",
                        ".claude.json",
                        // An organisation's settings (`join` keeps an absolute path).
                        "/Library/Application Support/ClaudeCode/managed-settings.json",
                        "/etc/claude-code/managed-settings.json",
                    ],
                    claude,
                )
        }
        "opencode" => {
            switched(&"OPENCODE_DISABLE_AUTOUPDATE")
                || any(
                    &[
                        ".config/opencode/opencode.json",
                        ".config/opencode/opencode.jsonc",
                    ],
                    opencode,
                )
        }
        "gemini" => any(&[".gemini/settings.json"], gemini),
        "codex" => read(&home.join(".codex/config.toml")).is_some_and(|config| codex(&config)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_agents_own_switch_is_read() {
        let v = |text: &str| json(text).unwrap();
        assert!(claude(&v(r#"{"env":{"DISABLE_AUTOUPDATER":"1"}}"#)));
        assert!(!claude(&v(r#"{"env":{"DISABLE_AUTOUPDATER":"0"}}"#)));
        assert!(claude(&v(r#"{"autoUpdates":false}"#)));
        assert!(!claude(&v(
            r#"{"autoUpdates":false,"autoUpdatesProtectedForNative":true}"#
        )));
        assert!(!claude(&v(r#"{"model":"opus"}"#)));
        assert!(opencode(&v(r#"{"autoupdate":"notify"}"#)));
        assert!(!opencode(&v(r#"{"autoupdate":true}"#)));
        assert!(gemini(&v(r#"{"general":{"enableAutoUpdate":false}}"#)));
        assert!(codex("check_for_update_on_startup = false\n[tui]\n"));
        assert!(!codex("model = \"x\"\n"));
    }
}
