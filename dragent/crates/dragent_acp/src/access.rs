//! What the agent may do without asking: one set of levels, and how each
//! agent is told about them.

use serde_json::{json, Value};

use crate::options::{Choice, Picker, SetVia};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Access {
    Plan,
    Ask,
    AcceptEdits,
    Full,
}

impl Access {
    const ALL: [Access; 4] = [Access::Plan, Access::Ask, Access::AcceptEdits, Access::Full];

    /// The picker's value; the same words the chat contract uses.
    pub fn id(self) -> &'static str {
        match self {
            Access::Plan => "plan",
            Access::Ask => "ask",
            Access::AcceptEdits => "accept_edits",
            Access::Full => "full",
        }
    }

    pub fn parse(id: &str) -> Option<Access> {
        Access::ALL.into_iter().find(|a| a.id() == id)
    }

    fn name(self) -> &'static str {
        match self {
            Access::Plan => "Plan",
            Access::Ask => "Ask for approval",
            Access::AcceptEdits => "Accept edits",
            Access::Full => "Full access",
        }
    }

    fn about(self) -> &'static str {
        match self {
            Access::Plan => "Reads only and proposes a plan",
            Access::Ask => "Asks before commands and edits",
            Access::AcceptEdits => "Edits files without asking, asks before commands",
            Access::Full => "Does everything without asking",
        }
    }

    /// Claude Code's `--permission-mode`.
    pub fn claude_mode(self) -> &'static str {
        match self {
            Access::Plan => "plan",
            Access::Ask => "default",
            Access::AcceptEdits => "acceptEdits",
            Access::Full => "bypassPermissions",
        }
    }

    pub fn from_claude_mode(mode: &str) -> Option<Access> {
        // Newer versions also call asking "manual".
        if mode == "manual" {
            return Some(Access::Ask);
        }
        Access::ALL.into_iter().find(|a| a.claude_mode() == mode)
    }

    /// Codex's approval policy. Accepting edits still asks about everything
    /// it doesn't trust; the driver answers the file changes itself.
    pub fn codex_approval(self) -> &'static str {
        match self {
            Access::Plan | Access::Full => "never",
            Access::Ask | Access::AcceptEdits => "untrusted",
        }
    }

    /// Inside a `wall` Codex can't put up a sandbox of its own; the wall
    /// also keeps planning to reading.
    pub fn codex_sandbox(self, wall: bool) -> Value {
        match self {
            Access::Plan | Access::Ask | Access::AcceptEdits if wall => {
                json!({"type": "externalSandbox", "networkAccess": "enabled"})
            }
            Access::Plan => json!({"type": "readOnly"}),
            // Codex keeps a command to this even once it is approved, so what
            // may be asked for has to fit. Anything but reading asks first.
            Access::Ask | Access::AcceptEdits => json!({"type": "workspaceWrite", "networkAccess": true}),
            Access::Full => json!({"type": "dangerFullAccess"}),
        }
    }
}

/// The access picker, with `current` chosen (empty: the agent's own setting).
pub(crate) fn picker(current: String) -> Picker {
    Picker {
        current,
        choices: Access::ALL
            .into_iter()
            .map(|a| Choice {
                id: a.id().into(),
                name: a.name().into(),
                description: Some(a.about().into()),
            })
            .collect(),
        via: SetVia::Mode,
    }
}
