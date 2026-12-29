//! What `$`, `#` and `@` name in a message besides files: the agent's
//! skills, the repository's pull requests, projects, models and other chats.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use dragent_host::chat::{AgentCommand, ChatAnswer, ChatRequest};
use warpui::{UpdateView as _, ViewContext};

use super::{ChatComposer, ComposerState, ProjectChoice};
use crate::chat::chat_links;
use crate::chat::tab::link::host_of;
use crate::console::mention_popup::{MentionEntry, MentionKind};
use crate::terminal::view::chat_mentions;
use crate::workspace::input_editor::chips::KeptChip;
use crate::workspace::project_links::{self, LinkKind, PromptLink};

const MOST: usize = 40;
/// Projects and models shown among an `@` search's results at most.
const FEW: usize = 4;
/// How long a repository's pull requests are offered before a new look.
const FRESH: Duration = Duration::from_secs(60);

/// How well `query` fits `name`: starting it, starting a word of it, or in it.
fn fit(name: &str, query: &str) -> Option<usize> {
    let (name, query) = (name.to_lowercase(), query.to_lowercase());
    if name.starts_with(&query) {
        Some(0)
    } else if name
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| word.starts_with(&query))
    {
        Some(1)
    } else {
        name.contains(&query).then_some(2)
    }
}

fn row(label: String, says: String, detail: String, payload: &str) -> MentionEntry {
    MentionEntry {
        path: says.into(),
        label,
        kind: MentionKind::Said,
        detail,
        payload: payload.into(),
        ..Default::default()
    }
}

/// A skill as the agent is told of it: Codex reads `$name` itself, others
/// read a sentence.
fn skill_words(agent: &str, name: &str) -> String {
    match agent {
        "codex" => format!("${name}"),
        _ => format!("the \"{name}\" skill"),
    }
}

/// The skills that fit, by name first and then by what they do.
pub(super) fn skill_rows(
    skills: &[(String, String)],
    agent: &str,
    query: &str,
) -> Vec<MentionEntry> {
    let mut found: Vec<(usize, &(String, String))> = skills
        .iter()
        .filter_map(|skill| {
            let tier = fit(&skill.0, query).or_else(|| {
                skill
                    .1
                    .to_lowercase()
                    .contains(&query.to_lowercase())
                    .then_some(3)
            })?;
            Some((tier, skill))
        })
        .collect();
    found.sort_by_key(|(tier, _)| *tier);
    found
        .into_iter()
        .take(MOST)
        .map(|(_, (name, about))| {
            row(
                format!("${name}"),
                skill_words(agent, name),
                about.clone(),
                "skill",
            )
        })
        .collect()
}

/// The skills the agent said it has, or else those in the folders it reads.
/// Reads the disk.
fn skills(agent: &str, folder: &Path, commands: &[AgentCommand]) -> Vec<(String, String)> {
    let said: Vec<(String, String)> = commands
        .iter()
        .filter(|command| command.skill)
        .map(|command| (command.name.clone(), command.about.clone()))
        .collect();
    if !said.is_empty() || folder.as_os_str().is_empty() || crate::remote_fs::is_remote(folder) {
        return said;
    }
    let home = dirs::home_dir().unwrap_or_default();
    let config = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| home.join(".claude"));
    let root = crate::git_status::repo_root(folder);
    chat_mentions::slash_entries(agent, &root, &home, &config)
        .into_iter()
        .filter(|entry| entry.skill)
        .map(|entry| (entry.name, entry.description))
        .collect()
}

/// Pull requests that fit `query`: digits by number, words by title. Those
/// of the branch worked on come first.
fn pull_rows(pulls: &[PromptLink], branch: Option<&str>, query: &str) -> Vec<MentionEntry> {
    let digits = !query.is_empty() && query.chars().all(|c| c.is_ascii_digit());
    let mine = |pull: &PromptLink| branch.is_some() && pull.head_branch.as_deref() == branch;
    let mut found: Vec<(bool, usize, &PromptLink)> = pulls
        .iter()
        .filter_map(|pull| {
            let tier = if query.is_empty() {
                0
            } else if digits {
                let number = pull.number?.to_string();
                number
                    .starts_with(query)
                    .then(|| number.len() - query.len())?
            } else {
                fit(&pull.title, query)?
            };
            Some((!mine(pull), tier, pull))
        })
        .collect();
    found.sort_by_key(|(other, tier, _)| (*other, *tier));
    found
        .into_iter()
        .take(MOST)
        .map(|(_, _, pull)| chat_mentions::link_row(pull))
        .collect()
}

