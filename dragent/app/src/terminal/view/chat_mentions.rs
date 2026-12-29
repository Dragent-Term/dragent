//! What an agent chat's two menus offer. `@`: the project's files. `/` (at
//! the start of a message): what the agent itself answers to there: the
//! person's own commands and skills (project, personal, and for Claude its
//! installed plugins'), then the agent's built-in commands. Read from where
//! each agent keeps them. Pure file reading: call off the UI thread.
//!
//! What runs where (checked against the agents): Claude runs commands and
//! skills as `/name` (a plugin's as `/plugin:name`). Codex answers only to
//! its built-ins: it no longer runs prompt files, and a sent `$skill` opens
//! its own insert menu, which eats the Enter. OpenCode runs command files
//! and skills as `/name` (reading Claude's skill folders too). Gemini and
//! Qwen run their command files as `/name`; their skills are named in words.
//!
//! Picking a command runs it at once: sent to the agent (Codex typed key by
//! key, as it ignores a pasted command), the view switching to the terminal
//! for one that opens a full screen of the agent's own, or answered by the
//! chat (`/model`). Picking a skill puts it in the message.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use warpui::{ReadModel as _, UpdateView as _};

use crate::console::fs_suggest::get_match_type_and_score;
use crate::console::mention_popup::{MentionEntry, MentionKind};

/// Most rows either menu lists; it shows `MENU_VISIBLE_ROWS` at a time and
/// scrolls through the rest.
const MAX_ROWS: usize = 40;
/// Rows the menu shows at once.
pub(crate) const MENU_VISIBLE_ROWS: usize = 7;
const MAX_SLASH_ROWS: usize = MAX_ROWS;
/// Recently attached files kept for `@`.
const MAX_RECENT: usize = 8;

/// Where an entry comes from, shown as its tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Project,
    Personal,
    Plugin,
    BuiltIn,
}

impl Source {
    fn label(self) -> String {
        match self {
            Source::Project => crate::i18n::translate(crate::terminal::ids::SLASH_TAG_PROJECT, "Project"),
            Source::Personal => crate::i18n::translate(crate::terminal::ids::SLASH_TAG_PERSONAL, "Personal"),
            Source::Plugin => crate::i18n::translate("terminal.chips.slash-tag-plugin", "Plugin"),
            Source::BuiltIn => crate::i18n::translate(crate::terminal::ids::SLASH_TAG_BUILTIN, "Built-in"),
        }
    }
}

/// One row of the `/` menu.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SlashEntry {
    /// As typed after the `/` (`ship`, `git:sync`, `superpowers:brainstorm`).
    pub name: String,
    pub description: String,
    /// What follows the name, when it takes something (`<pr number>`).
    pub argument_hint: String,
    pub source: Source,
    pub skill: bool,
    /// The skill's SKILL.md or the command's file (empty for built-ins).
    pub path: PathBuf,
}

/// `name:`, `description:` and `argument-hint:` from a markdown file's
/// front matter.
fn front_matter(text: &str) -> (Option<String>, Option<String>, Option<String>) {
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return (None, None, None);
    }
    let (mut name, mut description, mut hint) = (None, None, None);
    for line in lines {
        if line.trim() == "---" {
            break;
        }
        let value = |key: &str| {
            line.strip_prefix(key)
                .map(|v| v.trim().trim_matches(|c| c == '"' || c == '\'').to_string())
                .filter(|v| !v.is_empty())
        };
        if let Some(v) = value("name:") {
            name = Some(v);
        } else if let Some(v) = value("description:") {
            description = Some(v);
        } else if let Some(v) = value("argument-hint:") {
            hint = Some(v);
        }
    }
    (name, description, hint)
}

/// A command file's description: its front matter's, else its first line of
/// prose.
fn markdown_description(text: &str) -> (String, String) {
    let (_, description, hint) = front_matter(text);
    let description = description.unwrap_or_else(|| {
        let body = if text.trim_start().starts_with("---") {
            text.trim_start()
                .trim_start_matches("---")
                .split_once("\n---")
                .map(|(_, b)| b)
                .unwrap_or("")
        } else {
            text
        };
        body.lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or_default()
            .trim_start_matches('#')
            .trim()
            .to_string()
    });
    (description, hint.unwrap_or_default())
}

/// The skills in `dir` (each a folder holding SKILL.md), names prefixed
/// with `prefix` (a plugin's `name:`).
fn scan_skills(dir: &Path, source: Source, prefix: &str) -> Vec<SlashEntry> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path().join("SKILL.md");
            let text = std::fs::read_to_string(&path).ok()?;
            let (name, description, hint) = front_matter(&text);
            let name = name.unwrap_or_else(|| entry.file_name().to_string_lossy().into_owned());
            Some(SlashEntry {
                name: format!("{prefix}{name}"),
                description: description.unwrap_or_default(),
                argument_hint: hint.unwrap_or_default(),
                source,
                skill: true,
                path,
            })
        })
        .collect()
}

/// The command files in `dir` (`.md`, or `.toml` for Gemini and Qwen); a
/// sub-folder makes `folder:name`.
fn scan_commands(dir: &Path, ext: &str, source: Source, prefix: &str) -> Vec<SlashEntry> {
    let describe = |file: &Path| -> (String, String) {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        if ext == "toml" {
            let description = text
                .parse::<toml_edit::DocumentMut>()
                .ok()
                .and_then(|d| {
                    d.get("description")
                        .and_then(|v| v.as_str())
                        .map(str::to_string)
                })
                .unwrap_or_default();
            return (description, String::new());
        }
        markdown_description(&text)
    };
    let mut out = Vec::new();
    let mut add = |name: String, file: PathBuf| {
        let (description, argument_hint) = describe(&file);
        out.push(SlashEntry {
            name: format!("{prefix}{name}"),
            description,
            argument_hint,
            source,
            skill: false,
            path: file,
        });
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let folder = entry.file_name().to_string_lossy().into_owned();
            for inner in std::fs::read_dir(&path).into_iter().flatten().flatten() {
                let file = inner.path();
                if file.extension().and_then(|e| e.to_str()) == Some(ext) {
                    if let Some(stem) = file.file_stem() {
                        add(format!("{folder}:{}", stem.to_string_lossy()), file.clone());
                    }
                }
            }
        } else if path.extension().and_then(|e| e.to_str()) == Some(ext) {
            if let Some(stem) = path.file_stem() {
                add(stem.to_string_lossy().into_owned(), path.clone());
            }
        }
    }
    out
}

