//! A CLI agent's conversation, read from the transcript the agent itself
//! writes, so a phone can show it as a conversation rather than a terminal.
//!
//! Claude Code keeps one JSONL file per conversation under its config folder
//! (`projects/<folder named after the cwd>/<id>.jsonl`); Codex keeps one per
//! session under `sessions/<yyyy>/<mm>/<dd>/rollout-…-<id>.jsonl`. An account
//! profile moves that folder (`CLAUDE_CONFIG_DIR` / `CODEX_HOME`). Read-only.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::agent_sessions::AgentSession;

mod droid;
mod gemini;
mod grok;
mod hermes;
mod kimi;
mod more;
mod pi;

pub(crate) use gemini::parse_gemini;

/// How much of the end of a transcript is read.
const TAIL_BYTES: u64 = 768 * 1024;
/// Most rows returned.
pub const MAX_ROWS: usize = 200;
/// Longest text kept per row.
const MAX_TEXT: usize = 8 * 1024;
/// Days of Codex session folders searched.
const CODEX_DAYS: usize = 120;

/// One step of the conversation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Row {
    /// Stable within the transcript (its position from the start of the tail).
    pub id: String,
    /// `user`, `assistant` or `tool`.
    pub role: &'static str,
    pub text: String,
    /// A tool step's name (`Bash`, `Edit`, `exec`…).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// A tool's result reported an error.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub error: bool,
    /// When the agent wrote it, in Unix milliseconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
    /// A tool step with no result yet.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub running: bool,
    /// The file a tool step read or changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Lines a file change added and removed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removed: Option<u32>,
    /// The agent's id for a tool call, to pair it with its result.
    #[serde(skip)]
    call: Option<String>,
    /// A question the agent asked the person (Claude's `AskUserQuestion`),
    /// for the chat to show its options.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ask: Option<AgentAsk>,
}

/// The questions an agent asked at once (Claude's `AskUserQuestion`), as
/// its tool call gave them: one, or a form of several.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct AgentAsk {
    pub questions: Vec<AskQuestion>,
}

/// One question of an agent's form.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct AskQuestion {
    /// Its short header (`DB`), when it has one.
    pub header: String,
    pub question: String,
    /// Its options, in the order the agent shows them (none: a question
    /// answered only in words).
    pub options: Vec<AskOption>,
    /// Several options may be chosen.
    pub multi_select: bool,
    /// The agent also takes an answer in the person's own words.
    pub custom: bool,
}

/// One option of an agent's question.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct AskOption {
    pub label: String,
    pub description: String,
}

/// The tools agents ask the person with: Claude Code (and Qwen Code's
/// display name), OpenCode, Codex, Gemini CLI, Qwen Code and Cursor.
pub const QUESTION_TOOLS: &[&str] = &[
    "AskUserQuestion",
    "question",
    "request_user_input",
    "request_user_input_async",
    "ask_user",
    "ask_user_question",
    "AskQuestion",
];

/// Question tools that don't wait for the answer: the agent shows the
/// question and ends its turn, and the answer comes as an ordinary message
/// (Codex outside Plan mode).
pub const ASYNC_QUESTION_TOOLS: &[&str] = &["request_user_input_async"];

