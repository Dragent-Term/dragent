//! What an agent is doing right now and what it waits to be told: as much of
//! it as a row in a list has room for.

use std::path::{Component, Path};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::chat::{ChatEvent, Question, Tool, ToolStatus};

/// The longest text of a step that is kept.
const TEXT: usize = 300;
/// The longest command that can be allowed from a list: it is shown whole.
const COMMAND: usize = 120;

/// What of a tool's input says what it does. The rest (a file's new text)
/// would only be carried around.
const TOLD: [&str; 20] = [
    "command", "cmd", "description", "file_path", "path", "notebook_path", "pattern", "query", "url",
    "name", "label", "element", "target", "title", "text", "key", "keys", "app", "reason",
    "justification",
];
/// What a command's input may also hold without changing what is allowed.
const HARMLESS: [&str; 6] = ["command", "cmd", "description", "reason", "justification", "timeout"];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Now {
    /// The step it is on, or did last. A subagent's steps are not its own.
    pub step: Option<Tool>,
    /// What it waits for, the oldest first.
    pub asks: Vec<Asking>,
}

/// A question, without all there is to it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asking {
    /// Names it in the answer.
    pub id: String,
    pub tool: Option<Tool>,
    /// The question of a form.
    pub words: Option<String>,
    /// The choice that lets it go on, this once. Only when a few words tell
    /// everything there is to know before saying yes.
    pub allow: Option<String>,
}

impl Now {
    /// `folder`: where the agent works.
    pub fn heard(&mut self, event: &ChatEvent, folder: &Path) {
        match event {
            ChatEvent::TurnStarted | ChatEvent::TurnEnded { .. } => *self = Self::default(),
            // It is writing its answer.
            ChatEvent::Text { .. } => self.step = None,
            ChatEvent::Tool(tool) if tool.parent.is_none() => self.step = Some(brief(tool)),
            ChatEvent::ToolUpdate { id, title, status, .. } => {
                if let Some(step) = self.step.as_mut().filter(|step| step.id == *id) {
                    if let Some(title) = title {
                        step.title = cut(title);
                    }
                    step.status = status.unwrap_or(step.status);
                }
            }
            ChatEvent::Asked(question) => self.asks.push(Asking::of(question, folder)),
            ChatEvent::Answered { question, .. } | ChatEvent::Replied { question, .. } => {
                self.asks.retain(|ask| ask.id != *question)
            }
            _ => {}
        }
    }

    /// A terminal agent's own report of a tool, by its name and input.
    pub fn reported(name: &str, input: &Value, status: ToolStatus) -> Tool {
        let text = |keys: &[&str]| keys.iter().find_map(|key| input.get(key)?.as_str());
        let kind = match name.to_ascii_lowercase().as_str() {
            "bash" | "shell" | "exec_command" | "local_shell" | "run_shell_command" => "execute",
            "read" | "read_file" | "view" => "read",
            "edit" | "multiedit" | "write" | "notebookedit" | "apply_patch" | "write_file" | "replace" => "edit",
            "grep" | "glob" | "search_file_content" => "search",
            "webfetch" | "websearch" | "web_fetch" => "fetch",
            _ => "other",
        };
        let file = text(&["file_path", "path", "notebook_path"]).filter(|_| matches!(kind, "read" | "edit"));
        brief(&Tool {
            id: String::new(),
            title: file.unwrap_or(name).to_string(),
            kind: kind.into(),
            status,
            name: name.into(),
            files: file.into_iter().map(str::to_string).collect(),
            changes: Vec::new(),
            parent: None,
            input: Some(input.clone()),
        })
    }
}