/// The newest pull requests of `root`, kept for a moment: this is asked at
/// every key. Waits for GitHub. None when it can't be asked.
fn pulls(root: &Path) -> Vec<PromptLink> {
    static LAST: Mutex<Option<(PathBuf, Instant, Vec<PromptLink>)>> = Mutex::new(None);
    if let Ok(last) = LAST.lock() {
        if let Some((_, _, pulls)) = last
            .as_ref()
            .filter(|(of, at, _)| of == root && at.elapsed() < FRESH)
        {
            return pulls.clone();
        }
    }
    let found = project_links::search(LinkKind::PullRequest, root, "").unwrap_or_else(|error| {
        log::info!("[chat] no pull requests to offer: {error}");
        Vec::new()
    });
    if let Ok(mut last) = LAST.lock() {
        *last = Some((root.to_path_buf(), Instant::now(), found.clone()));
    }
    found
}

/// Projects by name; picking one types its folder.
fn project_rows(projects: &[ProjectChoice], here: &Path, query: &str) -> Vec<MentionEntry> {
    let mut found: Vec<(usize, &ProjectChoice)> = projects
        .iter()
        .filter(|project| project.root != here)
        .filter_map(|project| Some((fit(&project.name, query)?, project)))
        .collect();
    found.sort_by_key(|(tier, _)| *tier);
    found
        .into_iter()
        .take(FEW)
        .map(|(_, project)| {
            let folder = project.root.to_string_lossy().into_owned();
            let mut entry = row(
                project.name.clone(),
                String::new(),
                folder.clone(),
                "project",
            );
            entry.insert = Some(folder);
            entry
        })
        .collect()
}

/// Models of the agents that can be used here, by name. Picking one only
/// names it; the chat's own model stays.
fn model_rows(state: &ComposerState, query: &str) -> Vec<MentionEntry> {
    let usable = |agent: &str| {
        !state.signed_out_agents.iter().any(|out| out == agent)
            && match &state.installed_agents {
                Some(installed) => installed.iter().any(|known| known == agent),
                None => agent == state.agent,
            }
    };
    let mut found: Vec<(usize, MentionEntry)> = Vec::new();
    for agent in state.agents.iter().filter(|agent| usable(&agent.id)) {
        for (id, name) in crate::teams::models::choices_for_key(&agent.id) {
            let Some(tier) = fit(&name, query) else {
                continue;
            };
            let says = format!("the model {name} ({}, model id `{id}`)", agent.name);
            // The chat's own agent first.
            let tier = tier * 2 + usize::from(agent.id != state.agent);
            found.push((tier, row(name, says, agent.name.clone(), &agent.id)));
        }
    }
    found.sort_by_key(|(tier, _)| *tier);
    found.into_iter().take(FEW).map(|(_, row)| row).collect()
}

/// Links to chats in `text` become the chips they were: the text the box
/// shows, and its chips. None when it has no such link.
pub(super) fn chats_named_in(text: &str) -> Option<(String, Vec<KeptChip>)> {
    let mut shown = String::new();
    let mut chips = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        shown.push_str(&rest[..open]);
        rest = &rest[open..];
        let link = rest[1..].split_once("](").and_then(|(title, after)| {
            let (link, _) = after.split_once(')')?;
            let whole = title.len() + link.len() + 4;
            let named = !title.trim().is_empty() && !title.contains(['[', ']', '\n']);
            (named && chat_links::chat_of(link).is_some()).then_some((title, link, whole))
        });
        match link {
            Some((title, link, whole)) => {
                chips.push(KeptChip {
                    start: shown.chars().count(),
                    label: title.to_string(),
                    path: link.into(),
                    is_dir: false,
                    kind: MentionKind::Chat,
                });
                shown.push_str(title);
                rest = &rest[whole..];
            }
            None => {
                shown.push('[');
                rest = &rest[1..];
            }
        }
    }
    shown.push_str(rest);
    (!chips.is_empty()).then_some((shown, chips))
}

