//! The conversation a guest is given: bounded, cut and stripped.
//!
//! Nothing here trusts the chat's contents to be harmless. Text is cut, tool
//! input is dropped, file paths are kept only under the chat's folder (and
//! shortened to it), home paths are masked, picture paths stay as
//! placeholders until a guest asks for them, and pages, tool apps, form
//! answers and account settings never go out.

use std::path::{Component, Path, PathBuf};

use dragent_host::chat::{ChatEvent, Entry, TurnEnd};

/// Entries in one snapshot.
pub const SNAPSHOT_ENTRIES: usize = 400;
/// The most one snapshot takes on the wire, so it always fits in one frame.
pub const SNAPSHOT_BYTES: usize = 1_000_000;
/// Text in one entry.
pub const KEEP_TEXT: usize = 16 * 1024;
/// Changes in one entry.
const KEEP_CHANGES: usize = 40;

/// The newest entries that fit, made fit to share. `more` says older ones
/// were left out.
pub fn snapshot(
    entries: &[Entry],
    folder: &Path,
    home: Option<&Path>,
    limit: usize,
) -> (Vec<Entry>, bool) {
    let limit = limit.min(SNAPSHOT_ENTRIES);
    let mut kept: Vec<Entry> = Vec::new();
    let mut bytes = 0usize;
    let mut more = false;
    for entry in entries.iter().rev() {
        if kept.len() >= limit {
            more = true;
            break;
        }
        let Some(entry) = shareable(entry, folder, home) else {
            more = true;
            continue;
        };
        let size = serde_json::to_vec(&entry).map_or(usize::MAX, |bytes| bytes.len());
        if size > SNAPSHOT_BYTES || bytes + size > SNAPSHOT_BYTES {
            more = true;
            continue;
        }
        bytes += size;
        kept.push(entry);
    }
    kept.reverse();
    (kept, more)
}

/// One entry, or nothing when it may not be shared at all.
pub fn shareable(entry: &Entry, folder: &Path, home: Option<&Path>) -> Option<Entry> {
    let mut entry = entry.clone();
    match &mut entry.event {
        // A tool app's page is code the guest's app would run: never.
        ChatEvent::App { .. } | ChatEvent::Page { .. } => return None,
        // A form's answers can hold secrets the person typed.
        ChatEvent::Replied { .. } => return None,
        ChatEvent::You { files, text, .. } => {
            *files = shared_files(files, folder);
            scrub(text, folder, home);
        }
        ChatEvent::Text { text, .. }
        | ChatEvent::Thought { text }
        | ChatEvent::Notice { text }
        | ChatEvent::Plan { text }
        | ChatEvent::SubagentText { text, .. }
        | ChatEvent::Suggested { text } => scrub(text, folder, home),
        ChatEvent::Tool(tool) => {
            tool.input = None;
            scrub(&mut tool.title, folder, home);
            tool.files = shortened(&tool.files, folder);
            cut_changes(&mut tool.changes, folder, home);
        }
        ChatEvent::ToolUpdate {
            title,
            output,
            changes,
            images,
            ..
        } => {
            title.iter_mut().for_each(|text| scrub(text, folder, home));
            output.iter_mut().for_each(|text| scrub(text, folder, home));
            *images = shared_files(images, folder);
            cut_changes(changes, folder, home);
        }
        ChatEvent::Asked(question) => {
            // What could be approved stays the owner's; the guest only sees
            // that something was asked.
            question.form = None;
            question.choices.clear();
            if let Some(tool) = &mut question.tool {
                tool.input = None;
                scrub(&mut tool.title, folder, home);
                tool.files = shortened(&tool.files, folder);
                cut_changes(&mut tool.changes, folder, home);
            }
        }
        ChatEvent::Job(job) => {
            job.summary = None;
            scrub(&mut job.title, folder, home);
            job.doing
                .iter_mut()
                .for_each(|text| scrub(text, folder, home));
            for phase in &mut job.phases {
                scrub(&mut phase.title, folder, home);
                for agent in &mut phase.agents {
                    scrub(&mut agent.name, folder, home);
                    agent.said = None;
                }
            }
        }
        ChatEvent::Tasks { items } => items
            .iter_mut()
            .for_each(|item| scrub(&mut item.text, folder, home)),
        ChatEvent::Answered { name, .. } => scrub(name, folder, home),
        ChatEvent::Changed { what, value } => {
            if what == "account" {
                return None;
            }
            scrub(value, folder, home);
        }
        ChatEvent::Branched { title } => scrub(title, folder, home),
        ChatEvent::Undone { files, kept, .. } => {
            *files = shortened(files, folder);
            *kept = shortened(kept, folder);
        }
        ChatEvent::Goal { goal } => {
            if let Some(goal) = goal {
                scrub(&mut goal.text, folder, home);
                goal.note
                    .iter_mut()
                    .for_each(|note| scrub(note, folder, home));
            }
        }
        ChatEvent::TurnEnded { end } => match end {
            TurnEnd::Interrupted { reason } | TurnEnd::Failed { reason } => {
                scrub(reason, folder, home)
            }
            TurnEnd::LimitReached { message, .. } => scrub(message, folder, home),
            TurnEnd::Finished | TurnEnd::Stopped => {}
        },
        ChatEvent::WentBack { .. }
        | ChatEvent::TurnStarted
        | ChatEvent::Compacted
        | ChatEvent::NewSession
        | ChatEvent::ContextUsed { .. } => {}
        ChatEvent::HandedOver { more, .. } => {
            // Which accounts the owner has is not the guest's to know.
            if let Some(more) = more {
                more.from_account.clear();
                more.to_account.clear();
            }
        }
    }
    // A final size guard: one entry may not be a payload of its own.
    let size = serde_json::to_vec(&entry)
        .map(|bytes| bytes.len())
        .unwrap_or(0);
    if size > KEEP_TEXT * 8 {
        return None;
    }
    Some(entry)
}

