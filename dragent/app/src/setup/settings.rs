use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock, RwLock};

use crate::theme::{Theme, DEFAULT_THEME_ID};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AgentCommandConfig {
    pub command: String,
    pub prompt_command: String,
    #[serde(default)]
    pub prompt_suffix: String,
    #[serde(default)]
    pub prompt_stdin: bool,
}

impl Default for AgentCommandConfig {
    /// Empty commands never validate: an unset custom launch stays
    /// inert instead of launching an empty shell command.
    fn default() -> Self {
        Self {
            command: String::new(),
            prompt_command: String::new(),
            prompt_suffix: String::new(),
            prompt_stdin: false,
        }
    }
}

impl AgentCommandConfig {
    pub(crate) fn validate(&self) -> Result<(), String> {
        super::agent_command::validate(&self.command, &self.prompt_command, &self.prompt_suffix)
    }

    /// The shell line that starts this agent on `prompt`. A shell on this
    /// machine (`local`) reads a long or multi-line prompt from a file, so
    /// its terminal echoes a short command rather than the whole prompt.
    pub(crate) fn build_prompt_command(
        &self,
        prompt: &str,
        shell: &str,
        local: bool,
    ) -> Result<String, String> {
        use super::agent_command::PromptSource;
        self.validate()?;
        let staged = (local && (prompt.contains(['\n', '\r']) || prompt.chars().count() > 160))
            .then(|| super::agent_command::stage_prompt(prompt))
            .and_then(|staged| {
                staged
                    .map_err(|error| log::warn!("[agent-launch] prompt file: {error}"))
                    .ok()
            });
        super::agent_command::build_prompt_command(
            &self.command,
            &self.prompt_command,
            &self.prompt_suffix,
            self.prompt_stdin,
            match &staged {
                Some(path) => PromptSource::File(path),
                None => PromptSource::Inline(prompt),
            },
            shell,
            &uuid::Uuid::new_v4().simple().to_string(),
        )
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct UiSettings {
    #[serde(default)]
    pub diff_comment_terminal: Option<String>,
    #[serde(default)]
    pub diff_comment_agent: Option<String>,
    #[serde(default)]
    pub diff_comment_new_tab: bool,
    /// Where a diff comment starts a new agent session in this workspace:
    /// "split" or "tab". Falls back to `diff_comment_new_tab` when unset.
    #[serde(default)]
    pub diff_comment_placement: Option<String>,
    pub onboarding_completed: bool,
    #[serde(default)]
    pub github_cli_setup_completed: bool,
    #[serde(default)]
    pub gitlab_cli_setup_completed: bool,
    /// The guided tour's first five steps have been shown (or skipped):
    /// they kept this one mark. Later steps are in `tour_steps_seen`.
    #[serde(default)]
    pub app_tour_seen: bool,
    /// Ids of the guided tour's steps already shown.
    #[serde(default)]
    pub tour_steps_seen: Vec<String>,
    /// The sidebar's Scripts section is folded.
    #[serde(default)]
    pub scripts_collapsed: bool,
    #[serde(default = "default_theme_id")]
    pub theme_id: String,
    /// Follow the OS light/dark mode (Warp "Sync with OS" pattern).
    #[serde(default)]
    pub sync_os: bool,
    /// Theme applied when the OS is in light mode while syncing.
    #[serde(default = "default_sync_light_id")]
    pub sync_light_id: String,
    /// Theme applied when the OS is in dark mode while syncing.
    #[serde(default = "default_sync_dark_id")]
    pub sync_dark_id: String,
    /// Window material for light themes (Settings → Appearance).
    #[serde(default)]
    pub translucency_light: WindowMaterialSetting,
    /// Window material for dark themes (Settings → Appearance).
    #[serde(default)]
    pub translucency_dark: WindowMaterialSetting,
    /// The Dock icon shown while the app runs (Settings → Appearance).
    /// Independent of the theme; older settings files without the key
    /// load as the default icon.
    #[serde(default)]
    pub app_icon_style: crate::app_icon::AppIconStyle,
    /// User-defined launch commands keyed by PromptAgent::command_key().
    #[serde(default)]
    pub agent_commands: HashMap<String, String>,
    #[serde(default)]
    pub agent_command_configs: HashMap<String, AgentCommandConfig>,
    /// User-provided agents. They resolve through the same agent registry
    /// as built-ins (rail, tabs, installer, launcher, input editor).
    #[serde(default)]
    pub custom_agents: Vec<crate::workspace::CustomAgentDefinition>,
    /// Which change of the default theme this file has been brought up to
    /// (see [`RETIRED_DEFAULT_THEMES`]). Files saved before the field
    /// existed load as 0.
    #[serde(default)]
    pub theme_defaults_revision: u32,
}

/// The default theme's history: each entry is a theme id that used to be the
/// default and the revision that retired it. A settings file below that
/// revision that still holds the retired id was most likely never changed
/// from the default, so on load it moves to today's default; any other
/// choice is left as it is. When the default changes again, add the old
/// id here with the next revision number.
const RETIRED_DEFAULT_THEMES: &[(u32, &str)] = &[
    // Every release up to 0.2.9-rc.25 started in GitHub Dark.
    (1, "github_dark"),
];

/// The revision a settings file is at once it holds no retired default: the
/// newest revision in [`RETIRED_DEFAULT_THEMES`].
pub const THEME_DEFAULTS_REVISION: u32 = 1;

/// A fresh install starts in Dragent's own dark theme, not the OS scheme.
fn default_theme_id() -> String {
    DEFAULT_THEME_ID.to_string()
}

fn default_sync_light_id() -> String {
    "light".to_string()
}

/// How a window backs its surfaces: solid (fully opaque) or translucent
/// glass at `opacity` percent, optionally limited to the sidebar/rail.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowMaterialSetting {
    #[serde(default = "default_material_opaque")]
    pub opaque: bool,
    #[serde(default = "default_material_opacity")]
    pub opacity: u8,
    #[serde(default)]
    pub sidebar_only: bool,
}

fn default_material_opaque() -> bool {
    true
}

fn default_material_opacity() -> u8 {
    90
}

impl Default for WindowMaterialSetting {
    fn default() -> Self {
        Self {
            opaque: true,
            opacity: 90,
            sidebar_only: false,
        }
    }
}

fn default_sync_dark_id() -> String {
    default_theme_id()
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            diff_comment_terminal: None,
            diff_comment_agent: None,
            diff_comment_new_tab: false,
            diff_comment_placement: None,
            onboarding_completed: false,
            github_cli_setup_completed: false,
            gitlab_cli_setup_completed: false,
            app_tour_seen: false,
            tour_steps_seen: Vec::new(),
            scripts_collapsed: false,
            theme_id: default_theme_id(),
            sync_os: false,
            sync_light_id: default_sync_light_id(),
            sync_dark_id: default_sync_dark_id(),
            translucency_light: WindowMaterialSetting::default(),
            translucency_dark: WindowMaterialSetting::default(),
            app_icon_style: crate::app_icon::AppIconStyle::default(),
            agent_commands: HashMap::new(),
            agent_command_configs: HashMap::new(),
            custom_agents: Vec::new(),
            theme_defaults_revision: THEME_DEFAULTS_REVISION,
        }
    }
}

