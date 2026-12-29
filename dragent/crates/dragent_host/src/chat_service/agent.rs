//! Starting the agent behind a chat, with the account and tools the terminal
//! agents use.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use dragent_acp::{ChatDriver, SetVia};
use uuid::Uuid;

pub use super::closing::Closing;
use super::wall;
use crate::agent_accounts::{self, LaunchEnv, Registry, Selection};
use crate::chat::Access;
use crate::host_tools;

/// What an agent is started with.
#[derive(Clone, Debug)]
pub struct Launch {
    /// The chat it works in.
    pub chat: Uuid,
    /// The agent's CLI name: "claude", "codex".
    pub agent: String,
    /// "system", or an account profile's id.
    pub account: String,
    pub folder: PathBuf,
    pub access: Access,
    pub closed: Closing,
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// Why an agent didn't start, in words for the person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartError {
    NotInstalled(String),
    SignIn(String),
    Other(String),
}

/// Starts agents. Tests put a scripted one here.
pub trait StartAgent: Send + Sync {
    /// Refuse an agent that can't be a chat, or isn't here, without starting it.
    fn check(&self, launch: &Launch) -> Result<(), StartError>;
    /// Start it; the session is opened by the caller.
    fn start(&self, launch: &Launch) -> Result<Arc<dyn ChatDriver>, StartError>;
    /// The same, for no chat and without Dragent's tools.
    fn start_alone(&self, launch: &Launch) -> Result<Arc<dyn ChatDriver>, StartError> {
        Err(StartError::Other(format!("{} can't be asked here.", name(&launch.agent))))
    }
}

/// The agents installed on this computer.
pub struct InstalledAgents;

struct Command {
    program: PathBuf,
    args: Vec<String>,
    env: Vec<(String, String)>,
    tools: Vec<dragent_acp::ToolsServer>,
}

impl StartAgent for InstalledAgents {
    fn check(&self, launch: &Launch) -> Result<(), StartError> {
        command(launch).map(|_| ())
    }

    fn start(&self, launch: &Launch) -> Result<Arc<dyn ChatDriver>, StartError> {
        start_with(command(launch)?, launch)
    }

    fn start_alone(&self, launch: &Launch) -> Result<Arc<dyn ChatDriver>, StartError> {
        start_with(command_with(launch, false)?, launch)
    }
}

fn start_with(command: Command, launch: &Launch) -> Result<Arc<dyn ChatDriver>, StartError> {
    let driver = dragent_acp::start_chat(
        &launch.agent,
        &command.program,
        &command.args,
        &launch.folder,
        &command.env,
        command.tools,
    )
    .map_err(|error| {
        StartError::Other(format!("Couldn't start {}: {error}", name(&launch.agent)))
    })?;
    choose_before_open(driver.as_ref(), launch)?;
    Ok(driver)
}

/// Start `agent` with nothing of Dragent's, only to see whether it opens.
pub(super) fn start_bare(agent: &str, account: &str, folder: &Path) -> Result<Arc<dyn ChatDriver>, StartError> {
    let command = command_with(&bare(agent, account, folder), false)?;
    dragent_acp::start_chat(agent, &command.program, &command.args, folder, &command.env, Vec::new())
        .map_err(|error| StartError::Other(error.to_string()))
}

fn bare(agent: &str, account: &str, folder: &Path) -> Launch {
    Launch {
        chat: Uuid::nil(),
        agent: agent.into(),
        account: account.into(),
        folder: folder.into(),
        access: Access::Full,
        closed: Closing::default(),
        model: None,
        effort: None,
    }
}

/// `agent`'s program with `args` instead of a chat, for `account`.
pub(super) fn plain_command(
    agent: &str,
    account: &str,
    folder: &Path,
    args: &[&str],
) -> Result<std::process::Command, StartError> {
    let made = command_with(&bare(agent, account, folder), false)?;
    let mut command = std::process::Command::new(made.program);
    command.args(made.args).args(args).envs(made.env).current_dir(folder);
    Ok(command)
}

/// The drivers of these agents own their access, so it is never put on the
/// command line too: a flag there would outlive a later, lower choice.
fn choose_before_open(driver: &dyn ChatDriver, launch: &Launch) -> Result<(), StartError> {
    let access = mode_names(launch.access)[0];
    driver
        .set_option("", &SetVia::Mode, access)
        .map_err(|error| StartError::Other(format!("Couldn't set its access: {error}")))?;
    // Best told now, or it would start twice; the chat checks both later.
    if let Some(model) = &launch.model {
        let _ = driver.set_option("", &SetVia::Model, model);
    }
    if let Some(effort) = &launch.effort {
        let _ = driver.set_option("", &SetVia::ConfigOption("effort".into()), effort);
    }
    Ok(())
}

/// Why `agent` doesn't work on an access level it can't be held to.
fn cannot_keep(agent: &str) -> String {
    let name = name(agent);
    match Access::AcceptEdits.kept_by(agent) {
        true => format!("{name} edits files without asking first. Choose Accept edits, Full access or Plan."),
        false => format!("{name} can't ask before it does something. Choose Full access to use it."),
    }
}

