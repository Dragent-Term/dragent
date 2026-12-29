//! What an agent in a chat gets from Dragent: its `dragent` command and
//! tools, and the chat's id, by which they know who asks.

use std::path::Path;

use dragent_acp::ToolsServer;
use uuid::Uuid;

use crate::agent_capture::{claude_dragent_tools, codex_dragent_config};
use crate::agent_skills::{self, AGENT_PANE_ENV};

/// Said to an agent as its chat starts, besides what the tools say of
/// themselves.
const LOOK: &str = "The person reads you in Dragent, where pictures show in your answer. When you changed something \
that can be seen (a page, a screen, a chart) and it can run here, look at it before you say it is done: open its \
http address with browser_open (serve a plain HTML file first) and take browser_screenshot (a desktop app: \
computer_snapshot). You get the picture and the person sees it under your step. Look at it closely, fix what looks \
wrong and look again. Then show the last one in your answer as a Markdown image, ![what it shows](full path), with the \
path the tool gave. When you change a design that is there already, take one before you begin and show both, before and \
after. When it has a light and a dark look, check both. Skip all of this when nothing visible changed, when it can't \
run here, or when the person says so: a small job stays quick.

What the person has open in Dragent's editor comes with their message when it changed: \"this file\" and \"here\" mean \
the one in front. When they ask you to open or show a file, open it there with editor_open; a file's name or the end of \
its path is enough. editor_list says what is open now, panes_list which terminals there are (also those below the \
editor), pane_read what one shows.";

/// Add them to the command `program args` started with `env`; what it gives
/// back goes to the agents that take tools over their protocol.
pub(super) fn give(
    agent: &str,
    chat: Uuid,
    closed: super::closing::Closing,
    args: &mut Vec<String>,
    env: &mut Vec<(String, String)>,
) -> Vec<ToolsServer> {
    let Some(launcher) = agent_skills::dragent_launcher() else {
        return Vec::new();
    };
    let pane = chat.to_string();
    let look = match closed.about() {
        Some(about) => format!("{}\n\n{about}", look(&launcher)),
        None => look(&launcher),
    };
    let mut servers = Vec::new();
    match agent {
        "claude" => args.extend([
            "--mcp-config".into(),
            claude_dragent_tools(&launcher, &pane),
            "--append-system-prompt".into(),
            look,
        ]),
        "codex" => {
            let mut command = std::process::Command::new(agent);
            command.envs(env.iter().map(|(key, value)| (key, value)));
            args.extend(with_look(codex_dragent_config(&command, &pane), &look));
        }
        _ => servers.push(server(&launcher, &pane, look)),
    }
    if let Some(folder) = launcher.parent() {
        on_path(folder, env);
    }
    env.push((dragent_paths::AGENT_COMMAND_ENV.into(), launcher.to_string_lossy().into_owned()));
    env.push((AGENT_PANE_ENV.into(), pane));
    servers
}

/// [`LOOK`], and where the agent's own `dragent` is: a login shell may lose it
/// from the path, or find another edition's first.
fn look(launcher: &Path) -> String {
    format!(
        "{LOOK}\n\nYour `dragent` command is `{}`. Use that path when your shell doesn't find `dragent`, or \
         when it says Dragent isn't running or you aren't in a team: it may be another copy's.",
        launcher.display()
    )
}

/// Codex's options with `look` in the instructions, unless the person's own
/// are left as they are.
fn with_look(mut args: Vec<String>, look: &str) -> Vec<String> {
    const KEY: &str = "developer_instructions=";
    for arg in &mut args {
        let words = arg.strip_prefix(KEY).and_then(|text| serde_json::from_str::<String>(text).ok());
        if let Some(words) = words {
            *arg = format!("{KEY}{}", serde_json::Value::from(format!("{words}\n\n{look}")));
        }
    }
    args
}

/// Dragent's tools server. Some agents start it with next to nothing of their
/// own environment, so what it needs is spelt out.
/// Which service a copy built for development talks to. Some agents start
/// their tools without it, and those then take the person for signed out.
const SERVICE_ENV: [&str; 2] = ["DRAGENT_DEV_SERVER", "DRAGENT_WEB_ORIGIN"];

fn server(launcher: &Path, pane: &str, look: String) -> ToolsServer {
    let passed = crate::remote_mcp::DISPATCH_ENV
        .iter()
        .chain(&SERVICE_ENV)
        .filter_map(|key| Some((key.to_string(), std::env::var(key).ok()?)));
    ToolsServer {
        name: "dragent".into(),
        command: launcher.to_string_lossy().into_owned(),
        args: vec!["mcp".into()],
        env: std::iter::once((AGENT_PANE_ENV.to_string(), pane.to_string())).chain(passed).collect(),
        about: Some(look),
    }
}

/// `dragent` is found first in `folder`.
fn on_path(folder: &Path, env: &mut Vec<(String, String)>) {
    let own = env.iter().position(|(key, _)| key.eq_ignore_ascii_case("PATH"));
    let now = own
        .map(|at| env[at].1.clone().into())
        .or_else(|| std::env::var_os("PATH"))
        .unwrap_or_default();
    let folders = std::iter::once(folder.to_path_buf()).chain(std::env::split_paths(&now));
    let Ok(joined) = std::env::join_paths(folders) else {
        return;
    };
    let joined = joined.to_string_lossy().into_owned();
    match own {
        Some(at) => env[at].1 = joined,
        None => env.push(("PATH".into(), joined)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_is_told_to_look_at_its_work_after_what_it_is_told_already() {
        let args = with_look(vec!["-c".into(), "developer_instructions=\"Hi \\\"you\\\"\"".into()], &look(Path::new("/d/dragent")));
        let words: String = serde_json::from_str(args[1].strip_prefix("developer_instructions=").unwrap()).unwrap();
        assert!(words.starts_with("Hi \"you\"\n\nThe person reads"));
        assert!(words.contains("Your `dragent` command is `/d/dragent`."));
        assert_eq!(with_look(vec!["-c".into(), "a=1".into()], "x"), ["-c", "a=1"]);
    }

    #[test]
    fn the_tools_server_knows_its_chat() {
        let server = server(Path::new("/bin/dragent"), "7", String::new());
        assert_eq!((server.command.as_str(), server.args), ("/bin/dragent", vec!["mcp".to_string()]));
        assert!(server.env.contains(&(AGENT_PANE_ENV.to_string(), "7".to_string())));
    }

    #[test]
    fn the_command_comes_first_on_the_path_the_agent_already_had() {
        let mut env = vec![("PATH".to_string(), "/usr/bin".to_string())];
        on_path(Path::new("/dragent/bin"), &mut env);
        let folders: Vec<_> = std::env::split_paths(&env[0].1).collect();
        assert_eq!(folders[0], Path::new("/dragent/bin"));
        assert_eq!(folders[1], Path::new("/usr/bin"));
        assert_eq!(env.len(), 1);
    }
}
