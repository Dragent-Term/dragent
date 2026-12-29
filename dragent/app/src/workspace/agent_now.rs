//! What an agent is doing or asking, in a sidebar row's few words, and the
//! two buttons a yes-or-no question gets there.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use dragent_host::agent_transcript::QUESTION_TOOLS;
use dragent_host::chat::{Tool, ToolStatus};
use dragent_host::now::{Asking, Now};
use uuid::Uuid;
use warpui::color::ColorU;
use warpui::elements::{Container, Element, Flex, MainAxisSize, ParentElement, Text};
use warpui::fonts::FamilyId;
use warpui::EventContext;
use warpui_core::elements::{Hoverable, MouseStateHandle};
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::pane::WorkspacePane;
use super::worktree_status::WorktreeAgentStatus;
use crate::chat::layout::first_line;
use crate::chat::steps::{command_of, step_from_tool, step_words};
use crate::i18n::{translate, translate_fmt};
use crate::theme::Theme;

/// More than any row shows on its one line.
const LINE: usize = 140;

/// An agent of a workspace: what it is at, and where to answer it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AgentNow {
    pub now: Now,
    /// The chat it is, and that chat's folder. A terminal agent is answered
    /// in its terminal.
    pub chat: Option<(Uuid, PathBuf)>,
}

pub(crate) fn of_pane<C: warpui::ReadView>(pane: &WorkspacePane, ctx: &C) -> AgentNow {
    let WorkspacePane::Chat(chat) = pane else {
        return AgentNow::default();
    };
    chat.read(ctx, |chat, _| AgentNow {
        now: chat.now().clone(),
        chat: chat.chat_id().map(|id| (id, chat.folder().to_path_buf())),
    })
}

/// The rest of a row's story, by how its agent is.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Says {
    /// "Editing session.ts".
    Doing(String),
    /// "Wants to run npm test": answered where the agent is.
    Asks(String),
    /// The same, and it can be allowed from here.
    MayAllow(String, Pass),
}

/// What allows a question's one step.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pass {
    pub question: String,
    pub choice: String,
}

impl Says {
    pub(crate) fn of(status: &WorktreeAgentStatus, now: &Now, folder: &Path) -> Option<Self> {
        match status {
            WorktreeAgentStatus::Working { .. } => now.step.as_ref().map(doing).map(Self::Doing),
            WorktreeAgentStatus::Permission => {
                let ask = now.asks.iter().find(|ask| !was_answered(&ask.id))?;
                let words = wants(ask, folder)?;
                Some(match &ask.allow {
                    Some(choice) => Self::MayAllow(
                        words,
                        Pass { question: ask.id.clone(), choice: choice.clone() },
                    ),
                    None => Self::Asks(words),
                })
            }
            _ => None,
        }
        .filter(|says| !says.words().trim().is_empty())
    }

    pub(crate) fn words(&self) -> &str {
        match self {
            Self::Doing(words) | Self::Asks(words) | Self::MayAllow(words, _) => words,
        }
    }
}

fn doing(step: &Tool) -> String {
    let failed = step.status == ToolStatus::Failed;
    let running = !failed && step.status != ToolStatus::Done;
    first_line(&step_words(&step_from_tool(step, running, failed)), LINE)
}

/// `file` as named inside `folder`, else whole.
fn place(file: &str, folder: &Path) -> String {
    let path = Path::new(file);
    path.strip_prefix(folder).unwrap_or(path).to_string_lossy().into_owned()
}

fn wants(ask: &Asking, folder: &Path) -> Option<String> {
    if let Some(words) = &ask.words {
        return Some(first_line(words, LINE));
    }
    let tool = ask.tool.as_ref()?;
    if tool.name == "ExitPlanMode" {
        return Some(translate("workspace.agent_now.plan", "Has a plan for you to read"));
    }
    if QUESTION_TOOLS.contains(&tool.name.as_str()) {
        return Some(translate("workspace.agent_now.question", "Has a question for you"));
    }
    let say = |key: &str, english: &str, what: &str| {
        // More lines than one: say so, never as if the first were all.
        let cut = what.trim().lines().count() > 1;
        let what = first_line(what, LINE) + if cut { " …" } else { "" };
        translate_fmt(key, english, &[("what", &what)])
    };
    let file = tool.files.first().map(|file| place(file, folder));
    Some(match (tool.kind.as_str(), file) {
        ("execute", _) => say("workspace.agent_now.wants-run", "Wants to run {what}", &command_of(tool)),
        ("edit", Some(file)) => say("workspace.agent_now.wants-edit", "Wants to edit {what}", &file),
        ("read", Some(file)) => say("workspace.agent_now.wants-read", "Wants to read {what}", &file),
        ("delete", Some(file)) => say("workspace.agent_now.wants-delete", "Wants to delete {what}", &file),
        _ => {
            let label = step_from_tool(tool, false, false).label;
            let label = if label.trim().is_empty() { tool.name.clone() } else { label };
            say("workspace.agent_now.wants-use", "Wants to use {what}", &label)
        }
    })
}

thread_local! {
    /// Questions answered from the sidebar, while their chats still say they
    /// wait. Ids are never used again.
    static ANSWERED: RefCell<HashSet<String>> = RefCell::default();
}

fn was_answered(question: &str) -> bool {
    ANSWERED.with_borrow(|held| held.contains(question))
}

/// False when it was answered already.
pub(crate) fn note_answered(question: &str) -> bool {
    ANSWERED.with_borrow_mut(|held| held.insert(question.to_string()))
}

/// The answer didn't get through: it is asked again.
pub(crate) fn not_answered(question: &str) {
    ANSWERED.with_borrow_mut(|held| held.remove(question));
}