/// The agent's name as the person knows it.
pub fn name(agent: &str) -> &str {
    dragent_acp::chat_agent(agent).map_or(agent, |known| known.name)
}

fn command(launch: &Launch) -> Result<Command, StartError> {
    command_with(launch, true)
}

/// `tools`: with Dragent's own tools for the chat.
fn command_with(launch: &Launch, tools: bool) -> Result<Command, StartError> {
    let agent = launch.agent.as_str();
    let (_, program, _) = dragent_acp::driver_for(agent)
        .ok_or_else(|| StartError::Other(format!("{agent} can't be used in an agent chat.")))?;
    if !launch.access.kept_by(agent) {
        return Err(StartError::Other(cannot_keep(agent)));
    }
    if !launch.folder.is_dir() {
        return Err(StartError::Other(format!(
            "The folder {} doesn't exist.",
            launch.folder.display()
        )));
    }
    let (account, own_program) = account(agent, &launch.account).map_err(StartError::Other)?;
    let tool = host_tools::command(own_program.as_deref().unwrap_or(program));
    let mut env: Vec<(String, String)> = tool
        .get_envs()
        .filter_map(|(key, value)| {
            Some((
                key.to_string_lossy().into_owned(),
                value?.to_string_lossy().into_owned(),
            ))
        })
        .collect();
    let path = env
        .iter()
        .find(|(key, _)| key == "PATH")
        .map(|(_, path)| path.into());
    let found = find(
        tool.get_program(),
        path.or_else(|| std::env::var_os("PATH")),
    )
    .ok_or_else(|| {
        StartError::NotInstalled(format!("{} isn't installed on this computer.", name(agent)))
    })?;
    // Sees through the script npm installs on Windows.
    let resolved = crate::agent_launch::agent_command(&found.to_string_lossy());
    let mut args: Vec<String> = resolved
        .get_args()
        .chain(tool.get_args())
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let mut unset = account.unset;
    if launch.closed.files {
        // Not what the chosen account signs in with, which is added next.
        let around = std::env::vars_os().filter_map(|(key, _)| key.into_string().ok());
        unset.extend(
            env.iter()
                .map(|(key, _)| key.clone())
                .chain(around)
                .filter(|key| wall::is_secret_variable(key, agent))
                .filter(|key| !account.set.iter().any(|(set, _)| set == key)),
        );
        env.retain(|(key, _)| !unset.contains(key));
        unset.sort();
        unset.dedup();
    }
    env.extend(account.set);
    let tools = match tools {
        true => super::tools::give(agent, launch.chat, launch.closed, &mut args, &mut env),
        false => Vec::new(),
    };
    let mut command = Command {
        program: resolved.get_program().into(),
        args,
        env,
        tools,
    };
    // Set when Dragent itself was started from inside Claude Code, which
    // then refuses to run.
    unset.push("CLAUDECODE".into());
    unset.retain(|key| std::env::var_os(key).is_some());
    without(&mut command, unset);
    if !suggests_next(&std::fs::read(dragent_paths::home().join("app_settings.json")).unwrap_or_default()) {
        command.env.push(dragent_acp::no_suggestions());
    }
    if launch.closed.files {
        close_secrets(&mut command, launch);
    }
    Ok(command)
}

/// Settings → Agents → Message box → "Suggest the next message", on until
/// the person switches it off.
fn suggests_next(settings: &[u8]) -> bool {
    let settings: serde_json::Value = serde_json::from_slice(settings).unwrap_or_default();
    settings.pointer("/chat_box/suggest_next") != Some(&serde_json::Value::Bool(false))
}

/// Put the wall around `command`, or as much as there is of one here.
fn close_secrets(command: &mut Command, launch: &Launch) {
    use dragent_acp::SecretsClosed;
    let set = |name: &str| command.env.iter().any(|(key, _)| key == name) || std::env::var_os(name).is_some();
    let walled = wall::around(
        command.program.clone(),
        command.args.clone(),
        &launch.agent,
        &launch.folder,
        wall::holds_to_reading(&launch.agent, launch.access),
        launch.closed.logins,
        &set,
    );
    let certificates = wall::certificates(&launch.agent, launch.closed.logins, &set);
    let how = match walled {
        Some((program, args)) => {
            command.env.extend(certificates);
            command.program = program;
            command.args = args;
            // One wall can't be put up inside another.
            command.env.extend(["GEMINI_SANDBOX", "QWEN_SANDBOX"].map(|key| (key.to_string(), "false".to_string())));
            SecretsClosed::BySystem
        }
        None => SecretsClosed::ByAgent,
    };
    command.env.push(how.variable());
}