impl UiSettings {
    pub fn theme(&self) -> Theme {
        self.themed(Theme::from_id(&self.theme_id))
    }

    /// `theme` with this settings' window material for its variant applied.
    pub fn themed(&self, theme: Theme) -> Theme {
        let material = if theme.is_dark {
            &self.translucency_dark
        } else {
            &self.translucency_light
        };
        theme.with_window_material(material.opaque, material.opacity, material.sidebar_only)
    }

    /// Theme id dictated by the OS mode when syncing, `None` when sync is off.
    pub fn os_matched_id(&self, os_dark: bool) -> Option<String> {
        if !self.sync_os {
            return None;
        }
        Some(if os_dark {
            self.sync_dark_id.clone()
        } else if self.sync_light_id == "gruvbox_light" {
            // Older saved settings pointed OS-light sync at Gruvbox; the
            // light sync theme is the plain `light` theme now.
            "light".to_string()
        } else {
            self.sync_light_id.clone()
        })
    }

    /// Whether launch opens the onboarding flow instead of the workspace.
    /// Local mode (a Dev build with no server) opens straight into the
    /// workspace: its flow is mostly sign-in, which can't happen there.
    /// `DRAGENT_SHOW_ONBOARDING` still shows it, for working on the flow.
    pub fn shows_onboarding(&self) -> bool {
        onboarding_needed(
            self.onboarding_completed,
            crate::api::is_local_mode() && !force_show_onboarding(),
        )
    }