/// Claude's installed plugins: (plugin name, install folder), from
/// `plugins/installed_plugins.json` (`{"plugins": {"name@source": [{"installPath": …}]}}`).
/// Missing or unreadable reads as none; a folder that's gone is skipped.
fn claude_plugins(config: &Path) -> Vec<(String, PathBuf)> {
    let Some(value) = std::fs::read_to_string(config.join("plugins/installed_plugins.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
    else {
        return Vec::new();
    };
    let Some(plugins) = value.get("plugins").and_then(|p| p.as_object()) else {
        return Vec::new();
    };
    plugins
        .iter()
        .filter_map(|(key, installs)| {
            let name = key.split('@').next().unwrap_or(key).to_string();
            let path = installs
                .as_array()?
                .iter()
                .rev()
                .find_map(|i| i.get("installPath").and_then(|p| p.as_str()))
                .map(PathBuf::from)?;
            path.is_dir().then_some((name, path))
        })
        .collect()
}

/// What picking a built-in does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    /// Sent to the agent; it answers in the conversation.
    Send,
    /// Sent, and the tab shows the terminal: the agent answers with a
    /// full screen of its own that the chat can't show.
    Terminal,
    /// Answered by the chat's own model picker.
    ModelPicker,
}

/// Each agent's built-in commands the chat offers, checked against what the
/// agent does with them (a short list on purpose: only ones known to work
/// from a chat). Descriptions in our own words.
fn builtin_commands(provider: &str) -> &'static [(&'static str, &'static str, Route)] {
    use Route::*;
    match provider {
        // Commands that open a full screen of the agent's own switch the
        // tab to the terminal to show it (tagged "Terminal" in the menu).
        "claude" => &[
            ("model", "Choose the model", ModelPicker),
            (
                "compact",
                "Summarise the conversation to free up context",
                Send,
            ),
            ("clear", "Start again with an empty conversation", Send),
            ("init", "Write a CLAUDE.md guide for this project", Send),
            ("review", "Review a pull request", Send),
            (
                "security-review",
                "Check the pending changes for security problems",
                Send,
            ),
            ("pr-comments", "Show the comments on a pull request", Send),
            ("context", "Show how much of the context is used", Terminal),
            ("cost", "Show what this conversation has used", Terminal),
            ("usage", "Show your plan's usage limits", Terminal),
            ("status", "Show version, model and account", Terminal),
            ("resume", "Resume an earlier conversation", Terminal),
            ("rewind", "Go back to an earlier point", Terminal),
            ("memory", "Edit its memory files", Terminal),
            ("agents", "Manage subagents", Terminal),
            ("mcp", "Manage MCP servers", Terminal),
            ("hooks", "Manage hooks", Terminal),
            ("permissions", "Manage what it may do", Terminal),
            ("config", "Open its settings", Terminal),
            ("todos", "List the current to-dos", Terminal),
            ("export", "Save the conversation", Terminal),
            ("doctor", "Check the installation", Terminal),
            ("help", "List what it can do", Terminal),
        ],
        "codex" => &[
            ("model", "Choose the model", ModelPicker),
            ("new", "Start a new conversation", Send),
            (
                "compact",
                "Summarise the conversation to free up context",
                Send,
            ),
            ("init", "Write an AGENTS.md guide for this project", Send),
            ("plan", "Plan before changing anything", Send),
            ("goal", "Set or show the goal it works towards", Send),
            ("diff", "Show the changes, untracked files included", Send),
            ("status", "Show this session's settings and usage", Send),
            ("usage", "Show your plan's usage", Send),
            ("mcp", "List the MCP tools it can use", Send),
            ("fork", "Fork this conversation", Send),
            ("ps", "List background terminals", Send),
            ("stop", "Stop background terminals", Send),
            ("clear", "Clear the screen and start over", Send),
            ("review", "Review changes", Terminal),
            ("resume", "Resume an earlier session", Terminal),
            ("rename", "Rename this session", Terminal),
            ("permissions", "Choose what it may do", Terminal),
            ("skills", "Browse its skills", Terminal),
            ("plugins", "Manage plugins", Terminal),
            ("memories", "Choose how it uses memory", Terminal),
            ("subagents", "Manage subagents", Terminal),
            ("personality", "Choose how it talks", Terminal),
            (
                "experimental",
                "Turn experimental features on or off",
                Terminal,
            ),
            ("statusline", "Choose the status line", Terminal),
            ("theme", "Choose its colours", Terminal),
        ],
        "opencode" => &[
            ("models", "Choose the model", ModelPicker),
            ("clear", "Start again with an empty conversation", Send),
            ("sessions", "Switch sessions", Terminal),
            ("resume", "Resume an earlier session", Terminal),
            ("status", "Show its status", Terminal),
            ("diff", "Show the changes", Terminal),
            ("agents", "Choose the agent", Terminal),
            ("mcps", "List its MCP servers", Terminal),
            ("skills", "Browse its skills", Terminal),
            ("connect", "Connect a provider", Terminal),
            ("timeline", "Jump to a message", Terminal),
            ("fork", "Fork this session", Terminal),
            ("rename", "Rename this session", Terminal),
            ("export", "Export the conversation", Terminal),
            ("themes", "Choose its colours", Terminal),
            ("editor", "Write the message in your editor", Terminal),
            ("help", "List what it can do", Terminal),
        ],
        "gemini" | "qwen" => &[
            (
                "compress",
                "Summarise the conversation to free up context",
                Send,
            ),
            ("clear", "Start again with an empty conversation", Send),
            ("init", "Write a guide file for this project", Send),
            ("stats", "Show this session's usage", Send),
            ("tools", "List the tools it can use", Send),
            ("mcp", "List its MCP servers and their tools", Send),
        ],
        _ => &[],
    }
}

/// What picking `/name` does for `provider`: a built-in's own route, or
/// sent like a message (the person's own commands).
pub(crate) fn command_route(provider: &str, name: &str) -> Route {
    builtin_commands(provider)
        .iter()
        .find(|(n, _, _)| *n == name)
        .map(|(_, _, route)| *route)
        .unwrap_or(Route::Send)
}