/// The account's environment, and its own copy of the agent when it has one.
fn account(agent: &str, account: &str) -> Result<(LaunchEnv, Option<String>), String> {
    match Selection::parse(account)? {
        Selection::System => Ok((LaunchEnv::default(), None)),
        choice => {
            let registry = Registry::load()?;
            let binding = registry.resolve(agent, None, &choice)?;
            let own = registry
                .profiles
                .iter()
                .find(|profile| binding.selection == Selection::Profile(profile.id))
                .and_then(|profile| profile.config.binary_path.as_deref())
                .map(|path| {
                    agent_accounts::expand_home(path)
                        .to_string_lossy()
                        .into_owned()
                });
            Ok((agent_accounts::launch_env(&binding)?, own))
        }
    }
}

fn find(program: &std::ffi::OsStr, path: Option<std::ffi::OsString>) -> Option<PathBuf> {
    let as_path = Path::new(program);
    if as_path.is_absolute() {
        return as_path.is_file().then(|| as_path.to_path_buf());
    }
    let dirs: Vec<PathBuf> = std::env::split_paths(&path?).collect();
    host_tools::find_in(program.to_str()?, &dirs)
}

/// The drivers only add to the environment, so variables that must not reach
/// the agent (another account's key) are taken out by `env`.
fn without(command: &mut Command, unset: Vec<String>) {
    if unset.is_empty() {
        return;
    }
    #[cfg(unix)]
    {
        let mut args: Vec<String> = unset
            .into_iter()
            .flat_map(|key| ["-u".to_string(), key])
            .collect();
        args.push(command.program.to_string_lossy().into_owned());
        args.append(&mut command.args);
        command.program = "/usr/bin/env".into();
        command.args = args;
    }
    // An empty variable reads as none there.
    #[cfg(not(unix))]
    command
        .env
        .extend(unset.into_iter().map(|key| (key, String::new())));
}

/// The names agents that switch access while running give `access`.
pub fn mode_names(access: Access) -> &'static [&'static str] {
    match access {
        Access::Plan => &["plan"],
        Access::Ask => &["ask", "default"],
        Access::AcceptEdits => &["accept_edits", "acceptEdits"],
        Access::Full => &["full", "bypassPermissions"],
    }
}

pub fn access_named(mode: &str) -> Option<Access> {
    [Access::Plan, Access::Ask, Access::AcceptEdits, Access::Full]
        .into_iter()
        .find(|access| mode_names(*access).contains(&mode))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn chat_agents_never_see_variables_of_another_account() {
        // SAFETY: a name nothing else reads.
        unsafe { std::env::set_var("DRAGENT_CHAT_TEST_OTHER_KEY", "secret") };
        let mut command = Command {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                "echo [$DRAGENT_CHAT_TEST_OTHER_KEY] \"$1\"".into(),
                "sh".into(),
                "kept arg".into(),
            ],
            env: Vec::new(),
            tools: Vec::new(),
        };
        without(&mut command, vec!["DRAGENT_CHAT_TEST_OTHER_KEY".into()]);
        let out = std::process::Command::new(&command.program)
            .args(&command.args)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "[] kept arg\n");
    }

    #[test]
    fn chat_access_is_only_what_the_agent_can_be_held_to() {
        for access in [Access::Plan, Access::Ask, Access::AcceptEdits, Access::Full] {
            assert_eq!(access.for_agent("claude"), access);
            assert_eq!(access.for_agent("amp"), Access::Full);
        }
        assert_eq!(Access::Ask.for_agent("cursor-agent"), Access::AcceptEdits);
        assert_eq!(Access::Plan.for_agent("cursor-agent"), Access::Plan);
    }

    #[test]
    fn suggestions_are_on_until_switched_off() {
        assert!(suggests_next(b""));
        assert!(suggests_next(br#"{"chat_box": {"steer_on_enter": true}}"#));
        assert!(!suggests_next(br#"{"chat_box": {"suggest_next": false}}"#));
    }

    #[test]
    fn chat_start_refuses_what_cannot_run() {
        let folder = std::env::temp_dir();
        let launch = |agent: &str, account: &str, folder: &Path| Launch {
            chat: Uuid::nil(),
            agent: agent.into(),
            account: account.into(),
            folder: folder.into(),
            access: Access::Ask,
            closed: Closing::default(),
            model: None,
            effort: None,
        };
        let refused = |launch: Launch| InstalledAgents.check(&launch).expect_err("refused");
        assert!(matches!(
            refused(launch("nothing", "system", &folder)),
            StartError::Other(_)
        ));
        assert!(matches!(
            refused(launch("claude", "system", Path::new("/no/such/folder"))),
            StartError::Other(_)
        ));
        assert!(matches!(
            refused(launch("claude", "not-an-account", &folder)),
            StartError::Other(_)
        ));
        // Access they can't be held to, whether installed or not.
        for (agent, words) in [("amp", "Choose Full access"), ("cursor-agent", "Choose Accept edits")] {
            let StartError::Other(why) = refused(launch(agent, "system", &folder)) else {
                panic!("{agent} isn't refused for its access");
            };
            assert!(why.contains(words), "{why}");
        }
    }
}
