//! The `/` menu: Dragent's own commands first, then the agent's commands
//! and skills. Typed words are read only when the person sends the message:
//! nothing quoted, dropped or suggested runs a command by itself.

use dragent_host::chat::Access;
use warpui::{ViewAsRef, ViewContext};
use warpui_core::keymap::Keystroke;

use super::menu::{self, Menu};
use super::{ChatComposer, ComposerEvent, ComposerState, MenuChoice};

/// Dragent's own commands, as the tab carries them out.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Into plan mode, and again back to the access before it.
    Plan,
    Access(Access),
    Model(String),
    Effort(String),
    Fast,
    Snooze(Option<String>),
    Compact,
    Clear,
    Branch,
    Side(String),
    Goal(String),
    HandOver,
    Find(String),
    Rename(String),
    Copy,
    Export,
    Share,
}

/// Every Dragent command name, whether its row can be shown now or not.
pub const DRAGENT_NAMES: [&str; 17] = [
    "plan",
    "access",
    "model",
    "effort",
    "fast",
    "snooze",
    "compact",
    "clear",
    "branch",
    "side",
    "goal",
    "hand-over",
    "find",
    "rename",
    "copy",
    "export",
    "share",
];

pub fn is_dragent(name: &str) -> bool {
    DRAGENT_NAMES.contains(&name)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Dragent,
    Commands,
    Skills,
}

impl Group {
    pub fn name(self) -> String {
        match self {
            Group::Dragent => crate::i18n::translate("chat.slash.group-dragent", "Dragent"),
            Group::Commands => crate::i18n::translate("chat.slash.group-commands", "Commands"),
            Group::Skills => crate::i18n::translate("chat.slash.group-skills", "Skills"),
        }
    }
}

/// What picking a row does.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Run(Command),
    /// `/model`, `/effort` or `/access` with no words: the box's own menu.
    OpenMenu(Menu),
    /// It needs words: the command goes in the box, ready to type.
    Words,
    /// An agent command or skill, sent as an ordinary message.
    Agent(String),
}

/// One row of the `/` menu.
#[derive(Clone, Debug, PartialEq)]
pub struct SlashEntry {
    pub name: String,
    pub about: String,
    pub hint: Option<String>,
    pub group: Group,
    pub act: Act,
}

fn entry(name: &str, about: String, hint: Option<&str>, act: Act) -> SlashEntry {
    SlashEntry {
        name: name.to_string(),
        about,
        hint: hint.map(str::to_string),
        group: Group::Dragent,
        act,
    }
}

