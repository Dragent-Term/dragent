//! The terminal's agent at work, against a host that only pretends.

use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use dragent_agent::autonomy::TerminalAccess;
use dragent_host::chat::{Access, ChatEvent, ChatRequest, TurnEnd};
use serde_json::json;
use uuid::Uuid;

use super::turn::{choose, tell, tell_now, Note, Reply};
use super::turn_tests::{helper, until, Fake};
use super::suggest::suggest_on;
use super::work::{undo_on, work_on, News};
use super::{Ask, Stop, Told};
use crate::terminal::suggestion::offer::What;
use crate::terminal::suggestion::work::{Undo, Wanted, Work};
use crate::terminal::suggestion::Answer;

struct Rig {
    host: Arc<Fake>,
    stop: Stop,
    heard: Arc<Mutex<Vec<News>>>,
    runs: JoinHandle<()>,
}

impl Rig {
    fn new(access: TerminalAccess, agent: fn(&Fake, Uuid)) -> Self {
        let (host, stop, heard) = (Fake::new(agent), Stop::default(), Arc::new(Mutex::new(Vec::new())));
        let ask = Ask {
            pane: Uuid::from_u128(5),
            folder: "/nowhere/project".into(),
            words: None,
            failures: Vec::new(),
            images: Vec::new(),
            files: Vec::new(),
            bare: false,
            anew: true,
            jobs: Vec::new(),
            leads: false,
        };
        let (on, held, said) = (host.clone(), stop.clone(), heard.clone());
        let helper = super::Helper { access: Access::Ask, ..helper("claude") };
        let runs = std::thread::spawn(move || {
            let tell = Arc::new(move |news| said.lock().unwrap().push(news));
            work_on(on, helper, access, ask, Told::default(), &held, tell);
        });
        Self { host, stop, heard, runs }
    }

    fn work(&self) -> Work {
        let heard = self.heard.lock().unwrap();
        let last = heard.iter().rev().find_map(|news| match news {
            News::At(work) => Some(work.clone()),
            _ => None,
        });
        last.unwrap_or_default()
    }

    fn answers(&self) -> Vec<Result<Answer, String>> {
        let heard = self.heard.lock().unwrap();
        heard.iter().filter_map(|news| if let News::Over(over) = news { Some(over.clone()) } else { None }).collect()
    }

    fn waiting(&self) -> Vec<String> {
        let heard = self.heard.lock().unwrap();
        let last = heard.iter().rev().find_map(|news| match news {
            News::Stands(chat) => Some(chat.waiting.iter().map(|waiting| waiting.text.clone()).collect()),
            _ => None,
        });
        last.unwrap_or_default()
    }

    fn took(&self) -> Vec<String> {
        let heard = self.heard.lock().unwrap();
        heard.iter().filter_map(|news| if let News::TookUp { words, .. } = news { Some(words.clone()) } else { None }).collect()
    }

    fn gave_back(&self) -> Vec<String> {
        let heard = self.heard.lock().unwrap();
        let back = heard.iter().filter_map(|news| if let News::GaveBack(back) = news { Some(back) } else { None });
        back.flatten().map(|waiting| waiting.text.clone()).collect()
    }

    fn end(self) -> (Work, Vec<Result<Answer, String>>, Arc<Fake>) {
        until(|| self.runs.is_finished());
        (self.work(), self.answers(), self.host.clone())
    }
}

fn step(host: &Fake, id: &str, kind: &str, what: &str, status: &str) {
    let mut tool = json!({ "id": id, "title": what, "kind": kind, "status": status });
    match kind {
        "execute" => tool["input"] = json!({ "command": what }),
        "edit" => {
            tool["files"] = json!([what]);
            tool["changes"] = json!([{ "path": what, "diff": "@@ -1 +1 @@\n-nme\n+name\n" }]);
        }
        _ => {}
    }
    host.say(ChatEvent::Tool(serde_json::from_value(tool).unwrap()));
}

fn text(host: &Fake, words: &str) {
    host.say(ChatEvent::Text { reply: words.into(), text: words.into() });
}

