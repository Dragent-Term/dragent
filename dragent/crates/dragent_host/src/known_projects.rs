//! The projects the person already works on: the folders their agents'
//! conversations ran in and those they opened in another editor, for
//! bringing them into Dragent. Only what those programs keep on this
//! computer is read, and nothing is changed.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use crate::agent_history::{codex_files, homes, modified};

const DAY: i64 = 24 * 60 * 60;
/// One used this recently is suggested.
const RECENT: i64 = 30 * DAY;
/// An agent's folder with fewer conversations may have been tried once.
const OFTEN: usize = 3;
/// At most this many conversations or folders of one program are looked at.
const LOOKED_AT: usize = 300;
/// A conversation says its folder within its first bytes.
const FIRST: u64 = 256 * 1024;

/// Editors that keep the folders opened in them the same way, by the name of
/// their data folder.
const EDITORS: [&str; 4] = ["Cursor", "Antigravity", "Windsurf", "Code"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownProject {
    pub root: PathBuf,
    /// Conversations agents had in it.
    pub conversations: usize,
    /// Opened in an editor too.
    pub in_editor: bool,
    /// Unix seconds.
    pub used_at: i64,
}

impl KnownProject {
    /// Used often enough, and lately, to be suggested.
    pub fn suggested(&self, now: i64) -> bool {
        now - self.used_at < RECENT && (self.in_editor || self.conversations >= OFTEN)
    }
}

/// A folder something was done in.
struct Used {
    folder: PathBuf,
    conversations: usize,
    in_editor: bool,
    at: i64,
}

/// The `limit` projects used last, newest first. Reads many files.
pub fn known_projects(limit: usize) -> Vec<KnownProject> {
    let Some(home) = dirs::home_dir() else { return Vec::new() };
    let mut used = Vec::new();
    for (_, _, folder) in homes("claude") {
        claude(&folder, &mut used);
    }
    for (_, _, folder) in homes("codex") {
        codex(&folder, &mut used);
    }
    if let Some(data) = dirs::config_dir() {
        for editor in EDITORS {
            opened(&data.join(editor), &mut used);
        }
    }
    let mut projects = by_project(used, &home);
    projects.truncate(limit);
    projects
}

fn by_project(used: Vec<Used>, home: &Path) -> Vec<KnownProject> {
    let mut projects: HashMap<PathBuf, KnownProject> = HashMap::new();
    for one in used {
        let Some(root) = project_of(&one.folder, home) else { continue };
        let known = projects.entry(root.clone()).or_insert(KnownProject {
            root,
            conversations: 0,
            in_editor: false,
            used_at: 0,
        });
        known.conversations += one.conversations;
        known.in_editor |= one.in_editor;
        known.used_at = known.used_at.max(one.at);
    }
    let mut projects: Vec<_> = projects.into_values().collect();
    projects.sort_by(|a, b| b.used_at.cmp(&a.used_at).then_with(|| a.root.cmp(&b.root)));
    projects
}

/// The repository `folder` is in, when it is a project of the person's: not a
/// download, something temporary, or a copy a program keeps for itself.
fn project_of(folder: &Path, home: &Path) -> Option<PathBuf> {
    let root = folder.ancestors().find(|folder| folder.join(".git").exists())?;
    // Where `.git` is a file, it is a second checkout of another folder.
    if !root.join(".git").is_dir() || root == home {
        return None;
    }
    let within = root.strip_prefix(home).ok()?;
    let mut parts = within.components().filter_map(|part| match part {
        Component::Normal(name) => Some(name.to_string_lossy()),
        _ => None,
    });
    let first = parts.next()?;
    let own = !["Downloads", "Library"].contains(&first.as_ref()) && !first.starts_with('.');
    (own && !parts.any(|name| name.starts_with('.') || name == "node_modules")).then(|| root.to_path_buf())
}

fn files_in(folder: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).collect()
}

/// Newest first, with when each changed.
fn newest(paths: Vec<PathBuf>) -> Vec<(i64, PathBuf)> {
    let mut paths: Vec<_> = paths.into_iter().map(|path| (modified(&path), path)).collect();
    paths.sort_by(|a, b| b.cmp(a));
    paths.truncate(LOOKED_AT);
    paths
}

/// Claude Code has a folder of conversations for each folder it ran in.
fn claude(home: &Path, used: &mut Vec<Used>) {
    for (_, folder) in newest(files_in(&home.join("projects"))) {
        let mut talks = files_in(&folder);
        talks.retain(|path| path.extension().is_some_and(|ext| ext == "jsonl"));
        let conversations = talks.len();
        let talks = newest(talks);
        let said = talks.iter().take(3).find_map(|(at, talk)| Some((*at, claude_folder(talk)?)));
        if let Some((at, folder)) = said {
            used.push(Used { folder, conversations, in_editor: false, at });
        }
    }
}

fn claude_folder(talk: &Path) -> Option<PathBuf> {
    let file = std::fs::File::open(talk).ok()?;
    BufReader::new(file.take(FIRST)).lines().map_while(Result::ok).find_map(|line| {
        let line: Value = serde_json::from_str(&line).ok()?;
        Some(PathBuf::from(line.get("cwd")?.as_str()?))
    })
}

