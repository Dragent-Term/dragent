//! Agents that work with secret files closed to them, and what each driver
//! has to do for that.

use serde_json::{json, Value};

/// How the files that hold secrets are closed to an agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretsClosed {
    /// The operating system refuses them to the agent and all it runs. The
    /// agent can't put up a sandbox of its own inside that.
    BySystem,
    /// Only by the agent's own rules, when it has any.
    ByAgent,
}

const VARIABLE: &str = "DRAGENT_SECRETS_CLOSED";

impl SecretsClosed {
    /// Put in the agent's environment by whoever starts it.
    pub fn variable(self) -> (String, String) {
        let by = match self {
            SecretsClosed::BySystem => "system",
            SecretsClosed::ByAgent => "agent",
        };
        (VARIABLE.to_string(), by.to_string())
    }

    pub(crate) fn said_in(env: &[(String, String)]) -> Option<Self> {
        let (_, by) = env.iter().find(|(key, _)| key == VARIABLE)?;
        [SecretsClosed::BySystem, SecretsClosed::ByAgent].into_iter().find(|closed| closed.variable().1 == *by)
    }

    /// Settings for Claude Code.
    pub(crate) fn claude_settings(self) -> Value {
        match self {
            SecretsClosed::BySystem => json!({"sandbox": {"enabled": false}}),
            SecretsClosed::ByAgent => json!({"permissions": {"deny": [
                "Read(**/.env)", "Read(**/.env.local)", "Read(**/.env.*.local)", "Read(**/.env.production)",
                "Read(**/.env.development)", "Read(**/.envrc)", "Read(~/.ssh/id_*)", "Read(~/.aws/credentials)",
                "Read(~/.aws/sso/**)", "Read(~/.config/gcloud/**)", "Read(~/.azure/**)", "Read(~/.kube/**)",
                "Read(~/.netrc)", "Read(~/.git-credentials)",
            ]}}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::Access;

    #[test]
    fn it_is_read_back_from_the_environment() {
        for closed in [SecretsClosed::BySystem, SecretsClosed::ByAgent] {
            assert_eq!(SecretsClosed::said_in(&[closed.variable()]), Some(closed));
        }
        assert_eq!(SecretsClosed::said_in(&[("PATH".into(), "/bin".into())]), None);
    }

    #[test]
    fn codex_puts_up_no_sandbox_inside_the_wall() {
        for access in [Access::Plan, Access::Ask, Access::AcceptEdits] {
            assert_eq!(access.codex_sandbox(true)["type"], "externalSandbox");
        }
        assert_eq!(Access::Plan.codex_sandbox(false)["type"], "readOnly");
        assert_eq!(Access::Full.codex_sandbox(true)["type"], "dangerFullAccess");
    }
}
