use std::cell::{Cell, RefCell};

use super::*;

const DAY: i64 = 24 * 60 * 60 * 1000;

/// Session records of their own, on a clock the test moves.
struct Records {
    root: PathBuf,
    now: Cell<i64>,
    titles: RefCell<HashMap<String, Looked>>,
    looks: Cell<usize>,
    ended: RefCell<Vec<Uuid>>,
}

impl Drop for Records {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Records {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("dragent-listed-{}", Uuid::new_v4()));
        fs::create_dir_all(root.join("wake-requests")).unwrap();
        Self {
            root,
            now: Cell::new(ms(SystemTime::now())),
            titles: RefCell::default(),
            looks: Cell::new(0),
            ended: RefCell::default(),
        }
    }

    fn write(&self, pane: Uuid, name: &str, text: &str) {
        let dir = self.root.join(pane.to_string());
        fs::create_dir_all(&dir).unwrap();
        write_atomic(&dir, name, text.as_bytes()).unwrap();
    }

    /// A pane with a running agent, in an old record: no `used`.
    fn pane(&self, conversation: &str) -> Uuid {
        let pane = Uuid::new_v4();
        self.record(pane, serde_json::json!({"conversation_id": conversation}));
        pane
    }

    fn record(&self, pane: Uuid, change: serde_json::Value) {
        let mut record = serde_json::json!({
            "organisation_id": dragent_paths::organisation_id(),
            "pane_uuid": pane, "generation": pane, "provider": "codex", "cwd": "/w",
            "executable": "codex", "resume_options": [], "conversation_id": "c", "active": true,
            "workspace_id": "w", "terminal_id": "t",
        });
        let fields = change.as_object().unwrap().clone();
        record.as_object_mut().unwrap().extend(fields);
        self.write(pane, "session.json", &record.to_string());
        self.write(pane, "activity-version", &pane.to_string());
    }

    fn acts(&self, pane: Uuid, conversation: &str, event: &str, at_ms: i64) {
        let activity = serde_json::json!({
            "generation": pane, "conversation_id": conversation, "event": event, "at_ms": at_ms,
        });
        self.write(pane, "activity.json", &activity.to_string());
    }

    fn rows(&self) -> Vec<Conversation> {
        let title_of = |record: &AgentSession| {
            self.looks.set(self.looks.get() + 1);
            let id = record.conversation_id.as_ref().unwrap();
            self.titles.borrow().get(id).cloned().flatten()
        };
        let ended = |_: &[&AgentSession]| self.ended.borrow().clone();
        let world = World {
            now_ms: self.now.get(),
            title_of: &title_of,
            ended: &ended,
        };
        read(&self.root, &world)
    }

    #[track_caller]
    fn row(&self) -> Conversation {
        let mut rows = self.rows();
        assert_eq!(rows.len(), 1, "{rows:?}");
        rows.remove(0)
    }
}

#[test]
fn only_agents_that_were_given_a_message_are_listed() {
    let records = Records::new();
    let listed = records.pane("talk");
    let unused = Uuid::new_v4();
    records.record(unused, serde_json::json!({"used": false}));
    let nameless = Uuid::new_v4();
    records.record(nameless, serde_json::json!({"conversation_id": null}));
    let elsewhere = Uuid::new_v4();
    records.record(elsewhere, serde_json::json!({"organisation_id": "another"}));
    let account = Uuid::new_v4();
    records.record(
        listed,
        serde_json::json!({
            "conversation_id": "talk",
            "account": {"selection": {"kind": "profile", "id": account}, "provider": "codex",
                "machine_id": null, "label": "Work"},
        }),
    );
    let row = records.row();
    assert_eq!(row.key, ConversationKey::Terminal(listed));
    assert_eq!(
        (row.agent.as_str(), row.session.as_deref()),
        ("codex", Some("talk"))
    );
    assert_eq!(
        (row.account, row.folder),
        (account.to_string(), PathBuf::from("/w"))
    );
    assert_eq!((row.title.as_str(), row.snoozed_until_ms), ("", None));
}

#[test]
fn the_mark_follows_the_agents_reports_and_what_was_seen() {
    let records = Records::new();
    let pane = records.pane("c");
    let now = records.now.get();
    assert_eq!(records.row().mark, Mark::Quiet);
    let mark = |event: &str, at_ms: i64| {
        records.acts(pane, "c", event, at_ms);
        let row = records.row();
        assert_eq!(row.updated_at_ms, at_ms);
        row.mark
    };
    assert_eq!(
        mark("Stop", now - 9),
        Mark::Quiet,
        "first met: nothing to say"
    );
    records.write(pane, "activity-seen", &(now - 5).to_string());
    assert_eq!(mark("Start", now - 4), Mark::Working);
    assert_eq!(mark("PermissionRequest", now - 3), Mark::NeedsYou);
    assert_eq!(mark("Failed", now - 2), Mark::Failed);
    assert_eq!(mark("Stop", now - 1), Mark::Unread);
    records.write(pane, "activity-seen", &now.to_string());
    assert_eq!(records.row().mark, Mark::Quiet, "looked at");

    // Closed in the middle of its work.
    assert_eq!(mark("Start", now + 1), Mark::Working);
    records.ended.borrow_mut().push(pane);
    assert_eq!(records.row().mark, Mark::Quiet);
    records.ended.borrow_mut().clear();
    // Of an agent that isn't the one running now.
    records.record(pane, serde_json::json!({"generation": Uuid::new_v4()}));
    assert_eq!(records.row().mark, Mark::Quiet);
    assert_eq!(records.row().updated_at_ms, now + 1, "its last use stays");
}