impl Asking {
    fn of(question: &Question, folder: &Path) -> Self {
        let words = question.form.as_ref().map(|form| {
            let field = form.fields.first();
            let asked = field.map(|field| match field.question.trim().is_empty() {
                true => field.title.as_str(),
                false => field.question.as_str(),
            });
            cut(asked.filter(|asked| !asked.trim().is_empty()).unwrap_or(&form.message))
        });
        let clear = question.form.is_none()
            && question.tool.as_ref().is_some_and(|tool| tells_all(tool, folder));
        let once = question.choices.iter().find(|choice| choice.kind == "allow_once");
        Self {
            id: question.id.clone(),
            tool: question.tool.as_ref().map(brief),
            words,
            allow: once.filter(|_| clear).map(|choice| choice.id.clone()),
        }
    }
}

fn cut(text: &str) -> String {
    text.chars().take(TEXT).collect()
}

fn brief(tool: &Tool) -> Tool {
    let input = tool.input.as_ref().and_then(Value::as_object).map(|input| {
        let told = input.iter().filter(|(key, _)| TOLD.contains(&key.as_str()));
        let short = |value: &Value| match value {
            Value::String(text) => Some(Value::String(cut(text))),
            // The words of a command.
            Value::Array(words) => {
                let words = words.iter().take(12).filter_map(Value::as_str);
                Some(Value::Array(words.map(|word| Value::String(cut(word))).collect()))
            }
            _ => None,
        };
        Value::Object(told.filter_map(|(key, value)| Some((key.clone(), short(value)?))).collect::<Map<_, _>>())
    });
    Tool {
        title: cut(&tool.title),
        files: tool.files.iter().take(2).cloned().collect(),
        changes: Vec::new(),
        input,
        ..tool.clone()
    }
}