fn ends(host: &Fake) {
    host.say(ChatEvent::TurnEnded { end: TurnEnd::Finished });
}

fn asks_to_run(host: &Fake, id: &str, command: &str) {
    let question = json!({
        "id": id,
        "tool": { "id": format!("tool-{id}"), "title": command, "kind": "execute", "status": "waiting", "input": { "command": command } },
        "choices": [
            { "id": "yes", "name": "Allow", "kind": "allow_once" },
            { "id": "always", "name": "Always", "kind": "allow_always" },
            { "id": "no", "name": "Deny", "kind": "reject_once" },
        ],
    });
    host.say(ChatEvent::Asked(serde_json::from_value(question).unwrap()));
}

fn allowed(host: &Fake, id: &str) -> usize {
    host.count(|request| matches!(request, ChatRequest::Answer { question, choice, .. } if question == id && choice == "yes"))
}

#[test]
fn it_fixes_checks_and_says_so() {
    let rig = Rig::new(TerminalAccess::Full, |host, _| {
        text(host, "Let me look.");
        step(host, "works-1", "edit", "/nowhere/project/a.py", "done");
        step(host, "works-2", "execute", "python3 a.py", "done");
        text(host, "Fixed the name.\n\nIt was misspelled.");
        // A last tidy-up without a word after it.
        step(host, "works-3", "other", "Update the list", "done");
        ends(host);
    });
    let (work, answers, host) = rig.end();
    let [Ok(answer)] = &answers[..] else { panic!("{answers:?}") };
    assert_eq!((answer.offer.title.as_str(), &answer.offer.what), ("Fixed the name", &What::Words));
    let said: Vec<_> = work.said.iter().map(|said| (said.after, said.text.as_str())).collect();
    assert_eq!(said, [(0, "Let me look."), (2, "Fixed the name.\n\nIt was misspelled.")]);
    assert_eq!(work.edited[0].name, "a.py");
    assert_eq!(work.checked(), Some(("python3 a.py", true)));
    assert_eq!((work.undo, work.busy), (Undo::Can, false));
    assert_eq!(host.sends(), 1);
    assert!(host.sent().contains("run the failed command again"));
    let (chat, from) = work.at.unwrap();
    assert_eq!(undo_on(host.as_ref(), chat, from), Ok(1), "one was changed since");
    assert_eq!(host.count(|request| matches!(request, ChatRequest::Undo { .. })), 1);
}

#[test]
fn it_is_asked_once_more_when_it_ends_without_a_word() {
    let rig = Rig::new(TerminalAccess::Full, |host, _| {
        match host.sends() {
            1 => step(host, "works-1", "edit", "/nowhere/project/a.py", "done"),
            _ => text(host, "Fixed the name."),
        }
        ends(host);
    });
    let (work, answers, host) = rig.end();
    assert_eq!(host.sends(), 2);
    assert!(matches!(&answers[..], [Ok(answer)] if answer.offer.title == "Fixed the name"), "{answers:?}");
    assert_eq!(work.edited.len(), 1);
    // Never a word: what it did is still told.
    let rig = Rig::new(TerminalAccess::Full, |host, _| {
        step(host, "works-1", "edit", "/nowhere/project/a.py", "done");
        ends(host);
    });
    let (_, answers, _) = rig.end();
    assert!(matches!(&answers[..], [Ok(answer)] if answer.offer.title.contains("a.py")), "{answers:?}");
}

#[test]
fn only_what_is_risky_is_asked_and_the_rest_goes_on() {
    let rig = Rig::new(TerminalAccess::Risky, |host, _| {
        asks_to_run(host, "q1", "npm test");
        asks_to_run(host, "q2", "git push");
        asks_to_run(host, "q3", "rm -rf build");
    });
    until(|| rig.work().wants.len() == 2 && allowed(&rig.host, "q1") == 1);
    let wants = rig.work().wants;
    assert_eq!(wants[0].what, Wanted::Run { command: "git push".into(), always: None });
    assert_eq!(allowed(&rig.host, "q2") + allowed(&rig.host, "q3"), 0);
    // Allowed by the person, and everything after it.
    let task = rig.stop.task().unwrap();
    choose(&task, "q2", Reply::Choice("yes".into()));
    until(|| allowed(&rig.host, "q2") == 1);
    rig.stop.allow_all();
    asks_to_run(&rig.host, "q4", "rm -rf dist");
    until(|| allowed(&rig.host, "q4") == 1);
    text(&rig.host, "Done.");
    ends(&rig.host);
    let (work, answers, _) = rig.end();
    assert!(work.wants.is_empty() && answers.len() == 1);
}