/// Everything `provider`'s `/` menu offers in project `root`: the person's
/// own commands and skills (project before personal, one per name), then
/// the built-ins not shadowed by one of them.
/// `claude_config` is Claude's config folder (`CLAUDE_CONFIG_DIR`, else
/// `~/.claude`).
pub(crate) fn slash_entries(
    provider: &str,
    root: &Path,
    home: &Path,
    claude_config: &Path,
) -> Vec<SlashEntry> {
    let mut own: Vec<SlashEntry> = Vec::new();
    match provider {
        "claude" => {
            let config = claude_config;
            own.extend(scan_commands(
                &root.join(".claude/commands"),
                "md",
                Source::Project,
                "",
            ));
            own.extend(scan_commands(
                &config.join("commands"),
                "md",
                Source::Personal,
                "",
            ));
            own.extend(scan_skills(
                &root.join(".claude/skills"),
                Source::Project,
                "",
            ));
            own.extend(scan_skills(&config.join("skills"), Source::Personal, ""));
            for (plugin, folder) in claude_plugins(config) {
                let prefix = format!("{plugin}:");
                own.extend(scan_commands(
                    &folder.join("commands"),
                    "md",
                    Source::Plugin,
                    &prefix,
                ));
                own.extend(scan_skills(&folder.join("skills"), Source::Plugin, &prefix));
            }
        }
        "opencode" => {
            for name in ["command", "commands"] {
                own.extend(scan_commands(
                    &root.join(".opencode").join(name),
                    "md",
                    Source::Project,
                    "",
                ));
                own.extend(scan_commands(
                    &home.join(".config/opencode").join(name),
                    "md",
                    Source::Personal,
                    "",
                ));
            }
            for name in ["skill", "skills"] {
                own.extend(scan_skills(
                    &root.join(".opencode").join(name),
                    Source::Project,
                    "",
                ));
                own.extend(scan_skills(
                    &home.join(".config/opencode").join(name),
                    Source::Personal,
                    "",
                ));
            }
            // OpenCode reads Claude's skill folders too.
            own.extend(scan_skills(
                &root.join(".claude/skills"),
                Source::Project,
                "",
            ));
            own.extend(scan_skills(
                &home.join(".claude/skills"),
                Source::Personal,
                "",
            ));
            own.extend(scan_skills(
                &root.join(".agents/skills"),
                Source::Project,
                "",
            ));
            own.extend(scan_skills(
                &home.join(".agents/skills"),
                Source::Personal,
                "",
            ));
        }
        "gemini" | "qwen" => {
            let dot = format!(".{provider}");
            own.extend(scan_commands(
                &root.join(&dot).join("commands"),
                "toml",
                Source::Project,
                "",
            ));
            own.extend(scan_commands(
                &home.join(&dot).join("commands"),
                "toml",
                Source::Personal,
                "",
            ));
            own.extend(scan_skills(
                &root.join(&dot).join("skills"),
                Source::Project,
                "",
            ));
            own.extend(scan_skills(
                &home.join(&dot).join("skills"),
                Source::Personal,
                "",
            ));
            own.extend(scan_skills(
                &root.join(".agents/skills"),
                Source::Project,
                "",
            ));
            own.extend(scan_skills(
                &home.join(".agents/skills"),
                Source::Personal,
                "",
            ));
        }
        "cursor" => {
            own.extend(scan_skills(
                &root.join(".cursor/skills"),
                Source::Project,
                "",
            ));
            own.extend(scan_skills(
                &home.join(".cursor/skills"),
                Source::Personal,
                "",
            ));
            own.extend(scan_skills(
                &root.join(".agents/skills"),
                Source::Project,
                "",
            ));
            own.extend(scan_skills(
                &home.join(".agents/skills"),
                Source::Personal,
                "",
            ));
        }
        // Codex: built-ins only (see the module notes).
        _ => {}
    }
    // One per name: the first seen wins (project before personal).
    let mut seen: BTreeMap<String, ()> = BTreeMap::new();
    own.retain(|e| seen.insert(e.name.to_lowercase(), ()).is_none());
    own.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    for (name, description, _) in builtin_commands(provider) {
        if seen.insert(name.to_string(), ()).is_none() {
            own.push(SlashEntry {
                name: name.to_string(),
                description: builtin_description(description),
                argument_hint: String::new(),
                source: Source::BuiltIn,
                skill: false,
                path: PathBuf::new(),
            });
        }
    }
    own
}

