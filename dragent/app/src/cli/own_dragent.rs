//! With two editions on one machine, an agent's login shell may find the
//! other one's `dragent` first: its commands would act in an app that knows
//! nothing of the agent. A command run by an agent goes to the Dragent that
//! started it.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use dragent_paths::AGENT_COMMAND_ENV;

/// The command to hand over to, if `named` isn't this edition's own.
fn other(named: Option<OsString>, home: &Path, is_file: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let command = PathBuf::from(named?);
    (command.is_absolute() && !command.starts_with(home) && is_file(&command)).then_some(command)
}

/// Run this command with the Dragent that started the agent, if that is
/// another one: the exit code to end with.
pub(super) fn hand_over(args: &[String]) -> Option<i32> {
    let command = other(std::env::var_os(AGENT_COMMAND_ENV), &dragent_paths::home(), Path::is_file)?;
    // Handed over once: whichever answers, it doesn't pass it on.
    let status = std::process::Command::new(command).args(args).env_remove(AGENT_COMMAND_ENV).status().ok()?;
    Some(status.code().unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agents_command_goes_to_the_dragent_that_started_it() {
        let dir = std::env::temp_dir();
        let (home, theirs) = (dir.join("mine"), dir.join("theirs/bin/dragent"));
        let to = |named: Option<&Path>, there: bool| {
            other(named.map(|path| path.as_os_str().to_owned()), &home, |_| there)
        };
        assert_eq!(to(Some(&theirs), true), Some(theirs.clone()));
        assert_eq!(to(Some(&home.join("bin/dragent")), true), None);
        assert_eq!(to(Some(&home.join("organisations/a/bin/dragent")), true), None);
        assert_eq!(to(Some(&theirs), false), None);
        assert_eq!(to(Some(Path::new("dragent")), true), None);
        assert_eq!(to(None, true), None);
    }
}
