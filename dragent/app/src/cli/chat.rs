//! `dragent chat`, and the same as `dragent mcp` tools: what an agent whose
//! conversation is a chat in Dragent can show in it beyond plain text.
//! Agents in a terminal don't get these tools; nothing would show them.

use std::time::Duration;

use base64::Engine;
use dragent_host::chat::{Chat, ChatRequest};
use dragent_host::outcome::{Failure, Status};
use dragent_host::HostClient;
use serde_json::{json, Value};

use super::{page_files, requests};

const HELP: &str = "\
Show more than text in the chat you are talking in. Only for agents in a Dragent chat.

Usage: dragent chat <command>

  guide                       What your replies can hold: charts, tables, choices, pictures, pages
  preview FILE [--width N] [--out PICTURE.png]
                              Draw an HTML page out of sight: its picture, height and script errors
  show FILE --title TITLE     Show an HTML page in the conversation
  goal                        Show the goal this chat works towards
  goal reached --note TEXT    Say it is reached, with what proves it
  goal stuck --note TEXT      Say you can't go on without the person, and why";

/// What an agent reads before it shows anything but text.
const PAGES: &str = "\
Pages: for something to look at or try out that no block covers (a drawing, a simulation, a mock-up, \
an interactive explanation), write one HTML file and show it in the conversation with page_show \
(`dragent chat show FILE --title TITLE`). Look at it with page_preview (`dragent chat preview FILE`) \
first, and fix what is wrong, script errors above all.
- Everything ends up in the one page, at most 2 MB. Name files of this computer as usual (<img src=\"logo.png\">, \
url(font.woff2), <script src=\"app.js\">, a stylesheet): they are put in for you, and large pictures made smaller. \
The shown page has no network, no storage, no forms and no frames.
- It is a real browser page: canvas, WebGL, SVG, sound and animation work, so nearly anything can be shown or played \
with: a game, a 3D model, a map, a simulation, an instrument, a timeline, a lesson, a planner. For a library, download \
its single-file build (not its modules) next to the page and name that file.
- It is as wide as the conversation (about 700 px, less in a narrow window) and as tall as its content: \
no fixed heights, no height of 100vh, no scrolling inside.
- Use the app's colours, which follow light and dark: var(--background), var(--foreground), var(--muted), \
var(--faint), var(--card), var(--card-2), var(--border), var(--accent), var(--accent-text). Text starts at \
the app's font and size. Leave the page's own background out.
- When you offer a choice in a page, give each button data-pick=\"what it means\" and what is around them \
data-question=\"what is asked\". A click puts that answer in the person's next message, and the button is marked with \
data-picked while it is there. Don't add your own handler to it.
- A link opens in the person's browser, a clicked picture in full size.
- Say in your reply what the page shows; don't repeat its content as text.";

/// How a design is offered before it is built.
const MOCKUPS: &str = "\
Mock-ups: when the person doesn't like how something looks, asks for a redesign, or a new screen's look is open, \
show it before you build it, unless they say to change the code at once. Read the code first: its real screens, \
words, data, logo and pictures. Then make one page that works like the product:
- The whole interface, not a picture of one part: every main screen, and moving between them with the product's own \
menu, tabs and buttons. What can be clicked does something: menus open, dialogs come and go, fields take text, lists \
filter, forms answer. Hover, empty, loading and error states where they matter. Use real words and data, no filler.
- Two or three directions that really differ (layout, type, colour, tone), switched in a slim bar at the top; the \
screen the person is on stays when they switch. In that bar, one button for the direction shown, \
data-pick=\"its name\" inside data-question=\"Which design should I build?\", saying Use this design.
- The person opens it beside the chat or in full, on a computer's or a phone's screen, so it works from 360 to \
1400 px wide. Put data-full on <body>: it goes to the edges, and you keep the margins inside. Here its own colours and \
background are right. In the conversation give it a height of 560px; opened, <html> has data-open: \
:root[data-open] .app { height: 100vh }.
- Check each screen and direction with page_preview (width 1280 and 390) before page_show; then say in a line or two \
how the directions differ. When they pick one, build that one, true to the mock-up. When they want changes, change \
the mock-up and show it again.";

const LINKS: &str = "\
Pictures: a file you name as a Markdown picture ![what it shows](/full/path.png) is shown in the reply; \
so are SVG, sound and video files.
Links to files: name a file with its full path, [file.rs:42](/full/path/file.rs:42), and the person can open it.
Links to chats: [title](dragent://chat/<id>) names another chat. Read one the person links to with \
`dragent agents read <id>`.";

const DEFAULT_WIDTH: u64 = 700;
const PREVIEW_WAIT: Duration = Duration::from_secs(40);
/// Beyond this the app wouldn't show it.
const MAX_PAGE: u64 = 2 * 1024 * 1024;

fn guide() -> String {
    format!("{}\n\n{PAGES}\n\n{MOCKUPS}\n\n{LINKS}", dragent_viewer::terminal::render::cards::GUIDE.trim())
}

/// The chat this process's agent talks in.
fn own_chat() -> Option<Chat> {
    let pane = crate::integrations::policy::helper_pane()
        .or_else(|| std::env::var(dragent_host::agent_skills::AGENT_PANE_ENV).ok())?;
    dragent_host::chat_seat::find(&pane)
}

fn invalid(code: &str, message: String) -> String {
    Failure::new(Status::InvalidInput, code, message)
        .next(crate::i18n::translate("cli.chat.help-hint", "`dragent chat help` shows the commands."))
        .encode()
}

fn needs_chat() -> String {
    let words = crate::i18n::translate(
        "cli.chat.not-a-chat",
        "This works only for an agent the person talks to in a Dragent chat.",
    );
    Failure::new(Status::Unsupported, "not_a_chat", words).encode()
}

/// The page, with every file of this computer it names put into it.
fn page(arguments: &Value) -> Result<String, String> {
    let html = as_written(arguments)?;
    let file = arguments["file"].as_str().map(std::path::Path::new).and_then(std::path::Path::parent);
    let folder = file.map(std::path::Path::to_path_buf).or_else(|| std::env::current_dir().ok()).unwrap_or_default();
    let packed = page_files::pack(&html, &folder).map_err(|missing| {
        let vars = [("files", missing.join(", "))];
        let vars = vars.each_ref().map(|(name, value)| (*name, value.as_str()));
        invalid(
            "missing_files",
            crate::i18n::translate_fmt("cli.chat.missing-files", "The page names files that can't be read: {files}", &vars),
        )
    })?;
    if packed.len() as u64 > MAX_PAGE {
        let words = crate::i18n::translate(
            "cli.chat.packed-too-big",
            "The page is bigger than 2 MB with its files in it. Use fewer or smaller ones.",
        );
        return Err(invalid("page_too_big", words));
    }
    Ok(packed)
}

/// `html` itself, or the file named by `file`.
fn as_written(arguments: &Value) -> Result<String, String> {
    if let Some(html) = arguments["html"].as_str().filter(|html| !html.trim().is_empty()) {
        return Ok(html.to_string());
    }
    let Some(file) = arguments["file"].as_str().filter(|file| !file.is_empty()) else {
        let words = crate::i18n::translate("cli.chat.name-a-page", "Name the HTML file, or give the page itself.");
        return Err(invalid("missing_page", words));
    };
    let read = std::fs::metadata(file).and_then(|about| {
        if about.len() > MAX_PAGE {
            return Err(std::io::Error::other(crate::i18n::translate(
                "cli.chat.page-too-big",
                "the page is bigger than 2 MB",
            )));
        }
        std::fs::read_to_string(file)
    });
    read.map_err(|error| {
        let vars = [("file", file), ("error", &error.to_string())];
        invalid("unreadable_page", crate::i18n::translate_fmt("cli.chat.cannot-read", "Couldn't read {file}: {error}", &vars))
    })
}

fn preview(arguments: &Value) -> Result<Value, String> {
    let request = requests::Request::PagePreview {
        html: page(arguments)?,
        width: arguments["width"].as_u64().unwrap_or(DEFAULT_WIDTH).clamp(200, 2_000) as u32,
    };
    let response = super::ask_app_waiting(request, PREVIEW_WAIT)?;
    Ok(response.data.unwrap_or_default())
}

fn show(arguments: &Value) -> Result<String, String> {
    let chat = own_chat().ok_or_else(needs_chat)?;
    let Some(title) = arguments["title"].as_str().map(str::trim).filter(|title| !title.is_empty()) else {
        let words = crate::i18n::translate("cli.chat.name-the-title", "Give the page a title.");
        return Err(invalid("missing_title", words));
    };
    let request = ChatRequest::ShowPage { chat: chat.id, title: title.into(), html: page(arguments)? };
    HostClient::connect_existing().and_then(|client| client.chat(request)).map_err(|error| {
        Failure::new(Status::Unavailable, "page_not_shown", error.to_string()).encode()
    })?;
    Ok(crate::i18n::translate("cli.chat.shown", "The page is in the conversation."))
}

fn goal_words(goal: &dragent_host::chat::Goal) -> String {
    use dragent_host::chat::GoalState;
    let state = match goal.state {
        GoalState::Active => crate::i18n::translate("cli.chat.goal-active", "active"),
        GoalState::Paused => crate::i18n::translate("cli.chat.goal-paused", "paused"),
        GoalState::Reached => crate::i18n::translate("cli.chat.goal-reached", "reached"),
        GoalState::Stuck => crate::i18n::translate("cli.chat.goal-stuck", "stuck"),
    };
    let turns = goal.turns.to_string();
    let minutes = (goal.worked_ms / 60_000).to_string();
    let mut words = crate::i18n::translate_fmt(
        "cli.chat.goal",
        "Goal ({state}): {text}\nTurns: {turns}\nWorked: {minutes} min",
        &[("state", &state), ("text", &goal.text), ("turns", &turns), ("minutes", &minutes)],
    );
    if let Some(note) = &goal.note {
        words.push_str(&format!("\n{note}"));
    }
    words
}

/// The note after `--note`, in `--note VALUE` or `--note=VALUE`.
fn note_of(args: &[String]) -> Option<String> {
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if let Some(note) = arg.strip_prefix("--note=") {
            return (!note.trim().is_empty()).then(|| note.trim().to_string());
        }
        if arg == "--note" {
            return args.next().map(|note| note.trim().to_string()).filter(|note| !note.is_empty());
        }
    }
    None
}

fn end_goal(reached: bool, note: String) -> Result<String, String> {
    let chat = own_chat().ok_or_else(needs_chat)?;
    HostClient::connect_existing()
        .and_then(|client| client.chat(ChatRequest::EndGoal { chat: chat.id, reached, note }))
        .map_err(|error| Failure::new(Status::Unavailable, "goal_not_ended", error.to_string()).encode())?;
    Ok(crate::i18n::translate("cli.chat.goal-ended", "The goal is ended."))
}

/// `dragent chat goal`: show it, or say it is reached or stuck.
fn goal_command(rest: &[String]) -> Result<String, String> {
    let chat = own_chat().ok_or_else(needs_chat)?;
    let Some(goal) = chat.more.goal.as_ref() else {
        return Ok(crate::i18n::translate("cli.chat.no-goal", "There is no goal in this chat."));
    };
    let (action, args) = rest.split_first().map_or(("", &[][..]), |(action, args)| {
        (action.as_str(), args)
    });
    match action {
        "" => Ok(goal_words(goal)),
        "reached" | "stuck" => {
            let Some(note) = note_of(args) else {
                let words = crate::i18n::translate(
                    "cli.chat.goal-needs-note",
                    "Say what proves it, or what stops you, after --note.",
                );
                return Err(invalid("missing_note", words));
            };
            end_goal(action == "reached", note)
        }
        other => {
            let vars = [("other", other)];
            let words = crate::i18n::translate_fmt(
                "cli.chat.unknown-goal-command",
                "unknown goal command “{other}”: reached or stuck",
                &vars,
            );
            Err(invalid("unknown_goal_command", words))
        }
    }
}

/// What a preview says in words.
fn report(preview: &Value) -> String {
    let mut words = format!("Height: {} px.", preview["height"].as_f64().unwrap_or(0.0).round());
    let errors: Vec<&str> = preview["errors"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if errors.is_empty() {
        words.push_str(" No script errors.");
    } else {
        words.push_str(&format!("\nScript errors:\n- {}", errors.join("\n- ")));
    }
    words
}

pub fn run(args: &[String]) -> Result<String, String> {
    let (command, rest) = match args.split_first() {
        Some((command, rest)) => (command.as_str(), rest),
        None => ("help", &[][..]),
    };
    if command == "goal" {
        return goal_command(rest);
    }
    let mut arguments = json!({});
    let mut out = None;
    let mut rest = rest.iter();
    while let Some(arg) = rest.next() {
        let (name, given) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_string())),
            _ => (arg.as_str(), None),
        };
        match name {
            "--title" | "--width" | "--out" => {
                let Some(value) = given.or_else(|| rest.next().cloned()) else {
                    let vars = [("name", name)];
                    let words = crate::i18n::translate_fmt("cli.panes.name-needs-a-value", "{name} needs a value", &vars);
                    return Err(invalid("missing_value", words));
                };
                match name {
                    "--title" => arguments["title"] = json!(value),
                    "--out" => out = Some(value),
                    _ => arguments["width"] = json!(value.parse::<u64>().ok()),
                }
            }
            // Output switches the dispatcher already applied.
            "--json" | "--text" | "--quiet" => {}
            _ => arguments["file"] = json!(arg),
        }
    }
    match command {
        "help" | "--help" | "-h" => Ok(super::help_output("cli.chat.help", HELP)),
        "guide" => Ok(guide()),
        "show" => show(&arguments),
        "preview" => {
            let drawn = preview(&arguments)?;
            let picture = drawn["picture"].as_str().unwrap_or_default();
            let picture = base64::engine::general_purpose::STANDARD.decode(picture).unwrap_or_default();
            let path = out.map_or_else(
                || std::env::temp_dir().join(format!("dragent-page-{}.png", std::process::id())),
                Into::into,
            );
            std::fs::write(&path, picture).map_err(|error| {
                let vars = [("path", &*path.display().to_string()), ("error", &error.to_string())];
                let words = crate::i18n::translate_fmt("cli.chat.cannot-save", "Couldn't save {path}: {error}", &vars);
                Failure::new(Status::Unavailable, "picture_not_saved", words).encode()
            })?;
            Ok(format!("{}\nPicture: {}", report(&drawn), path.display()))
        }
        other => {
            let vars = [("other", other)];
            let words = crate::i18n::translate_fmt("cli.chat.unknown-command", "unknown chat command “{other}”", &vars);
            Err(invalid("unknown_command", words))
        }
    }
}