/// Dragent's commands that can be done now, in menu order.
pub fn dragent_entries(state: &ComposerState) -> Vec<SlashEntry> {
    if state.compact.is_some() {
        return Vec::new();
    }
    let words = |key: &str, english: &str| crate::i18n::translate(key, english);
    let mut rows = vec![
        entry(
            "plan",
            words("chat.slash.plan", "Read only, then propose a plan."),
            None,
            Act::Run(Command::Plan),
        ),
        entry(
            "access",
            words(
                "chat.slash.access",
                "How much the agent may do without asking.",
            ),
            Some("<level>"),
            Act::OpenMenu(Menu::Access),
        ),
    ];
    if !state.models.is_empty() {
        rows.push(entry(
            "model",
            words("chat.slash.model", "Change the model."),
            Some("<name>"),
            Act::OpenMenu(Menu::Agent),
        ));
    }
    if !state.efforts.is_empty() {
        rows.push(entry(
            "effort",
            words("chat.slash.effort", "Change how hard the agent thinks."),
            Some("<level>"),
            Act::OpenMenu(Menu::Agent),
        ));
    }
    let chat = state.chat.as_ref();
    if chat.is_some_and(|chat| chat.more.can_go_fast) {
        rows.push(entry(
            "fast",
            words(
                "chat.slash.fast",
                "Work faster, for more of the plan's usage.",
            ),
            None,
            Act::Run(Command::Fast),
        ));
    }
    if chat.is_some() {
        rows.push(entry(
            "snooze",
            words(
                "chat.slash.snooze",
                "Put this chat away until later.",
            ),
            Some("<when>"),
            Act::OpenMenu(Menu::Snooze),
        ));
    }
    if chat.is_some() && !state.working && !state.sent.is_empty() {
        rows.push(entry(
            "compact",
            words(
                "chat.slash.compact",
                "Sum up the earlier messages to make room.",
            ),
            None,
            Act::Run(Command::Compact),
        ));
    }
    rows.push(entry(
        "clear",
        words(
            "chat.slash.clear",
            "Start the agent afresh. Earlier messages stay above.",
        ),
        None,
        Act::Run(Command::Clear),
    ));
    if !state.sent.is_empty() {
        rows.push(entry(
            "branch",
            words(
                "chat.slash.branch",
                "A new chat from the last finished turn.",
            ),
            None,
            Act::Run(Command::Branch),
        ));
    }
    rows.push(entry(
        "goal",
        words(
            "chat.slash.goal",
            "Give the agent something to keep working towards.",
        ),
        Some("<text>"),
        Act::Words,
    ));
    // A side chat has none of its own.
    if chat.is_some() && !state.is_side() {
        rows.push(entry(
            "side",
            words(
                "chat.slash.side",
                "Ask on the side, without changing this chat.",
            ),
            Some("<question>"),
            Act::Words,
        ));
    }
    if chat.is_some() {
        rows.push(entry(
            "hand-over",
            words("chat.slash.hand-over", "Go on in another agent."),
            None,
            Act::Run(Command::HandOver),
        ));
    }
    if chat.is_some() && !state.sent.is_empty() {
        rows.push(entry(
            "find",
            words("chat.slash.find", "Find words in this conversation."),
            Some("<words>"),
            Act::Words,
        ));
    }
    if chat.is_some() {
        rows.push(entry(
            "rename",
            words("chat.slash.rename", "Change this chat's title."),
            Some("<title>"),
            Act::Words,
        ));
    }
    if !state.sent.is_empty() {
        rows.push(entry(
            "copy",
            words("chat.slash.copy", "Copy the last reply."),
            None,
            Act::Run(Command::Copy),
        ));
    }
    if chat.is_some() {
        rows.push(entry(
            "export",
            words(
                "chat.slash.export",
                "Save this conversation as a Markdown file.",
            ),
            None,
            Act::Run(Command::Export),
        ));
        rows.push(entry(
            "share",
            words("chat.slash.share", "Share this chat with a guest."),
            None,
            Act::Run(Command::Share),
        ));
    }
    rows
}

/// The agent's commands and skills, after Dragent's.
pub fn agent_entries(state: &ComposerState) -> Vec<SlashEntry> {
    state
        .commands
        .iter()
        .filter(|command| !command.name.is_empty() && (state.compact.is_some() || !is_dragent(&command.name)))
        .map(|command| SlashEntry {
            name: command.name.clone(),
            about: command.about.clone(),
            hint: command.hint.clone(),
            group: if command.skill {
                Group::Skills
            } else {
                Group::Commands
            },
            act: Act::Agent(command.name.clone()),
        })
        .collect()
}

/// Everything the menu can hold.
pub fn entries(state: &ComposerState) -> Vec<SlashEntry> {
    let mut rows = dragent_entries(state);
    rows.extend(agent_entries(state));
    rows
}

/// The typed command word when `text` is only that: a leading `/`, no
/// spaces, no second slash. A path like `/usr/bin` is not one.
pub fn query_of(text: &str) -> Option<&str> {
    let query = text.strip_prefix('/')?;
    if query.contains(char::is_whitespace) || query.contains('/') {
        return None;
    }
    Some(query)
}

/// Name first (starting with the query, then containing it), then description.
/// Each group stays together, the one with the best match first.
pub fn filtered(rows: &[SlashEntry], query: &str) -> Vec<SlashEntry> {
    let query = query.to_lowercase();
    let tier = |row: &SlashEntry| {
        let name = row.name.to_lowercase();
        if name.starts_with(&query) {
            0
        } else if name.contains(&query) {
            1
        } else if row.about.to_lowercase().contains(&query) {
            2
        } else {
            3
        }
    };
    let mut ranked: Vec<(usize, usize, SlashEntry)> = rows
        .iter()
        .enumerate()
        .filter_map(|(index, row)| {
            let tier = tier(row);
            (tier < 3).then(|| (tier, index, row.clone()))
        })
        .collect();
    let best: std::collections::HashMap<Group, (usize, usize)> =
        ranked.iter().rev().fold(Default::default(), |mut best, (tier, index, row)| {
            let first = best.entry(row.group).or_insert((*tier, *index));
            *first = (*first).min((*tier, *index));
            best
        });
    ranked.sort_by_key(|(tier, index, row)| (best[&row.group], *tier, *index));
    ranked.into_iter().map(|(_, _, row)| row).collect()
}