#[test]
fn a_file_is_changed_unasked_and_deleted_only_when_allowed() {
    fn asks_to_change(host: &Fake, id: &str, file: &str, diff: &str) {
        let question = json!({
            "id": id,
            "tool": {
                "id": format!("tool-{id}"), "title": file, "kind": "edit", "status": "waiting", "files": [file],
                "changes": [{ "path": file, "diff": diff }],
            },
            "choices": [
                { "id": "yes", "name": "Allow", "kind": "allow_once" },
                { "id": "no", "name": "Deny", "kind": "reject_once" },
            ],
        });
        host.say(ChatEvent::Asked(serde_json::from_value(question).unwrap()));
    }
    let rig = Rig::new(TerminalAccess::Risky, |host, _| {
        asks_to_change(host, "q1", "/nowhere/project/a.py", "@@ -1 +1 @@\n-nme\n+name\n");
        asks_to_change(host, "q2", "/nowhere/project/old.txt", "+++ /dev/null\n@@ -1,1 +0,0 @@\n-x\n");
        asks_to_change(host, "q3", "/nowhere/other/a.py", "@@ -1 +1 @@\n-nme\n+name\n");
    });
    until(|| rig.work().wants.len() == 2 && allowed(&rig.host, "q1") == 1);
    assert_eq!(allowed(&rig.host, "q2") + allowed(&rig.host, "q3"), 0);
    rig.stop.now();
    rig.end();
}

#[test]
fn asked_first_it_waits_for_each() {
    let rig = Rig::new(TerminalAccess::Ask, |host, _| asks_to_run(host, "q1", "npm install left-pad"));
    until(|| rig.work().wants.len() == 1);
    assert_eq!(
        rig.work().wants[0].what,
        Wanted::Run { command: "npm install left-pad".into(), always: Some("npm install".into()) }
    );
    rig.stop.now();
    let (_, answers, host) = rig.end();
    assert!(answers.is_empty(), "stopped by the person");
    until(|| host.count(|request| matches!(request, ChatRequest::Stop { .. })) == 1);
}

#[test]
fn what_is_said_meanwhile_is_part_of_it() {
    let rig = Rig::new(TerminalAccess::Full, |host, _| match host.sends() {
        1 => host.say(ChatEvent::TurnStarted),
        // Taken up in a turn of its own.
        _ => {
            text(host, "Used pnpm.");
            ends(host);
        }
    });
    until(|| rig.work().busy);
    assert!(tell(&rig.stop, &note("use pnpm", true)));
    until(|| rig.took() == ["use pnpm"]);
    let (_, answers, host) = rig.end();
    assert!(matches!(&answers[..], [Ok(answer)] if answer.offer.title == "Used pnpm"), "{answers:?}");
    assert_eq!(host.count(|request| matches!(request, ChatRequest::Send { steer: true, .. })), 1);
}

