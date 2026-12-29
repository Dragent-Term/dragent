//! Running a shell block of a reply: which blocks are commands, and who runs
//! them. Nothing offers to run unless the view drawing the reply says how.

use std::cell::RefCell;
use std::rc::Rc;

use warpui::EventContext;

type Run = Rc<dyn Fn(&str, &mut EventContext)>;

thread_local! {
    static RUN: RefCell<Vec<Run>> = const { RefCell::new(Vec::new()) };
}

pub struct CommandsRun;

impl Drop for CommandsRun {
    fn drop(&mut self) {
        RUN.with(|held| held.borrow_mut().pop());
    }
}

/// Until the guard goes, shell blocks drawn have a Run button that hands
/// their command to `run`.
#[must_use]
pub fn commands_run(run: impl Fn(&str, &mut EventContext) + 'static) -> CommandsRun {
    RUN.with(|held| held.borrow_mut().push(Rc::new(run)));
    CommandsRun
}

/// The command in a block written as `language`, and how to run it, when it
/// can be.
pub(crate) fn runnable(code: &str, language: Option<&str>) -> Option<(String, Run)> {
    let run = RUN.with(|held| held.borrow().last().cloned())?;
    Some((command_in(code, language?)?, run))
}

/// What a person would type of a shell block: a transcript gives only the
/// lines after its prompts.
fn command_in(code: &str, language: &str) -> Option<String> {
    let transcript = match language.to_ascii_lowercase().as_str() {
        "sh" | "bash" | "zsh" | "shell" | "fish" => false,
        "console" | "shell-session" | "shellsession" | "terminal" => true,
        "powershell" | "pwsh" | "ps1" if cfg!(windows) => false,
        _ => return None,
    };
    let prompts = code.lines().any(|line| line.starts_with("$ "));
    if transcript && !prompts {
        return None;
    }
    let mut lines = Vec::new();
    let mut goes_on = false;
    for line in code.lines() {
        let line = match line.strip_prefix("$ ") {
            Some(typed) => typed,
            // The rest of a command cut with a backslash, or a plain block.
            None if goes_on || !prompts => line,
            None => continue,
        };
        goes_on = line.ends_with('\\');
        lines.push(line);
    }
    let command = lines.join("\n").trim().to_string();
    let does_something = command
        .lines()
        .any(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'));
    does_something.then_some(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shell_block_is_its_own_command() {
        assert_eq!(command_in("cargo test\n", "bash").as_deref(), Some("cargo test"));
        assert_eq!(command_in("a \\\n  b\nc\n", "sh").as_deref(), Some("a \\\n  b\nc"));
        assert_eq!(command_in("# only a note\n", "sh"), None);
        assert_eq!(command_in("let x = 1;", "rust"), None);
    }

    #[test]
    fn a_transcript_gives_only_what_was_typed() {
        let shown = "$ git add . \\\n  --all\nwarning: line endings\n$ git status\nclean\n";
        let typed = "git add . \\\n  --all\ngit status";
        assert_eq!(command_in(shown, "console").as_deref(), Some(typed));
        assert_eq!(command_in(shown, "bash").as_deref(), Some(typed));
        assert_eq!(command_in("just output\n", "console"), None);
    }

    #[test]
    fn nothing_runs_without_someone_to_run_it() {
        assert!(runnable("ls", Some("sh")).is_none());
        let guard = commands_run(|_, _| {});
        assert_eq!(runnable("ls", Some("sh")).unwrap().0, "ls");
        assert!(runnable("ls", None).is_none());
        drop(guard);
        assert!(runnable("ls", Some("sh")).is_none());
    }
}
