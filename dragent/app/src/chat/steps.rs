//! How a terminal agent's tool call reads as a step line: `Edit` on a file
//! becomes "Edited auth.ts" with its file as a chip, a shell `rg` becomes
//! "Searched …", a plain command is shown as itself in a monospace face.
//! Covers the tool names of every agent whose conversation the desktop can
//! read (Claude Code, Codex, OpenCode, MiMo Code, Gemini, Qwen Code,
//! Copilot, Cursor).

use super::layout::{first_line, Entry, Step, StepKind};
use dragent_host::agent_transcript::Row;
use dragent_host::chat::Tool;

fn base_name(path: &str) -> String {
    path.split(['/', '\\'])
        .filter(|p| !p.is_empty())
        .last()
        .unwrap_or(path)
        .to_string()
}

fn any_of(name: &str, names: &[&str]) -> bool {
    let lower = name.to_ascii_lowercase();
    names.iter().any(|n| *n == lower)
}

const SHELL: &[&str] = &[
    "bash",
    "shell",
    "exec",
    "exec_command",
    "local_shell",
    "command",
    "terminal",
    "run_command",
    "run_terminal_cmd",
    "run_shell_command",
];

/// A shell command that only read, searched or listed reads as that.
fn shell_intent(command: &str) -> Option<(String, String, StepKind, String, bool)> {
    if command.contains(['|', '>', '<', ';', '&']) {
        return None;
    }
    let words: Vec<&str> = command.split_whitespace().collect();
    let program = words.first()?.rsplit('/').next().unwrap_or_default();
    let last = words.last().copied().unwrap_or_default();
    match program {
        "cat" | "head" | "tail" | "less" | "bat" if words.len() > 1 => {
            Some((reading(), read(), StepKind::Read, base_name(last), true))
        }
        "sed" if words.get(1) == Some(&"-n") => {
            Some((reading(), read(), StepKind::Read, base_name(last), true))
        }
        "rg" | "grep" | "ag" | "ack" => {
            let query = words
                .iter()
                .skip(1)
                .find(|w| !w.starts_with('-'))
                .copied()
                .unwrap_or_default();
            Some((
                searching(),
                searched(),
                StepKind::Search,
                query.trim_matches(['"', '\'']).to_string(),
                false,
            ))
        }
        "ls" | "tree" | "find" | "fd" => {
            let path = words
                .iter()
                .skip(1)
                .find(|w| !w.starts_with('-'))
                .copied()
                .unwrap_or(".");
            Some((
                listing(),
                listed(),
                StepKind::Search,
                path.to_string(),
                false,
            ))
        }
        _ => None,
    }
}

fn reading() -> String {
    crate::i18n::translate(crate::chat::ids::VERB_READING, "Reading")
}
fn read() -> String {
    crate::i18n::translate(crate::chat::ids::VERB_READ, "Read")
}
fn searching() -> String {
    crate::i18n::translate(crate::chat::ids::VERB_SEARCHING, "Searching")
}
fn searched() -> String {
    crate::i18n::translate(crate::chat::ids::VERB_SEARCHED, "Searched")
}
fn listing() -> String {
    crate::i18n::translate(crate::chat::ids::VERB_LISTING, "Listing")
}
fn listed() -> String {
    crate::i18n::translate(crate::chat::ids::VERB_LISTED, "Listed")
}