impl AgentAsk {
    /// From a question tool's input. Every agent's takes the same shape,
    /// with its own spellings: `{questions: [{header, question, options:
    /// [{label, description}] | [label], multiSelect | multiple, custom,
    /// type}]}`. `None` when it isn't one, or any question in it is
    /// malformed (the chat then offers the terminal rather than answer part
    /// of a form).
    pub fn from_input(input: &serde_json::Value) -> Option<Self> {
        let text = |v: Option<&serde_json::Value>| {
            v.and_then(|v| v.as_str()).unwrap_or("").trim().to_string()
        };
        let questions: Option<Vec<AskQuestion>> = input
            .get("questions")?
            .as_array()?
            .iter()
            .map(|q| {
                // Codex's async form names a question by `title` (sometimes
                // with no `question` at all).
                let title = text(q.get("title"));
                let mut question = text(q.get("question").or_else(|| q.get("prompt")));
                if question.is_empty() {
                    question = title.clone();
                }
                let options: Vec<AskOption> = q
                    .get("options")
                    .and_then(|o| o.as_array())
                    .map(|list| {
                        list.iter()
                            .map(|o| match o.as_str() {
                                Some(label) => AskOption {
                                    label: label.trim().to_string(),
                                    description: String::new(),
                                },
                                None => AskOption {
                                    label: text(o.get("label").or_else(|| o.get("value"))),
                                    description: text(o.get("description")),
                                },
                            })
                            .filter(|o| !o.label.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();
                // A question answered only in words (Gemini's `type: text`).
                let words_only = q.get("type").and_then(|t| t.as_str()) == Some("text");
                let header = {
                    let header = text(q.get("header"));
                    if header.is_empty() && title != question {
                        title.clone()
                    } else {
                        header
                    }
                };
                (!question.is_empty() && (!options.is_empty() || words_only)).then(|| AskQuestion {
                    header,
                    question,
                    multi_select: q
                        .get("multiSelect")
                        .or_else(|| q.get("multiple"))
                        .and_then(|m| m.as_bool())
                        .unwrap_or(false),
                    custom: options.is_empty()
                        || q.get("custom").and_then(|c| c.as_bool()).unwrap_or(true),
                    options,
                })
            })
            .collect();
        let questions = questions?;
        (!questions.is_empty()).then_some(AgentAsk { questions })
    }
}

impl Row {
    /// A row with only its id, role (`user`, `assistant` or `tool`) and text.
    pub fn new(id: String, role: &'static str, text: String) -> Self {
        Row {
            id,
            role,
            text,
            tool: None,
            error: false,
            at: None,
            running: false,
            path: None,
            added: None,
            removed: None,
            call: None,
            ask: None,
        }
    }
}

/// A row's `timestamp` (RFC 3339, as both agents write it) in Unix milliseconds.
fn timestamp(value: &serde_json::Value) -> Option<i64> {
    rfc3339_millis(value.get("timestamp")?.as_str()?)
}

/// `2026-11-14T10:00:02.500Z` (or with a `±hh:mm` offset) in Unix milliseconds.
fn rfc3339_millis(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() < 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b't' | b' ')
    {
        return None;
    }
    let num = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (hour, minute, second) = (num(11..13)?, num(14..16)?, num(17..19)?);
    let mut rest = &text[19..];
    let mut millis = 0;
    if let Some(fraction) = rest.strip_prefix('.') {
        let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
        let padded = format!("{:0<3}", &fraction[..digits.min(3)]);
        millis = padded.parse::<i64>().ok()?;
        rest = &fraction[digits..];
    }
    let offset = match rest {
        "Z" | "z" => 0,
        _ if rest.len() == 6 => {
            let sign = match rest.as_bytes()[0] {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            sign * (rest.get(1..3)?.parse::<i64>().ok()? * 60
                + rest.get(4..6)?.parse::<i64>().ok()?)
        }
        _ => return None,
    };
    // Days since 1970-01-01 for a proleptic Gregorian date.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 24 + hour) * 60 + minute - offset) * 60_000 + second * 1000 + millis)
}

fn line_count(text: &str) -> u32 {
    if text.is_empty() {
        0
    } else {
        text.lines().count() as u32
    }
}

/// What a tool call changed or read: its file and, for a change, the lines
/// added and removed.
fn tool_effect(name: &str, input: &serde_json::Value) -> (Option<String>, Option<(u32, u32)>) {
    let field = |key: &str| input.get(key).and_then(|v| v.as_str());
    let any = |keys: &[&str]| keys.iter().find_map(|key| field(key));
    let path = any(&[
        "file_path",
        "filePath",
        "absolute_path",
        "path",
        "target_file",
        "notebook_path",
    ])
    .map(str::to_string);
    let old = any(&["old_string", "oldString", "old_str", "oldText", "old_text"]);
    let new = any(&["new_string", "newString", "new_str", "newText", "new_text"]);
    let written = any(&["content", "file_text", "contents"]);
    let lower = name.to_ascii_lowercase();
    if matches!(lower.as_str(), "apply_patch" | "applypatch" | "patch") {
        let patch = input
            .as_str()
            .or_else(|| any(&["input", "patch", "patchText"]))
            .unwrap_or("");
        return patch_effect(patch);
    }
    let edits = input.get("edits").and_then(|e| e.as_array());
    let counts = match lower.as_str() {
        "multiedit" | "edit" if edits.is_some() => edits.map(|edits| {
            edits.iter().fold((0, 0), |(a, r), edit| {
                let text = |keys: &[&str]| {
                    keys.iter()
                        .find_map(|k| edit.get(*k).and_then(|v| v.as_str()))
                        .unwrap_or("")
                };
                (
                    a + line_count(text(&["new_string", "newString", "new_text", "newText"])),
                    r + line_count(text(&["old_string", "oldString", "old_text", "oldText"])),
                )
            })
        }),
        "write" | "write_file" | "create" | "create_file" => {
            written.map(|text| (line_count(text), 0))
        }
        _ if old.is_some() || new.is_some() => {
            Some((line_count(new.unwrap_or("")), line_count(old.unwrap_or(""))))
        }
        _ => None,
    };
    (path, counts)
}

/// The first file a patch (`*** Update File: …` format) touches and the
/// lines it adds and removes.
fn patch_effect(patch: &str) -> (Option<String>, Option<(u32, u32)>) {
    let mut path = None;
    let (mut added, mut removed) = (0, 0);
    for line in patch.lines() {
        if let Some(rest) = ["*** Update File: ", "*** Add File: ", "*** Delete File: "]
            .iter()
            .find_map(|p| line.strip_prefix(p))
        {
            path.get_or_insert_with(|| rest.trim().to_string());
        } else if line.starts_with('+') && !line.starts_with("+++") {
            added += 1;
        } else if line.starts_with('-') && !line.starts_with("---") {
            removed += 1;
        }
    }
    let counts = (path.is_some()).then_some((added, removed));
    (path, counts)
}

fn tool_row(
    id: String,
    name: String,
    input: &serde_json::Value,
    at: Option<i64>,
    call: Option<String>,
) -> Row {
    let (path, counts) = tool_effect(&name, input);
    let text = if matches!(
        name.to_ascii_lowercase().as_str(),
        "apply_patch" | "applypatch"
    ) {
        path.clone().unwrap_or_else(|| "patch".into())
    } else {
        tool_summary(&name, input)
    };
    let ask = QUESTION_TOOLS
        .contains(&name.as_str())
        .then(|| AgentAsk::from_input(input))
        .flatten();
    Row {
        tool: Some(name),
        ask,
        at,
        running: call.is_some(),
        path,
        added: counts.map(|c| c.0),
        removed: counts.map(|c| c.1),
        call,
        ..Row::new(id, "tool", text)
    }
}

/// Marks the tool call `call` as answered (and failed, when `error`).
fn settle(rows: &mut [Row], call: Option<&str>, error: bool) {
    let found = match call {
        Some(call) => rows
            .iter_mut()
            .rev()
            .find(|row| row.call.as_deref() == Some(call)),
        None => rows.iter_mut().rev().find(|row| row.role == "tool"),
    };
    if let Some(row) = found {
        row.running = false;
        row.error |= error;
    }
}

/// Agents whose transcripts can be read.
pub fn supported(provider: &str) -> bool {
    matches!(
        provider,
        "claude"
            | "codex"
            | "opencode"
            | "mimo"
            | "gemini"
            | "qwen"
            | "copilot"
            | "cursor-agent"
            | "grok"
            | "kimi"
            | "droid"
            | "hermes"
            | "pi"
            | "omp"
    )
}

/// `HOME`, else the account's home folder: Windows apps started from the
/// Start menu or taskbar have no `HOME`, and without this fallback no
/// transcript was found there.
fn home() -> Option<PathBuf> {
    home_from(std::env::var_os("HOME"))
}

/// [`home`] for a given `HOME` value, so tests need not change the
/// process-wide variable other tests read at the same time.
fn home_from(home: Option<std::ffi::OsString>) -> Option<PathBuf> {
    home.filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .or_else(dirs::home_dir)
}

/// The agent's own folder for this session: its account profile's, else the
/// standard one.
fn agent_home(record: &AgentSession) -> Option<PathBuf> {
    if let Some(home) = more::home(record) {
        return Some(home);
    }
    if let Some(binding) = &record.account {
        if let crate::agent_accounts::Selection::Profile(id) = binding.selection {
            return Some(crate::agent_accounts::root().join(id.to_string()));
        }
    }
    match record.provider.as_str() {
        "claude" => std::env::var_os("CLAUDE_CONFIG_DIR")
            .map(PathBuf::from)
            .or_else(|| home().map(|h| h.join(".claude"))),
        "codex" => std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .or_else(|| home().map(|h| h.join(".codex"))),
        "opencode" => data_home().map(|d| d.join("opencode")),
        "mimo" => data_home().map(|d| d.join("mimocode")),
        "gemini" => home().map(|h| h.join(".gemini")),
        "qwen" => home().map(|h| h.join(".qwen")),
        "cursor-agent" => home().map(|h| h.join(".cursor")),
        "copilot" => std::env::var_os("COPILOT_HOME")
            .map(PathBuf::from)
            .or_else(|| home().map(|h| h.join(".copilot"))),
        _ => None,
    }
}

/// `$XDG_DATA_HOME`, else `~/.local/share` (where the OpenCode family keeps its data on every platform).
pub(crate) fn data_home() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| home().map(|h| h.join(".local").join("share")))
}

/// Claude Code's folder name for a working directory. It names the folder
/// after the plain path it runs in, so a canonical Windows path (`\\?\C:\…`)
/// is read without its prefix.
pub fn claude_project_folder(cwd: &Path) -> String {
    dunce::simplified(cwd)
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// Claude Code's conversation `id`: its file under the agent's folder
/// (`CLAUDE_CONFIG_DIR`, else `~/.claude`), in whichever project folder
/// holds it. `None` when it was never saved.
pub fn claude_conversation_file(id: &str) -> Option<PathBuf> {
    if !safe_id(id) {
        return None;
    }
    let base = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".claude")))?;
    sorted_dirs(&base.join("projects"))
        .into_iter()
        .map(|project| project.join(format!("{id}.jsonl")))
        .find(|path| path.is_file())
}