fn codex(home: &Path, used: &mut Vec<Used>) {
    for talk in codex_files(home, LOOKED_AT) {
        let Ok(file) = std::fs::File::open(&talk) else { continue };
        let mut first = String::new();
        let _ = BufReader::new(file.take(FIRST)).read_line(&mut first);
        let Ok(first) = serde_json::from_str::<Value>(&first) else { continue };
        if let Some(folder) = first.pointer("/payload/cwd").and_then(Value::as_str) {
            used.push(Used { folder: folder.into(), conversations: 1, in_editor: false, at: modified(&talk) });
        }
    }
}

/// An editor keeps a folder of state for each folder opened in it.
fn opened(data: &Path, used: &mut Vec<Used>) {
    for (at, kept) in newest(files_in(&data.join("User/workspaceStorage"))) {
        let Ok(bytes) = std::fs::read(kept.join("workspace.json")) else { continue };
        let Ok(said) = serde_json::from_slice::<Value>(&bytes) else { continue };
        let Some(folder) = said.get("folder").and_then(Value::as_str).and_then(path_of) else { continue };
        let at = at.max(modified(&kept.join("state.vscdb")));
        used.push(Used { folder, conversations: 0, in_editor: true, at });
    }
}

/// The folder a `file://` address of this computer names.
fn path_of(address: &str) -> Option<PathBuf> {
    let path = address.strip_prefix("file://").filter(|path| path.starts_with('/'))?.as_bytes();
    let mut plain = Vec::with_capacity(path.len());
    let mut at = 0;
    while at < path.len() {
        let code = (path[at] == b'%').then(|| path.get(at + 1..at + 3)).flatten();
        let code = code.and_then(|code| u8::from_str_radix(std::str::from_utf8(code).ok()?, 16).ok());
        plain.push(code.unwrap_or(path[at]));
        at += if code.is_some() { 3 } else { 1 };
    }
    let plain = String::from_utf8(plain).ok()?;
    // "/c:/work" on Windows.
    Some(PathBuf::from(if cfg!(windows) { plain.trim_start_matches('/') } else { &plain }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn projects_are_found_in_what_agents_and_editors_keep() {
        let home = std::env::temp_dir().join(format!("known-projects-{}", uuid::Uuid::new_v4()));
        let home = home.as_path();
        for project in ["work/shop", "work/my app", "Downloads/tried", ".cache/copy"] {
            std::fs::create_dir_all(home.join(project).join(".git")).unwrap();
        }
        write(home.join("work/second/.git"), "gitdir: elsewhere");
        let line = |folder: &str| format!("{{\"type\":\"summary\"}}\n{{\"cwd\":\"{}\"}}\n", home.join(folder).display());
        // Three conversations in a folder inside the project.
        for n in 0..3 {
            write(home.join(format!(".claude/projects/a/{n}.jsonl")), &line("work/shop/api"));
        }
        write(home.join(".claude/projects/b/1.jsonl"), &line("Downloads/tried"));
        write(home.join(".claude/projects/c/1.jsonl"), &line("work/second"));
        write(home.join(".claude/projects/d/1.jsonl"), &line(".cache/copy"));
        let codex_line = format!("{{\"type\":\"session_meta\",\"payload\":{{\"cwd\":\"{}\"}}}}\n", home.join("work/shop").display());
        write(home.join(".codex/sessions/2026/12/01/rollout-1.jsonl"), &codex_line);
        let address = format!("{{\"folder\":\"file://{}\"}}", home.join("work/my app").display().to_string().replace(' ', "%20"));
        write(home.join("data/User/workspaceStorage/x/workspace.json"), &address);
        write(home.join("data/User/workspaceStorage/y/workspace.json"), "{\"folder\":\"vscode-remote://ssh/x\"}");

        let mut used = Vec::new();
        claude(&home.join(".claude"), &mut used);
        codex(&home.join(".codex"), &mut used);
        opened(&home.join("data"), &mut used);
        let mut found = by_project(used, home);
        found.sort_by(|a, b| a.root.cmp(&b.root));
        let short: Vec<_> = found.iter().map(|one| (one.root.file_name().unwrap().to_str().unwrap(), one.conversations, one.in_editor)).collect();
        assert_eq!(short, [("my app", 0, true), ("shop", 4, false)]);
        let now = found[0].used_at;
        assert!(found.iter().all(|one| one.suggested(now)));
        assert!(!found[1].suggested(now + 40 * DAY), "long ago");
        assert!(!KnownProject { conversations: 1, ..found[1].clone() }.suggested(now), "tried once");
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn only_a_folder_of_this_computer_has_a_path() {
        assert_eq!(path_of("file:///a%20b/c%C3%A9"), Some("/a b/cé".into()));
        assert_eq!(path_of("vscode-remote://ssh/a"), None);
        assert_eq!(path_of("file:///50%/x"), Some("/50%/x".into()));
    }
}