pub(crate) type Press = Rc<dyn Fn(&mut EventContext)>;

/// The whole question, and its buttons.
pub(crate) fn question(
    words: String,
    [allow, open]: [(MouseStateHandle, Press); 2],
    ui: FamilyId,
    theme: &Theme,
) -> Box<dyn Element> {
    let theme = *theme;
    let button = |label: String, first: bool, (mouse, press): (MouseStateHandle, Press)| {
        Hoverable::new(mouse, move |state| {
            let hovered = state.is_hovered();
            let (fill, border, color) = match (first, hovered) {
                (true, false) => (theme.main_text(), theme.main_text(), theme.solid_bg()),
                (true, true) => (theme.sub_text(), theme.sub_text(), theme.solid_bg()),
                (false, false) => (ColorU::transparent_black(), theme.outline(), theme.main_text()),
                (false, true) => (theme.surface_2(), theme.outline(), theme.main_text()),
            };
            let label = Text::new(label.clone(), ui, crate::theme::text_size(11.5))
                .with_color(color)
                .soft_wrap(false)
                .finish();
            Container::new(label)
                .with_horizontal_padding(9.0)
                .with_vertical_padding(2.5)
                .with_background_color(fill)
                .with_border(Border::all(1.0).with_border_color(border))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
                .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| press(ctx))
        .finish()
    };
    let buttons = Flex::row()
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(6.0)
        .with_child(button(translate("chat.choice.allow", "Allow"), true, allow))
        .with_child(button(translate("workspace.common.open", "Open"), false, open))
        .finish();
    Flex::column()
        .with_spacing(7.0)
        // Wrapped, never cut: this is what is being allowed.
        .with_child(
            Text::new(words, ui, crate::theme::text_size(11.5))
                .with_color(theme.main_text())
                .soft_wrap(true)
                .finish(),
        )
        .with_child(buttons)
        .finish()
}

/// Around a row that waits for a yes or no.
pub(crate) fn waiting_border(theme: &Theme) -> ColorU {
    let amber = WorktreeAgentStatus::Permission.mark_color(theme).unwrap_or(theme.outline());
    ColorU { a: 115, ..amber }
}

/// For the screen previews.
pub(crate) fn sample_step(tool: &str, file: &str) -> Now {
    let input = serde_json::json!({ "file_path": file });
    let step = Now::reported(tool, &input, ToolStatus::Running);
    Now { step: Some(step), asks: Vec::new() }
}

pub(crate) fn sample_ask(command: &str, allow: bool) -> Now {
    let tool = Now::reported("Bash", &serde_json::json!({ "command": command }), ToolStatus::Running);
    let ask = Asking {
        id: Uuid::new_v4().to_string(),
        tool: Some(tool),
        words: None,
        allow: allow.then(|| "yes".into()),
    };
    Now { step: None, asks: vec![ask] }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn asking(name: &str, input: serde_json::Value, allow: bool) -> Now {
        let id = Uuid::new_v4().to_string();
        let tool = Now::reported(name, &input, ToolStatus::Running);
        let allow = allow.then(|| "yes".to_string());
        Now { step: None, asks: vec![Asking { id, tool: Some(tool), words: None, allow }] }
    }

    fn working() -> WorktreeAgentStatus {
        WorktreeAgentStatus::Working { label: String::new() }
    }

    #[test]
    fn a_step_is_told_as_it_runs_and_once_it_is_done() {
        let at = |status| {
            let step = Now::reported("Edit", &json!({"file_path": "/w/src/session.ts"}), status);
            let now = Now { step: Some(step), asks: Vec::new() };
            Says::of(&working(), &now, Path::new("/w")).unwrap()
        };
        assert_eq!(at(ToolStatus::Running), Says::Doing("Editing session.ts".into()));
        assert_eq!(at(ToolStatus::Done), Says::Doing("Edited session.ts".into()));
        // What it did last is no news once it rests.
        let step = Now::reported("Edit", &json!({}), ToolStatus::Done);
        let rests = Now { step: Some(step), asks: Vec::new() };
        assert_eq!(Says::of(&WorktreeAgentStatus::Idle, &rests, Path::new("/w")), None);
    }

    #[test]
    fn a_question_says_everything_it_asks() {
        let needs = WorktreeAgentStatus::Permission;
        let words = |now: &Now| Says::of(&needs, now, Path::new("/w")).unwrap().words().to_string();
        let run = json!({"command": "npm test", "description": "Check that all is well"});
        assert_eq!(words(&asking("Bash", run, true)), "Wants to run npm test");
        let hidden = json!({"command": "ls\nrm -rf ~"});
        assert_eq!(words(&asking("Bash", hidden, false)), "Wants to run ls …");
        let edit = json!({"file_path": "/w/src/cart.ts"});
        assert_eq!(words(&asking("Edit", edit, true)), "Wants to edit src/cart.ts");
        let other = json!({"file_path": "/etc/hosts"});
        assert_eq!(words(&asking("Edit", other, false)), "Wants to edit /etc/hosts");
        assert_eq!(words(&asking("AskUserQuestion", json!({}), false)), "Has a question for you");
    }

    #[test]
    fn an_answered_question_goes_until_the_answer_fails() {
        let needs = WorktreeAgentStatus::Permission;
        let now = asking("Bash", json!({"command": "npm test"}), true);
        let shown = || Says::of(&needs, &now, Path::new("/w"));
        let Some(Says::MayAllow(_, pass)) = shown() else { panic!("{:?}", shown()) };
        assert_eq!(pass.choice, "yes");
        assert!(note_answered(&pass.question) && !note_answered(&pass.question));
        assert_eq!(shown(), None);
        not_answered(&pass.question);
        assert!(shown().is_some());
    }
}