/// Where Claude Code has to run to continue the conversation in `file`.
/// It files conversations under a folder named after the path it was
/// started from, and looks only there, so the same directory reached another
/// way (through a symlink such as `~/.old-name` → `~/.new-name`, or resolved)
/// finds nothing. Tries `cwd` as given, resolved, and through each symlink in
/// the home folder, and returns the spelling whose folder holds `file`.
pub fn claude_resume_dir(file: &Path, cwd: &Path) -> Option<PathBuf> {
    let folder = file.parent()?.file_name()?.to_string_lossy().into_owned();
    let mut candidates = vec![cwd.to_path_buf()];
    if let Ok(real) = cwd.canonicalize() {
        candidates.push(real.clone());
        if let Some(home) = home() {
            for entry in std::fs::read_dir(&home)
                .ok()
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
            {
                let link = entry.path();
                if !entry.file_type().is_ok_and(|t| t.is_symlink()) {
                    continue;
                }
                let Ok(target) = link.canonicalize() else {
                    continue;
                };
                if let Ok(rest) = real.strip_prefix(&target) {
                    candidates.push(link.join(rest));
                }
            }
        }
    }
    candidates
        .into_iter()
        .find(|candidate| claude_project_folder(candidate) == folder)
}

fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The transcript file of this session's conversation, if it can be found.
pub fn locate(record: &AgentSession) -> Option<PathBuf> {
    let id = record.conversation_id.as_deref().filter(|id| safe_id(id))?;
    let base = agent_home(record)?;
    match record.provider.as_str() {
        "claude" => {
            let projects = base.join("projects");
            let direct = projects
                .join(claude_project_folder(&record.cwd))
                .join(format!("{id}.jsonl"));
            if direct.is_file() {
                return Some(direct);
            }
            // The folder was named after another spelling of the cwd.
            std::fs::read_dir(&projects)
                .ok()?
                .filter_map(Result::ok)
                .map(|entry| entry.path().join(format!("{id}.jsonl")))
                .find(|path| path.is_file())
        }
        "codex" => {
            let sessions = base.join("sessions");
            let suffix = format!("-{id}.jsonl");
            let mut days: Vec<PathBuf> = Vec::new();
            for year in sorted_dirs(&sessions) {
                for month in sorted_dirs(&year) {
                    days.extend(sorted_dirs(&month));
                }
            }
            days.sort();
            days.reverse();
            days.into_iter().take(CODEX_DAYS).find_map(|day| {
                std::fs::read_dir(day)
                    .ok()?
                    .filter_map(Result::ok)
                    .map(|e| e.path())
                    .find(|p| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| n.starts_with("rollout-") && n.ends_with(&suffix))
                    })
            })
        }
        // One database for every conversation; the id picks the session.
        "opencode" => Some(base.join("opencode.db")).filter(|p| p.is_file()),
        "mimo" => Some(base.join("mimocode.db")).filter(|p| p.is_file()),
        "copilot" => {
            Some(base.join("session-state").join(id).join("events.jsonl")).filter(|p| p.is_file())
        }
        // `projects/<folder named after the cwd>/agent-transcripts/<id>/<id>.jsonl`.
        "cursor-agent" => {
            let file = format!("{id}.jsonl");
            sorted_dirs(&base.join("projects"))
                .into_iter()
                .map(|project| project.join("agent-transcripts").join(id).join(&file))
                .find(|path| path.is_file())
        }
        "kimi" | "droid" | "grok" | "hermes" | "pi" | "omp" => {
            more::locate(&base, id, &record.provider)
        }
        // `tmp/<project>/chats/session-<time>-<id prefix>.jsonl`, confirmed by its first line.
        "gemini" | "qwen" => {
            let prefix: String = id.chars().take(8).collect();
            sorted_dirs(&base.join("tmp"))
                .into_iter()
                .find_map(|project| {
                    std::fs::read_dir(project.join("chats"))
                        .ok()?
                        .filter_map(Result::ok)
                        .map(|e| e.path())
                        .find(|path| {
                            let name = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or_default();
                            name.starts_with("session-")
                                && name.contains(&prefix)
                                && gemini_session_id(path).as_deref() == Some(id)
                        })
                })
        }
        _ => None,
    }
}