/// Said to agents in a chat, beside what every agent is told of the tools.
pub(crate) const INSTRUCTIONS: &str = " The person reads you in a chat that shows more than text: \
call chat_guide once before you first show numbers, a comparison, a choice, a picture or an interactive page, and \
before you change how something looks: a redesign is shown first as a mock-up they can click through. \
When you changed something that can be seen and it can run here, look at it with browser_open and \
browser_screenshot before you say it is done; the person sees the picture too.";

/// The tools, for an agent whose conversation is a chat; none for others.
pub(crate) fn catalog() -> Vec<Value> {
    match own_chat() {
        Some(_) => tools(),
        None => Vec::new(),
    }
}

fn tools() -> Vec<Value> {
    let page = json!({
        "file": { "type": "string", "description": "Full path of the HTML file" },
        "html": { "type": "string", "description": "The page itself, instead of a file" },
    });
    let with = |more: Value| {
        let mut all = page.as_object().cloned().unwrap_or_default();
        all.extend(more.as_object().cloned().unwrap_or_default());
        all
    };
    let tool = |name: &str, about: &str, arguments: Value, needed: &[&str], reads: bool| {
        json!({
            "name": name,
            "description": about,
            "inputSchema": { "type": "object", "properties": arguments, "required": needed },
            "annotations": { "readOnlyHint": reads, "destructiveHint": false, "openWorldHint": false },
        })
    };
    let title = json!({ "title": { "type": "string", "description": "A few words over the page" } });
    let width = json!({ "width": { "type": "integer", "description": "Width in pixels (default 700)" } });
    vec![
        tool(
            "chat_guide",
            "What your replies in this chat can hold besides text: charts, figures, tables, comparisons, choices the person clicks, calculators, pictures, and live HTML pages. Read it once before you first use one.",
            json!({}),
            &[],
            true,
        ),
        tool(
            "page_preview",
            "Draw an HTML page out of sight as the chat would show it: a picture of it, its height, and any script errors. Check a page with this before page_show.",
            json!(with(width)),
            &[],
            true,
        ),
        tool(
            "page_show",
            "Show an HTML page in this conversation, where the person can use it: a mock-up of an interface to click through, a simulation, a report. Read chat_guide first for what a page can do.",
            json!(with(title)),
            &["title"],
            false,
        ),
        tool(
            "goal_reached",
            "Say the goal is reached, with a short note of what proves it.",
            goal_note(),
            &["note"],
            false,
        ),
        tool(
            "goal_stuck",
            "Say you can't go on with the goal without the person, and why.",
            goal_note(),
            &["note"],
            false,
        ),
    ]
}

