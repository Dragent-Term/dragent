//! What setting an agent up does to this computer.

use std::ffi::OsString;
use std::sync::{mpsc, Mutex, PoisonError};

use dragent_host::development::{execute, AccountsRequest, AccountsResponse, DevelopmentRequest, DevelopmentResponse};
use dragent_host::{host_tools, provider_accounts};
use dragent_pty::{Quiet, Said};

use crate::i18n::translate;
use crate::settings::tool_catalog::{self, Os};
use crate::workspace::PromptAgent;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Installed {
    Yes,
    No { needs_node: bool },
}

/// All of these wait: background threads only.
pub(crate) trait World: Send + Sync {
    fn installed(&self, agent: PromptAgent) -> Installed;
    /// Run its installer, or say why it failed.
    fn install(&self, agent: PromptAgent) -> Result<(), String>;
    /// Whether it lets the person in; `None` when it can't tell.
    fn lets_in(&self, agent: PromptAgent, again: bool) -> Option<bool>;
    /// Asking it while it signs in costs little and changes nothing.
    fn can_tell(&self, agent: PromptAgent) -> bool;
    fn sign_in(&self, agent: PromptAgent) -> Result<(Quiet, mpsc::Receiver<Said>), String>;
    /// It can be used now.
    fn ready(&self, agent: PromptAgent);
    /// Nothing in it may be done for real.
    fn is_still(&self) -> bool {
        false
    }
}

/// Where nothing happens, for pictures of the screens.
pub(crate) struct Nowhere;

impl World for Nowhere {
    fn installed(&self, _: PromptAgent) -> Installed {
        Installed::No { needs_node: false }
    }
    fn install(&self, _: PromptAgent) -> Result<(), String> {
        Err(String::new())
    }
    fn lets_in(&self, _: PromptAgent, _: bool) -> Option<bool> {
        None
    }
    fn can_tell(&self, _: PromptAgent) -> bool {
        false
    }
    fn sign_in(&self, _: PromptAgent) -> Result<(Quiet, mpsc::Receiver<Said>), String> {
        Err(String::new())
    }
    fn ready(&self, _: PromptAgent) {}
    fn is_still(&self) -> bool {
        true
    }
}

pub(crate) struct ThisComputer;

fn found(program: &str) -> bool {
    host_tools::lookup(&[program.to_string()]).iter().any(|(_, found)| *found)
}

fn path() -> Option<OsString> {
    std::env::join_paths(host_tools::search_dirs()).ok()
}

impl World for ThisComputer {
    fn installed(&self, agent: PromptAgent) -> Installed {
        let key = agent.command_key();
        if found(key) {
            return Installed::Yes;
        }
        let with_npm = agent.install_command().is_some_and(|command| command.starts_with("npm "));
        let other = cfg!(unix) && agent.installer_without_npm().is_some();
        Installed::No { needs_node: with_npm && !other && !found("npm") }
    }

    fn install(&self, agent: PromptAgent) -> Result<(), String> {
        // Two at once can break each other.
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        let key = agent.command_key();
        let checked = tool_catalog::recommended(key, Os::of(std::env::consts::OS)).map(|method| method.install);
        let command = checked.filter(|_| cfg!(unix)).or_else(|| agent.install_command().map(str::to_string));
        let command = command.ok_or_else(|| {
            translate("agent-setup.no-installer", "It has no installer Dragent can run.")
        })?;
        let log = dragent_paths::home().join("logs").join(format!("install-{key}.log"));
        run(&command, &log).map_err(|why| {
            if why == crate::workspace::agent_updates::NEEDS_PASSWORD {
                translate(
                    "agent-setup.needs-password",
                    "Installing it needs your administrator password, so Dragent can't do it by itself. Pick another agent, or install this one yourself.",
                )
            } else {
                why
            }
        })
    }

    fn lets_in(&self, agent: PromptAgent, again: bool) -> Option<bool> {
        // It has free models that need no account.
        if agent == PromptAgent::OpenCode {
            return Some(true);
        }
        let provider = agent.command_key().to_string();
        let asked = DevelopmentRequest::Accounts(AccountsRequest::LetsIn { provider, target: None, again });
        match execute(asked) {
            Ok(DevelopmentResponse::Accounts(AccountsResponse::Status(who))) if !who.unknown && who.error.is_none() => {
                Some(who.signed_in)
            }
            _ => None,
        }
    }

    fn can_tell(&self, agent: PromptAgent) -> bool {
        matches!(agent, PromptAgent::Claude | PromptAgent::Codex | PromptAgent::Cursor)
    }

    fn sign_in(&self, agent: PromptAgent) -> Result<(Quiet, mpsc::Receiver<Said>), String> {
        let key = agent.command_key();
        let how = provider_accounts::sign_in(key)
            .ok_or_else(|| translate("agent-setup.no-sign-in", "It has no sign-in Dragent can start."))?;
        let mut words: Vec<OsString> = match host_tools::launch_words(key) {
            Some(words) => words.into_iter().map(OsString::from).collect(),
            // npm's `.cmd` files only start through the command prompt.
            None if cfg!(windows) => ["cmd", "/C", key].map(OsString::from).to_vec(),
            None => {
                let dirs = host_tools::search_dirs();
                let program = host_tools::find_in(key, &dirs).map(OsString::from);
                vec![program.unwrap_or_else(|| key.into())]
            }
        };
        words.extend(how.args.iter().map(OsString::from));
        let env: Vec<_> = path().map(|path| ("PATH".into(), path)).into_iter().collect();
        let folder = dirs::home_dir().unwrap_or_else(std::env::temp_dir);
        dragent_pty::run_quietly(&words, &env, &folder).map_err(|error| format!("{error:#}"))
    }

    fn ready(&self, agent: PromptAgent) {
        let key = agent.command_key();
        crate::agent_offer::told(key, false);
        crate::agent_offer::switch(key, true);
        let mut settings = crate::settings::AppSettings::load();
        if settings.agent.default_agent.is_none() {
            settings.agent.default_agent = Some(key.to_string());
            settings.save();
        }
    }
}

#[cfg(not(windows))]
fn run(command: &str, log: &std::path::Path) -> Result<(), String> {
    crate::workspace::agent_updates::run(command, log, None)
}

#[cfg(windows)]
fn run(command: &str, log: &std::path::Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt as _;
    let _ = log;
    let mut process = std::process::Command::new("cmd");
    // As typed: the command holds its own quotes.
    process.raw_arg("/C").raw_arg(command).stdin(std::process::Stdio::null()).creation_flags(0x0800_0000);
    if let Some(path) = path() {
        process.env("PATH", path);
    }
    let output = process.output().map_err(|error| error.to_string())?;
    if output.status.success() {
        return Ok(());
    }
    let said = [output.stdout, output.stderr].concat();
    Err(crate::workspace::agent_updates::reason(&String::from_utf8_lossy(&said)))
}