/// The `sessionId` a Gemini-family chat file declares first.
fn gemini_session_id(path: &Path) -> Option<String> {
    use std::io::BufRead;
    let file = std::fs::File::open(path).ok()?;
    let mut first = String::new();
    std::io::BufReader::new(file)
        .take(256 * 1024)
        .read_line(&mut first)
        .ok()?;
    let value: serde_json::Value = serde_json::from_str(first.trim()).ok()?;
    value
        .get("sessionId")
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

fn sorted_dirs(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

thread_local! {
    /// Longest text kept per row by what this thread reads now.
    static LONGEST: std::cell::Cell<usize> = const { std::cell::Cell::new(MAX_TEXT) };
}

/// [`read_source`] with nothing left out or cut short.
pub fn read_whole(source: &Source) -> std::io::Result<Vec<Row>> {
    LONGEST.set(usize::MAX);
    let rows = read_source(source, Extent::Full);
    LONGEST.set(MAX_TEXT);
    rows
}

fn clip(text: &str) -> String {
    let text = text.trim();
    let longest = LONGEST.get();
    if text.len() <= longest {
        return text.to_string();
    }
    let mut end = longest;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

/// The last lines of a file (whole lines only).
fn tail_lines(path: &Path) -> std::io::Result<Vec<String>> {
    lines_of(path, Extent::Recent)
}

/// How much of a conversation to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extent {
    /// Its end only (sent to a phone, over the network).
    Recent,
    /// All of it (shown on this machine, read straight from disk).
    Full,
}

fn lines_of(path: &Path, extent: Extent) -> std::io::Result<Vec<String>> {
    if extent == Extent::Full {
        let text = std::fs::read(path)?;
        return Ok(String::from_utf8_lossy(&text)
            .lines()
            .map(str::to_string)
            .collect());
    }
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let start = len.saturating_sub(TAIL_BYTES);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take(TAIL_BYTES).read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    if start > 0 && !lines.is_empty() {
        lines.remove(0); // Cut mid-line.
    }
    Ok(lines)
}

/// A one-line summary of a tool call's input.
fn tool_summary(name: &str, input: &serde_json::Value) -> String {
    let field = |key: &str| {
        let value = input.get(key)?;
        value.as_str().map(str::to_string).or_else(|| {
            // Codex passes a command as its argv.
            let parts: Vec<&str> = value
                .as_array()?
                .iter()
                .filter_map(|v| v.as_str())
                .collect();
            let parts = match parts.as_slice() {
                ["bash" | "sh" | "zsh", "-lc" | "-c", rest @ ..] => rest.to_vec(),
                _ => parts,
            };
            (!parts.is_empty()).then(|| parts.join(" "))
        })
    };
    let text = field("command")
        .or_else(|| field("cmd"))
        .or_else(|| {
            field("file_path")
                .or_else(|| field("filePath"))
                .or_else(|| field("absolute_path"))
                .or_else(|| field("path"))
                .or_else(|| field("target_file"))
        })
        .or_else(|| field("pattern"))
        .or_else(|| field("glob_pattern"))
        .or_else(|| field("search_term"))
        .or_else(|| field("description"))
        .or_else(|| field("url"))
        .or_else(|| field("query"))
        .or_else(|| input.as_str().map(str::to_string))
        .unwrap_or_else(|| name.to_string());
    let line = text.lines().next().unwrap_or_default().trim().to_string();
    clip(&line)
}

/// Text the person typed, or `None` for what the agent injected itself.
fn person_text(text: &str) -> Option<String> {
    let trimmed = crate::open_now::without(text).trim();
    if trimmed.is_empty()
        || trimmed.starts_with("<command-")
        || trimmed.starts_with("<local-command")
        || trimmed.starts_with("<system-reminder>")
        || trimmed.starts_with("<environment_context>")
        || trimmed.starts_with("<session_context>")
        || trimmed.starts_with("<user_instructions>")
        || trimmed.starts_with("Caveat: ")
    {
        return None;
    }
    Some(clip(trimmed))
}

fn add(rows: &mut Vec<Row>, index: usize, role: &'static str, text: String, at: Option<i64>) {
    let id = format!("{index}.{}", rows.len());
    rows.push(Row {
        at,
        ..Row::new(id, role, text)
    });
}

fn parse_claude(lines: &[String]) -> Vec<Row> {
    let mut rows = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let kind = value
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if !matches!(kind, "user" | "assistant")
            || value.get("isSidechain").and_then(|v| v.as_bool()) == Some(true)
            || value.get("isMeta").and_then(|v| v.as_bool()) == Some(true)
        {
            continue;
        }
        let at = timestamp(&value);
        let Some(content) = value.get("message").and_then(|m| m.get("content")) else {
            continue;
        };
        if let Some(text) = content.as_str() {
            if kind == "user" {
                if let Some(text) = person_text(text) {
                    add(&mut rows, index, "user", text, at);
                }
            } else if !text.trim().is_empty() {
                add(&mut rows, index, "assistant", clip(text), at);
            }
            continue;
        }
        for block in content.as_array().into_iter().flatten() {
            match block
                .get("type")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
            {
                "text" => {
                    let text = block
                        .get("text")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default();
                    if kind == "user" {
                        if let Some(text) = person_text(text) {
                            add(&mut rows, index, "user", text, at);
                        }
                    } else if !text.trim().is_empty() {
                        add(&mut rows, index, "assistant", clip(text), at);
                    }
                }
                "tool_use" => {
                    let name = block
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Tool")
                        .to_string();
                    let input = block.get("input").cloned().unwrap_or_default();
                    let call = block.get("id").and_then(|v| v.as_str()).map(str::to_string);
                    let id = format!("{index}.{}", rows.len());
                    rows.push(tool_row(id, name, &input, at, call));
                }
                "tool_result" => {
                    // The step it answers is done, and failed when it says so.
                    let error = block.get("is_error").and_then(|v| v.as_bool()) == Some(true);
                    settle(
                        &mut rows,
                        block.get("tool_use_id").and_then(|v| v.as_str()),
                        error,
                    );
                }
                _ => {}
            }
        }
    }
    rows
}

fn parse_codex(lines: &[String]) -> Vec<Row> {
    let mut rows = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if value.get("type").and_then(|v| v.as_str()) != Some("response_item") {
            continue;
        }
        let Some(payload) = value.get("payload") else {
            continue;
        };
        let id = format!("{index}");
        let at = timestamp(&value);
        match payload
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
        {
            "message" => {
                let role = match payload.get("role").and_then(|v| v.as_str()) {
                    Some("user") => "user",
                    Some("assistant") => "assistant",
                    _ => continue,
                };
                let text: String = payload
                    .get("content")
                    .and_then(|c| c.as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(|part| part.get("text").and_then(|t| t.as_str()))
                    .collect::<Vec<_>>()
                    .join("\n");
                let text = if role == "user" {
                    person_text(&text)
                } else {
                    Some(clip(&text)).filter(|t| !t.is_empty())
                };
                if let Some(text) = text {
                    rows.push(Row {
                        at,
                        ..Row::new(id, role, text)
                    });
                }
            }
            "custom_tool_call" | "function_call" | "local_shell_call" => {
                let name = payload
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("tool")
                    .to_string();
                let input = payload
                    .get("input")
                    .cloned()
                    .or_else(|| {
                        payload
                            .get("arguments")
                            .and_then(|a| a.as_str())
                            .and_then(|a| serde_json::from_str(a).ok())
                    })
                    .unwrap_or_default();
                let call = payload
                    .get("call_id")
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                rows.push(tool_row(id, name, &input, at, call));
            }
            "function_call_output" | "custom_tool_call_output" | "local_shell_call_output" => {
                let output = payload.get("output");
                let text = output
                    .and_then(|o| o.as_str())
                    .map(str::to_string)
                    .unwrap_or_default();
                // Shell results report their exit code in the output.
                let failed = output
                    .and_then(|o| o.get("metadata"))
                    .and_then(|m| m.get("exit_code"))
                    .and_then(|c| c.as_i64())
                    .or_else(|| {
                        serde_json::from_str::<serde_json::Value>(&text)
                            .ok()
                            .and_then(|v| v.get("metadata")?.get("exit_code")?.as_i64())
                    })
                    .is_some_and(|code| code != 0);
                settle(
                    &mut rows,
                    payload.get("call_id").and_then(|v| v.as_str()),
                    failed,
                );
            }
            _ => {}
        }
    }
    rows
}

/// The text of a message's content: a string, or the `text` of its parts.
fn content_text(content: Option<&serde_json::Value>) -> String {
    match content {
        Some(serde_json::Value::String(text)) => text.clone(),
        Some(serde_json::Value::Array(parts)) => parts
            .iter()
            .filter_map(|part| {
                part.as_str()
                    .or_else(|| part.get("text").and_then(|t| t.as_str()))
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// What the person asked, out of a Cursor message: the `<user_query>` it
/// wraps, else the text itself.
fn cursor_query(text: &str) -> Option<String> {
    if let Some(start) = text.find("<user_query>") {
        let rest = &text[start + "<user_query>".len()..];
        let end = rest.find("</user_query>").unwrap_or(rest.len());
        return person_text(&rest[..end]);
    }
    if text.trim_start().starts_with('<') {
        return None; // Context Cursor attached, not something typed.
    }
    person_text(text)
}

/// Cursor's CLI agent: `projects/<folder>/agent-transcripts/<id>/<id>.jsonl`,
/// one message per line with text and `tool_use` parts.
fn parse_cursor(lines: &[String]) -> Vec<Row> {
    let mut rows = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let role = value
            .get("role")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let Some(content) = value.get("message").and_then(|m| m.get("content")) else {
            continue;
        };
        let parts: Vec<serde_json::Value> = match content {
            serde_json::Value::Array(parts) => parts.clone(),
            serde_json::Value::String(text) => {
                vec![serde_json::json!({"type": "text", "text": text})]
            }
            _ => continue,
        };
        for part in parts {
            match part
                .get("type")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
            {
                "text" => {
                    let text = part
                        .get("text")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default();
                    if role == "user" {
                        if let Some(text) = cursor_query(text) {
                            add(&mut rows, index, "user", text, None);
                        }
                    } else if role == "assistant" && !text.trim().is_empty() {
                        add(&mut rows, index, "assistant", clip(text), None);
                    }
                }
                "tool_use" if role == "assistant" => {
                    let name = part
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Tool")
                        .to_string();
                    let input = part.get("input").cloned().unwrap_or_default();
                    let id = format!("{index}.{}", rows.len());
                    rows.push(tool_row(id, name, &input, None, None));
                }
                _ => {}
            }
        }
    }
    rows
}

/// GitHub Copilot CLI: `session-state/<id>/events.jsonl`, one event per line.
pub(crate) fn parse_copilot(lines: &[String]) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let at = timestamp(&value);
        let Some(data) = value.get("data") else {
            continue;
        };
        let id = format!("{index}.{}", rows.len());
        let call = |data: &serde_json::Value| {
            data.get("toolCallId")
                .and_then(|v| v.as_str())
                .map(str::to_string)
        };
        let arguments = |value: Option<&serde_json::Value>| match value {
            Some(serde_json::Value::String(text)) => serde_json::from_str(text)
                .unwrap_or_else(|_| serde_json::Value::String(text.clone())),
            Some(other) => other.clone(),
            None => serde_json::Value::Null,
        };
        match value
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
        {
            "user.message" => {
                if let Some(text) = person_text(&content_text(data.get("content"))) {
                    rows.push(Row {
                        at,
                        ..Row::new(id, "user", text)
                    });
                }
            }
            "assistant.message" => {
                let text = content_text(data.get("content"));
                if !text.trim().is_empty() {
                    rows.push(Row {
                        at,
                        ..Row::new(id, "assistant", clip(&text))
                    });
                }
                for request in data
                    .get("toolRequests")
                    .and_then(|r| r.as_array())
                    .into_iter()
                    .flatten()
                {
                    let call_id = call(request);
                    if call_id.is_some() && rows.iter().any(|row| row.call == call_id) {
                        continue;
                    }
                    let name = request
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("tool")
                        .to_string();
                    let input = arguments(request.get("arguments"));
                    let id = format!("{index}.{}", rows.len());
                    rows.push(tool_row(id, name, &input, at, call_id));
                }
            }
            "tool.execution_start" => {
                let call_id = call(data);
                if call_id.is_some() && rows.iter().any(|row| row.call == call_id) {
                    continue;
                }
                let name = data
                    .get("toolName")
                    .and_then(|v| v.as_str())
                    .unwrap_or("tool")
                    .to_string();
                let input = arguments(data.get("arguments"));
                rows.push(tool_row(id, name, &input, at, call_id));
            }
            "tool.execution_complete" => {
                let failed = data.get("success").and_then(|v| v.as_bool()) == Some(false);
                settle(
                    &mut rows,
                    data.get("toolCallId").and_then(|v| v.as_str()),
                    failed,
                );
            }
            _ => {}
        }
    }
    rows
}

/// The OpenCode family keeps every conversation in one SQLite database:
/// `message` rows (role, time) and their `part` rows (text, tool calls).
fn read_opencode(path: &Path, session: &str) -> std::io::Result<Vec<Row>> {
    read_opencode_with(path, session, Extent::Recent)
}

fn read_opencode_with(path: &Path, session: &str, extent: Extent) -> std::io::Result<Vec<Row>> {
    use diesel::prelude::*;
    use diesel::sql_types::Text;

    #[derive(QueryableByName)]
    struct Item {
        #[diesel(sql_type = Text)]
        message: String,
        #[diesel(sql_type = diesel::sql_types::Nullable<Text>)]
        part: Option<String>,
    }

    let unavailable = |e: &dyn std::fmt::Display| std::io::Error::other(e.to_string());
    let location = uri_path(path);
    // Read-only: the agent owns this database and may be writing to it.
    let mut connection = diesel::SqliteConnection::establish(&format!("file:{location}?mode=ro"))
        .map_err(|e| unavailable(&e))?;
    let items: Vec<Item> = diesel::sql_query(
        "SELECT m.data AS message, p.data AS part FROM \
           (SELECT id, data, time_created FROM message WHERE session_id = ? ORDER BY time_created DESC, id DESC LIMIT ?) m \
         LEFT JOIN part p ON p.message_id = m.id \
         ORDER BY m.time_created, m.id, p.id",
    )
    .bind::<Text, _>(session)
    // -1: no limit.
    .bind::<diesel::sql_types::BigInt, _>(if extent == Extent::Full { -1 } else { 400 })
    .load(&mut connection)
    .map_err(|e| unavailable(&e))?;
    Ok(parse_opencode(
        items
            .iter()
            .map(|item| (item.message.as_str(), item.part.as_deref())),
    ))
}

/// `(message data, part data)` pairs, in order, as rows.
fn parse_opencode<'a>(items: impl Iterator<Item = (&'a str, Option<&'a str>)>) -> Vec<Row> {
    let mut rows = Vec::new();
    for (index, (message, part)) in items.enumerate() {
        let Ok(message) = serde_json::from_str::<serde_json::Value>(message) else {
            continue;
        };
        let Some(part) = part.and_then(|p| serde_json::from_str::<serde_json::Value>(p).ok())
        else {
            continue;
        };
        let role = message
            .get("role")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let at = message
            .get("time")
            .and_then(|t| t.get("created"))
            .and_then(|v| v.as_i64());
        match part
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
        {
            "text" if part.get("synthetic").and_then(|v| v.as_bool()) != Some(true) => {
                let text = part
                    .get("text")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                if role == "user" {
                    if let Some(text) = person_text(text) {
                        add(&mut rows, index, "user", text, at);
                    }
                } else if role == "assistant" && !text.trim().is_empty() {
                    add(&mut rows, index, "assistant", clip(text), at);
                }
            }
            "tool" if role == "assistant" => {
                let name = part
                    .get("tool")
                    .and_then(|v| v.as_str())
                    .unwrap_or("tool")
                    .to_string();
                let state = part.get("state");
                let input = state
                    .and_then(|s| s.get("input"))
                    .cloned()
                    .unwrap_or_default();
                let status = state
                    .and_then(|s| s.get("status"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("completed");
                let started = state
                    .and_then(|s| s.get("time"))
                    .and_then(|t| t.get("start"))
                    .and_then(|v| v.as_i64());
                let id = format!("{index}.{}", rows.len());
                let mut row = tool_row(id, name, &input, started.or(at), None);
                row.running = matches!(status, "pending" | "running");
                row.error = status == "error";
                rows.push(row);
            }
            _ => {}
        }
    }
    rows
}

/// Whether [`read_latest`] can find `provider`'s conversation without a
/// session record (an agent started by hand in a terminal).
pub fn reads_latest(provider: &str) -> bool {
    matches!(provider, "claude" | "opencode" | "mimo" | "cursor-agent")
}

/// Cursor's folder name for a working directory: every run of characters
/// that isn't a letter or digit becomes one `-`.
pub(crate) fn cursor_project_folder(cwd: &Path) -> String {
    let mut out = String::new();
    for c in cwd.to_string_lossy().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

/// The newest file in `dir` whose name passes `keep`.
fn newest_file(dir: &Path, keep: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| keep(p))
        .filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p)))
        .max_by_key(|(at, _)| *at)
        .map(|(_, p)| p)
}