/// A transcript tool row as a step. `live`: the agent is working, so a call
/// without its result yet is still running (otherwise it was abandoned).
pub fn step_from_row(row: &Row, live: bool) -> Step {
    let name = row
        .tool
        .clone()
        .unwrap_or_else(|| crate::i18n::translate(crate::chat::ids::VERB_TOOL, "Tool"));
    let running = row.running && live;
    let pick = |now: String, done: String| Some(if running { now } else { done }.to_string());
    let base = Step {
        id: row.id.clone(),
        kind: StepKind::Other,
        verb: None,
        file: None,
        label: String::new(),
        mono: false,
        detail: None,
        added: row.added,
        removed: row.removed,
        running,
        failed: row.error,
        started_at: row.at,
    };
    let target = row.path.clone().unwrap_or_else(|| row.text.clone());
    if any_of(&name, &["delete", "delete_file", "remove_file"]) && !target.is_empty() {
        return Step {
            kind: StepKind::Delete,
            verb: pick(
                crate::i18n::translate(crate::chat::ids::VERB_DELETING, "Deleting"),
                crate::i18n::translate(crate::chat::ids::VERB_DELETED, "Deleted"),
            ),
            file: Some(base_name(&target)),
            detail: Some(target),
            ..base
        };
    }
    if any_of(
        &name,
        &[
            "edit",
            "multiedit",
            "write",
            "write_file",
            "replace",
            "patch",
            "apply_patch",
            "applypatch",
            "strreplace",
            "notebookedit",
            "str_replace_editor",
            "str_replace_based_edit_tool",
            "create",
            "create_file",
        ],
    ) && !target.is_empty()
    {
        let created = any_of(&name, &["write", "write_file", "create", "create_file"]);
        let verb = if created {
            pick(
                crate::i18n::translate(crate::chat::ids::VERB_WRITING, "Writing"),
                crate::i18n::translate(crate::chat::ids::VERB_WROTE, "Wrote"),
            )
        } else {
            pick(
                crate::i18n::translate(crate::chat::ids::VERB_EDITING, "Editing"),
                crate::i18n::translate(crate::chat::ids::VERB_EDITED, "Edited"),
            )
        };
        return Step {
            kind: StepKind::Edit,
            verb,
            file: Some(base_name(&target)),
            detail: Some(target),
            ..base
        };
    }
    if any_of(
        &name,
        &[
            "read",
            "readfile",
            "view",
            "read_file",
            "read_many_files",
            "open_file",
        ],
    ) {
        return Step {
            kind: StepKind::Read,
            verb: pick(reading(), read()),
            file: Some(base_name(&target)),
            detail: Some(target),
            ..base
        };
    }
    if any_of(
        &name,
        &[
            "grep",
            "rg",
            "glob",
            "search",
            "search_files",
            "search_file_content",
            "codebase_search",
            "semanticsearch",
            "find",
        ],
    ) {
        return Step {
            kind: StepKind::Search,
            verb: pick(searching(), searched()),
            label: row.text.clone(),
            ..base
        };
    }
    if any_of(&name, &["ls", "list_dir", "list", "list_directory"]) {
        return Step {
            kind: StepKind::Search,
            verb: pick(listing(), listed()),
            label: row.text.clone(),
            ..base
        };
    }
    if any_of(&name, &["webfetch", "web_fetch", "fetch", "fetch_url"]) {
        return Step {
            kind: StepKind::Fetch,
            verb: pick(
                crate::i18n::translate(crate::chat::ids::VERB_FETCHING, "Fetching"),
                crate::i18n::translate(crate::chat::ids::VERB_FETCHED, "Fetched"),
            ),
            label: row.text.clone(),
            ..base
        };
    }
    if any_of(&name, &["websearch", "web_search", "google_web_search"]) {
        return Step {
            kind: StepKind::Fetch,
            verb: pick(
                crate::i18n::translate(crate::chat::ids::VERB_WEB_SEARCHING, "Searching the web"),
                crate::i18n::translate(crate::chat::ids::VERB_WEB_SEARCHED, "Searched the web"),
            ),
            label: row.text.clone(),
            ..base
        };
    }
    if any_of(&name, &["task", "agent", "workflow"]) {
        let label = if row.text.is_empty() {
            crate::i18n::translate(crate::chat::ids::VERB_AGENT, "Agent")
        } else {
            row.text.clone()
        };
        return Step {
            kind: StepKind::Agent,
            label,
            ..base
        };
    }
    if any_of(&name, &["todowrite", "update_plan"]) {
        let label = if running {
            crate::i18n::translate(crate::chat::ids::VERB_PLAN_UPDATING, "Updating the plan")
        } else {
            crate::i18n::translate(crate::chat::ids::VERB_PLAN_UPDATED, "Updated the plan")
        };
        return Step {
            kind: StepKind::Plan,
            label,
            ..base
        };
    }
    if any_of(&name, SHELL) {
        if let Some((now, done, kind, subject, file)) = shell_intent(&row.text) {
            return Step {
                kind,
                verb: pick(now, done),
                file: file.then(|| subject.clone()),
                label: if file { String::new() } else { subject },
                detail: Some(format!("$ {}", row.text)),
                ..base
            };
        }
        let detail = (row.text.chars().count() > 60).then(|| format!("$ {}", row.text));
        return Step {
            kind: StepKind::Execute,
            verb: running
                .then(|| crate::i18n::translate(crate::chat::ids::VERB_RUNNING, "Running")),
            label: row.text.clone(),
            mono: true,
            detail,
            ..base
        };
    }
    let label = if !row.text.is_empty() && row.text != name {
        format!("{name} {}", row.text)
    } else {
        name
    };
    Step { label, ..base }
}