/// Localized copy for the built-in `/` command descriptions the audit found
/// still rendering in English. The table above stays `&'static str` (shared
/// across providers); only these descriptions are translated here, at the
/// single site where built-ins enter the menu. Anything else passes through
/// untouched so agent-owned copy is never altered by accident.
fn builtin_description(description: &str) -> String {
    use crate::terminal::ids as Ids;
    match description {
        "Start again with an empty conversation" => crate::i18n::translate(
            Ids::BUILTIN_CLEAR_RESTART,
            "Start again with an empty conversation",
        ),
        "Show version, model and account" => crate::i18n::translate(
            Ids::BUILTIN_VERSION_MODEL_ACCOUNT,
            "Show version, model and account",
        ),
        "Show this session's settings and usage" => crate::i18n::translate(
            Ids::BUILTIN_SESSION_SETTINGS_USAGE,
            "Show this session's settings and usage",
        ),
        "Choose the status line" => {
            crate::i18n::translate(Ids::BUILTIN_STATUSLINE, "Choose the status line")
        }
        "Show its status" => crate::i18n::translate(Ids::BUILTIN_STATUS, "Show its status"),
        "Jump to a message" => crate::i18n::translate(Ids::BUILTIN_TIMELINE, "Jump to a message"),
        "Write the message in your editor" => {
            crate::i18n::translate(Ids::BUILTIN_EDITOR, "Write the message in your editor")
        }
        "Choose the model" => crate::i18n::translate("terminal.builtin.choose-the-model", "Choose the model"),
        "Write a CLAUDE.md guide for this project" => crate::i18n::translate("terminal.builtin.write-a-claude-md-guide-for-this-project", "Write a CLAUDE.md guide for this project"),
        "Review a pull request" => crate::i18n::translate("terminal.builtin.review-a-pull-request", "Review a pull request"),
        "Show the comments on a pull request" => crate::i18n::translate("terminal.builtin.show-the-comments-on-a-pull-request", "Show the comments on a pull request"),
        "Show how much of the context is used" => crate::i18n::translate("terminal.builtin.show-how-much-of-the-context-is-used", "Show how much of the context is used"),
        "Show what this conversation has used" => crate::i18n::translate("terminal.builtin.show-what-this-conversation-has-used", "Show what this conversation has used"),
        "Show your plan's usage limits" => crate::i18n::translate("terminal.builtin.show-your-plan-s-usage-limits", "Show your plan's usage limits"),
        "Resume an earlier conversation" => crate::i18n::translate("terminal.builtin.resume-an-earlier-conversation", "Resume an earlier conversation"),
        "Go back to an earlier point" => crate::i18n::translate("terminal.builtin.go-back-to-an-earlier-point", "Go back to an earlier point"),
        "Edit its memory files" => crate::i18n::translate("terminal.builtin.edit-its-memory-files", "Edit its memory files"),
        "Manage subagents" => crate::i18n::translate("terminal.builtin.manage-subagents", "Manage subagents"),
        "Manage MCP servers" => crate::i18n::translate("terminal.builtin.manage-mcp-servers", "Manage MCP servers"),
        "Manage hooks" => crate::i18n::translate("terminal.builtin.manage-hooks", "Manage hooks"),
        "Manage what it may do" => crate::i18n::translate("terminal.builtin.manage-what-it-may-do", "Manage what it may do"),
        "Open its settings" => crate::i18n::translate("terminal.builtin.open-its-settings", "Open its settings"),
        "List the current to-dos" => crate::i18n::translate("terminal.builtin.list-the-current-to-dos", "List the current to-dos"),
        "Save the conversation" => crate::i18n::translate("terminal.builtin.save-the-conversation", "Save the conversation"),
        "Check the installation" => crate::i18n::translate("terminal.builtin.check-the-installation", "Check the installation"),
        "List what it can do" => crate::i18n::translate("terminal.builtin.list-what-it-can-do", "List what it can do"),
        "Start a new conversation" => crate::i18n::translate("terminal.builtin.start-a-new-conversation", "Start a new conversation"),
        "Write an AGENTS.md guide for this project" => crate::i18n::translate("terminal.builtin.write-an-agents-md-guide-for-this-project", "Write an AGENTS.md guide for this project"),
        "Plan before changing anything" => crate::i18n::translate("terminal.builtin.plan-before-changing-anything", "Plan before changing anything"),
        "Set or show the goal it works towards" => crate::i18n::translate("terminal.builtin.set-or-show-the-goal-it-works-towards", "Set or show the goal it works towards"),
        "Show the changes, untracked files included" => crate::i18n::translate("terminal.builtin.show-the-changes-untracked-files-included", "Show the changes, untracked files included"),
        "Show your plan's usage" => crate::i18n::translate("terminal.builtin.show-your-plan-s-usage", "Show your plan's usage"),
        "List the MCP tools it can use" => crate::i18n::translate("terminal.builtin.list-the-mcp-tools-it-can-use", "List the MCP tools it can use"),
        "Fork this conversation" => crate::i18n::translate("terminal.builtin.fork-this-conversation", "Fork this conversation"),
        "List background terminals" => crate::i18n::translate("terminal.builtin.list-background-terminals", "List background terminals"),
        "Stop background terminals" => crate::i18n::translate("terminal.builtin.stop-background-terminals", "Stop background terminals"),
        "Clear the screen and start over" => crate::i18n::translate("terminal.builtin.clear-the-screen-and-start-over", "Clear the screen and start over"),
        "Review changes" => crate::i18n::translate("terminal.builtin.review-changes", "Review changes"),
        "Resume an earlier session" => crate::i18n::translate("terminal.builtin.resume-an-earlier-session", "Resume an earlier session"),
        "Rename this session" => crate::i18n::translate("terminal.builtin.rename-this-session", "Rename this session"),
        "Choose what it may do" => crate::i18n::translate("terminal.builtin.choose-what-it-may-do", "Choose what it may do"),
        "Browse its skills" => crate::i18n::translate("terminal.builtin.browse-its-skills", "Browse its skills"),
        "Manage plugins" => crate::i18n::translate("terminal.builtin.manage-plugins", "Manage plugins"),
        "Choose how it uses memory" => crate::i18n::translate("terminal.builtin.choose-how-it-uses-memory", "Choose how it uses memory"),
        "Choose how it talks" => crate::i18n::translate("terminal.builtin.choose-how-it-talks", "Choose how it talks"),
        "Choose its colours" => crate::i18n::translate("terminal.builtin.choose-its-colours", "Choose its colours"),
        "Switch sessions" => crate::i18n::translate("terminal.builtin.switch-sessions", "Switch sessions"),
        "Show the changes" => crate::i18n::translate("terminal.builtin.show-the-changes", "Show the changes"),
        "Choose the agent" => crate::i18n::translate("terminal.builtin.choose-the-agent", "Choose the agent"),
        "List its MCP servers" => crate::i18n::translate("terminal.builtin.list-its-mcp-servers", "List its MCP servers"),
        "Connect a provider" => crate::i18n::translate("terminal.builtin.connect-a-provider", "Connect a provider"),
        "Fork this session" => crate::i18n::translate("terminal.builtin.fork-this-session", "Fork this session"),
        "Export the conversation" => crate::i18n::translate("terminal.builtin.export-the-conversation", "Export the conversation"),
        "Write a guide file for this project" => crate::i18n::translate("terminal.builtin.write-a-guide-file-for-this-project", "Write a guide file for this project"),
        "Show this session's usage" => crate::i18n::translate("terminal.builtin.show-this-session-s-usage", "Show this session's usage"),
        "List the tools it can use" => crate::i18n::translate("terminal.builtin.list-the-tools-it-can-use", "List the tools it can use"),
        "List its MCP servers and their tools" => crate::i18n::translate("terminal.builtin.list-its-mcp-servers-and-their-tools", "List its MCP servers and their tools"),
        "Summarise the conversation to free up context" => crate::i18n::translate("terminal.builtin.summarise-the-conversation-to-free-up-context", "Summarise the conversation to free up context"),
        "Check the pending changes for security problems" => crate::i18n::translate("terminal.builtin.check-the-pending-changes-for-security-problems", "Check the pending changes for security problems"),
        "Turn experimental features on or off" => crate::i18n::translate("terminal.builtin.turn-experimental-features-on-or-off", "Turn experimental features on or off"),
        other => other.to_string(),
    }
}

fn matches(query: &str, text: &str) -> Option<f64> {
    if query.is_empty() {
        return Some(0.0);
    }
    get_match_type_and_score(query, text).map(|(_, score)| score as f64)
}

