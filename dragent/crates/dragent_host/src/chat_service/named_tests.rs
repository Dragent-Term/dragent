//! What a chat is called, with an agent that answers what it is told to.

use std::path::Path;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dragent_acp::{ChatDriver, Event, RpcError, Session, SessionOptions, SetVia, StopReason, Update};
use uuid::Uuid;

use super::agent::{Launch, StartAgent, StartError};
use super::fake::FakeAgents;
use super::live::aside::{ask, Aside};
use super::live::LiveChat;
use crate::chat::{Access, NewChat, Waiting};

/// Chats run on the scripted agent; asked aside, it gives the next answer.
#[derive(Default)]
struct Namer {
    answers: Mutex<Vec<&'static str>>,
    asked: Arc<Mutex<Vec<String>>>,
    launched: Mutex<Vec<Launch>>,
    /// An answer takes until this is let go.
    held: Mutex<()>,
}

impl StartAgent for Namer {
    fn check(&self, launch: &Launch) -> Result<(), StartError> {
        FakeAgents.check(launch)
    }

    fn start(&self, launch: &Launch) -> Result<Arc<dyn ChatDriver>, StartError> {
        FakeAgents.start(launch)
    }

    fn start_alone(&self, launch: &Launch) -> Result<Arc<dyn ChatDriver>, StartError> {
        self.launched.lock().unwrap().push(launch.clone());
        drop(self.held.lock().unwrap());
        let mut answers = self.answers.lock().unwrap();
        if answers.is_empty() {
            return Err(StartError::Other("It has no answer.".into()));
        }
        let (events, taken) = channel();
        let answer = answers.remove(0);
        Ok(Arc::new(Once { answer, asked: self.asked.clone(), events, taken: Mutex::new(Some(taken)) }))
    }
}

struct Once {
    answer: &'static str,
    asked: Arc<Mutex<Vec<String>>>,
    events: Sender<Event>,
    taken: Mutex<Option<Receiver<Event>>>,
}

impl ChatDriver for Once {
    fn take_events(&self) -> Option<Receiver<Event>> {
        self.taken.lock().unwrap().take()
    }
    fn open(&self, _: &Path, _: Option<&str>) -> Result<Session, RpcError> {
        Ok(Session { id: "aside".into(), options: SessionOptions::default() })
    }
    fn replays_history(&self) -> bool {
        false
    }
    fn prompt(&self, _: &str, _: &str) -> Result<StopReason, RpcError> {
        Ok(StopReason::EndTurn)
    }
    fn send(&self, session: &str, turn: u64, text: &str, _: &[std::path::PathBuf]) -> Result<(), RpcError> {
        self.asked.lock().unwrap().push(text.into());
        for text in ["Let me think. ", self.answer] {
            let update = match text == self.answer {
                true => Update::ToolCall(Default::default()),
                false => Update::Other(String::new()),
            };
            let _ = self.events.send(Event::Update { session_id: session.into(), update });
            let update = Update::AgentText { message_id: None, text: text.into() };
            let _ = self.events.send(Event::Update { session_id: session.into(), update });
        }
        let _ = self.events.send(Event::TurnEnded { session_id: session.into(), turn, result: Ok(StopReason::EndTurn) });
        Ok(())
    }
    fn cancel(&self, _: &str) -> Result<(), RpcError> {
        Ok(())
    }
    fn set_option(&self, _: &str, _: &SetVia, _: &str) -> Result<Option<SessionOptions>, RpcError> {
        Ok(None)
    }
    fn answer_permission(&self, _: &serde_json::Value, _: Option<&str>) -> Result<(), RpcError> {
        Ok(())
    }
    fn shutdown(&self) {}
    fn error_output(&self) -> Option<String> {
        None
    }
}

struct Rig {
    base: std::path::PathBuf,
    namer: Arc<Namer>,
    chat: Arc<LiveChat>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.chat.shut_down();
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn rig(answers: &[&'static str]) -> Rig {
    let base = std::env::temp_dir().join(format!("dragent-named-{}", Uuid::new_v4()));
    let folder = base.join("shop");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(".env"), "SHOP_PASSWORD=blue-horse-12\n").unwrap();
    let namer = Arc::new(Namer { answers: Mutex::new(answers.to_vec()), ..Namer::default() });
    let new = NewChat {
        workspace: None,
        folder,
        agent: "claude".into(),
        account: "system".into(),
        model: None,
        effort: None,
        access: Access::Full,
        fast: false,
        ultracode: false,
        in_terminal: None,
        secrets_closed: false,
    };
    let chat = LiveChat::create(&base.join("chats"), new, namer.clone()).unwrap();
    Rig { base, namer, chat }
}

impl Rig {
    fn say(&self, text: &str) {
        let message = Waiting { id: Uuid::new_v4(), text: text.into(), files: vec![], from: None };
        self.chat.send(message, false).unwrap();
    }