fn access_of(word: &str) -> Option<Access> {
    Some(match word.to_lowercase().as_str() {
        "plan" => Access::Plan,
        "ask" => Access::Ask,
        "accept-edits" | "accept_edits" | "acceptedits" => Access::AcceptEdits,
        "full" => Access::Full,
        _ => return None,
    })
}

/// The choice `arg` names: its id or name, or else the first with it in them.
fn resolve(choices: &[MenuChoice], arg: &str) -> Option<String> {
    let arg = arg.to_lowercase();
    let holds = |choice: &&MenuChoice, whole: bool| {
        let (id, name) = (choice.id.to_lowercase(), choice.name.to_lowercase());
        if whole { id == arg || name == arg } else { id.contains(&arg) || name.contains(&arg) }
    };
    let whole = choices.iter().find(|choice| holds(choice, true));
    whole.or_else(|| choices.iter().find(|choice| holds(choice, false))).map(|choice| choice.id.clone())
}

fn picked(choices: &[MenuChoice], arg: &str, run: fn(String) -> Command) -> Parsed {
    match resolve(choices, arg) {
        Some(id) => Parsed::Run(run(id)),
        None => Parsed::Say(crate::i18n::translate_fmt(
            "chat.slash.no-such-choice",
            "There's no \u{201c}{name}\u{201d} to pick here.",
            &[("name", arg)],
        )),
    }
}

/// What the sent words mean, read at the moment of sending.
#[derive(Clone, Debug, PartialEq)]
pub enum Parsed {
    Run(Command),
    OpenMenu(Menu),
    /// Leave this in the box, with this said under it.
    Words(String, String),
    Say(String),
}

/// The Dragent command `text` is, if it is one.
pub fn parse(text: &str, state: &ComposerState) -> Option<Parsed> {
    // On a terminal's card there are only the agent's.
    let rest = text.strip_prefix('/').filter(|_| state.compact.is_none())?;
    let (name, words) = match rest.split_once(char::is_whitespace) {
        Some((name, words)) => (name, words.trim()),
        None => (rest, ""),
    };
    if name.is_empty() || name.contains('/') {
        return None;
    }
    let first = words.split_whitespace().next().unwrap_or_default();
    Some(match name {
        "plan" => Parsed::Run(Command::Plan),
        "access" if words.is_empty() => Parsed::OpenMenu(Menu::Access),
        "access" => match access_of(first) {
            Some(access) => Parsed::Run(Command::Access(access)),
            None => Parsed::Say(crate::i18n::translate(
                "chat.slash.unknown-access",
                "That access level isn't offered. Type plan, ask, accept-edits or full.",
            )),
        },
        "model" if words.is_empty() => Parsed::OpenMenu(Menu::Agent),
        "model" => picked(&state.models, words, Command::Model),
        "effort" if words.is_empty() => Parsed::OpenMenu(Menu::Agent),
        "effort" => picked(&state.efforts, words, Command::Effort),
        "fast" => Parsed::Run(Command::Fast),
        "snooze" if words.is_empty() => Parsed::OpenMenu(Menu::Snooze),
        "snooze" => Parsed::Run(Command::Snooze(Some(words.to_string()))),
        "compact" => Parsed::Run(Command::Compact),
        "clear" => Parsed::Run(Command::Clear),
        "branch" => Parsed::Run(Command::Branch),
        "side" if words.is_empty() => Parsed::Words(
            "/side ".to_string(),
            crate::i18n::translate("chat.slash.side-needs", "Write the question after /side."),
        ),
        "side" => Parsed::Run(Command::Side(words.to_string())),
        "goal" => Parsed::Run(Command::Goal(words.to_string())),
        "hand-over" => Parsed::Run(Command::HandOver),
        "find" if words.is_empty() => Parsed::Words(
            "/find ".to_string(),
            crate::i18n::translate(
                "chat.slash.find-needs",
                "Write the words to find after /find.",
            ),
        ),
        "find" => Parsed::Run(Command::Find(words.to_string())),
        "rename" if words.is_empty() => Parsed::Words(
            "/rename ".to_string(),
            crate::i18n::translate(
                "chat.slash.rename-needs",
                "Write the new title after /rename.",
            ),
        ),
        "rename" => Parsed::Run(Command::Rename(words.to_string())),
        "copy" => Parsed::Run(Command::Copy),
        "export" => Parsed::Run(Command::Export),
        "share" => Parsed::Run(Command::Share),
        _ => return None,
    })
}