/// `provider`'s newest conversation in folder `cwd`, for an agent started
/// by hand (no session record says which conversation it is in).
pub fn read_latest(provider: &str, cwd: &Path) -> std::io::Result<Vec<Row>> {
    let missing = || std::io::Error::new(std::io::ErrorKind::NotFound, "no conversation here");
    let home = home().ok_or_else(missing)?;
    let mut rows = match provider {
        "claude" => {
            let base = std::env::var_os("CLAUDE_CONFIG_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".claude"));
            let dir = base.join("projects").join(claude_project_folder(cwd));
            let file = newest_file(&dir, |p| p.extension().is_some_and(|e| e == "jsonl"))
                .ok_or_else(missing)?;
            parse_claude(&tail_lines(&file)?)
        }
        "cursor-agent" => {
            let dir = home
                .join(".cursor")
                .join("projects")
                .join(cursor_project_folder(cwd))
                .join("agent-transcripts");
            let chat = newest_file(&dir, |p| p.is_dir()).ok_or_else(missing)?;
            let file = newest_file(&chat, |p| p.extension().is_some_and(|e| e == "jsonl"))
                .ok_or_else(missing)?;
            parse_cursor(&tail_lines(&file)?)
        }
        "opencode" | "mimo" => {
            let (folder, name) = if provider == "opencode" {
                ("opencode", "opencode.db")
            } else {
                ("mimocode", "mimocode.db")
            };
            let db = data_home().ok_or_else(missing)?.join(folder).join(name);
            if !db.is_file() {
                return Err(missing());
            }
            let session = latest_opencode_session(&db, cwd)?.ok_or_else(missing)?;
            read_opencode(&db, &session)?
        }
        _ => return Err(missing()),
    };
    if rows.len() > MAX_ROWS {
        rows.drain(..rows.len() - MAX_ROWS);
    }
    Ok(rows)
}

/// The OpenCode-family session last used in `cwd` (top-level, not a subagent's).
fn latest_opencode_session(db: &Path, cwd: &Path) -> std::io::Result<Option<String>> {
    use diesel::prelude::*;
    use diesel::sql_types::Text;

    #[derive(QueryableByName)]
    struct Session {
        #[diesel(sql_type = Text)]
        id: String,
    }
    let unavailable = |e: &dyn std::fmt::Display| std::io::Error::other(e.to_string());
    let mut connection =
        diesel::SqliteConnection::establish(&format!("file:{}?mode=ro", uri_path(db)))
            .map_err(|e| unavailable(&e))?;
    let found: Vec<Session> = diesel::sql_query(
        "SELECT id FROM session WHERE directory = ? AND parent_id IS NULL ORDER BY time_updated DESC LIMIT 1",
    )
    // OpenCode records the plain path it ran in, never `\\?\C:\…`.
    .bind::<Text, _>(dunce::simplified(cwd).to_string_lossy().to_string())
    .load(&mut connection)
    .map_err(|e| unavailable(&e))?;
    Ok(found.into_iter().next().map(|s| s.id))
}

/// A path as the `file:` URI SQLite reads (spaces and URI marks escaped).
pub(crate) fn uri_path(path: &Path) -> String {
    path.to_string_lossy()
        .chars()
        .map(|c| match c {
            ' ' => "%20".to_string(),
            '?' => "%3f".to_string(),
            '#' => "%23".to_string(),
            '%' => "%25".to_string(),
            c => c.to_string(),
        })
        .collect()
}

/// The conversation's last steps, oldest first. `path` is what [`locate`]
/// found for `record`.
pub fn read(path: &Path, record: &AgentSession) -> std::io::Result<Vec<Row>> {
    let id = record.conversation_id.as_deref().filter(|id| safe_id(id));
    read_rows(path, &record.provider, id, Extent::Recent)
}

/// Where a conversation is: its file (or database) and, for a database, the
/// session in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub path: PathBuf,
    pub provider: String,
    pub session: Option<String>,
}