/// The `@` menu's first rows: attach files, the kinds of work that can be
/// linked (pull requests, then each connected service), and connecting
/// another service; each kept when it matches what's typed.
pub(crate) fn source_rows(
    query: &str,
    connected: &[crate::workspace::project_links::LinkKind],
) -> Vec<MentionEntry> {
    use crate::workspace::project_links::LinkKind;
    let fits =
        |label: &str| query.is_empty() || label.to_lowercase().contains(&query.to_lowercase());
    let entry = |kind: MentionKind, label: String, detail: &str, payload: String| MentionEntry {
        path: PathBuf::new(),
        label,
        is_dir: false,
        kind,
        detail: detail.to_string(),
        tag: String::new(),
        insert: None,
        hint: String::new(),
        run: false,
        payload,
    };
    let mut rows = Vec::new();
    if fits("Attach files") || fits(&crate::i18n::translate_static("terminal.mentions.attach-files", "Attach files…")) {
        rows.push(entry(
            MentionKind::Action,
            crate::i18n::translate("terminal.mentions.attach-files", "Attach files…"),
            crate::i18n::translate_static("terminal.mentions.pick-files", "Pick files from your computer"),
            "attach".into(),
        ));
    }
    #[cfg(not(target_family = "wasm"))]
    for (label, english, detail, payload) in [
        (
            crate::i18n::translate_static("terminal.mentions.snap-window", "Picture of a window"),
            "Picture of a window",
            crate::i18n::translate_static("terminal.mentions.snap-window-detail", "The window behind Dragent"),
            "snap-window",
        ),
        (
            crate::i18n::translate_static("terminal.mentions.snap-page", "Picture of the page"),
            "Picture of the page",
            crate::i18n::translate_static("terminal.mentions.snap-page-detail", "As Dragent's browser shows it now"),
            "snap-page",
        ),
    ] {
        if fits(label) || fits(english) {
            rows.push(entry(MentionKind::Action, label.into(), detail, payload.into()));
        }
    }
    for kind in std::iter::once(LinkKind::PullRequest).chain(
        connected
            .iter()
            .copied()
            .filter(|k| *k != LinkKind::PullRequest),
    ) {
        let label = plural(&kind.label());
        if fits(&label) {
            rows.push(entry(
                MentionKind::LinkKind,
                label,
                crate::i18n::translate_static("terminal.mentions.search-and-link", "Search and link"),
                serde_json::to_string(&kind).unwrap_or_default(),
            ));
        }
    }
    if fits("Connect more") {
        rows.push(entry(
            MentionKind::Action,
            if connected.is_empty() {
                crate::i18n::translate("terminal.mentions.connect-services", "Connect Linear, Jira, Slack…")
            } else {
                crate::i18n::translate("terminal.mentions.connect-more", "Connect more…")
            },
            crate::i18n::translate_static("terminal.mentions.settings-integrations", "Settings → Integrations"),
            "connect".into(),
        ));
    }
    rows
}

/// "Pull request" → "Pull requests", "GitHub issue" → "GitHub issues".
fn plural(label: &str) -> String {
    if label.ends_with('s') {
        label.to_string()
    } else {
        format!("{label}s")
    }
}

/// One found piece of linked work, as a row.
pub(crate) fn link_row(link: &crate::workspace::project_links::PromptLink) -> MentionEntry {
    MentionEntry {
        path: PathBuf::new(),
        label: format!("{} {}", link.identifier, link.title)
            .trim()
            .to_string(),
        is_dir: false,
        kind: MentionKind::Link,
        detail: link.detail.clone().unwrap_or_default(),
        tag: String::new(),
        insert: None,
        hint: String::new(),
        run: false,
        payload: serde_json::to_string(link).unwrap_or_default(),
    }
}

/// The `@` menu: the project's files and folders, best match first. With
/// nothing typed yet, files attached lately in this chat come first.
pub(crate) fn at_candidates(
    query: &str,
    files: &[PathBuf],
    files_root: &Path,
    recent: &[PathBuf],
) -> Vec<MentionEntry> {
    let mut folders: std::collections::BTreeSet<PathBuf> = std::collections::BTreeSet::new();
    for file in files {
        for folder in file.ancestors().skip(1) {
            if folder.as_os_str().is_empty() || !folders.insert(folder.to_path_buf()) {
                break;
            }
        }
    }
    let mut all: Vec<PathBuf> = files.to_vec();
    all.extend(folders.iter().cloned());
    let mut rows =
        crate::console::mention_popup::score_and_filter(&all, files_root, query, MAX_ROWS);
    for row in &mut rows {
        if let Ok(rel) = row.path.strip_prefix(files_root) {
            if folders.contains(rel) {
                row.is_dir = true;
                row.label.push('/');
            }
        }
    }
    if query.is_empty() {
        let recent_rows: Vec<MentionEntry> = recent
            .iter()
            .filter(|p| p.exists())
            .map(|p| MentionEntry {
                path: p.clone(),
                label: p
                    .strip_prefix(files_root)
                    .unwrap_or(p)
                    .to_string_lossy()
                    .replace('\\', "/")
                    + if p.is_dir() { "/" } else { "" },
                is_dir: p.is_dir(),
                kind: MentionKind::File,
                detail: String::new(),
                tag: "Recent".into(),
                insert: None,
                hint: String::new(),
                run: false,
                payload: String::new(),
            })
            .collect();
        rows.retain(|r| !recent.contains(&r.path));
        rows.splice(0..0, recent_rows);
        rows.truncate(MAX_ROWS);
    }
    rows
}

/// The kinds of work that can be linked from a connected service.
pub(crate) fn connected_kinds() -> Vec<crate::workspace::project_links::LinkKind> {
    crate::workspace::project_links::LinkKind::items()
        .filter(|kind| crate::integrations::is_connected(kind.provider()))
        .collect()
}

/// What `@` lists for a chat working in `cwd`: things to add, then files and
/// folders; or, searching one kind of linked work, what it found. Waits for
/// the disk and the service: call off the UI thread.
pub(crate) fn at_rows(
    cwd: &Path,
    query: &str,
    searching: Option<crate::workspace::project_links::LinkKind>,
    connected: &[crate::workspace::project_links::LinkKind],
    recent: &[PathBuf],
) -> Vec<MentionEntry> {
    let Some(kind) = searching else {
        let mut rows = source_rows(query, connected);
        if cwd.as_os_str().is_empty() {
            return rows;
        }
        let (root, files) = crate::console::mention_popup::project_files(cwd);
        rows.extend(at_candidates(query, &files, &root, recent));
        return rows;
    };
    // A service, or pull requests on this repository.
    let root = crate::git_status::repo_root(cwd);
    match crate::workspace::project_links::search(kind, &root, query) {
        Ok(found) => found.iter().take(MAX_ROWS).map(link_row).collect(),
        Err(error) => vec![MentionEntry {
            path: PathBuf::new(),
            label: crate::i18n::translate_fmt(
                "terminal.mentions.couldnt-search",
                "Couldn't search: {error}",
                &[("error", error.as_str())],
            ),
            is_dir: false,
            kind: MentionKind::Action,
            detail: String::new(),
            tag: String::new(),
            insert: None,
            hint: String::new(),
            run: false,
            payload: "none".into(),
        }],
    }
}