    /// Move a theme that is still an old default to today's default, until
    /// the file is saved at the current revision. The theme saved in the file can't say whether it was picked
    /// or just never changed, so a retired default is taken as never
    /// changed; picking it again afterwards sticks, because the file is
    /// then at the current revision. Returns whether anything changed.
    pub fn adopt_current_default_theme(&mut self) -> bool {
        if self.theme_defaults_revision >= THEME_DEFAULTS_REVISION {
            return false;
        }
        for &(revision, retired) in RETIRED_DEFAULT_THEMES {
            if self.theme_defaults_revision >= revision {
                continue;
            }
            if self.theme_id == retired {
                self.theme_id = default_theme_id();
            }
            // The OS-sync dark theme starts as the default too.
            if self.sync_dark_id == retired {
                self.sync_dark_id = default_sync_dark_id();
            }
        }
        self.theme_defaults_revision = THEME_DEFAULTS_REVISION;
        true
    }

    pub fn load() -> Self {
        let mut settings: UiSettings = settings_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        // An upgrade from a version with an older default theme. The move
        // happens in memory only: loading never writes the file, so a read
        // can't damage it or race a save. The first save records the new
        // revision, and the move gives the same answer until then.
        settings.adopt_current_default_theme();

        if force_show_onboarding() {
            settings.onboarding_completed = false;
        }

        settings
    }

    pub fn save(&self) {
        let _ = self.save_checked();
    }

    pub fn save_checked(&self) -> std::io::Result<()> {
        let path = settings_path()
            .ok_or_else(|| std::io::Error::other(crate::i18n::translate("setup.settings.directory-unavailable", "Settings directory is unavailable")))?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        std::fs::write(path, json)?;
        Self::refresh_global(self);
        Ok(())
    }

    // ── Global snapshot ───────────────────────────────────────────────────────
    //
    // Hot paths (agent launch) read this cached snapshot instead of the file:
    // a launch must never stop the UI thread on disk. `save` refreshes it, so
    // a change made in Settings is visible everywhere on the next read.

    fn global_cell() -> &'static RwLock<Arc<UiSettings>> {
        static GLOBAL: OnceLock<RwLock<Arc<UiSettings>>> = OnceLock::new();
        GLOBAL.get_or_init(|| RwLock::new(Arc::new(UiSettings::load())))
    }

    /// Current settings snapshot (cheap: one RwLock read + Arc clone).
    pub fn global() -> Arc<UiSettings> {
        Self::global_cell()
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|p| p.into_inner().clone())
    }

    fn refresh_global(settings: &UiSettings) {
        let snapshot = Arc::new(settings.clone());
        match Self::global_cell().write() {
            Ok(mut g) => *g = snapshot,
            Err(mut p) => **p.get_mut() = snapshot,
        }
    }
}

fn settings_path() -> Option<PathBuf> {
    Some(dragent_paths::home().join("ui_settings.json"))
}

/// Set `DRAGENT_SHOW_ONBOARDING=1` to show the wizard even when onboarding was completed.
/// Onboarding shows on a launch that hasn't completed it, unless the build
/// is in local mode. Pure, for tests.
pub(crate) fn onboarding_needed(completed: bool, local_mode: bool) -> bool {
    !completed && !local_mode
}

fn force_show_onboarding() -> bool {
    std::env::var_os("DRAGENT_SHOW_ONBOARDING").is_some_and(|v| {
        v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("yes")
    })
}