#[test]
fn a_title_is_looked_up_once_and_the_persons_name_wins() {
    let records = Records::new();
    let pane = records.pane("c");
    let now = records.now.get();
    assert_eq!(records.row().title, "");
    assert_eq!(records.row().title, "");
    assert_eq!(records.looks.get(), 1, "nothing found is remembered");
    records
        .titles
        .borrow_mut()
        .insert("c".into(), Some(("Fix the menu".into(), None)));
    records.acts(pane, "c", "Stop", now + 1);
    records.now.set(now + LOOK_AGAIN_USED_MS);
    assert_eq!(
        records.row().title,
        "Fix the menu",
        "looked for again after more was said"
    );
    records.now.set(now + DAY);
    assert_eq!(records.row().title, "Fix the menu");
    assert_eq!(records.looks.get(), 2);

    say_name(&records.root, now, pane, "  Mine ").unwrap();
    assert_eq!(records.row().title, "Mine");
    say_name(&records.root, now, pane, " ").unwrap();
    assert_eq!(records.row().title, "Fix the menu");
    say_name(&records.root, now, pane, "Mine").unwrap();
    // A new conversation in the same pane is another one.
    records.record(pane, serde_json::json!({"conversation_id": "d"}));
    assert_eq!(records.row().title, "");
    assert!(say_name(&records.root, now, Uuid::new_v4(), "x").is_err());
}

#[test]
fn done_and_removed_last_until_the_agent_does_something() {
    let records = Records::new();
    let pane = records.pane("c");
    let now = records.now.get();
    records.acts(pane, "c", "Stop", now);
    say_done(&records.root, now, pane, true).unwrap();
    let row = records.row();
    assert!(
        row.done && row.updated_at_ms == now,
        "its place stays: {row:?}"
    );
    records.acts(pane, "c", "Start", now + 1);
    assert!(!records.row().done, "a new message brings it back");
    say_done(&records.root, now + 2, pane, true).unwrap();
    say_done(&records.root, now + 2, pane, false).unwrap();
    assert!(!records.row().done);

    say_removed(&records.root, now + 2, pane).unwrap();
    assert!(records.rows().is_empty());
    records.acts(pane, "c", "Start", now + 3);
    assert_eq!(records.row().mark, Mark::Working);
}

#[test]
fn a_week_without_use_is_done_unless_the_person_took_it_out() {
    let records = Records::new();
    let pane = records.pane("c");
    let now = records.now.get();
    let old = now - 8 * DAY;
    records.acts(pane, "c", "Stop", old);
    assert!(records.row().done);
    records.write(pane, "activity-seen", &(old - 1).to_string());
    assert!(!records.row().done, "not looked at yet");
    records.write(pane, "activity-seen", &now.to_string());
    say_done(&records.root, now, pane, false).unwrap();
    assert!(!records.row().done);
    records.now.set(now + 7 * DAY);
    assert!(records.row().done, "a week later it goes again");
}

#[test]
fn panes_of_one_conversation_are_one_row_that_keeps_what_was_said() {
    let records = Records::new();
    let now = records.now.get();
    let first = records.pane("c");
    records.acts(first, "c", "Stop", now - 100);
    say_name(&records.root, now, first, "Mine").unwrap();
    say_done(&records.root, now, first, true).unwrap();
    records.record(first, serde_json::json!({"active": false}));
    // Opened again in a new pane, to read.
    let second = records.pane("c");
    let row = records.row();
    assert_eq!(row.key, ConversationKey::Terminal(second), "where it runs");
    assert_eq!(
        (row.title.as_str(), row.done, row.updated_at_ms),
        ("Mine", true, now - 100)
    );
    records.acts(second, "c", "Start", now + 1);
    let row = records.row();
    assert_eq!((row.mark, row.done), (Mark::Working, false));
    // Gone from both, so the other one doesn't take its place.
    say_removed(&records.root, now + 2, second).unwrap();
    assert!(records.rows().is_empty());
}

