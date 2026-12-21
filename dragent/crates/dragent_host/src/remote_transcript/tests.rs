use super::*;
use crate::agent_transcript::{read_source, Extent};
use std::process::{Child, Command, Stdio};

struct Machine {
    home: PathBuf,
    copy: PathBuf,
    child: Option<Child>,
}
impl Machine {
    fn new() -> Self {
        let home = std::env::temp_dir().join(format!("dragent-follow-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&home).unwrap();
        Self {
            copy: home.join("copy.db"),
            home,
            child: None,
        }
    }
    /// Run the real script against this pretend home and take in its frames
    /// on a thread, handing every view over.
    fn follow(&mut self, target: &Target) -> std::sync::mpsc::Receiver<View> {
        self.carry_on(target, &None)
    }
    fn carry_on(&mut self, target: &Target, reached: &Reached) -> std::sync::mpsc::Receiver<View> {
        let mut child = Command::new("sh")
            .arg("-c")
            .arg(script(target, reached))
            .env("HOME", &self.home)
            .env_remove("XDG_DATA_HOME")
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CODEX_HOME")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        self.child = Some(child);
        let (send, views) = std::sync::mpsc::channel();
        let (target, copy) = (target.clone(), self.copy.clone());
        std::thread::spawn(move || {
            receive(output, &target, &copy, |view, _| send.send(view).is_ok())
        });
        views
    }
}
impl Drop for Machine {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

fn target(provider: &str, conversation: Option<&str>) -> Target {
    Target {
        provider: provider.into(),
        conversation: conversation.map(str::to_string),
        cwd: "/home/dev/it's app".into(),
        profile: None,
    }
}
fn next(views: &std::sync::mpsc::Receiver<View>) -> View {
    views.recv_timeout(Duration::from_secs(20)).expect("a view")
}
fn texts(view: &View) -> Vec<String> {
    let View::Ready(source) = view else {
        panic!("not ready: {view:?}")
    };
    read_source(source, Extent::Full)
        .unwrap()
        .into_iter()
        .map(|row| row.text)
        .collect()
}
fn said(text: &str) -> String {
    format!("{{\"type\":\"user\",\"message\":{{\"role\":\"user\",\"content\":\"{text}\"}}}}\n")
}
fn add(path: &Path, text: &str) {
    std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
}

#[test]
fn a_file_is_sent_once_then_only_what_is_added() {
    let mut machine = Machine::new();
    let folder = machine.home.join(".claude/projects/-home-dev-it-s-app");
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("abc-1.jsonl");
    add(&file, &said("hello"));
    // Another conversation in the folder is newer, but not this one.
    add(&folder.join("other.jsonl"), &said("not me"));
    let views = machine.follow(&target("claude", Some("abc-1")));
    assert_eq!(texts(&next(&views)), ["hello"]);
    add(&file, &said("and more"));
    assert_eq!(texts(&next(&views)), ["hello", "and more"]);
    // Cut short: sent again from the start.
    std::fs::write(&file, said("new")).unwrap();
    assert_eq!(texts(&next(&views)), ["new"]);
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        std::fs::metadata(&machine.copy)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
}

#[test]
fn a_long_conversation_shows_its_end_first_and_then_all_of_it() {
    let mut machine = Machine::new();
    let folder = machine.home.join(".claude/projects/-home-dev-it-s-app");
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("abc-1.jsonl");
    let mut long = said("the first");
    // Lines no chat shows are never sent.
    long.push_str(&format!(
        "{{\"type\":\"attachment\",\"note\":\"UNSHOWN{}\"}}\n",
        "x".repeat(FIRST as usize)
    ));
    long.push_str(&said("the last"));
    add(&file, &long);
    let views = machine.follow(&target("claude", Some("abc-1")));
    let first = next(&views);
    // Whichever of the two is on disk by now, the end is there.
    assert_eq!(texts(&first).last().unwrap(), "the last");
    assert_eq!(texts(&next(&views)), ["the first", "the last"]);
    assert!(!std::fs::read_to_string(&machine.copy)
        .unwrap()
        .contains("UNSHOWN"));
    // A half-written line waits for its end.
    let line = said("later");
    add(&file, &line[..20]);
    assert!(views.recv_timeout(Duration::from_secs(1)).is_err());
    add(&file, &line[20..]);
    assert_eq!(texts(&next(&views)).last().unwrap(), "later");
}

#[test]
fn a_new_stream_carries_on_where_the_last_one_ended() {
    let mut machine = Machine::new();
    let folder = machine.home.join(".claude/projects/-home-dev-it-s-app");
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("abc-1.jsonl");
    let had = said("had");
    add(&file, &had);
    add(&file, &said("missed"));
    add(&machine.copy, &said("had, as copied"));
    let reached = Some((file.to_string_lossy().into_owned(), had.len() as u64));
    let views = machine.carry_on(&target("claude", Some("abc-1")), &reached);
    assert_eq!(texts(&next(&views)), ["had, as copied", "missed"]);
}

#[test]
fn without_an_id_the_folders_newest_is_followed_once_there_is_one() {
    let mut machine = Machine::new();
    let views = machine.follow(&target("claude", None));
    assert_eq!(next(&views), View::Missing);
    let folder = machine.home.join(".claude/projects/-home-dev-it-s-app");
    std::fs::create_dir_all(&folder).unwrap();
    add(&folder.join("one.jsonl"), &said("first"));
    assert_eq!(texts(&next(&views)), ["first"]);
}

#[test]
fn a_codex_conversation_is_found_by_its_id() {
    let mut machine = Machine::new();
    let day = machine.home.join(".codex/sessions/2026/12/18");
    std::fs::create_dir_all(&day).unwrap();
    add(&day.join("rollout-2026-12-18T10-00-00-id-7.jsonl"), "{}\n");
    assert!(matches!(
        next(&machine.follow(&target("codex", Some("id-7")))),
        View::Ready(_)
    ));
}

#[test]
fn letting_go_ends_the_script_on_the_machine() {
    let mut machine = Machine::new();
    let views = machine.follow(&target("claude", None));
    assert_eq!(next(&views), View::Missing);
    let mut child = machine.child.take().unwrap();
    drop(child.stdin.take());
    child.wait().unwrap();
    // Its worker held the output open until it ended as well.
    assert!(matches!(
        views.recv_timeout(Duration::from_secs(10)),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
    ));
}

#[test]
fn a_database_conversation_is_kept_up_to_date_without_tool_results() {
    use diesel::connection::SimpleConnection;
    let mut machine = Machine::new();
    let folder = machine.home.join(".local/share/opencode");
    std::fs::create_dir_all(&folder).unwrap();
    let mut db =
        diesel::SqliteConnection::establish(&folder.join("opencode.db").to_string_lossy()).unwrap();
    db.batch_execute(
        r#"PRAGMA journal_mode = WAL;
        CREATE TABLE session (id TEXT, parent_id TEXT, directory TEXT, time_updated INTEGER);
        CREATE TABLE message (id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER, time_updated INTEGER, data TEXT);
        CREATE TABLE part (id TEXT PRIMARY KEY, message_id TEXT, session_id TEXT, time_created INTEGER, time_updated INTEGER, data TEXT);
        INSERT INTO session VALUES ('s1', NULL, '/home/dev/it''s app', 5), ('s2', 's1', '/home/dev/it''s app', 9);
        INSERT INTO message VALUES ('m1', 's1', 1, 1, '{"role":"user"}'), ('m2', 's1', 2, 2, '{"role":"assistant"}'), ('x', 's2', 3, 3, '{"role":"user"}');
        INSERT INTO part VALUES ('p1', 'm1', 's1', 1, 1, '{"type":"text","text":"hi"}'),
          ('p2', 'm2', 's1', 2, 2, '{"type":"tool","tool":"bash","state":{"status":"completed","input":{"command":"ls"},"output":"SECRETSIZE"}}'),
          ('p3', 'm2', 's1', 2, 2, '{"type":"text","text":"wor"}');"#,
    )
    .unwrap();
    let views = machine.follow(&target("opencode", None));
    let first = next(&views);
    let words = texts(&first);
    assert_eq!(
        (words.len(), words[0].as_str(), words[2].as_str()),
        (3, "hi", "wor")
    );
    assert!(
        !String::from_utf8_lossy(&std::fs::read(&machine.copy).unwrap()).contains("SECRETSIZE")
    );
    // A part that grew and a new message.
    db.batch_execute(
        r#"BEGIN; UPDATE part SET data = '{"type":"text","text":"working"}', time_updated = 4 WHERE id = 'p3';
        INSERT INTO message VALUES ('m3', 's1', 5, 5, '{"role":"user"}');
        INSERT INTO part VALUES ('p4', 'm3', 's1', 5, 5, '{"type":"text","text":"thanks"}'); COMMIT;"#,
    )
    .unwrap();
    let words = texts(&next(&views));
    assert_eq!(
        (words.len(), words[2].as_str(), words[3].as_str()),
        (4, "working", "thanks")
    );
    // Taken back.
    db.batch_execute(
        "BEGIN; DELETE FROM part WHERE id = 'p4'; DELETE FROM message WHERE id = 'm3'; COMMIT;",
    )
    .unwrap();
    assert_eq!(texts(&next(&views)).len(), 3);
}

#[test]
fn rows_printed_by_the_agents_own_command_are_read_too() {
    let copy = std::env::temp_dir().join(format!("dragent-joined-{}.db", Uuid::new_v4()));
    let rows = r#"[{"session":"s","message":"m","at":1,"data":"{\"role\":\"user\"}","part":"p","body":"{\"type\":\"text\",\"text\":\"hi\"}"},{"session":"s","message":"n","at":2,"data":"{\"role\":\"assistant\"}","part":null,"body":null}]"#;
    let stream = format!("J {}\n{rows}J 2\n[]E\n", rows.len());
    let mut views = Vec::new();
    receive(
        stream.as_bytes(),
        &target("opencode", None),
        &copy,
        |view, _| {
            if matches!(view, View::Ready(_)) {
                assert_eq!(texts(&view), ["hi"]);
            }
            views.push(view);
            true
        },
    )
    .unwrap();
    assert!(matches!(
        views.as_slice(),
        [View::Ready(_), View::Missing, View::Unreadable]
    ));
    remove_copy(&copy);
}

#[test]
fn a_cut_or_broken_stream_is_an_error_and_keeps_the_copy() {
    let copy = std::env::temp_dir().join(format!("dragent-cut-{}.jsonl", Uuid::new_v4()));
    let line = said("kept");
    let stream = format!("F 1 {} 9 /a b\n{line}F 1 999 9 /a b\nshort", line.len());
    assert!(receive(
        stream.as_bytes(),
        &target("claude", Some("a")),
        &copy,
        |_, _| true
    )
    .is_err());
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), line);
    assert!(receive(
        &b"banner text\n"[..],
        &target("claude", None),
        &copy,
        |_, _| true
    )
    .is_err());
    remove_copy(&copy);
}

/// Read-only look at a real machine: `LIVE_SSH_*` say which, and
/// `LIVE_CHATS` is `provider=conversation,…` (empty: newest in the folder).
#[test]
#[ignore = "needs a machine"]
fn live_conversations_arrive() {
    let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    // The organisation whose runtime is already there: none is started.
    dragent_paths::select_organisation(&var("LIVE_SSH_ORG").unwrap());
    let host = serde_json::from_value(serde_json::json!({
        "host": var("LIVE_SSH_HOST").unwrap(),
        "user": var("LIVE_SSH_USER"),
        "port": null,
        "identity_file": var("LIVE_SSH_KEY"),
    }))
    .unwrap();
    let connection = Arc::new(RemoteConnection::connect(host).unwrap());
    for chat in var("LIVE_CHATS").unwrap().split(',') {
        let (provider, id) = chat.split_once('=').unwrap();
        let wanted = Target {
            provider: provider.into(),
            conversation: Some(id.to_string()).filter(|id| !id.is_empty()),
            cwd: var("LIVE_SSH_CWD").unwrap(),
            profile: None,
        };
        let (pane, started) = (Uuid::new_v4(), Instant::now());
        let source = loop {
            match view(pane, &connection, wanted.clone()) {
                View::Ready(source) => break source,
                other => assert!(
                    started.elapsed() < Duration::from_secs(30),
                    "{provider}: {other:?}"
                ),
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let rows = read_source(&source, Extent::Full).unwrap();
        eprintln!("{chat}: {} rows after {:?}", rows.len(), started.elapsed());
        // The machine answers everything else meanwhile.
        let endpoint = connection.endpoint().unwrap();
        for _ in 0..5 {
            let asked = Instant::now();
            assert!(crate::discovery::ping(&endpoint, "probe"));
            eprintln!("  ping {:?}", asked.elapsed());
        }
        eprintln!(
            "  then {} rows",
            read_source(&source, Extent::Full).unwrap().len()
        );
        assert!(!rows.is_empty());
        let follower = followers().remove(&pane).unwrap();
        follower.close();
    }
}