/// Deletes persisted UI settings so the next launch shows onboarding again.
pub fn reset_for_onboarding() -> bool {
    if let Some(path) = settings_path() {
        if path.exists() {
            let removed = std::fs::remove_file(path).is_ok();
            if removed {
                UiSettings::refresh_global(&UiSettings::load());
            }
            return removed;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_onboarding_not_completed() {
        let s = UiSettings::default();
        assert!(!s.onboarding_completed);
        // A fresh install is Dragent Dark, not the OS scheme (which could be
        // light).
        assert_eq!(s.theme_id, DEFAULT_THEME_ID);
        assert_eq!(s.theme_id, "dark");
        assert!(!s.sync_os);
        assert_eq!(s.sync_light_id, "light");
        assert_eq!(s.sync_dark_id, "dark");
        assert!(s.theme().is_dark);
        assert_eq!(s.os_matched_id(true), None);
    }

    #[test]
    fn legacy_settings_without_theme_fields_default_to_dragent_dark() {
        // Older settings files may not carry the theme fields. Missing ones
        // take the new defaults; everything else saved stays as it was.
        let legacy = serde_json::json!({
            "onboarding_completed": true,
            "agent_commands": { "claude": "claude --x" }
        });
        let loaded: UiSettings = serde_json::from_value(legacy).unwrap();
        assert!(loaded.onboarding_completed);
        assert_eq!(loaded.theme_id, "dark");
        assert!(!loaded.sync_os);
        assert_eq!(loaded.sync_light_id, "light");
        assert_eq!(loaded.sync_dark_id, "dark");
        assert_eq!(loaded.agent_commands["claude"], "claude --x");
    }

    #[test]
    fn upgrade_moves_the_old_default_theme_to_dragent_dark() {
        // A file saved by 0.2.9-rc.25 or earlier, never changed from the
        // GitHub Dark default (OS sync off, its dark side the default too).
        let legacy = serde_json::json!({
            "onboarding_completed": true,
            "theme_id": "github_dark",
            "sync_os": false,
            "sync_light_id": "gruvbox_light",
            "sync_dark_id": "github_dark",
            "agent_commands": { "claude": "claude --x" }
        });
        let mut loaded: UiSettings = serde_json::from_value(legacy).unwrap();
        assert_eq!(loaded.theme_defaults_revision, 0);
        assert!(loaded.adopt_current_default_theme());
        assert_eq!(loaded.theme_id, DEFAULT_THEME_ID);
        assert_eq!(loaded.sync_dark_id, DEFAULT_THEME_ID);
        assert_eq!(loaded.theme_defaults_revision, THEME_DEFAULTS_REVISION);
        // Nothing else moves.
        assert!(loaded.onboarding_completed);
        assert_eq!(loaded.sync_light_id, "gruvbox_light");
        assert_eq!(loaded.agent_commands["claude"], "claude --x");
        // Once only.
        assert!(!loaded.adopt_current_default_theme());
    }

    #[test]
    fn upgrade_keeps_a_theme_the_person_picked() {
        let legacy = serde_json::json!({
            "onboarding_completed": true,
            "theme_id": "dracula",
            "sync_os": true,
            "sync_light_id": "light",
            "sync_dark_id": "gruvbox_dark"
        });
        let mut loaded: UiSettings = serde_json::from_value(legacy).unwrap();
        assert!(loaded.adopt_current_default_theme());
        assert_eq!(loaded.theme_id, "dracula");
        assert!(loaded.sync_os);
        assert_eq!(loaded.sync_dark_id, "gruvbox_dark");
        assert_eq!(loaded.theme_defaults_revision, THEME_DEFAULTS_REVISION);

        // Only the side still on the old default moves.
        let mixed = serde_json::json!({
            "onboarding_completed": true,
            "theme_id": "github_dark",
            "sync_dark_id": "ayu_dark"
        });
        let mut loaded: UiSettings = serde_json::from_value(mixed).unwrap();
        loaded.adopt_current_default_theme();
        assert_eq!(loaded.theme_id, DEFAULT_THEME_ID);
        assert_eq!(loaded.sync_dark_id, "ayu_dark");
    }

    #[test]
    fn picking_github_dark_after_the_upgrade_sticks() {
        // Saved at the current revision, GitHub Dark is a choice.
        let mut settings = UiSettings {
            onboarding_completed: true,
            theme_id: "github_dark".to_string(),
            ..Default::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        assert!(json.contains(&format!(
            r#""theme_defaults_revision":{THEME_DEFAULTS_REVISION}"#
        )));
        let mut restored: UiSettings = serde_json::from_str(&json).unwrap();
        assert!(!restored.adopt_current_default_theme());
        assert_eq!(restored.theme_id, "github_dark");
        assert!(!settings.adopt_current_default_theme());
    }

    #[test]
    fn fresh_install_is_already_at_the_current_revision() {
        let mut fresh = UiSettings::default();
        assert_eq!(fresh.theme_defaults_revision, THEME_DEFAULTS_REVISION);
        assert_eq!(
            RETIRED_DEFAULT_THEMES
                .iter()
                .map(|(revision, _)| *revision)
                .max(),
            Some(THEME_DEFAULTS_REVISION)
        );
        assert!(!fresh.adopt_current_default_theme());
        // No retired default is today's default.
        assert!(RETIRED_DEFAULT_THEMES
            .iter()
            .all(|(_, id)| *id != DEFAULT_THEME_ID));
    }

    #[test]
    fn app_icon_defaults_to_default_icon_without_the_key() {
        // Settings saved before the icon choice existed must load with the
        // default icon and keep everything else as it was.
        let legacy = serde_json::json!({ "onboarding_completed": true });
        let loaded: UiSettings = serde_json::from_value(legacy).unwrap();
        assert_eq!(
            loaded.app_icon_style,
            crate::app_icon::AppIconStyle::Default
        );

        assert_eq!(
            UiSettings::default().app_icon_style,
            crate::app_icon::AppIconStyle::Default
        );
    }

    #[test]
    fn app_icon_style_round_trips_through_json() {
        for (style, wire) in [
            (crate::app_icon::AppIconStyle::Default, "default"),
            (crate::app_icon::AppIconStyle::Snow, "snow"),
            (crate::app_icon::AppIconStyle::Classic, "classic"),
        ] {
            let mut settings = UiSettings::default();
            settings.app_icon_style = style;
            let json = serde_json::to_string(&settings).unwrap();
            assert!(
                json.contains(&format!(r#""app_icon_style":"{wire}""#)),
                "got: {json}"
            );
            let restored: UiSettings = serde_json::from_str(&json).unwrap();
            assert_eq!(restored.app_icon_style, style);
        }
    }

    #[test]
    fn round_trip_serialization() {
        let s = UiSettings {
            onboarding_completed: true,
            github_cli_setup_completed: true,
            theme_id: "light".to_string(),
            ..Default::default()
        };
        let json = serde_json::to_string(&s).unwrap();
        let back: UiSettings = serde_json::from_str(&json).unwrap();
        assert!(back.onboarding_completed);
        assert!(back.github_cli_setup_completed);
        assert_eq!(back.theme_id, "light");
    }

    #[test]
    fn saved_agent_fields_drive_prompt_launches_after_reload() {
        let config = AgentCommandConfig {
            command: "capture --plain".into(),
            prompt_command: "capture --prompt".into(),
            prompt_suffix: "--suffix".into(),
            prompt_stdin: true,
        };
        let mut settings = UiSettings::default();
        settings
            .agent_command_configs
            .insert("claude".into(), config.clone());
        let json = serde_json::to_string(&settings).unwrap();
        let loaded: UiSettings = serde_json::from_str(&json).unwrap();
        let saved = &loaded.agent_command_configs["claude"];
        assert_eq!(saved, &config);
        let launch = saved
            .build_prompt_command("hello", "/bin/zsh", false)
            .unwrap();
        assert!(launch.starts_with("capture --prompt --suffix <<'"));
        assert!(launch.contains("\nhello\n"));
        let mut argument = saved.clone();
        argument.prompt_stdin = false;
        argument.prompt_command.clear();
        assert_eq!(
            argument
                .build_prompt_command("hello", "/bin/zsh", false)
                .unwrap(),
            "capture --plain 'hello' --suffix"
        );
    }
}
