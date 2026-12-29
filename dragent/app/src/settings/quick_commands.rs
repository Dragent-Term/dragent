//! Quick commands: named reusable terminal snippets, scoped global or
//! per-project, run from the terminal workflow palette (Ctrl/Cmd+Shift+P).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum QuickCommandAction {
    #[default]
    TerminalCommand,
    AgentPrompt,
}

impl QuickCommandAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::TerminalCommand => crate::i18n::intern_label(crate::i18n::translate("settings.quick_commands.terminal-command", "Terminal command")),
            Self::AgentPrompt => crate::i18n::intern_label(crate::i18n::translate("settings.quick_commands.agent-prompt", "Agent prompt")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum QuickCommandScope {
    #[default]
    Global,
    Project {
        root: PathBuf,
    },
}

impl QuickCommandScope {
    /// Global commands apply everywhere; project commands apply when the
    /// pane's directory is the project root or inside it.
    pub fn applies_to(&self, cwd: Option<&Path>) -> bool {
        match self {
            Self::Global => true,
            Self::Project { root } => {
                cwd.is_some_and(|cwd| cwd == root.as_path() || cwd.starts_with(root))
            }
        }
    }

    pub fn is_global(&self) -> bool {
        matches!(self, Self::Global)
    }

    pub fn project_root(&self) -> Option<&Path> {
        match self {
            Self::Global => None,
            Self::Project { root } => Some(root.as_path()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalQuickCommand {
    pub id: String,
    pub label: String,
    pub command: String,
    #[serde(default)]
    pub action: QuickCommandAction,
    #[serde(default)]
    pub scope: QuickCommandScope,
}

impl TerminalQuickCommand {
    pub fn new(label: impl Into<String>, command: impl Into<String>) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            label: label.into(),
            command: command.into(),
            action: QuickCommandAction::default(),
            scope: QuickCommandScope::Global,
        }
    }

    /// Label and command must be non-blank; a project scope needs a root.
    pub fn is_valid(&self) -> bool {
        if self.label.trim().is_empty() || self.command.trim().is_empty() {
            return false;
        }
        match &self.scope {
            QuickCommandScope::Global => true,
            QuickCommandScope::Project { root } => !root.as_os_str().is_empty(),
        }
    }

    pub fn applies_to(&self, cwd: Option<&Path>) -> bool {
        self.scope.applies_to(cwd)
    }
}

/// The commands from `all` visible in a pane whose directory is `cwd`.
pub fn commands_for<'a>(
    all: &'a [TerminalQuickCommand],
    cwd: Option<&Path>,
) -> Vec<&'a TerminalQuickCommand> {
    all.iter().filter(|c| c.applies_to(cwd)).collect()
}

/// Palette markers carried in `Workflow.command` (same precedent as the
/// dev perf-overlay entry in the workflow palette).
pub const QUICK_TERMINAL_PREFIX: &str = "__dragent_quick_terminal__:";
pub const QUICK_AGENT_PREFIX: &str = "__dragent_quick_agent__:";

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> TerminalQuickCommand {
        TerminalQuickCommand {
            id: "abc-123".into(),
            label: crate::i18n::translate("settings.quick_commands.git-status", "Git status").into(),
            command: "git status".into(),
            action: QuickCommandAction::TerminalCommand,
            scope: QuickCommandScope::Global,
        }
    }

    #[test]
    fn round_trip_through_json() {
        let mut agent = sample();
        agent.action = QuickCommandAction::AgentPrompt;
        agent.scope = QuickCommandScope::Project {
            root: PathBuf::from("/work/demo"),
        };
        let json = serde_json::to_string(&agent).unwrap();
        let restored: TerminalQuickCommand = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, agent);
        let global = sample();
        let restored: TerminalQuickCommand =
            serde_json::from_str(&serde_json::to_string(&global).unwrap()).unwrap();
        assert_eq!(restored.scope, QuickCommandScope::Global);
    }

    #[test]
    fn legacy_entry_without_action_or_scope_loads_with_defaults() {
        let restored: TerminalQuickCommand =
            serde_json::from_str(r#"{"id":"x","label":"L","command":"ls"}"#).unwrap();
        assert_eq!(restored.action, QuickCommandAction::TerminalCommand);
        assert_eq!(restored.scope, QuickCommandScope::Global);
    }

    #[test]
    fn validation_requires_label_and_command() {
        assert!(sample().is_valid());
        let mut c = sample();
        c.label = "  ".into();
        assert!(!c.is_valid());
        c = sample();
        c.command = String::new();
        assert!(!c.is_valid());
        c = sample();
        c.scope = QuickCommandScope::Project {
            root: PathBuf::new(),
        };
        assert!(!c.is_valid());
    }

    #[test]
    fn project_scope_matches_root_and_children_only() {
        let mut c = sample();
        c.scope = QuickCommandScope::Project {
            root: PathBuf::from("/work/demo"),
        };
        assert!(c.applies_to(Some(Path::new("/work/demo"))));
        assert!(c.applies_to(Some(Path::new("/work/demo/sub/dir"))));
        assert!(!c.applies_to(Some(Path::new("/work/other"))));
        assert!(!c.applies_to(Some(Path::new("/work/demo-other"))));
        assert!(!c.applies_to(None));
        assert!(sample().applies_to(None));
    }

    #[test]
    fn commands_for_filters_by_scope() {
        let mut proj = sample();
        proj.id = "p".into();
        proj.scope = QuickCommandScope::Project {
            root: PathBuf::from("/work/demo"),
        };
        let all = vec![sample(), proj];
        assert_eq!(commands_for(&all, Some(Path::new("/work/demo/x"))).len(), 2);
        assert_eq!(commands_for(&all, Some(Path::new("/elsewhere"))).len(), 1);
    }
}
