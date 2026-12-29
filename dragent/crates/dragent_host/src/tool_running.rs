//! Whether a command-line tool runs anywhere on this computer, in Dragent or
//! not. Replacing an agent's files under a live session can break it.

use std::path::Path;

use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

/// `args` is a run of `tool`: the program itself, or an interpreter running
/// it (`node …/bin/codex`, `node …/codex.js`).
fn runs(args: &[String], tool: &str) -> bool {
    args.iter().take(2).any(|arg| {
        // Windows paths are split by hand: `Path` only knows its own.
        let name = Path::new(arg.rsplit('\\').next().unwrap_or(arg))
            .file_name()
            .map(|name| name.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let name = [".js", ".mjs", ".cjs", ".exe", ".cmd"]
            .iter()
            .find_map(|end| name.strip_suffix(end))
            .unwrap_or(&name);
        name == tool
    })
}

/// Those of `tools` with at least one process running now.
pub fn running(tools: &[&str]) -> Vec<String> {
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always),
    );
    let commands: Vec<Vec<String>> = system
        .processes()
        .values()
        .map(|process| {
            process
                .cmd()
                .iter()
                .take(2)
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect()
        })
        .collect();
    tools
        .iter()
        .filter(|tool| commands.iter().any(|args| runs(args, tool)))
        .map(|tool| tool.to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_is_found_however_it_was_started() {
        let run = |args: &[&str]| args.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        assert!(runs(&run(&["claude", "--resume"]), "claude"));
        assert!(runs(&run(&["/opt/homebrew/bin/claude"]), "claude"));
        assert!(runs(&run(&["node", "/usr/local/bin/codex"]), "codex"));
        assert!(runs(
            &run(&["node", "/x/@openai/codex/bin/codex.js"]),
            "codex"
        ));
        assert!(runs(&run(&["C:\\npm\\codex.exe"]), "codex"));
        // A mention further along, or another program, isn't a run.
        assert!(!runs(&run(&["tail", "-F", "/tmp/codex"]), "codex"));
        assert!(!runs(&run(&["codex-code-mode-host"]), "codex"));
        assert!(!runs(&run(&[]), "codex"));
    }
}