fn goal_note() -> Value {
    json!({ "note": { "type": "string", "description": "A short note" } })
}

pub(crate) fn has(name: &str) -> bool {
    matches!(
        name,
        "chat_guide" | "page_preview" | "page_show" | "goal_reached" | "goal_stuck"
    )
}

/// Run a tool; `page_preview` answers with what [`unpack`] takes apart.
pub(crate) fn call(name: &str, arguments: &Value) -> Result<String, String> {
    match name {
        "chat_guide" => Ok(guide()),
        "page_preview" => preview(arguments).map(|drawn| drawn.to_string()),
        "goal_reached" => end_goal(true, arguments["note"].as_str().unwrap_or_default().into()),
        "goal_stuck" => end_goal(false, arguments["note"].as_str().unwrap_or_default().into()),
        _ => show(arguments),
    }
}

/// A `page_preview` answer as words and its picture (base64 PNG).
pub(crate) fn unpack(output: &str) -> (String, Option<String>) {
    let drawn: Value = serde_json::from_str(output).unwrap_or_default();
    (report(&drawn), drawn["picture"].as_str().map(str::to_string))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_says_what_is_wrong_with_the_page() {
        let drawn = json!({"height": 412.4, "errors": ["x is not defined"], "picture": "aGk="});
        let (words, picture) = unpack(&drawn.to_string());
        assert_eq!(words, "Height: 412 px.\nScript errors:\n- x is not defined");
        assert_eq!(picture.as_deref(), Some("aGk="));
        let (words, _) = unpack(&json!({"height": 10.0, "errors": []}).to_string());
        assert_eq!(words, "Height: 10 px. No script errors.");
    }

    #[test]
    fn a_page_comes_from_a_file_or_as_it_is() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("page.html");
        std::fs::write(&file, "<b>hi</b>").unwrap();
        assert_eq!(page(&json!({ "file": file })).unwrap(), "<b>hi</b>");
        assert_eq!(page(&json!({ "html": "<i>x</i>" })).unwrap(), "<i>x</i>");
        assert!(page(&json!({})).is_err());
        std::fs::write(&file, vec![b'a'; MAX_PAGE as usize + 1]).unwrap();
        assert!(page(&json!({ "file": file })).is_err());
    }

    #[test]
    fn every_tool_is_one_it_can_run() {
        for tool in tools() {
            assert!(has(tool["name"].as_str().unwrap()));
            assert_eq!(tool["inputSchema"]["type"], "object");
        }
        assert!(!has("browser_open"));
    }
}