impl ChatComposer {
    /// What was typed after `$` or `#`.
    pub(super) fn search_named(
        &mut self,
        trigger: char,
        anchor: usize,
        query: String,
        ctx: &mut ViewContext<Self>,
    ) {
        self.mention_generation += 1;
        let generation = self.mention_generation;
        let folder = self.folder().unwrap_or_default();
        let (agent, commands) = (self.state.agent.clone(), self.state.commands.clone());
        let done = crate::bg::run_result(move || {
            if trigger == '$' {
                return Ok(skill_rows(
                    &skills(&agent, &folder, &commands),
                    &agent,
                    &query,
                ));
            }
            if folder.as_os_str().is_empty() {
                return Ok(Vec::new());
            }
            let root = crate::git_status::repo_root(&folder);
            let branch = crate::workspace::project_naming::local_branch_name(&folder);
            let mut rows = pull_rows(&pulls(&root), branch.as_deref(), &query);
            // An older one, by its number or a word of its title.
            if rows.is_empty() && !query.is_empty() {
                let older = project_links::search(LinkKind::PullRequest, &root, &query);
                rows = pull_rows(&older.unwrap_or_default(), branch.as_deref(), &query);
            }
            Ok(rows)
        });
        ctx.spawn(done, move |view, rows, ctx| {
            if generation != view.mention_generation {
                return;
            }
            let rows = rows.unwrap_or_default();
            ctx.update_view(&view.editor, |editor, ectx| {
                // "$5" and "#1" are often only that.
                if rows.is_empty() {
                    editor.close_mention(ectx);
                } else {
                    editor.set_mention_candidates(anchor, rows, ectx);
                }
            });
            view.changed(ctx);
        });
    }

    /// For the preview window: `$` or `#` just typed, with these to pick from.
    pub(crate) fn preview_named(
        &mut self,
        trigger: char,
        skills: &[(String, String)],
        pulls: &[PromptLink],
        ctx: &mut ViewContext<Self>,
    ) {
        let rows = match trigger {
            '$' => skill_rows(skills, &self.state.agent, ""),
            _ => pull_rows(
                pulls,
                pulls.first().and_then(|pull| pull.head_branch.as_deref()),
                "",
            ),
        };
        ctx.update_view(&self.editor, |editor, ectx| {
            editor.insert_char(trigger, ectx);
            editor.set_mention_candidates(0, rows, ectx);
        });
        self.changed(ctx);
    }

    /// Projects and models for an `@` search. None before something is
    /// typed: files are what is usually looked for.
    pub(super) fn other_rows(
        &mut self,
        query: &str,
        ctx: &mut ViewContext<Self>,
    ) -> Vec<MentionEntry> {
        if self.state.projects.is_empty() {
            // Here by the time a name is typed.
            ctx.emit(super::ComposerEvent::ProjectsWanted);
        }
        let query = query.trim();
        if query.is_empty() {
            return Vec::new();
        }
        let here = self.folder().unwrap_or_default();
        let mut rows = project_rows(&self.state.projects, &here, query);
        rows.extend(model_rows(&self.state, query));
        rows
    }

    /// Name another chat where the caret is, as picking it with `@` does.
    pub fn mention_chat(&mut self, link: &str, title: &str, ctx: &mut ViewContext<Self>) {
        if self.guest || chat_links::chat_of(link).is_none() {
            return;
        }
        let mut title = title.trim().replace(['[', ']', '\n'], "");
        if title.is_empty() {
            title = crate::i18n::translate("chat.composer.a-chat", "Another chat");
        }
        let chip = KeptChip {
            start: 0,
            label: title.clone(),
            path: link.into(),
            is_dir: false,
            kind: MentionKind::Chat,
        };
        self.insert_chips(&format!("{title} "), vec![chip], ctx);
        self.focus(ctx);
    }

    pub(super) fn insert_chips(
        &mut self,
        text: &str,
        chips: Vec<KeptChip>,
        ctx: &mut ViewContext<Self>,
    ) {
        ctx.update_view(&self.editor, |editor, ectx| {
            editor.insert_with_chips(text, chips, ectx)
        });
    }