#[test]
fn work_left_running_is_followed_to_its_end() {
    fn job(host: &Fake, state: &str) {
        let job = json!({
            "id": "j1", "call": null, "kind": "command", "title": "npm run build", "doing": null, "role": null, "model": null,
            "tokens": 0, "steps": 0, "background": true, "state": state, "started_ms": 0, "ended_ms": null, "summary": null,
        });
        host.say(ChatEvent::Job(serde_json::from_value(job).unwrap()));
    }
    let rig = Rig::new(TerminalAccess::Full, |host, _| {
        job(host, "running");
        text(host, "The build runs.");
        ends(host);
    });
    until(|| rig.answers().len() == 1);
    assert_eq!(rig.work().jobs[0].title, "npm run build");
    job(&rig.host, "done");
    rig.host.say_in(2, ChatEvent::TurnStarted);
    until(|| rig.work().busy);
    rig.host.say_in(2, ChatEvent::Text { reply: "2".into(), text: "The build works.".into() });
    rig.host.say_in(2, ChatEvent::TurnEnded { end: TurnEnd::Finished });
    let (work, answers, _) = rig.end();
    assert!(work.jobs.is_empty());
    assert!(matches!(&answers[..], [Ok(_), Ok(last)] if last.offer.title == "The build works"), "{answers:?}");
    // Left alone, it isn't stopped.
    let rig = Rig::new(TerminalAccess::Full, |host, _| {
        job(host, "running");
        text(host, "The server runs.");
        ends(host);
    });
    until(|| rig.answers().len() == 1);
    rig.stop.leave();
    let (_, _, host) = rig.end();
    assert_eq!(host.count(|request| matches!(request, ChatRequest::Stop { .. })), 0);
}

#[test]
fn a_team_keeps_it_listening_and_its_own_workspace_is_open_to_it() {
    let rig = Rig::new(TerminalAccess::AcceptEdits, |host, _| {
        let made = std::env::temp_dir().join("dragent-made-by-the-agent");
        step(host, "s1", "execute", "dragent workspaces create --json", "running");
        let said = serde_json::json!({ "ok": true, "workspace": made, "title": "Login" }).to_string();
        let done = json!({ "type": "tool_update", "id": "s1", "status": "done", "output": said });
        host.say(serde_json::from_value(done).unwrap());
        let file = made.join("a.js").display().to_string();
        let question = json!({
            "id": "q1",
            "tool": { "id": "works-9", "title": file, "kind": "edit", "status": "waiting", "files": [file],
                "changes": [{ "path": file, "diff": "@@ -1 +1 @@\n-a\n+b\n" }] },
            "choices": [{ "id": "yes", "name": "Allow", "kind": "allow_once" }, { "id": "no", "name": "Deny", "kind": "reject_once" }],
        });
        host.say(ChatEvent::Asked(serde_json::from_value(question).unwrap()));
        step(host, "s2", "other", "mcp__dragent__team_create", "done");
        text(host, "They are at it.");
        ends(host);
    });
    until(|| allowed(&rig.host, "q1") == 1 && rig.answers().len() == 1);
    assert_eq!(rig.work().made[0].name, "Login");
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(!rig.runs.is_finished(), "news of the team comes in turns of their own");
    rig.stop.team_works(false);
    rig.host.say(ChatEvent::TurnStarted);
    text(&rig.host, "All of it is in your folder.");
    ends(&rig.host);
    let (_, answers, _) = rig.end();
    assert_eq!(answers.last().unwrap().as_ref().unwrap().offer.title, "All of it is in your folder");
}

fn note(words: &str, steer: bool) -> Note {
    Note { id: Uuid::new_v4(), words: words.into(), files: Vec::new(), steer }
}

/// Works on the first message until it is told to go on.
fn holding() -> Rig {
    let rig = Rig::new(TerminalAccess::Full, |host, _| match host.sends() {
        1 => {
            host.holds.store(true, std::sync::atomic::Ordering::SeqCst);
            host.say(ChatEvent::TurnStarted);
        }
        _ => {
            text(host, "Did that too.");
            ends(host);
        }
    });
    until(|| rig.work().busy);
    rig
}

fn first_ends(host: &Fake) {
    host.say_in(1, ChatEvent::Text { reply: "1".into(), text: "Did it.".into() });
    host.say_in(1, ChatEvent::TurnEnded { end: TurnEnd::Finished });
}

