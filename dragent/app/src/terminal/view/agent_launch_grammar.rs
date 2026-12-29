//! Per-agent launch flags: how each access level is started, every flag
//! that sets access (removed before the chosen one is added), and the
//! model flag. Every flag here is listed in the agent's own `--help` or
//! official documentation.

use super::Access;

/// One agent's flags.
pub(super) struct Grammar {
    /// The flags each level adds.
    pub(super) levels: &'static [(Access, &'static [&'static str])],
    /// Access flags taking no value.
    pub(super) switches: &'static [&'static str],
    /// Access flags taking a value (`--flag v` or `--flag=v`).
    pub(super) valued: &'static [&'static str],
    /// The model flag(s); the first is the one written. Empty: none.
    pub(super) model: &'static [&'static str],
    /// A leading subcommand the access flags belong after, when the
    /// program takes them only there.
    pub(super) after: &'static [&'static str],
}

pub(super) fn grammar(provider: &str) -> Option<Grammar> {
    Some(match provider {
        "claude" => Grammar {
            levels: &[
                (Access::Ask, &[]),
                (Access::AcceptEdits, &["--permission-mode", "acceptEdits"]),
                (Access::Auto, &["--permission-mode", "auto"]),
                (Access::Full, &["--dangerously-skip-permissions"]),
            ],
            switches: &[
                "--dangerously-skip-permissions",
                "--allow-dangerously-skip-permissions",
            ],
            valued: &["--permission-mode"],
            model: &["--model"],
            after: &[],
        },
        "codex" => Grammar {
            levels: &[
                (Access::Ask, &[]),
                (Access::Auto, &["--approve-for-me"]),
                (
                    Access::Full,
                    &["--dangerously-bypass-approvals-and-sandbox"],
                ),
            ],
            switches: &[
                "--approve-for-me",
                "--full-auto",
                "--dangerously-bypass-approvals-and-sandbox",
                "--yolo",
            ],
            valued: &["-a", "--ask-for-approval", "-s", "--sandbox"],
            model: &["--model", "-m"],
            after: &[],
        },
        "gemini" => Grammar {
            levels: &[
                (Access::Ask, &[]),
                (Access::AcceptEdits, &["--approval-mode", "auto_edit"]),
                (Access::Full, &["--approval-mode", "yolo"]),
            ],
            switches: &["-y", "--yolo"],
            valued: &["--approval-mode"],
            model: &["--model", "-m"],
            after: &[],
        },
        "agy" => Grammar {
            levels: &[
                (Access::Ask, &[]),
                (Access::AcceptEdits, &["--mode", "accept-edits"]),
                (Access::Auto, &["--mode", "auto"]),
                (Access::Full, &["--dangerously-skip-permissions"]),
            ],
            switches: &["--dangerously-skip-permissions"],
            valued: &["--mode"],
            model: &["--model"],
            after: &[],
        },
        "qwen" => Grammar {
            levels: &[
                (Access::Ask, &[]),
                (Access::AcceptEdits, &["--approval-mode", "auto-edit"]),
                (Access::Auto, &["--approval-mode", "auto"]),
                (Access::Full, &["--approval-mode", "yolo"]),
            ],
            switches: &["-y", "--yolo"],
            valued: &["--approval-mode"],
            model: &["--model", "-m"],
            after: &[],
        },
        "opencode" => Grammar {
            levels: &[(Access::Ask, &[]), (Access::Full, &["--auto"])],
            switches: &["--auto"],
            valued: &[],
            model: &["--model", "-m"],
            after: &[],
        },
        "cursor-agent" => Grammar {
            levels: &[(Access::Ask, &[]), (Access::Full, &["--force"])],
            switches: &["-f", "--force", "--yolo"],
            valued: &[],
            model: &["--model"],
            after: &[],
        },
        "copilot" => Grammar {
            levels: &[(Access::Ask, &[]), (Access::Full, &["--allow-all-tools"])],
            switches: &["--allow-all-tools", "--allow-all"],
            valued: &["--allow-tool"],
            model: &["--model"],
            after: &[],
        },
        "grok" => Grammar {
            levels: &[
                (Access::Ask, &["--permission-mode", "default"]),
                (Access::AcceptEdits, &["--permission-mode", "acceptEdits"]),
                (Access::Auto, &["--permission-mode", "auto"]),
                (Access::Full, &["--always-approve"]),
            ],
            switches: &[
                "--always-approve",
                "--yolo",
                "--dangerously-skip-permissions",
            ],
            valued: &["--permission-mode", "--allow"],
            model: &["--model", "-m"],
            after: &[],
        },
        "kimi" => Grammar {
            levels: &[
                (Access::Ask, &[]),
                (Access::Auto, &["--yolo"]),
                (Access::Full, &["--auto"]),
            ],
            switches: &["-y", "--yolo", "--yes", "--auto-approve", "--auto"],
            valued: &[],
            model: &["--model", "-m"],
            after: &[],
        },
        "kiro-cli" => Grammar {
            levels: &[(Access::Ask, &[]), (Access::Full, &["--trust-all-tools"])],
            switches: &["-a", "--trust-all-tools"],
            valued: &["--trust-tools"],
            model: &["--model"],
            after: &["chat"],
        },
        "goose" => Grammar {
            // Its mode is set by environment, not a flag (see `asking_env`).
            levels: &[(Access::Ask, &[])],
            switches: &[],
            valued: &[],
            model: &[],
            after: &[],
        },
        "auggie" => Grammar {
            levels: &[(
                Access::Ask,
                &[
                    "--permission",
                    "save-file:ask-user",
                    "--permission",
                    "str-replace-editor:ask-user",
                    "--permission",
                    "apply_patch:ask-user",
                    "--permission",
                    "remove-files:ask-user",
                    "--permission",
                    "launch-process:ask-user",
                    "--permission",
                    "write-process:ask-user",
                ],
            )],
            switches: &[],
            valued: &["--permission"],
            model: &["--model", "-m"],
            after: &[],
        },
        "cline" => Grammar {
            levels: &[
                (Access::Ask, &["--auto-approve", "false"]),
                (Access::Full, &["--yolo"]),
            ],
            switches: &["-y", "--yolo"],
            valued: &["--auto-approve"],
            model: &["--model", "-m"],
            after: &[],
        },
        "droid" => Grammar {
            levels: &[
                (Access::Ask, &[]),
                (Access::Full, &["--skip-permissions-unsafe"]),
            ],
            switches: &["--skip-permissions-unsafe"],
            valued: &["--auto"],
            model: &["--model", "-m"],
            after: &[],
        },
        "devin" => Grammar {
            levels: &[
                (Access::Ask, &[]),
                (Access::AcceptEdits, &["--permission-mode", "accept-edits"]),
                (Access::Auto, &["--permission-mode", "smart"]),
                (Access::Full, &["--permission-mode", "dangerous"]),
            ],
            switches: &[],
            valued: &["--permission-mode"],
            model: &["--model"],
            after: &[],
        },
        "kilo" => Grammar {
            levels: &[(Access::Ask, &[]), (Access::Full, &["--auto"])],
            switches: &["--auto", "--yolo", "--dangerously-skip-permissions"],
            valued: &[],
            model: &["--model", "-m"],
            after: &[],
        },
        "codebuddy" => Grammar {
            levels: &[
                (Access::Ask, &[]),
                (Access::AcceptEdits, &["--permission-mode", "acceptEdits"]),
                (Access::Auto, &["--permission-mode", "auto"]),
                (Access::Full, &["--dangerously-skip-permissions"]),
            ],
            switches: &["-y", "--dangerously-skip-permissions"],
            valued: &["--permission-mode"],
            model: &["--model"],
            after: &[],
        },
        "qodercli" => Grammar {
            levels: &[
                (Access::Ask, &[]),
                (Access::AcceptEdits, &["--permission-mode", "accept_edits"]),
                (Access::Auto, &["--permission-mode", "auto"]),
                (Access::Full, &["--yolo"]),
            ],
            switches: &["--yolo", "--dangerously-skip-permissions"],
            valued: &["--permission-mode"],
            model: &["--model", "-m"],
            after: &[],
        },
        "vibe" => Grammar {
            levels: &[
                (Access::Ask, &["--approval-policy", "ask"]),
                (Access::AcceptEdits, &["--approval-policy", "accept-edits"]),
                (Access::Auto, &["--approval-policy", "smart-approve"]),
                (Access::Full, &["--auto-approve"]),
            ],
            switches: &["--auto-approve", "--yolo", "--smart-approve"],
            valued: &["--approval-policy"],
            model: &["--model"],
            after: &[],
        },
        "junie" => Grammar {
            levels: &[(Access::Ask, &[]), (Access::Full, &["--brave"])],
            switches: &["--brave", "--act-as-interactive"],
            valued: &[],
            model: &["--model"],
            after: &[],
        },
        "autohand" => Grammar {
            levels: &[
                (Access::Ask, &["--set", "defaultInteractionMode=default"]),
                (Access::Full, &["--unrestricted"]),
            ],
            switches: &[
                "--unrestricted",
                "--restricted",
                "--yes",
                "--y",
                "-y",
                "--yolo",
            ],
            valued: &["--set"],
            model: &["--model"],
            after: &[],
        },
        "omp" => Grammar {
            levels: &[
                (Access::Ask, &["--approval-mode", "always-ask"]),
                (Access::AcceptEdits, &["--approval-mode", "write"]),
                (Access::Full, &["--auto-approve"]),
            ],
            switches: &["--auto-approve", "--yolo"],
            valued: &["--approval-mode"],
            model: &["--model"],
            after: &[],
        },
        "hermes" => Grammar {
            levels: &[(Access::Ask, &[]), (Access::Full, &["--yolo"])],
            switches: &["--yolo"],
            valued: &[],
            model: &["--model", "-m"],
            after: &["chat"],
        },
        "mimo" => Grammar {
            levels: &[
                (Access::Ask, &[]),
                (Access::Full, &["--dangerously-skip-permissions"]),
            ],
            switches: &["--dangerously-skip-permissions", "--yolo", "--never-ask"],
            valued: &[],
            model: &["--model", "-m"],
            after: &[],
        },
        _ => return None,
    })
}

/// Switches that are other names for Full access.
pub(super) const FULL_ALIASES: &[&str] = &[
    "--yolo",
    "-y",
    "-f",
    "--allow-all",
    "-a",
    "--dangerously-skip-permissions",
];