#[test]
fn an_agent_without_reports_is_placed_by_its_file_and_not_by_a_restart() {
    let records = Records::new();
    let pane = records.pane("c");
    let met = records.row().updated_at_ms;
    std::thread::sleep(Duration::from_millis(20));
    records.record(pane, serde_json::json!({"generation": Uuid::new_v4()}));
    assert_eq!(
        records.row().updated_at_ms,
        met,
        "a restart writes the record again"
    );

    let file = records.root.join("talk.jsonl");
    fs::write(&file, "x").unwrap();
    let used = SystemTime::now() - Duration::from_secs(500);
    fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(used)
        .unwrap();
    let other = records.pane("d");
    records
        .titles
        .borrow_mut()
        .insert("d".into(), Some(("Talk".into(), Some(file))));
    let rows = records.rows();
    let row = rows
        .iter()
        .find(|row| row.key == ConversationKey::Terminal(other))
        .unwrap();
    assert_eq!(row.updated_at_ms, ms(used));
}

#[test]
fn a_title_is_read_from_the_agents_own_file() {
    let home = std::env::temp_dir().join(format!("dragent-titles-{}", Uuid::new_v4()));
    let project = home.join(".claude/projects/-w");
    fs::create_dir_all(&project).unwrap();
    let id = Uuid::new_v4();
    let asked =
        serde_json::json!({"type": "user", "cwd": "/w", "message": {"content": "plant the oak"}});
    fs::write(project.join(format!("{id}.jsonl")), format!("{asked}\n")).unwrap();
    // Another program: the agent's folder is found through its environment.
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "conversations::terminals::tests::title_in_this_home",
            "--exact",
            "--ignored",
            "--nocapture",
        ])
        .env("HOME", &home)
        .env("CLAUDE_CONFIG_DIR", home.join(".claude"))
        .env("DRAGENT_HOME", &home)
        .env("DRAGENT_DEV_HOME", &home)
        .env("DRAGENT_TEST_CONVERSATION", id.to_string())
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(&home);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
#[ignore = "launched by a_title_is_read_from_the_agents_own_file"]
fn title_in_this_home() {
    let Ok(id) = std::env::var("DRAGENT_TEST_CONVERSATION") else {
        return;
    };
    let pane = Uuid::new_v4();
    let record = serde_json::json!({
        "organisation_id": dragent_paths::organisation_id(), "pane_uuid": pane,
        "generation": pane, "provider": "claude", "cwd": "/w", "executable": "claude",
        "resume_options": [], "conversation_id": id, "active": false,
        "workspace_id": "w", "terminal_id": "t",
    });
    let dir = root().join(pane.to_string());
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("session.json"), record.to_string()).unwrap();
    assert_eq!(terminal_conversations()[0].title, "plant the oak");
    rename_terminal(pane, "Oak").unwrap();
    set_terminal_done(pane, true).unwrap();
    let row = &terminal_conversations()[0];
    assert_eq!((row.title.as_str(), row.done), ("Oak", true));
    remove_terminal(pane).unwrap();
    assert!(terminal_conversations().is_empty());
    assert!(
        crate::agent_transcript::claude_conversation_file(&id).is_some(),
        "the agent's own stays"
    );
}

#[test]
fn a_thousand_records_are_read_again_in_no_time() {
    let records = Records::new();
    let settled = SystemTime::now() - Duration::from_secs(60);
    for at in 0..1_000 {
        let (pane, conversation) = (Uuid::new_v4(), format!("c{at}"));
        let dir = records.root.join(pane.to_string());
        fs::create_dir_all(&dir).unwrap();
        // Written plainly: the disk isn't waited for a thousand times.
        let record = serde_json::json!({
            "organisation_id": dragent_paths::organisation_id(), "pane_uuid": pane,
            "generation": pane, "provider": "codex", "cwd": "/w", "executable": "codex",
            "resume_options": [], "conversation_id": conversation, "active": true,
            "workspace_id": "w", "terminal_id": "t",
        });
        let activity = serde_json::json!({"generation": pane, "conversation_id": conversation,
            "event": "Stop", "at_ms": at});
        fs::write(dir.join("session.json"), record.to_string()).unwrap();
        fs::write(dir.join("activity.json"), activity.to_string()).unwrap();
    }
    let started = Instant::now();
    assert_eq!(records.rows().len(), 1_000);
    let first = started.elapsed();
    records.now.set(records.now.get() + 1);
    while records.looks.get() < 1_000 {
        records.rows();
    }
    for entry in fs::read_dir(&records.root).unwrap().flatten() {
        #[cfg(unix)]
        fs::File::open(entry.path())
            .unwrap()
            .set_modified(settled)
            .unwrap();
        #[cfg(not(unix))]
        let _ = (&entry, settled);
    }
    records.rows();
    let started = Instant::now();
    assert_eq!(records.rows().len(), 1_000);
    let again = started.elapsed();
    println!("1,000 records: first {first:?}, again {again:?}");
    assert_eq!(records.looks.get(), 1_000);
    #[cfg(unix)]
    assert!(again < Duration::from_millis(400), "{again:?}");
}