/// The conversation `record` points at.
pub fn source(record: &AgentSession) -> Option<Source> {
    let path = locate(record)?;
    let session = record.conversation_id.clone().filter(|id| safe_id(id));
    Some(Source {
        path,
        provider: record.provider.clone(),
        session,
    })
}

/// `provider`'s newest conversation in folder `cwd`, for an agent started by
/// hand (see [`read_latest`]).
pub fn latest_source(provider: &str, cwd: &Path) -> Option<Source> {
    let home = home()?;
    let (path, session) = match provider {
        "claude" => {
            let base = std::env::var_os("CLAUDE_CONFIG_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".claude"));
            let dir = base.join("projects").join(claude_project_folder(cwd));
            (
                newest_file(&dir, |p| p.extension().is_some_and(|e| e == "jsonl"))?,
                None,
            )
        }
        "cursor-agent" => {
            let dir = home
                .join(".cursor")
                .join("projects")
                .join(cursor_project_folder(cwd))
                .join("agent-transcripts");
            let chat = newest_file(&dir, |p| p.is_dir())?;
            (
                newest_file(&chat, |p| p.extension().is_some_and(|e| e == "jsonl"))?,
                None,
            )
        }
        "opencode" | "mimo" => {
            let (folder, name) = if provider == "opencode" {
                ("opencode", "opencode.db")
            } else {
                ("mimocode", "mimocode.db")
            };
            let db = data_home()?.join(folder).join(name);
            let session = latest_opencode_session(&db, cwd).ok().flatten()?;
            (db, Some(session))
        }
        _ => return None,
    };
    Some(Source {
        path,
        provider: provider.to_string(),
        session,
    })
}

/// Read `source`'s conversation, all of it or its end.
pub fn read_source(source: &Source, extent: Extent) -> std::io::Result<Vec<Row>> {
    read_rows(
        &source.path,
        &source.provider,
        source.session.as_deref(),
        extent,
    )
}

/// What changes whenever the conversation does: its file's size and time
/// (a database's write-ahead log included). Reading again is pointless while
/// this stays the same.
pub fn signature(source: &Source) -> Option<(u64, std::time::SystemTime)> {
    let stamp = |path: &Path| {
        std::fs::metadata(path)
            .ok()
            .and_then(|m| Some((m.len(), m.modified().ok()?)))
    };
    let (mut len, mut at) = stamp(&source.path)?;
    let mut wal = source.path.clone().into_os_string();
    wal.push("-wal");
    if let Some((wal_len, wal_at)) = stamp(Path::new(&wal)) {
        len = len.wrapping_add(wal_len);
        at = at.max(wal_at);
    }
    if source.provider == "grok" {
        let updates = source.path.with_file_name("updates.jsonl");
        if updates != source.path {
            if let Some((updates_len, updates_at)) = stamp(&updates) {
                len = len.wrapping_add(updates_len);
                at = at.max(updates_at);
            }
        }
    }
    Some((len, at))
}

fn read_rows(
    path: &Path,
    provider: &str,
    session: Option<&str>,
    extent: Extent,
) -> std::io::Result<Vec<Row>> {
    let mut rows = match provider {
        "claude" => parse_claude(&lines_of(path, extent)?),
        "codex" => parse_codex(&lines_of(path, extent)?),
        "copilot" => parse_copilot(&lines_of(path, extent)?),
        "cursor-agent" => parse_cursor(&lines_of(path, extent)?),
        "gemini" | "qwen" => parse_gemini(&std::fs::read_to_string(path)?),
        "opencode" | "mimo" => read_opencode_with(path, session.unwrap_or_default(), extent)?,
        "kimi" | "droid" | "grok" | "hermes" | "pi" | "omp" => {
            more::read(path, provider, session, extent)?
        }
        _ => Vec::new(),
    };
    if extent == Extent::Recent && rows.len() > MAX_ROWS {
        rows.drain(..rows.len() - MAX_ROWS);
    }
    Ok(rows)
}

#[cfg(test)]
mod tests;