impl ChatComposer {
    /// The query in the box now, when the `/` menu can be open.
    pub(super) fn slash_open(
        &self,
        app: &impl ViewAsRef,
    ) -> Option<(String, Vec<SlashEntry>, usize)> {
        let text = self.text(app);
        if self.slash_dismissed.as_deref() == Some(text.as_str()) {
            return None;
        }
        let query = query_of(&text)?.to_string();
        let rows = filtered(&entries(&self.state), &query);
        if rows.is_empty() {
            return None;
        }
        let selected = self.slash_selected.min(rows.len() - 1);
        Some((query, rows, selected))
    }

    /// The text changed: a new command word starts at the first row.
    pub(super) fn slash_text_changed(&mut self, text: &str) {
        let query = query_of(text).unwrap_or_default().to_string();
        if query != self.slash_query {
            self.slash_query = query;
            self.slash_selected = 0;
        }
    }

    /// Keys for the `/` list. True when it took one.
    pub(super) fn slash_key(&mut self, key: &Keystroke, ctx: &mut ViewContext<Self>) -> bool {
        if !self.editor.as_ref(ctx).is_focused(ctx) {
            return false;
        }
        let Some((_, rows, selected)) = self.slash_open(ctx) else {
            return false;
        };
        match key.key.as_str() {
            "escape" => {
                self.slash_dismissed = Some(self.text(ctx));
            }
            "up" | "down" => {
                self.slash_selected = menu::step(selected, rows.len(), key.key == "down");
            }
            k if (k == "enter" || k == "numpadenter" || k == "tab") && !key.shift => {
                let Some(row) = rows.get(selected).cloned() else {
                    return false;
                };
                self.pick_slash(row, ctx);
            }
            _ => return false,
        }
        true
    }

    pub(super) fn pick_slash_index(&mut self, index: usize, ctx: &mut ViewContext<Self>) {
        let Some((_, rows, _)) = self.slash_open(ctx) else {
            return;
        };
        let Some(row) = rows.get(index).cloned() else {
            return;
        };
        self.pick_slash(row, ctx);
    }