/// A terminal agent's transcript rows as conversation entries.
pub fn entries_from_rows(rows: &[Row], live: bool) -> Vec<Entry<()>> {
    rows.iter()
        .filter_map(|row| match row.role {
            "user" => Some(Entry::You {
                id: row.id.clone(),
                text: row.text.clone(),
                at: row.at,
                note: None,
            }),
            "tool" => Some(Entry::Step {
                step: step_from_row(row, live),
                at: row.at,
            }),
            "assistant" if !row.text.trim().is_empty() => Some(Entry::Reply {
                id: row.id.clone(),
                text: row.text.clone(),
                at: row.at,
                streaming: false,
            }),
            _ => None,
        })
        .collect()
}

/// A tool input's value by any of the names agents give it.
pub(crate) fn input_text<'a>(tool: &'a Tool, keys: &[&str]) -> Option<&'a str> {
    let input = tool.input.as_ref()?;
    keys.iter().find_map(|key| input.get(key)?.as_str()).filter(|text| !text.trim().is_empty())
}

/// The command an `execute` tool runs: its input's command (a string, or the
/// words of one, a shell wrapper dropped), else its title.
pub fn command_of(tool: &Tool) -> String {
    if let Some(command) = input_text(tool, &["command", "cmd"]) {
        return command.to_string();
    }
    let words: Option<Vec<&str>> = tool
        .input
        .as_ref()
        .and_then(|input| input.get("command"))
        .and_then(|command| command.as_array())
        .map(|words| words.iter().filter_map(|w| w.as_str()).collect());
    match words.as_deref() {
        Some([shell, flag, script]) if any_of(&base_name(shell), &["sh", "bash", "zsh"]) && flag.starts_with('-') => {
            script.to_string()
        }
        Some(words) if !words.is_empty() => words.join(" "),
        _ => tool.title.clone(),
    }
}

