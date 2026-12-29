//! Agents started for someone else (a team's lead, the command line) that
//! work in an agent chat: the chat is made and given its task in the
//! background, then shown as a tab without taking the front.

use std::path::{Path, PathBuf};

use dragent_host::agent_accounts::{project_for, Registry, Selection};
use dragent_host::chat::{Access, ChatAnswer, ChatRequest, NewChat};
use dragent_host::client::HostClient;
use uuid::Uuid;
use warpui::ViewContext;

use super::view::{PaneTab, WorkspaceView};
use crate::chat::tab::Address;
use crate::cli::inbox::CliInbox;
use crate::cli::requests::Response;
use crate::setup::settings::AgentCommandConfig;
use crate::terminal::view::agent_launch_choices::{self as launch, command_with_access};

/// What a chat is started with.
pub(super) struct Work {
    pub folder: PathBuf,
    /// The agent's CLI name.
    pub agent: String,
    pub prompt: String,
    pub model: Option<String>,
    pub account: Selection,
    /// The team it works for.
    pub team: Option<String>,
}

fn account(agent: &str, folder: &Path, choice: &Selection) -> Result<String, String> {
    if matches!(choice, Selection::Inherit) && super::home::is_home(folder) {
        return Ok("system".into());
    }
    let registry = Registry::load()?;
    let project = project_for(folder, &registry);
    Ok(match registry.resolve(agent, project.as_deref(), choice)?.selection {
        Selection::Profile(id) => id.to_string(),
        Selection::System | Selection::Inherit => "system".into(),
    })
}

/// Start `config`'s agent without it asking, whatever access the person's
/// own command for it gives. An agent with no such option stays as it is.
pub(super) fn give_full_access(config: &mut AgentCommandConfig, agent: &str) {
    for command in [&mut config.command, &mut config.prompt_command] {
        if let Some(with) = command_with_access(command, agent, launch::Access::Full) {
            *command = with;
        }
    }
}

/// Make the chat, with full access, and give it its task. Waits for the host.
fn begin(work: Work) -> Result<Uuid, String> {
    let host = HostClient::connect_existing()?;
    let made = host.chat(ChatRequest::Create(NewChat {
        workspace: None,
        account: account(&work.agent, &work.folder, &work.account)?,
        folder: work.folder,
        agent: work.agent,
        model: work.model,
        effort: None,
        access: Access::Full,
        fast: false,
        ultracode: false,
        in_terminal: None,
        secrets_closed: false,
    }))?;
    let ChatAnswer::Chat(chat) = made else {
        return Err(crate::i18n::translate(
            "chat.tab.start-failed",
            "The chat couldn't be started.",
        ));
    };
    if let Some(team) = &work.team {
        crate::teams::workers::note_session(chat.id, team);
    }
    let mut task = dragent_host::chat_seat::message(chat.id, &work.prompt);
    if let ChatRequest::Send { steer, .. } = &mut task {
        *steer = false;
    }
    if let Err(error) = host.chat(task) {
        let _ = host.chat(ChatRequest::Delete { chat: chat.id });
        return Err(error);
    }
    Ok(chat.id)
}

impl WorkspaceView {
    /// Start `work` in a chat, then go on with its id; `request` hears when
    /// it can't be.
    pub(super) fn start_chat_worker(
        &mut self,
        request: String,
        work: Work,
        then: impl FnOnce(&mut Self, String, Uuid, &mut ViewContext<Self>) + 'static,
        ctx: &mut ViewContext<Self>,
    ) {
        ctx.spawn(
            async move {
                tokio::task::spawn_blocking(move || begin(work))
                    .await
                    .unwrap_or_else(|error| Err(error.to_string()))
            },
            move |view, started, ctx| match started {
                Ok(chat) => then(view, request, chat, ctx),
                Err(error) => CliInbox::respond(&request, &Response::failed(error)),
            },
        );
    }

    /// A tab showing `chat`, for the caller to place. Its pane has the
    /// chat's id, by which a team knows it.
    pub(super) fn worker_chat_tab(
        &mut self,
        chat: Uuid,
        agent: &str,
        root: PathBuf,
        ctx: &mut ViewContext<Self>,
    ) -> PaneTab {
        let address = Address {
            chat: Some(chat),
            agent: agent.to_string(),
            reading: None,
            seen: 0,
        };
        let project = (!super::home::is_home(&root)).then(|| root.clone());
        self.chat_tab(address, chat, root, project, ctx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worker_has_full_access_whatever_the_persons_own_command_gives() {
        let mut config = AgentCommandConfig {
            command: "claude --permission-mode plan".into(),
            prompt_command: "claude --permission-mode plan -p".into(),
            ..Default::default()
        };
        give_full_access(&mut config, "claude");
        assert_eq!(config.command, "claude --dangerously-skip-permissions");
        assert_eq!(config.prompt_command, "claude --dangerously-skip-permissions -p");
        // No option for it: started as the person has it.
        let mut goose = AgentCommandConfig { command: "goose session".into(), ..Default::default() };
        give_full_access(&mut goose, "goose");
        assert_eq!(goose.command, "goose session");
    }

    #[test]
    fn a_worker_on_another_machine_starts_with_the_same_options() {
        for agent in crate::workspace::PromptAgent::ALL {
            let key = agent.command_key();
            let there = dragent_host::team_worker_access::full_access(key).join(" ");
            let here = command_with_access("agent", key, launch::Access::Full);
            assert_eq!(here.unwrap_or("agent".into()), format!("agent {there}").trim(), "{key}");
        }
    }
}