/// Paths under the chat's folder, shortened to it. Pictures stay as names
/// so a guest can ask for their bytes.
fn shared_files(files: &[PathBuf], folder: &Path) -> Vec<PathBuf> {
    files
        .iter()
        .filter(|path| keep_path(&path.to_string_lossy(), folder))
        .filter_map(|path| shorten(&path.to_string_lossy(), folder))
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .collect()
}

fn shortened(files: &[String], folder: &Path) -> Vec<String> {
    files
        .iter()
        .filter(|path| keep_path(path, folder))
        .filter_map(|path| shorten(path, folder))
        .filter(|path| !path.is_empty())
        .collect()
}

/// Whether a path is under the chat's folder (and so safe to name): never one
/// that climbs out of it again.
fn keep_path(path: &str, folder: &Path) -> bool {
    shorten(path, folder).is_some()
}

/// A path as the chat's folder sees it.
fn shorten(path: &str, folder: &Path) -> Option<String> {
    let path = Path::new(path);
    let inside = if path.is_relative() {
        Some(path)
    } else {
        path.strip_prefix(folder).ok()
    };
    inside
        .filter(|rel| {
            rel.components()
                .all(|part| matches!(part, Component::Normal(_)))
        })
        .map(|rel| rel.to_string_lossy().into_owned())
}

fn cut_changes(
    changes: &mut Vec<dragent_host::chat::FileChange>,
    folder: &Path,
    home: Option<&Path>,
) {
    changes.retain(|change| keep_path(&change.path, folder));
    for change in changes.iter_mut().take(KEEP_CHANGES) {
        change.path = shorten(&change.path, folder).unwrap_or_default();
        scrub(&mut change.diff, folder, home);
    }
    changes.truncate(KEEP_CHANGES);
}

/// Mask the home folder, shorten the chat's folder, and cut long text.
fn scrub(text: &mut String, folder: &Path, home: Option<&Path>) {
    // Far more than is kept, so a huge output isn't searched to its end.
    cut_to(text, KEEP_TEXT * 4);
    if let Some(folder) = named(folder) {
        *text = replace_path(text, &folder, ".");
    }
    if let Some(home) = home.and_then(named) {
        *text = replace_path(text, &home, "~");
    }
    cut(text, KEEP_TEXT);
}

fn named(folder: &Path) -> Option<String> {
    let folder = folder.to_string_lossy();
    let folder = folder.trim_end_matches(['/', '\\']);
    (!folder.is_empty()).then(|| folder.to_string())
}