/// The `/` menu for `query`: the person's own entries before built-ins,
/// best match first within each, at most `MAX_SLASH_ROWS`. Picking types
/// `/name ` — except another agent's skill (not Claude's), which becomes a
/// chip sent as words, since those agents can't run a skill by name.
///
/// `start`: the `/` begins the message. Mid-sentence only the person's own
/// commands and skills are offered (built-ins act on the whole message),
/// matched from the start of the name only, so `/tmp` in a path stays text.
pub(crate) fn slash_candidates(
    query: &str,
    provider: &str,
    entries: &[SlashEntry],
    start: bool,
) -> Vec<MentionEntry> {
    // Commands first (the person's own, then the built-ins), then skills —
    // the order both reference apps list them in.
    let mut scored: Vec<((bool, bool), f64, usize, &SlashEntry)> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            start
                || (e.source != Source::BuiltIn
                    && e.name.to_lowercase().starts_with(&query.to_lowercase()))
        })
        .filter_map(|(i, e)| {
            Some((
                (e.skill, e.source == Source::BuiltIn),
                matches(query, &e.name)?,
                i,
                e,
            ))
        })
        .collect();
    scored.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal))
            .then(a.2.cmp(&b.2))
    });
    scored
        .into_iter()
        .take(MAX_SLASH_ROWS)
        .map(|(_, _, _, e)| {
            // Claude, OpenCode and Cursor run a skill named `/name` in the
            // message; for the rest a skill is named in words.
            let runs_by_name = !e.skill || matches!(provider, "claude" | "opencode" | "cursor");
            MentionEntry {
                path: e.path.clone(),
                label: if runs_by_name {
                    format!("/{}", e.name)
                } else {
                    e.name.clone()
                },
                is_dir: false,
                kind: if e.skill {
                    MentionKind::Skill
                } else {
                    MentionKind::Command
                },
                // A skill shows its name and where it lives only.
                detail: if e.skill {
                    String::new()
                } else {
                    e.description.clone()
                },
                // Built-ins that show the agent's own screen say so.
                tag: if e.source == Source::BuiltIn
                    && !e.skill
                    && command_route(provider, &e.name) == Route::Terminal
                {
                    "Terminal".to_string()
                } else {
                    e.source.label().to_string()
                },
                insert: runs_by_name.then(|| format!("/{}", e.name)),
                hint: e.argument_hint.clone(),
                // A command runs when picked, as in the reference apps — unless
                // it needs something typed after it (`<…>`). A skill goes into
                // the message for the request that follows it.
                run: !e.skill && !e.argument_hint.contains('<'),
                payload: String::new(),
            }
        })
        .collect()
}

/// The message as sent: the typed text, then each attached file as a quoted
/// path (agents read a path in the message as the file to look at).
pub(crate) fn message_with_files(text: &str, files: &[PathBuf]) -> String {
    let paths: Vec<String> = files
        .iter()
        .map(|p| {
            let path = p.to_string_lossy();
            let plain = path
                .chars()
                .all(|c| c.is_alphanumeric() || "/._-+@:,~".contains(c));
            if plain {
                path.into_owned()
            } else {
                super::terminal_helpers::shell_quote(&path)
            }
        })
        .collect();
    match (text.trim().is_empty(), paths.is_empty()) {
        (_, true) => text.trim().to_string(),
        (true, false) => paths.join(" "),
        (false, false) => format!("{}\n\n{}", text.trim(), paths.join(" ")),
    }
}

/// Most files one message carries.
const MAX_CHAT_FILES: usize = 10;

impl super::TerminalView {
    /// Attach files to the chat's next message (dropped, picked with `+`,
    /// or `@`-picked): shown as icon + name chips, sent as paths.
    pub(crate) fn add_chat_files(
        &mut self,
        paths: Vec<PathBuf>,
        ctx: &mut warpui::ViewContext<Self>,
    ) {
        for path in paths {
            if self.chat_files.contains(&path) {
                continue;
            }
            if self.chat_files.len() >= MAX_CHAT_FILES {
                let max_s = MAX_CHAT_FILES.to_string();
                let notice = if MAX_CHAT_FILES == 1 {
                    crate::i18n::translate_fmt(
                        crate::terminal::ids::CHAT_FILES_MAX_ONE,
                        "At most {max} file in one message.",
                        &[("max", max_s.as_str())],
                    )
                } else {
                    crate::i18n::translate_fmt(
                        crate::terminal::ids::CHAT_FILES_MAX_OTHER,
                        "At most {max} files in one message.",
                        &[("max", max_s.as_str())],
                    )
                };
                self.show_chat_notice(notice, ctx);
                break;
            }
            self.recent_chat_files.retain(|p| p != &path);
            self.recent_chat_files.insert(0, path.clone());
            self.recent_chat_files.truncate(MAX_RECENT);
            self.chat_files.push(path);
        }
        ctx.update_view(&self.rich_input_editor, |_editor, ectx| ectx.focus_self());
        ctx.notify();
    }

    /// Act on an action, a kind of linked work or a linked item picked from
    /// the `@` menu (the chat's or Dragent's).
    pub(crate) fn handle_mention_pick(
        &mut self,
        kind: MentionKind,
        payload: String,
        ctx: &mut warpui::ViewContext<Self>,
    ) {
        use crate::workspace::project_links::{LinkKind, PromptLink};
        match kind {
            MentionKind::Action if payload == "attach" => self.attach_context_files(ctx),
            MentionKind::Action if payload.starts_with("snap-") => ctx.dispatch_typed_action_deferred(
                crate::workspace::WorkspaceAction::Snap { page: payload == "snap-page" },
            ),
            MentionKind::Action if payload == "connect" => {
                ctx.dispatch_typed_action_deferred(
                    crate::workspace::WorkspaceAction::OpenSettingsSection(
                        crate::settings::SettingsSection::Integrations,
                    ),
                );
            }
            MentionKind::LinkKind => {
                self.mention_link_kind = serde_json::from_str::<LinkKind>(&payload).ok();
            }
            MentionKind::Link => {
                if let Ok(link) = serde_json::from_str::<PromptLink>(&payload) {
                    if !self
                        .context_links
                        .iter()
                        .any(|l| l.url == link.url && l.identifier == link.identifier)
                    {
                        self.context_links.push(link);
                    }
                }
                self.mention_link_kind = None;
            }
            _ => {}
        }
        ctx.notify();
    }

    /// Run a `/command` picked from the chat's menu, the way its agent
    /// takes it (see the module notes).
    pub(crate) fn run_chat_command(
        &mut self,
        command: String,
        ctx: &mut warpui::ViewContext<Self>,
    ) {
        let provider = self.cli_chat_provider(ctx).unwrap_or_default();
        let name = command.trim_start_matches('/').to_string();
        match command_route(&provider, &name) {
            Route::ModelPicker => {
                self.mode_menu_open = false;
                self.model_menu_open = true;
                ctx.notify();
            }
            route => {
                if provider == "codex" {
                    // Codex runs a command only when typed: one key at a time.
                    let mut keys: Vec<super::cli_question::Key> =
                        command.chars().map(|c| (c.to_string(), 40, None)).collect();
                    keys.push(("\r".to_string(), 0, None));
                    self.note_cli_chat_sent(command.clone(), ctx);
                    self.type_into_agent(keys, ctx);
                } else {
                    ctx.update_view(&self.rich_input_editor, |editor, ectx| {
                        editor.set_text(&command, ectx)
                    });
                    warpui::TypedActionView::handle_action(
                        self,
                        &super::actions::TerminalAction::SubmitRichInput,
                        ctx,
                    );
                }
                if route == Route::Terminal {
                    self.set_cli_chat(false, ctx);
                }
            }
        }
    }