    /// Paste words that name chats, as chips. False when they name none.
    pub(super) fn paste_chats(&mut self, words: &str, ctx: &mut ViewContext<Self>) -> bool {
        if self.guest {
            return false;
        }
        if let Some((shown, chips)) = chats_named_in(words) {
            self.insert_chips(&shown, chips, ctx);
            return true;
        }
        let link = words.trim().to_string();
        let Some(id) = chat_links::chat_of(&link) else {
            return false;
        };
        // Only the link was copied: its chat's title is the host's to say.
        let folder = self.folder().unwrap_or_default();
        let done = crate::bg::run_result(move || {
            Ok(match host_of(&folder).chat(ChatRequest::List) {
                Ok(ChatAnswer::Chats { chats }) => chats
                    .into_iter()
                    .find(|chat| chat.id == id)
                    .map(|chat| chat.title),
                _ => None,
            })
        });
        ctx.spawn(done, move |view, title, ctx| {
            let title = title.ok().flatten().unwrap_or_default();
            view.mention_chat(&link, &title, ctx);
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pull(number: u64, title: &str, branch: &str) -> PromptLink {
        serde_json::from_value(serde_json::json!({
            "kind": "PullRequest",
            "identifier": format!("#{number}"),
            "title": title,
            "url": format!("https://example.com/pull/{number}"),
            "number": number,
            "head_branch": branch,
        }))
        .unwrap()
    }

    fn labels(rows: &[MentionEntry]) -> Vec<&str> {
        rows.iter().map(|row| row.label.as_str()).collect()
    }

    #[test]
    fn pull_requests_are_found_by_number_or_title_this_branchs_first() {
        let pulls = [
            pull(120, "Faster search", "speed"),
            pull(12, "Fix the login", "login"),
            pull(7, "Docs for 12", "docs"),
        ];
        assert_eq!(
            labels(&pull_rows(&pulls, Some("docs"), "")),
            ["#7 Docs for 12", "#120 Faster search", "#12 Fix the login"]
        );
        assert_eq!(
            labels(&pull_rows(&pulls, None, "12")),
            ["#12 Fix the login", "#120 Faster search"]
        );
        assert_eq!(
            labels(&pull_rows(&pulls, None, "log")),
            ["#12 Fix the login"]
        );
        assert!(pull_rows(&pulls, None, "zzz").is_empty());
    }

    #[test]
    fn each_agent_is_told_of_a_skill_its_own_way() {
        let skills = [
            ("review".to_string(), "Reads the diff".to_string()),
            ("tidy".to_string(), "After a review".to_string()),
        ];
        let rows = skill_rows(&skills, "claude", "rev");
        assert_eq!(
            labels(&rows),
            ["$review", "$tidy"],
            "its name counts before what it does"
        );
        assert_eq!(rows[0].path, PathBuf::from("the \"review\" skill"));
        assert_eq!(
            skill_rows(&skills, "codex", "tid")[0].path,
            PathBuf::from("$tidy")
        );
        assert!(skill_rows(&skills, "claude", "5").is_empty());
    }

    #[test]
    fn a_project_is_named_by_its_folder() {
        let project = |name: &str| ProjectChoice {
            root: format!("/work/{name}").into(),
            name: name.into(),
        };
        let rows = project_rows(
            &[project("api"), project("web-api")],
            Path::new("/work/api"),
            "ap",
        );
        assert_eq!(labels(&rows), ["web-api"], "not the one worked in");
        assert_eq!(rows[0].insert.as_deref(), Some("/work/web-api"));
    }

    #[test]
    fn pasted_links_to_chats_become_chips() {
        let id = uuid::Uuid::from_u128(5);
        let link = chat_links::link_to(id);
        let (shown, chips) =
            chats_named_in(&format!("é see [Login]({link}) and [docs](https://a.b) [x")).unwrap();
        assert_eq!(shown, "é see Login and [docs](https://a.b) [x");
        assert_eq!(
            (chips.len(), chips[0].start, chips[0].label.as_str()),
            (1, 6, "Login")
        );
        assert!(chats_named_in("[docs](https://a.b)").is_none());
        assert!(chats_named_in("no links").is_none());
    }
}