/// One line without anything that could make it read as something else.
fn plain(text: &str) -> bool {
    let odd = |c: char| {
        c.is_control()
            || matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    !text.trim().is_empty() && !text.contains(odd) && !text.contains("   ")
}

/// Whether the few words a row has for `tool` leave nothing out.
fn tells_all(tool: &Tool, folder: &Path) -> bool {
    match tool.kind.as_str() {
        "execute" => {
            let Some(input) = tool.input.as_ref().and_then(Value::as_object) else {
                return plain(&tool.title) && tool.title.chars().count() <= COMMAND;
            };
            let here = |key: &str, value: &Value| {
                matches!(key, "cwd" | "workdir") && value.as_str().is_some_and(|at| Path::new(at) == folder)
            };
            let known = |(key, value): (&String, &Value)| {
                value.is_null() || HARMLESS.contains(&key.as_str()) || here(key, value)
            };
            let command = input.get("command").or_else(|| input.get("cmd")).and_then(Value::as_str);
            input.iter().all(known)
                && command.is_some_and(|command| plain(command) && command.chars().count() <= COMMAND)
        }
        // Inside its folder; a hidden file can be somebody's settings.
        "read" | "edit" => {
            let [file] = tool.files.as_slice() else {
                return false;
            };
            let path = Path::new(file);
            let inside = match path.is_absolute() {
                true => path.strip_prefix(folder).ok(),
                false => Some(path),
            };
            let named = |part: Component| match part {
                Component::Normal(name) => name.to_str().is_some_and(|name| !name.starts_with('.') && plain(name)),
                _ => false,
            };
            inside.is_some_and(|inside| inside.components().count() > 0 && inside.components().all(named))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::{Choice, Form, TurnEnd};
    use serde_json::json;

    fn tool(id: &str, kind: &str, input: Value) -> Tool {
        let file = input.get("file_path").and_then(Value::as_str).map(str::to_string);
        Tool {
            id: id.into(),
            title: id.into(),
            kind: kind.into(),
            status: ToolStatus::Running,
            name: kind.into(),
            files: file.into_iter().collect(),
            changes: Vec::new(),
            parent: None,
            input: Some(input),
        }
    }

    fn question(tool: Tool, form: Option<Form>) -> ChatEvent {
        let choice = |id: &str, kind: &str| Choice { id: id.into(), name: id.into(), kind: kind.into() };
        ChatEvent::Asked(Question {
            id: "q".into(),
            tool: Some(tool),
            choices: vec![choice("always", "allow_always"), choice("yes", "allow_once"), choice("no", "reject_once")],
            form,
        })
    }

    fn allows(tool: Tool) -> bool {
        let mut now = Now::default();
        now.heard(&question(tool, None), Path::new("/work/shop"));
        now.asks[0].allow.as_deref() == Some("yes")
    }

    #[test]
    fn follows_the_agents_own_steps() {
        let here = Path::new("/work");
        let mut now = Now::default();
        let edit = tool("a", "edit", json!({"file_path": "/work/a.rs", "new_string": "x".repeat(9_000)}));
        now.heard(&ChatEvent::Tool(edit), here);
        let step = now.step.clone().unwrap();
        assert_eq!(step.input, Some(json!({"file_path": "/work/a.rs"})));

        let mut inner = tool("b", "read", json!({}));
        inner.parent = Some("a".into());
        now.heard(&ChatEvent::Tool(inner), here);
        assert_eq!(now.step.as_ref().unwrap().id, "a");

        now.heard(&ChatEvent::Text { reply: "r".into(), text: "Done".into() }, here);
        assert_eq!(now.step, None);
        now.heard(&question(tool("c", "execute", json!({"command": "npm test"})), None), here);
        assert_eq!(now.asks.len(), 1);
        let answered = ChatEvent::Answered { question: "q".into(), choice: "yes".into(), name: "Yes".into() };
        now.heard(&answered, here);
        assert!(now.asks.is_empty());
        now.heard(&ChatEvent::Tool(tool("d", "read", json!({}))), here);
        now.heard(&ChatEvent::TurnEnded { end: TurnEnd::Finished }, here);
        assert_eq!(now, Now::default());
    }

    #[test]
    fn only_what_is_shown_whole_can_be_allowed() {
        let run = |input: Value| allows(tool("t", "execute", input));
        assert!(run(json!({"command": "npm install stripe", "description": "Add it", "timeout": 5})));
        assert!(run(json!({"command": "npm test", "cwd": "/work/shop"})));
        assert!(!run(json!({"command": "npm test", "cwd": "/"})));
        assert!(!run(json!({"command": "ls\nrm -rf ~"})));
        assert!(!run(json!({"command": "ls            ; rm -rf ~"})));
        assert!(!run(json!({"command": "echo \u{202e}olleh"})));
        assert!(!run(json!({"command": "x".repeat(121)})));
        assert!(!run(json!({"command": "ls", "dangerouslyDisableSandbox": true})));

        let edit = |path: &str| allows(tool("t", "edit", json!({"file_path": path})));
        assert!(edit("/work/shop/src/cart.ts") && edit("src/cart.ts"));
        assert!(!edit("/Users/me/notes.txt") && !edit("../other/a.ts"));
        assert!(!edit("/work/shop/.git/hooks/pre-commit") && !edit("/work/shop"));
        assert!(!allows(tool("t", "fetch", json!({"url": "https://example.com"}))));
    }

    #[test]
    fn a_form_shows_its_question_and_is_answered_in_the_chat() {
        let form = Form { message: "Which card should I test with?".into(), ..Form::default() };
        let mut now = Now::default();
        now.heard(&question(tool("t", "execute", json!({"command": "ls"})), Some(form)), Path::new("/"));
        assert_eq!(now.asks[0].words.as_deref(), Some("Which card should I test with?"));
        assert_eq!(now.asks[0].allow, None);
    }

    #[test]
    fn a_terminal_agents_report_reads_as_a_step() {
        let step = Now::reported("Edit", &json!({"file_path": "/w/session.ts", "old_string": "a"}), ToolStatus::Running);
        assert_eq!((step.kind.as_str(), step.files.as_slice()), ("edit", &["/w/session.ts".to_string()][..]));
        assert_eq!(step.input, Some(json!({"file_path": "/w/session.ts"})));
    }
}