    /// Fill the chat's open menu for `query`: `@` the project's files, `/`
    /// this agent's commands and skills. Read off the
    /// UI thread.
    pub(crate) fn refresh_chat_mentions(
        &mut self,
        editor: warpui::ViewHandle<crate::workspace::InputEditor>,
        anchor: usize,
        trigger: char,
        query: String,
        ctx: &mut warpui::ViewContext<Self>,
    ) {
        let cwd = self.model.read(ctx, |m, _| m.cwd().to_path_buf());
        let provider = if self.is_builtin_agent_tab() && !self.showing_cli_chat(ctx) {
            "dragent".to_string()
        } else {
            self.cli_chat_provider(ctx).unwrap_or_default()
        };
        let recent = self.recent_chat_files.clone();
        let link_kind = self.mention_link_kind;
        let connected = connected_kinds();
        // A service search waits for typing to pause; the newest wins.
        self.link_search_generation = self.link_search_generation.wrapping_add(1);
        let generation = self.link_search_generation;
        let delay = if link_kind.is_some() && !query.is_empty() {
            250
        } else {
            0
        };
        // A new query lists from the top.
        self.chat_menu_offset.set(0);
        self.chat_menu_scrolled.set(false);
        let (sender, receiver) = async_channel::bounded(1);
        crate::bg::detach(move || {
            if delay > 0 {
                std::thread::sleep(std::time::Duration::from_millis(delay));
            }
            let home = dirs::home_dir().unwrap_or_default();
            let rows = if trigger == '/' {
                let root = crate::git_status::repo_root(&cwd);
                let claude_config = std::env::var_os("CLAUDE_CONFIG_DIR")
                    .map(PathBuf::from)
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or_else(|| home.join(".claude"));
                slash_candidates(
                    &query,
                    &provider,
                    &slash_entries(&provider, &root, &home, &claude_config),
                    anchor == 0,
                )
            } else {
                at_rows(&cwd, &query, link_kind, &connected, &recent)
            };
            let _ = sender.send_blocking(rows);
        });
        ctx.spawn(
            async move { receiver.recv().await.ok() },
            move |view, entries, ctx| {
                let Some(entries) = entries else { return };
                if view.link_search_generation != generation {
                    return;
                }
                ctx.update_view(&editor, |editor, ectx| {
                    // A mid-sentence `/` that names nothing of theirs is just
                    // text (a path, a fraction): no menu, keys work as usual.
                    if trigger == '/' && anchor != 0 && entries.is_empty() {
                        editor.close_mention(ectx);
                    } else {
                        editor.set_mention_candidates(anchor, entries, ectx);
                    }
                });
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "dragent-chat-mentions-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn claudes_menu_has_own_commands_skills_and_plugins_before_built_ins() {
        let home = temp("claude-home");
        let root = temp("claude-root");
        write(
            root.join(".claude/commands/ship.md"),
            "---\ndescription: Ship it\nargument-hint: <branch>\n---\nDo things",
        );
        write(
            home.join(".claude/commands/git/sync.md"),
            "# Sync the branch\nsteps",
        );
        write(
            home.join(".claude/skills/review-pr/SKILL.md"),
            "---\nname: review-pr\ndescription: Review a PR\n---",
        );
        write(
            root.join(".claude/skills/review-pr/SKILL.md"),
            "---\nname: review-pr\ndescription: Project one\n---",
        );
        let plugin = home.join("plugin-install");
        write(
            plugin.join("skills/brainstorm/SKILL.md"),
            "---\nname: brainstorm\ndescription: Think first\n---",
        );
        write(
            home.join(".claude/plugins/installed_plugins.json"),
            &format!(
                r#"{{"plugins":{{"powers@market":[{{"installPath":"{}"}}]}}}}"#,
                plugin.display()
            ),
        );
        let entries = slash_entries("claude", &root, &home, &home.join(".claude"));
        let own: Vec<(&str, Source)> = entries
            .iter()
            .filter(|e| e.source != Source::BuiltIn)
            .map(|e| (e.name.as_str(), e.source))
            .collect();
        assert_eq!(
            own,
            [
                ("git:sync", Source::Personal),
                ("powers:brainstorm", Source::Plugin),
                ("review-pr", Source::Project),
                ("ship", Source::Project)
            ]
        );
        let ship = entries.iter().find(|e| e.name == "ship").unwrap();
        assert_eq!(
            (ship.description.as_str(), ship.argument_hint.as_str()),
            ("Ship it", "<branch>")
        );
        assert_eq!(
            entries
                .iter()
                .find(|e| e.name == "git:sync")
                .unwrap()
                .description,
            "Sync the branch"
        );

        let rows = slash_candidates("", "claude", &entries, true);
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        // Own commands, then built-ins, then skills.
        assert_eq!(&labels[..3], ["/git:sync", "/ship", "/model"]);
        assert_eq!(
            &labels[labels.len() - 2..],
            ["/powers:brainstorm", "/review-pr"]
        );
        let skill = rows.iter().find(|r| r.kind == MentionKind::Skill).unwrap();
        assert_eq!(
            (skill.insert.as_deref(), skill.detail.as_str()),
            (Some("/powers:brainstorm"), "")
        );
        let rows = slash_candidates("comp", "claude", &entries, true);
        assert_eq!(
            (rows[0].label.as_str(), rows[0].tag.as_str()),
            ("/compact", "Built-in")
        );
        // Mid-sentence: own entries only, by the start of their name.
        let mid: Vec<String> = slash_candidates("s", "claude", &entries, false)
            .into_iter()
            .map(|r| r.label)
            .collect();
        assert_eq!(mid, ["/ship"]);
        assert!(slash_candidates("comp", "claude", &entries, false).is_empty());
        assert!(slash_candidates("hip", "claude", &entries, false).is_empty());
    }

    #[test]
    fn picked_commands_run_the_way_each_agent_takes_them() {
        assert_eq!(command_route("claude", "model"), Route::ModelPicker);
        assert_eq!(command_route("opencode", "models"), Route::ModelPicker);
        assert_eq!(command_route("claude", "compact"), Route::Send);
        assert_eq!(command_route("claude", "help"), Route::Terminal);
        assert_eq!(command_route("codex", "resume"), Route::Terminal);
        assert_eq!(command_route("opencode", "sessions"), Route::Terminal);
        // The person's own commands are sent like a message.
        assert_eq!(command_route("claude", "ship"), Route::Send);
        let entries = vec![
            SlashEntry {
                name: "compact".into(),
                description: String::new(),
                argument_hint: String::new(),
                source: Source::BuiltIn,
                skill: false,
                path: PathBuf::new(),
            },
            SlashEntry {
                name: "fix".into(),
                description: String::new(),
                argument_hint: "<issue>".into(),
                source: Source::Personal,
                skill: false,
                path: PathBuf::new(),
            },
            SlashEntry {
                name: "tidy".into(),
                description: "x".into(),
                argument_hint: String::new(),
                source: Source::Personal,
                skill: true,
                path: PathBuf::new(),
            },
        ];
        let rows = slash_candidates("", "opencode", &entries, true);
        let run: Vec<(&str, bool)> = rows.iter().map(|r| (r.label.as_str(), r.run)).collect();
        // Runs at once; needs its argument typed; a skill goes into the message.
        assert_eq!(run, [("/fix", false), ("/compact", true), ("/tidy", false)]);
        assert_eq!(rows[2].insert.as_deref(), Some("/tidy"));
    }

    #[test]
    fn codex_offers_only_its_built_ins() {
        let home = temp("codex-home");
        write(home.join(".codex/prompts/mine.md"), "x");
        write(home.join(".agents/skills/s/SKILL.md"), "---\nname: s\n---");
        let entries = slash_entries("codex", Path::new("/nowhere"), &home, &home.join(".claude"));
        assert!(entries.iter().all(|e| e.source == Source::BuiltIn));
        assert!(entries.iter().any(|e| e.name == "review"));
    }

    #[test]
    fn other_agents_skills_become_chips_and_their_commands_run_by_name() {
        let home = temp("oc-home");
        let root = temp("oc-root");
        write(
            root.join(".opencode/command/deploy.md"),
            "---\ndescription: Deploy\n---",
        );
        write(
            home.join(".agents/skills/tidy/SKILL.md"),
            "---\nname: tidy\ndescription: Tidy up\n---",
        );
        write(
            root.join(".gemini/commands/plan.toml"),
            "description = \"Plan work\"\nprompt = \"x\"\n",
        );
        let rows = slash_candidates(
            "",
            "opencode",
            &slash_entries("opencode", &root, &home, &home.join(".claude")),
            true,
        );
        let deploy = rows.iter().find(|r| r.label == "/deploy").unwrap();
        assert_eq!(deploy.insert.as_deref(), Some("/deploy"));
        // OpenCode runs a skill named in the message.
        let tidy = rows.iter().find(|r| r.label == "/tidy").unwrap();
        assert_eq!(
            (tidy.insert.as_deref(), tidy.kind, tidy.run),
            (Some("/tidy"), MentionKind::Skill, false)
        );
        // Gemini doesn't: its skill is a chip, named in words.
        let gemini_rows = slash_candidates(
            "",
            "gemini",
            &slash_entries("gemini", &root, &home, &home.join(".claude")),
            true,
        );
        assert_eq!(
            gemini_rows
                .iter()
                .find(|r| r.label == "tidy")
                .unwrap()
                .insert,
            None
        );
        let gemini = slash_entries("gemini", &root, &home, &home.join(".claude"));
        assert_eq!(
            gemini
                .iter()
                .find(|e| e.name == "plan")
                .unwrap()
                .description,
            "Plan work"
        );
    }

    #[test]
    fn at_starts_with_attach_link_work_and_connect() {
        use crate::workspace::project_links::LinkKind;
        let github = LinkKind::Item(crate::integrations::Provider::Github);
        let rows = source_rows("", &[github]);
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Attach files…",
                "Picture of a window",
                "Picture of the page",
                "Pull requests",
                "GitHub issues",
                "Connect more…"
            ]
        );
        assert_eq!(
            (rows[0].kind, rows[0].payload.as_str()),
            (MentionKind::Action, "attach")
        );
        assert_eq!(rows[3].kind, MentionKind::LinkKind);
        assert_eq!(
            serde_json::from_str::<LinkKind>(&rows[4].payload).unwrap(),
            github
        );
        assert_eq!(rows[5].payload, "connect");
        // Nothing connected: connecting is offered by name.
        assert_eq!(
            source_rows("", &[]).last().unwrap().label,
            "Connect Linear, Jira, Slack…"
        );
        // Typing narrows them.
        let rows = source_rows("pull", &[github]);
        assert_eq!(
            rows.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(),
            ["Pull requests"]
        );
    }

