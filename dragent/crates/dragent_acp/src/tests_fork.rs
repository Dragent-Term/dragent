//! Going on in a copy of a conversation.

use serde_json::json;

use crate::tests_turns::{codex, completed, sent, until_end};
#[cfg(unix)]
use crate::tests_turns::{folder, launchable};
use crate::*;

#[test]
#[cfg(unix)]
fn claude_goes_on_in_a_copy_until_the_copy_has_a_message() {
    let dir = folder("claude-fork");
    let (script, log) = launchable(&dir);
    let env = [("LOG".to_string(), log.display().to_string())];
    let claude = Claude::spawn(&script, &[], &env);
    let events = claude.take_events().unwrap();
    let last = || {
        let all = std::fs::read_to_string(&log).unwrap();
        all.lines().last().unwrap().to_string()
    };
    let session = claude.fork(&dir, "old", Some("m1")).unwrap();
    assert_ne!(session.id, "old");
    let copy = format!(
        "--resume old --resume-session-at m1 --fork-session --session-id {}",
        session.id
    );
    assert!(last().contains(&copy), "{}", last());
    // Nothing is saved yet, so a restart copies again.
    let effort = SetVia::ConfigOption("effort".into());
    claude.set_option(&session.id, &effort, "high").unwrap();
    claude.send(&session.id, 1, "one", &[]).unwrap();
    until_end(&events).2.unwrap();
    assert!(last().contains(&copy) && last().contains("--effort high"));
    // From here on it is a conversation like any other.
    claude.set_option(&session.id, &effort, "low").unwrap();
    claude.send(&session.id, 2, "two", &[]).unwrap();
    until_end(&events).2.unwrap();
    assert!(last().contains(&format!("--resume {}", session.id)));
    assert!(!last().contains("--fork-session"));
    claude.shutdown();
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn codex_forks_through_the_turn_it_said_it_was_at() {
    let (codex, events, seen) = codex(|id, _| Some(vec![completed(id, "completed")]));
    assert_eq!(codex.point(), None);
    codex.send("t1", 1, "hi", &[]).unwrap();
    until_end(&events).2.unwrap();
    assert_eq!(codex.point().as_deref(), Some("u1"));
    let session = codex
        .fork(std::path::Path::new("/work"), "t1", Some("u1"))
        .unwrap();
    assert_eq!(session.id, "t2");
    let asked = &sent(&seen, "thread/fork")[0];
    assert_eq!(asked["threadId"], json!("t1"));
    assert_eq!(asked["lastTurnId"], json!("u1"));
    assert_eq!(sent(&seen, "initialize").len(), 1, "said hello once");
}
