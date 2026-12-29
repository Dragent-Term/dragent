//! Undoing the files a chat's turns changed, in a real repository.

use std::path::Path;
use std::process::Command;

use super::*;
use crate::chat::{
    Access, ChatAnswer, ChatEvent, ChatRequest, ChatState, NewChat, UndoFile, UndoFrom,
};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn repository(rig: &Rig) {
    let work = rig.work();
    git(&work, &["init", "-q"]);
    git(&work, &["config", "user.name", "Test"]);
    git(&work, &["config", "user.email", "test@example.invalid"]);
    std::fs::write(work.join(".gitignore"), "agent.log\n").unwrap();
    std::fs::write(work.join("a.txt"), "one").unwrap();
    std::fs::write(work.join("b.txt"), "two").unwrap();
    git(&work, &["add", "-A"]);
    git(&work, &["commit", "-qm", "start"]);
}

fn read(rig: &Rig, name: &str) -> Option<String> {
    std::fs::read_to_string(rig.work().join(name)).ok()
}

fn undoable(rig: &Rig, chat: Uuid, from: UndoFrom) -> Vec<UndoFile> {
    match rig.ask(ChatRequest::Undoable { chat, from }) {
        Ok(ChatAnswer::Undoable { files }) => files,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_turn_is_undone_and_the_peoples_work_is_kept() {
    let rig = Rig::new();
    repository(&rig);
    let head = git(&rig.work(), &["rev-parse", "HEAD"]);
    let chat = rig.new_chat();
    rig.send(chat, "write a.txt agent\ndelete b.txt\nwrite c.txt made");
    rig.wait_ends(chat, 1);
    rig.wait_state(chat, ChatState::Idle);
    let turn = UndoFrom::Turn { turn: 1 };
    let files = undoable(&rig, chat, turn);
    let names: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(names, ["a.txt", "b.txt", "c.txt"]);
    assert!(files.iter().all(|file| !file.changed_since));

    rig.done(ChatRequest::Undo { chat, from: turn });
    assert_eq!(read(&rig, "a.txt").as_deref(), Some("one"));
    assert_eq!(read(&rig, "b.txt").as_deref(), Some("two"));
    assert_eq!(read(&rig, "c.txt"), None);
    // HEAD and the index are the person's still.
    assert_eq!(git(&rig.work(), &["rev-parse", "HEAD"]), head);
    assert_eq!(git(&rig.work(), &["diff", "--cached", "--name-only"]), "");
    let undone = rig
        .entries(chat)
        .into_iter()
        .find_map(|entry| match entry.event {
            ChatEvent::Undone { files, kept, .. } => Some((files, kept)),
            _ => None,
        })
        .expect("the log says it was undone");
    assert_eq!(undone.0, ["a.txt", "b.txt", "c.txt"]);
    assert!(undone.1.is_empty());

    // Doing it again is safe.
    rig.done(ChatRequest::Undo { chat, from: turn });
    assert_eq!(read(&rig, "a.txt").as_deref(), Some("one"));
}

#[test]
fn a_file_the_person_changed_after_the_turn_is_left_alone() {
    let rig = Rig::new();
    repository(&rig);
    let chat = rig.new_chat();
    rig.send(chat, "write a.txt agent");
    rig.wait_ends(chat, 1);
    rig.wait_state(chat, ChatState::Idle);
    let turn = UndoFrom::Turn { turn: 1 };
    // The turn's picture is taken before the person edits.
    let _ = undoable(&rig, chat, turn);
    std::fs::write(rig.work().join("a.txt"), "person").unwrap();
    let files = undoable(&rig, chat, turn);
    assert!(files
        .iter()
        .any(|file| file.path == "a.txt" && file.changed_since));
    rig.done(ChatRequest::Undo { chat, from: turn });
    assert_eq!(read(&rig, "a.txt").as_deref(), Some("person"));
}

#[test]
fn a_subfolder_chat_undoes_changes_above_it_too() {
    let rig = Rig::new();
    repository(&rig);
    let sub = rig.work().join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let chat = match rig.ask(ChatRequest::Create(NewChat {
        workspace: None,
        folder: sub,
        agent: "claude".into(),
        account: "system".into(),
        model: None,
        effort: None,
        access: Access::Ask,
        fast: false,
        ultracode: false,
        in_terminal: None,
        secrets_closed: false,
    })) {
        Ok(ChatAnswer::Chat(chat)) => chat.id,
        other => panic!("{other:?}"),
    };
    rig.send(chat, "write a.txt agent");
    rig.wait_ends(chat, 1);
    rig.wait_state(chat, ChatState::Idle);
    let turn = UndoFrom::Turn { turn: 1 };
    let files = undoable(&rig, chat, turn);
    assert_eq!(files.len(), 1);
    rig.done(ChatRequest::Undo { chat, from: turn });
    assert_eq!(read(&rig, "a.txt").as_deref(), Some("one"));
}