    #[test]
    fn a_found_item_carries_itself_to_the_message() {
        use crate::workspace::project_links::{LinkKind, PromptLink};
        let link = PromptLink {
            kind: LinkKind::PullRequest,
            identifier: "#42".into(),
            title: "Fix login".into(),
            url: "https://example.com/pr/42".into(),
            body: String::new(),
            number: Some(42),
            head_branch: None,
            branch: None,
            detail: Some("open".into()),
            reference: None,
        };
        let row = link_row(&link);
        assert_eq!(
            (row.label.as_str(), row.detail.as_str(), row.kind),
            ("#42 Fix login", "open", MentionKind::Link)
        );
        let back: PromptLink = serde_json::from_str(&row.payload).unwrap();
        assert_eq!(back.url, link.url);
    }

    #[test]
    fn at_offers_project_files_only() {
        let files: Vec<PathBuf> = (0..20)
            .map(|i| PathBuf::from(format!("src/f{i}.rs")))
            .collect();
        let rows = at_candidates("f1", &files, Path::new("/p"), &[]);
        assert!(rows.iter().all(|r| r.kind == MentionKind::File));
        assert!(rows.iter().any(|r| r.label == "src/f1.rs" && !r.is_dir));
        let rows = at_candidates("sr", &files, Path::new("/p"), &[]);
        assert_eq!((rows[0].label.as_str(), rows[0].is_dir), ("src/", true));
        let home = temp("recent");
        let recent = home.join("notes.md");
        std::fs::write(&recent, "x").unwrap();
        let rows = at_candidates("", &files, Path::new("/p"), std::slice::from_ref(&recent));
        assert_eq!(
            (rows[0].path.clone(), rows[0].tag.as_str()),
            (recent, "Recent")
        );
    }

    #[test]
    fn files_follow_the_text_as_quoted_paths() {
        let files = vec![PathBuf::from("/a/My File.png"), PathBuf::from("/b/c.rs")];
        assert_eq!(
            message_with_files("look", &files),
            "look\n\n'/a/My File.png' /b/c.rs"
        );
        assert_eq!(message_with_files("  ", &files), "'/a/My File.png' /b/c.rs");
        assert_eq!(message_with_files("hi", &[]), "hi");
    }
}