#[test]
fn a_message_with_a_file_waits_and_is_taken_up_with_it() {
    let rig = holding();
    let file = Note { files: vec!["/tmp/shot.png".into()], ..note("like this", true) };
    assert!(tell(&rig.stop, &file));
    until(|| rig.waiting() == ["like this"]);
    first_ends(&rig.host);
    until(|| rig.answers().len() == 1);
    assert!(rig.took().is_empty(), "not yet");
    rig.host.take_up();
    until(|| rig.runs.is_finished());
    assert_eq!(rig.took(), ["like this"]);
    assert!(rig.host.asked().iter().any(|request| matches!(request, ChatRequest::Send { files, .. } if *files == file.files)));
    let (_, answers, _) = rig.end();
    assert!(matches!(&answers[..], [_, Ok(answer)] if answer.offer.title == "Did that too"), "{answers:?}");
}

#[test]
fn it_is_over_once_the_last_message_that_waits_is_taken_out() {
    let rig = holding();
    let later = note("and then this", false);
    assert!(tell(&rig.stop, &later));
    until(|| rig.waiting().len() == 1);
    first_ends(&rig.host);
    until(|| rig.answers().len() == 1);
    assert!(!rig.runs.is_finished(), "it still has something to do");
    let chat = rig.work().at.unwrap().0;
    crate::chat::tab::link::Host::chat(rig.host.as_ref(), ChatRequest::RemoveWaiting { chat, id: later.id }).unwrap();
    rig.end();
}

#[test]
fn what_waits_can_be_sent_into_the_work() {
    let rig = holding();
    assert!(tell(&rig.stop, &note("look at a.py", false)));
    until(|| rig.waiting().len() == 1);
    let chat = rig.host.chats.lock().unwrap()[0].clone();
    assert!(tell_now(&rig.stop, chat.id, chat.waiting[0].clone()));
    until(|| rig.took() == ["look at a.py"]);
    assert!(rig.waiting().is_empty());
    rig.end();
}

#[test]
fn stopped_what_waits_is_the_persons_again() {
    let rig = holding();
    assert!(tell(&rig.stop, &note("and then this", false)));
    until(|| rig.waiting().len() == 1);
    rig.stop.now();
    until(|| rig.runs.is_finished());
    assert_eq!(rig.gave_back(), ["and then this"]);
    assert!(rig.host.chats.lock().unwrap()[0].waiting.is_empty());
    assert!(!tell(&rig.stop, &note("too late", true)));
}

#[test]
fn files_and_folders_reach_it_and_one_that_is_gone_is_named() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("notes.txt");
    std::fs::write(&file, "hello").unwrap();
    let ask = |files: Vec<std::path::PathBuf>| Ask {
        pane: Uuid::from_u128(5),
        folder: folder.path().into(),
        words: Some(String::new()),
        failures: Vec::new(),
        images: Vec::new(),
        files,
        bare: false,
        anew: true,
        jobs: Vec::new(),
        leads: false,
    };
    let go = |files| {
        let host = Fake::new(|host, _| {
            text(host, "A note.");
            ends(host);
        });
        let alone = super::Helper { access: Access::Plan, alone: true, folder: folder.path().into(), ..helper("claude") };
        let tell: super::work::Tell = Arc::new(|_| ());
        let found = suggest_on(host.clone(), alone, ask(files), Told::default(), &Stop::default(), &tell);
        (host, found)
    };
    let given = vec![file.clone(), folder.path().to_path_buf()];
    let (host, found) = go(given.clone());
    assert_eq!(found.unwrap().offer.title, "A note");
    assert!(host.asked().iter().any(|request| matches!(request, ChatRequest::Send { files, .. } if *files == given)));
    assert!(host.sent().starts_with("Look at what I attached"));
    let (_, lost) = go(vec![folder.path().join("gone.png")]);
    assert!(lost.unwrap_err().contains("gone.png"));
}

#[test]
fn quoted_words_lose_their_secrets_first() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join(".env"), "SHOP_PASSWORD=horse-battery\n").unwrap();
    let quoted = super::masked("logged in with horse-battery, key sk-abcdefghijklmnopqrstuv", folder.path());
    assert!(!quoted.contains("horse-battery") && !quoted.contains("sk-abc"), "{quoted}");
    assert!(quoted.contains("[hidden "));
}