    /// Pick a row: menus open, words are left to type, the rest runs at once.
    pub(super) fn pick_slash(&mut self, row: SlashEntry, ctx: &mut ViewContext<Self>) {
        self.slash_selected = 0;
        self.slash_query.clear();
        match row.act {
            Act::OpenMenu(menu) => {
                if !menu::available(&self.state, menu) {
                    self.notice = Some(crate::i18n::translate(
                        "chat.slash.nothing-to-pick",
                        "There is nothing to pick from.",
                    ));
                    self.changed(ctx);
                    return;
                }
                self.put_text("", ctx);
                self.toggle_menu(menu, ctx);
            }
            Act::Words => {
                self.put_text(&format!("/{} ", row.name), ctx);
                self.focus_field(ctx);
            }
            Act::Run(command) => {
                self.put_text("", ctx);
                ctx.emit(ComposerEvent::Command(command));
                self.slash_dismissed = None;
                self.focus_field(ctx);
            }
            Act::Agent(name) => {
                if row.hint.is_some() {
                    self.put_text(&format!("/{name} "), ctx);
                    self.focus_field(ctx);
                } else {
                    self.put_text(&format!("/{name}"), ctx);
                    self.send(false, ctx);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dragent_host::chat::AgentCommand as HostCommand;

    fn item(id: &str) -> MenuChoice {
        MenuChoice {
            id: id.into(),
            name: id.into(),
            about: None,
        }
    }

    fn state() -> ComposerState {
        ComposerState {
            agent: "claude".into(),
            models: vec![item("opus"), item("sonnet")],
            efforts: vec![item("low"), item("high")],
            sent: vec!["hi".into()],
            ..Default::default()
        }
    }

    #[test]
    fn only_a_command_word_at_the_start_opens_the_menu() {
        assert_eq!(query_of("/"), Some(""));
        assert_eq!(query_of("/rev"), Some("rev"));
        assert_eq!(query_of("/usr/bin"), None, "a path is not a command");
        assert_eq!(query_of("/review now"), None, "the words have started");
        assert_eq!(query_of(" /review"), None);
        assert_eq!(query_of("hello"), None);
    }

    #[test]
    fn filtering_puts_a_starting_name_first_then_description() {
        let rows = vec![
            SlashEntry {
                name: "other".into(),
                about: "review the code".into(),
                hint: None,
                group: Group::Commands,
                act: Act::Agent("other".into()),
            },
            SlashEntry {
                name: "preview".into(),
                about: String::new(),
                hint: None,
                group: Group::Commands,
                act: Act::Agent("preview".into()),
            },
            SlashEntry {
                name: "review".into(),
                about: String::new(),
                hint: None,
                group: Group::Commands,
                act: Act::Agent("review".into()),
            },
        ];
        let names: Vec<String> = filtered(&rows, "rev").iter().map(|row| row.name.clone()).collect();
        assert_eq!(names, ["review", "preview", "other"]);
        assert!(filtered(&rows, "zzz").is_empty());
        // A skill that starts with it doesn't split the commands in two.
        let mut mixed = rows;
        mixed.push(SlashEntry {
            name: "reviewer".into(),
            about: String::new(),
            hint: None,
            group: Group::Skills,
            act: Act::Agent("reviewer".into()),
        });
        let groups: Vec<Group> = filtered(&mixed, "rev").iter().map(|row| row.group).collect();
        assert_eq!(groups, [Group::Commands, Group::Commands, Group::Commands, Group::Skills]);
    }

    #[test]
    fn fast_shows_only_when_the_model_can_go_fast() {
        let plain: Vec<String> = dragent_entries(&state()).iter().map(|row| row.name.clone()).collect();
        assert!(!plain.contains(&"fast".to_string()), "{plain:?}");
        let mut now = state();
        now.chat = Some(crate::chat::composer::tests::chat());
        now.chat.as_mut().unwrap().more.can_go_fast = true;
        let rows = dragent_entries(&now);
        assert!(rows.iter().any(|row| row.name == "fast"));
        let snooze = rows.iter().find(|row| row.name == "snooze").expect("a snooze row in a chat");
        assert!(matches!(snooze.act, Act::OpenMenu(Menu::Snooze)));
        assert!(!dragent_entries(&state()).iter().any(|row| row.name == "snooze"), "no chat, no snooze");
    }

    #[test]
    fn an_agent_command_with_dragents_name_is_not_offered_twice() {
        let mut now = state();
        now.commands = vec![
            HostCommand {
                name: "clear".into(),
                about: "Theirs".into(),
                hint: None,
                skill: false,
            },
            HostCommand {
                name: "tidy".into(),
                about: "Ours".into(),
                hint: Some("<file>".into()),
                skill: true,
            },
        ];
        let rows = entries(&now);
        assert_eq!(rows.iter().filter(|row| row.name == "clear").count(), 1);
        let tidy = rows.iter().find(|row| row.name == "tidy").unwrap();
        assert_eq!(
            (tidy.group, tidy.hint.as_deref()),
            (Group::Skills, Some("<file>"))
        );
        assert_eq!(rows.first().unwrap().group, Group::Dragent);
    }

    #[test]
    fn sent_words_read_as_commands_only_at_the_start() {
        let now = state();
        assert_eq!(parse("/compact", &now), Some(Parsed::Run(Command::Compact)));
        assert_eq!(parse("/usr/bin/env", &now), None, "a path sends as usual");
        assert_eq!(parse("/unknown thing", &now), None);
        assert_eq!(parse(" /compact", &now), None);
        assert_eq!(
            parse("/model opus", &now),
            Some(Parsed::Run(Command::Model("opus".into())))
        );
        assert_eq!(
            parse("/model SON", &now),
            Some(Parsed::Run(Command::Model("sonnet".into())))
        );
        assert!(matches!(parse("/model nonsense", &now), Some(Parsed::Say(_))));
        assert_eq!(parse("/model", &now), Some(Parsed::OpenMenu(Menu::Agent)));
        assert_eq!(
            parse("/access full", &now),
            Some(Parsed::Run(Command::Access(Access::Full)))
        );
        assert!(matches!(parse("/access huge", &now), Some(Parsed::Say(_))));
        assert_eq!(parse("/snooze", &now), Some(Parsed::OpenMenu(Menu::Snooze)));
        assert_eq!(
            parse("/snooze 2h", &now),
            Some(Parsed::Run(Command::Snooze(Some("2h".into()))))
        );
        assert_eq!(parse("/fast", &now), Some(Parsed::Run(Command::Fast)));
        assert!(matches!(parse("/side", &now), Some(Parsed::Words(_, _))));
        assert_eq!(
            parse("/find the loop", &now),
            Some(Parsed::Run(Command::Find("the loop".into())))
        );
    }
}