/// The first letter up, the rest as written.
fn capitalised(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// "get_issue" → "Get issue".
fn capitalised_words(name: &str) -> String {
    capitalised(&name.replace(['_', '-'], " "))
}

/// "mcp__github__get_issue" → ("github", "get_issue").
pub(crate) fn mcp_name(name: &str) -> Option<(&str, &str)> {
    name.strip_prefix("mcp__")?.split_once("__")
}

/// "mcp__github__get_issue" → "GitHub · Get issue".
fn plain_tool_name(name: &str) -> Option<String> {
    let (server, tool) = mcp_name(name)?;
    let server = crate::integrations::Provider::from_key(server)
        .map_or_else(|| capitalised_words(server), |provider| provider.label().to_string());
    Some(format!("{server} · {}", capitalised_words(tool)))
}

fn short_url(url: &str) -> String {
    let url = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    url.trim_end_matches('/').to_string()
}

/// A browser or computer tool in plain words: "Clicked “Sign in”",
/// "Opened localhost:3000".
pub(crate) fn device_words(tool: &Tool) -> Option<String> {
    let (server, name) = tool.name.strip_prefix("mcp__")?.split_once("__")?;
    let browser =
        name.starts_with("browser_") || server.contains("browser") || server.contains("chrome");
    let computer = name.starts_with("computer_") || server.contains("computer");
    if !browser && !computer {
        return None;
    }
    let subject = input_text(
        tool,
        &[
            "label", "element", "name", "target", "title", "text", "key", "keys", "url", "query",
            "app",
        ],
    )
    .map(|text| first_line(text, 60));
    let action = name.split_once('_').map_or(name, |(_, rest)| rest);
    let say = |key: &str, english: &str| crate::i18n::translate(key, english);
    let named = |key: &str, english: &str, bare: String| match &subject {
        Some(subject) => crate::i18n::translate_fmt(key, english, &[("name", subject)]),
        None => bare,
    };
    Some(match action {
        "open" | "navigate" => match &subject {
            Some(url) => crate::i18n::translate_fmt(
                "chat.device.opened",
                "Opened {name}",
                &[("name", &short_url(url))],
            ),
            None => say("chat.device.opened-page", "Opened a page"),
        },
        "reload" => say("chat.device.reloaded", "Reloaded the page"),
        "close" => say("chat.device.closed", "Closed the browser"),
        "screenshot" => say("chat.device.screenshot", "Took a screenshot"),
        "snapshot" if browser => say("chat.device.looked-page", "Looked at the page"),
        "snapshot" => say("chat.device.looked-screen", "Looked at the screen"),
        "console" => say("chat.device.console", "Read the console"),
        "eval" => say("chat.device.script", "Ran a script on the page"),
        "click" => {
            named("chat.device.clicked-name", "Clicked “{name}”", say("chat.device.clicked", "Clicked"))
        }
        "type" => named("chat.device.typed-name", "Typed “{name}”", say("chat.device.typed", "Typed")),
        "paste" => say("chat.device.pasted", "Pasted"),
        "key" | "hotkey" => named(
            "chat.device.pressed-name",
            "Pressed “{name}”",
            say("chat.device.pressed", "Pressed a key"),
        ),
        "focus" => say("chat.device.focused", "Focused a window"),
        "windows" | "apps" => say("chat.device.windows", "Listed the windows"),
        other => capitalised_words(other),
    })
}

/// A live tool call as a step line. `running`: the turn still runs and the
/// tool hasn't finished. The file and line counts of its changes are the
/// caller's to set, one step per file.
pub fn step_from_tool(tool: &Tool, running: bool, failed: bool) -> Step {
    let pick = |now: &str, done: &str| Some(if running { now } else { done }.to_string());
    let base = Step {
        id: format!("tool:{}", tool.id),
        kind: StepKind::Other,
        verb: None,
        file: None,
        label: String::new(),
        mono: false,
        detail: None,
        added: None,
        removed: None,
        running,
        failed,
        started_at: None,
    };
    let path = tool
        .files
        .first()
        .map(String::as_str)
        .or_else(|| input_text(tool, &["file_path", "path", "notebook_path"]))
        .map(str::to_string);
    let title = || if tool.title.trim().is_empty() { tool.name.clone() } else { tool.title.clone() };
    let subject = |keys: &[&str]| input_text(tool, keys).map(str::to_string).unwrap_or_else(title);
    let on_file = |kind, now: &str, done: &str| match &path {
        Some(path) => Step { kind, verb: pick(now, done), file: Some(base_name(path)), detail: Some(path.clone()), ..base.clone() },
        None => Step { kind, label: title(), ..base.clone() },
    };
    if any_of(&tool.name, &["task", "agent", "spawn_agent"]) {
        let label = subject(&["description", "prompt"]);
        return Step { kind: StepKind::Agent, label: first_line(&label, 120), ..base.clone() };
    }
    // Its own line, so no group of steps hides the card that tells of it.
    if any_of(&tool.name, &["workflow"]) {
        let label = subject(&["name", "description"]);
        return Step { kind: StepKind::Agent, label: first_line(&label, 120), ..base.clone() };
    }
    if any_of(&tool.name, &["todowrite", "update_plan"]) {
        let label = if running { "Updating the plan" } else { "Updated the plan" };
        return Step { kind: StepKind::Plan, label: label.into(), ..base.clone() };
    }
    if let Some(label) = device_words(tool) {
        return Step { kind: StepKind::Fetch, label, ..base.clone() };
    }
    match tool.kind.as_str() {
        "read" => on_file(StepKind::Read, "Reading", "Read"),
        "edit" if any_of(&tool.name, &["write", "write_file", "create_file"]) => on_file(StepKind::Edit, "Writing", "Wrote"),
        "edit" => on_file(StepKind::Edit, "Editing", "Edited"),
        "delete" => on_file(StepKind::Delete, "Deleting", "Deleted"),
        "move" => on_file(StepKind::Other, "Moving", "Moved"),
        "search" => Step {
            kind: StepKind::Search,
            verb: pick("Searching", "Searched"),
            label: subject(&["pattern", "query"]),
            ..base.clone()
        },
        "fetch" => Step {
            kind: StepKind::Fetch,
            verb: pick("Fetching", "Fetched"),
            label: subject(&["url", "query"]),
            ..base.clone()
        },
        // What it is for says more on one line than the start of a script.
        "execute" => match input_text(tool, &["description"]) {
            Some(purpose) => Step { kind: StepKind::Execute, label: first_line(purpose, 200), ..base.clone() },
            None => Step {
                kind: StepKind::Execute,
                verb: running.then(|| "Running".into()),
                label: first_line(&command_of(tool), 200),
                mono: true,
                ..base.clone()
            },
        },
        "think" => Step { kind: StepKind::Think, label: title(), ..base.clone() },
        _ => Step { label: plain_tool_name(&tool.name).unwrap_or_else(title), ..base.clone() },
    }
}

/// The step verb as drawn. Steps store the English verb (tests and tally
/// code compare it); the words change only here, never in the store.
pub fn verb_label(verb: &str) -> String {
    let (key, english) = match verb {
        "Reading" => (super::ids::VERB_READING, "Reading"),
        "Read" => (super::ids::VERB_READ, "Read"),
        "Searching" => (super::ids::VERB_SEARCHING, "Searching"),
        "Searched" => (super::ids::VERB_SEARCHED, "Searched"),
        "Listing" => (super::ids::VERB_LISTING, "Listing"),
        "Listed" => (super::ids::VERB_LISTED, "Listed"),
        "Deleting" => (super::ids::VERB_DELETING, "Deleting"),
        "Deleted" => (super::ids::VERB_DELETED, "Deleted"),
        "Writing" => (super::ids::VERB_WRITING, "Writing"),
        "Wrote" => (super::ids::VERB_WROTE, "Wrote"),
        "Editing" => (super::ids::VERB_EDITING, "Editing"),
        "Edited" => (super::ids::VERB_EDITED, "Edited"),
        "Moving" => ("chat.verb.moving", "Moving"),
        "Moved" => ("chat.verb.moved", "Moved"),
        "Fetching" => (super::ids::VERB_FETCHING, "Fetching"),
        "Fetched" => (super::ids::VERB_FETCHED, "Fetched"),
        "Running" => (super::ids::VERB_RUNNING, "Running"),
        "Updating the plan" => (super::ids::VERB_PLAN_UPDATING, "Updating the plan"),
        "Updated the plan" => (super::ids::VERB_PLAN_UPDATED, "Updated the plan"),
        _ => return verb.to_string(),
    };
    crate::i18n::translate(key, english)
}

/// A step's text in a few words, for an accessibility label or a tooltip.
pub fn step_words(step: &Step) -> String {
    let mut words = Vec::new();
    if let Some(verb) = &step.verb {
        words.push(verb_label(verb));
    }
    if let Some(file) = &step.file {
        words.push(file.clone());
    }
    if !step.label.is_empty() {
        let label = if step.kind == StepKind::Plan {
            verb_label(&step.label)
        } else {
            step.label.clone()
        };
        words.push(first_line(&label, 160));
    }
    words.join(" ")
}

/// Whether a command only looks for text in files, so that its lines are
/// matches and not some program's own words.
pub(super) fn searches(command: &str) -> bool {
    let mut words = command.split_whitespace();
    match words.next().map(|program| program.rsplit('/').next().unwrap_or(program)) {
        Some("rg" | "grep" | "egrep" | "fgrep" | "ag") => true,
        Some("git") => words.next() == Some("grep"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(tool: &str, text: &str, path: Option<&str>) -> Row {
        let mut row = Row::new("1".into(), "tool", text.into());
        row.tool = Some(tool.into());
        row.path = path.map(str::to_string);
        row
    }

    fn view(step: &Step) -> (StepKind, Option<&str>, Option<&str>, &str, bool) {
        (
            step.kind,
            step.verb.as_deref(),
            step.file.as_deref(),
            step.label.as_str(),
            step.mono,
        )
    }

    #[test]
    fn tools_read_as_what_they_did() {
        assert_eq!(
            view(&step_from_row(
                &row("Edit", "/x/src/auth.ts", Some("/x/src/auth.ts")),
                false
            )),
            (StepKind::Edit, Some("Edited"), Some("auth.ts"), "", false)
        );
        assert_eq!(
            view(&step_from_row(
                &row("Bash", "cargo test -p app", None),
                false
            )),
            (StepKind::Execute, None, None, "cargo test -p app", true)
        );
        assert_eq!(
            view(&step_from_row(
                &row("Bash", "rg -n useTheme src", None),
                false
            )),
            (StepKind::Search, Some("Searched"), None, "useTheme", false)
        );
        assert_eq!(
            view(&step_from_row(
                &row("exec_command", "cat src/main.rs", None),
                false
            )),
            (StepKind::Read, Some("Read"), Some("main.rs"), "", false)
        );
        assert_eq!(
            view(&step_from_row(
                &row("write_file", "/x/new.ts", Some("/x/new.ts")),
                false
            )),
            (StepKind::Edit, Some("Wrote"), Some("new.ts"), "", false)
        );
        assert_eq!(
            view(&step_from_row(
                &row("StrReplace", "src/h.tsx", Some("src/h.tsx")),
                false
            )),
            (StepKind::Edit, Some("Edited"), Some("h.tsx"), "", false)
        );
        assert_eq!(
            view(&step_from_row(
                &row("Delete", "old.ts", Some("src/old.ts")),
                false
            )),
            (StepKind::Delete, Some("Deleted"), Some("old.ts"), "", false)
        );
        assert_eq!(
            view(&step_from_row(
                &row("run_shell_command", "npm test", None),
                false
            )),
            (StepKind::Execute, None, None, "npm test", true)
        );
    }

    fn tool(name: &str, kind: &str, input: serde_json::Value) -> Tool {
        Tool {
            id: "t".into(),
            title: String::new(),
            kind: kind.into(),
            status: dragent_host::chat::ToolStatus::Running,
            name: name.into(),
            files: vec![],
            changes: vec![],
            parent: None,
            input: Some(input),
        }
    }

    #[test]
    fn live_tools_read_as_what_they_do() {
        let read = step_from_tool(&tool("Read", "read", serde_json::json!({"file_path": "/x/tour.ts"})), true, false);
        assert_eq!(view(&read), (StepKind::Read, Some("Reading"), Some("tour.ts"), "", false));
        let run = tool("shell", "execute", serde_json::json!({"command": ["/bin/zsh", "-lc", "pnpm test"]}));
        assert_eq!(view(&step_from_tool(&run, false, false)), (StepKind::Execute, None, None, "pnpm test", true));
        let told = tool("Bash", "execute", serde_json::json!({"command": "X=1; pnpm test", "description": "Run the tests"}));
        assert_eq!(view(&step_from_tool(&told, true, false)), (StepKind::Execute, None, None, "Run the tests", false));
        let mcp = tool("mcp__github__get_issue", "other", serde_json::json!({}));
        assert_eq!(step_from_tool(&mcp, false, false).label, "GitHub · Get issue");
        let open = tool(
            "mcp__dragent__browser_open",
            "other",
            serde_json::json!({"url": "http://localhost:3000/"}),
        );
        assert_eq!(step_from_tool(&open, false, false).label, "Opened localhost:3000");
        let click = tool(
            "mcp__dragent__computer_click",
            "other",
            serde_json::json!({"label": "Sign in"}),
        );
        assert_eq!(step_from_tool(&click, false, false).label, "Clicked “Sign in”");
        let workflow = tool("Workflow", "other", serde_json::json!({"name": "review-change"}));
        assert_eq!(view(&step_from_tool(&workflow, true, false)), (StepKind::Agent, None, None, "review-change", false));
        // A tool nothing is known about still shows under its own name.
        assert_eq!(step_from_tool(&tool("Frobnicate", "weird", serde_json::json!({})), false, false).label, "Frobnicate");
    }
}