    fn until(&self, what: &str, done: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < end, "never: {what}; it is called {:?}", self.chat.chat().title);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn asked(&self) -> usize {
        self.namer.asked.lock().unwrap().len()
    }

    fn quiet(&self) {
        self.until("quiet", || self.chat.is_quiet());
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_chat_is_named_once_it_says_what_it_is_about() {
    let rig = rig(&[r#"{"unclear": true}"#, r#"{"unclear": false, "title": "Fix invoice totals"}"#]);
    rig.say("hey");
    rig.quiet();
    assert_eq!((rig.chat.chat().title.as_str(), rig.asked()), ("hey", 0), "a greeting costs nothing");
    rig.say("fix this");
    rig.until("asked", || rig.asked() == 1);
    rig.quiet();
    assert_eq!(rig.chat.chat().title, "hey");
    rig.say("the totals are wrong, blue-horse-12 is the password");
    rig.until("named", || rig.chat.chat().title == "Fix invoice totals");
    assert!(!rig.chat.chat().more.unnamed);
    let asked = rig.namer.asked.lock().unwrap().clone();
    assert!(asked[1].contains("the totals are wrong") && asked[1].contains("fix this") && asked[1].contains("\"shop\""));
    assert!(!asked[1].contains("blue-horse-12"), "a password is told to nobody");
    rig.say("and another thing");
    rig.quiet();
    assert_eq!(rig.asked(), 2, "named once");
    let launched = rig.namer.launched.lock().unwrap().clone();
    assert!(launched.iter().all(|launch| launch.closed.files && launch.closed.logins && launch.access == Access::Plan));
    assert!(launched.iter().all(|launch| !launch.folder.starts_with(&rig.base) && launch.model.as_deref() == Some("haiku")));
}

/// What is said while it looks for a name is looked at next, and only once.
#[test]
fn what_is_said_during_a_try_counts_too() {
    let rig = rig(&[r#"{"unclear": true}"#, r#"{"unclear": false, "title": "Fix invoice totals"}"#]);
    let held = rig.namer.held.lock().unwrap();
    rig.say("fix this");
    rig.until("a try", || rig.namer.launched.lock().unwrap().len() == 1);
    rig.quiet();
    rig.say("the totals are wrong");
    rig.quiet();
    drop(held);
    rig.until("named", || rig.chat.chat().title == "Fix invoice totals");
    rig.quiet();
    assert_eq!(rig.asked(), 2);
}

#[test]
fn a_name_the_person_gave_stays() {
    let rig = rig(&[r#"{"title": "Something else"}"#]);
    rig.say("hey");
    rig.chat.rename("Mine".into());
    rig.say("fix the totals");
    rig.quiet();
    assert_eq!((rig.chat.chat().title.as_str(), rig.asked()), ("Mine", 0));
    // Asked for, it is named anew.
    rig.chat.name_again().unwrap();
    assert_eq!(rig.chat.chat().title, "Something else");
    assert!(rig.namer.asked.lock().unwrap()[0].contains("\"Mine\""));
    // Nothing answers now: it says so, and the title stays.
    assert!(rig.chat.name_again().is_err());
    assert_eq!(rig.chat.chat().title, "Something else");
}

#[test]
fn an_answer_is_the_last_thing_it_said() {
    let namer = Namer { answers: Mutex::new(vec!["feat: add totals"]), ..Namer::default() };
    let aside = Aside::quick("codex", "system", Some("big".into()), "Write it".into());
    assert_eq!((aside.model.as_deref(), aside.effort.as_deref()), (Some("big"), Some("low")));
    assert_eq!(ask(&namer, &aside).as_deref(), Ok("feat: add totals"));
    assert_eq!(ask(&namer, &aside), Err("It has no answer.".into()));
}