/// `path` as `short` wherever it stands in `text`, but not where it only
/// begins another folder's name (`/work/app` in `/work/app2`). What is inside
/// it is named from it: `/work/app/src` becomes `src` for `.`.
fn replace_path(text: &str, path: &str, short: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(path) {
        let after = &rest[at + path.len()..];
        out.push_str(&rest[..at]);
        let mut next = after.chars();
        match next.next() {
            Some(c) if c.is_alphanumeric() || matches!(c, '_' | '-') => out.push_str(path),
            Some('/' | '\\')
                if short == "."
                    && next
                        .next()
                        .is_some_and(|c| c.is_alphanumeric() || matches!(c, '.' | '_')) =>
            {
                rest = &after[1..];
                continue;
            }
            _ => out.push_str(short),
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

fn cut_to(text: &mut String, keep: usize) -> bool {
    if text.len() <= keep {
        return false;
    }
    let mut end = keep;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    true
}

fn cut(text: &mut String, keep: usize) {
    if cut_to(text, keep) {
        text.push_str("\n… (the rest is too long to share)");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dragent_host::chat::{Question, Tool, ToolStatus};
    use uuid::Uuid;

    fn entry(seq: u64, event: ChatEvent) -> Entry {
        Entry {
            seq,
            at_ms: 0,
            turn: 1,
            event,
        }
    }

    fn folder() -> PathBuf {
        PathBuf::from("/work/app")
    }

    #[test]
    fn the_newest_entries_are_kept() {
        let entries: Vec<Entry> = (1..=5)
            .map(|seq| {
                entry(
                    seq,
                    ChatEvent::Notice {
                        text: format!("n{seq}"),
                    },
                )
            })
            .collect();
        let (kept, more) = snapshot(&entries, &folder(), None, 3);
        assert!(more);
        assert_eq!(
            kept.iter().map(|entry| entry.seq).collect::<Vec<_>>(),
            vec![3, 4, 5]
        );
    }

    #[test]
    fn a_snapshot_stays_within_its_size_budget() {
        let big = "x".repeat(KEEP_TEXT);
        let entries: Vec<Entry> = (1..=200)
            .map(|seq| {
                entry(
                    seq,
                    ChatEvent::Text {
                        reply: "r".into(),
                        text: big.clone(),
                    },
                )
            })
            .collect();
        let (kept, more) = snapshot(&entries, &folder(), None, 400);
        assert!(more);
        assert!(!kept.is_empty());
        let size: usize = kept
            .iter()
            .map(|entry| serde_json::to_vec(entry).unwrap().len())
            .sum();
        assert!(size <= SNAPSHOT_BYTES);
        assert_eq!(kept.last().unwrap().seq, 200);
    }

    #[test]
    fn pages_apps_and_form_answers_are_left_out() {
        let entries = vec![
            entry(
                1,
                ChatEvent::Page {
                    id: Uuid::nil(),
                    title: "p".into(),
                },
            ),
            entry(
                2,
                ChatEvent::App {
                    page: Uuid::nil(),
                    call: "c".into(),
                    service: "s".into(),
                    title: "t".into(),
                    input: serde_json::Value::Null,
                    result: serde_json::Value::Null,
                },
            ),
            entry(
                3,
                ChatEvent::Replied {
                    question: "q".into(),
                    answers: Some(vec![("token".into(), "hunter2".into())]),
                },
            ),
            entry(
                4,
                ChatEvent::Notice {
                    text: "kept".into(),
                },
            ),
        ];
        let (kept, _) = snapshot(&entries, &folder(), None, 10);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].seq, 4);
    }

    #[test]
    fn paths_are_shortened_and_outside_ones_dropped() {
        let entries = vec![entry(
            1,
            ChatEvent::Tool(Tool {
                id: "t".into(),
                title: "Read /work/app/src/main.rs".into(),
                kind: "read".into(),
                status: ToolStatus::Done,
                name: "Read".into(),
                files: vec![
                    "/work/app/src/main.rs".into(),
                    "/Users/me/.ssh/id_ed25519".into(),
                ],
                changes: vec![
                    dragent_host::chat::FileChange {
                        path: "/work/app/src/lib.rs".into(),
                        diff: "+a".into(),
                    },
                    dragent_host::chat::FileChange {
                        path: "/Users/me/notes".into(),
                        diff: "+b".into(),
                    },
                ],
                parent: None,
                input: Some(serde_json::json!({"command": "cat /etc/shadow"})),
            }),
        )];
        let home = PathBuf::from("/Users/me");
        let (kept, _) = snapshot(&entries, &folder(), Some(&home), 10);
        let ChatEvent::Tool(tool) = &kept[0].event else {
            panic!("tool kept");
        };
        assert_eq!(tool.files, vec!["src/main.rs"]);
        assert_eq!(tool.changes.len(), 1);
        assert_eq!(tool.changes[0].path, "src/lib.rs");
        assert_eq!(tool.input, None);
        assert_eq!(tool.title, "Read src/main.rs");
    }

    #[test]
    fn folders_are_named_from_the_chats_own() {
        let home = PathBuf::from("/Users/me");
        for (said, shown) in [
            ("cat /work/app/src/a.rs", "cat src/a.rs"),
            ("cd /work/app && ls", "cd . && ls"),
            ("ls /work/app/", "ls ./"),
            ("in /work/app2/x", "in /work/app2/x"),
            ("/Users/me/x and /Users/melissa", "~/x and /Users/melissa"),
        ] {
            let mut text = said.to_string();
            scrub(&mut text, &folder(), Some(&home));
            assert_eq!(text, shown);
        }
        assert_eq!(shorten("/work/app/../secret.png", &folder()), None);
        assert_eq!(shorten("../secret.png", &folder()), None);
        assert_eq!(shorten("a/b.png", &folder()).as_deref(), Some("a/b.png"));
    }

    #[test]
    fn the_home_path_is_masked_and_long_output_cut() {
        let long = format!("/Users/me/notes {}", "x".repeat(KEEP_TEXT * 2));
        let entries = vec![entry(
            1,
            ChatEvent::ToolUpdate {
                id: "t".into(),
                title: None,
                status: None,
                output: Some(long),
                exit_code: None,
                changes: Vec::new(),
                images: vec!["/Users/me/pic.png".into(), "/work/app/shot.png".into()],
            },
        )];
        let home = PathBuf::from("/Users/me");
        let (kept, _) = snapshot(&entries, &folder(), Some(&home), 10);
        let ChatEvent::ToolUpdate { output, images, .. } = &kept[0].event else {
            panic!("kept");
        };
        let output = output.as_ref().unwrap();
        assert!(output.starts_with("~/notes"));
        assert!(!output.contains("/Users/me"));
        assert!(output.len() < KEEP_TEXT + 64);
        assert_eq!(images, &vec![PathBuf::from("shot.png")]);
    }

    #[test]
    fn the_owner_has_no_name_and_questions_lose_their_controls() {
        let entries = vec![
            entry(
                1,
                ChatEvent::You {
                    id: Uuid::nil(),
                    text: "hi".into(),
                    files: vec!["/work/app/a.txt".into(), "/work/app/b.png".into()],
                    steered: false,
                    from: None,
                },
            ),
            entry(
                2,
                ChatEvent::Asked(Question {
                    id: "q".into(),
                    tool: None,
                    choices: vec![dragent_host::chat::Choice {
                        id: "allow".into(),
                        name: "Allow".into(),
                        kind: "allow_once".into(),
                    }],
                    form: Some(dragent_host::chat::Form {
                        from: None,
                        message: "ask".into(),
                        fields: Vec::new(),
                        url: Some("https://example.test/sign-in".into()),
                    }),
                }),
            ),
        ];
        let (kept, _) = snapshot(&entries, &folder(), None, 10);
        let ChatEvent::You { files, from, .. } = &kept[0].event else {
            panic!("you kept");
        };
        assert_eq!(files, &vec![PathBuf::from("a.txt"), PathBuf::from("b.png")]);
        assert_eq!(from, &None, "the owner's own, with no account name");
        let ChatEvent::Asked(question) = &kept[1].event else {
            panic!("asked kept");
        };
        assert!(question.form.is_none());
        assert!(question.choices.is_empty());
    }

    #[test]
    fn account_changes_and_absolute_undo_paths_are_left_out() {
        let entries = vec![
            entry(
                1,
                ChatEvent::Changed {
                    what: "account".into(),
                    value: "Work account".into(),
                },
            ),
            entry(
                2,
                ChatEvent::Undone {
                    files: vec!["/work/app/a.txt".into(), "/Users/me/.ssh/id_rsa".into()],
                    kept: vec!["/work/app/b.txt".into()],
                    turn: Some(1),
                },
            ),
        ];
        let (kept, _) = snapshot(&entries, &folder(), None, 10);
        assert_eq!(kept.len(), 1);
        let ChatEvent::Undone { files, kept, .. } = &kept[0].event else {
            panic!("undone kept");
        };
        assert_eq!(files, &vec!["a.txt".to_string()]);
        assert_eq!(kept, &vec!["b.txt".to_string()]);
    }
}
