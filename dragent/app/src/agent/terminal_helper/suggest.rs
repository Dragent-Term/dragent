//! Asking the terminal's agent for a suggestion: it may only look, and what
//! it says becomes a card with a command or a change to accept.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use dragent_agent::attachments::MessageAttachment;
use dragent_agent::pipeline::{AgentEventKind, PipelineEvent};
use dragent_agent::runtime::{StreamLaunchRequest, StreamSender};
use dragent_agent::types::SessionMessage;
use dragent_host::chat::{Chat, ChatEvent, Entry, Question, Waiting};
use uuid::Uuid;

use super::turn::{cancel, launch_watched, project_of, Reply, Watch};
use super::work::{News, Tell};
use super::{Failure, Helper, Told};
use crate::agent::pipeline::stream::keepalive_event;
use crate::chat::tab::link::{host_of, Host};
use crate::terminal::suggestion::change::prepare;
use crate::terminal::suggestion::offer::{read, Offer, What, FORM};
use crate::terminal::suggestion::work::Background;
use crate::terminal::suggestion::Answer;

/// What a terminal tab asks.
#[derive(Clone, Debug)]
pub(crate) struct Ask {
    pub pane: Uuid,
    /// Where the terminal is.
    pub folder: PathBuf,
    /// The person's own; `None`: what went wrong with `failures`.
    pub words: Option<String>,
    pub failures: Vec<Failure>,
    pub images: Vec<MessageAttachment>,
    /// What goes with the words: files and folders.
    pub files: Vec<PathBuf>,
    /// The words are a command of the agent's own, and go as they are.
    pub bare: bool,
    /// Nothing said before in this tab matters.
    pub anew: bool,
    /// What still runs of what it did before.
    pub jobs: Vec<Background>,
    /// It leads a team already.
    pub leads: bool,
}

/// Stops an ask, whenever.
#[derive(Clone, Default)]
pub(crate) struct Stop(Arc<Reins>);

#[derive(Default)]
struct Reins {
    stopped: AtomicBool,
    task: Mutex<Option<String>>,
    /// The person allowed everything until it is done.
    all: AtomicBool,
    /// The team it leads is at work no more.
    team_over: AtomicBool,
    /// Its chat, and the message that began this.
    at: Mutex<Option<(Uuid, Uuid)>>,
    /// Nothing more comes of the ask.
    over: AtomicBool,
}

impl Ask {
    pub(super) fn attached(&self) -> Vec<MessageAttachment> {
        let files = self.files.iter().map(|path| MessageAttachment {
            name: path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned()),
            media_type: String::new(),
            data_b64: String::new(),
            source_path: Some(path.clone()),
        });
        self.images.iter().cloned().chain(files).collect()
    }

    /// The words, or `otherwise`, and how to answer them.
    pub(super) fn query(&self, otherwise: &str, how: &str) -> String {
        let words = self.words.as_deref().filter(|words| !words.trim().is_empty());
        match words {
            Some(words) if self.bare => words.to_string(),
            Some(words) => format!("{words}\n\n{how}"),
            None if self.files.is_empty() && self.images.is_empty() => format!("{otherwise}\n\n{how}"),
            None => format!("Look at what I attached.\n\n{how}"),
        }
    }
}

impl Stop {
    pub(super) fn is_set(&self) -> bool {
        self.0.stopped.load(Ordering::SeqCst)
    }

    /// Doesn't wait: this is called from the screen.
    pub fn now(&self) {
        self.0.stopped.store(true, Ordering::SeqCst);
        if let Some(task) = self.held().as_deref() {
            cancel(task);
        }
    }

    /// Nothing more is heard of it; what still runs goes on.
    pub fn leave(&self) {
        if let Some(task) = self.held().as_deref() {
            super::turn::leave(task);
        }
    }

    pub fn allow_all(&self) {
        self.0.all.store(true, Ordering::SeqCst);
    }

    pub fn allows_all(&self) -> bool {
        self.0.all.load(Ordering::SeqCst)
    }

    /// Whether a team it leads is at work: its agent is heard until then.
    pub fn team_works(&self, works: bool) {
        self.0.team_over.store(!works, Ordering::SeqCst);
    }

    pub(super) fn is_team_over(&self) -> bool {
        self.0.team_over.load(Ordering::SeqCst)
    }

    /// Its chat, and the message that began this, once it was sent.
    pub fn at(&self) -> Option<(Uuid, Uuid)> {
        *self.0.at.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Nothing more comes of the ask: what is written now is for the next.
    pub fn finish(&self) {
        self.0.over.store(true, Ordering::SeqCst);
    }

    pub fn is_over(&self) -> bool {
        self.0.over.load(Ordering::SeqCst)
    }

    /// The turn it steers.
    pub fn task(&self) -> Option<String> {
        self.held().clone()
    }

    fn held(&self) -> std::sync::MutexGuard<'_, Option<String>> {
        self.0.task.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn began(&self, task: String) {
        *self.held() = Some(task.clone());
        if self.is_set() {
            cancel(&task);
        }
    }
}

/// Waits for the agent: background threads only.
/// `tell` hears its words as they come, and what waits for it.
pub(crate) fn suggest(ask: Ask, stop: &Stop, tell: impl Fn(News) + Send + Sync + 'static) -> Result<Answer, String> {
    let helper = super::of(ask.pane, &ask.folder, true)?;
    let told = super::told(&ask.failures);
    suggest_on(host_of(&ask.folder), helper, ask, told, stop, &(Arc::new(tell) as Tell))
}

/// Hears of what the person writes while it looks, and keeps where this
/// stands in its chat, to be gone back to.
struct Listener {
    tell: Tell,
    own: Vec<Uuid>,
    stop: Stop,
    /// Where its words go too: what is said there is heard in its turn.
    tx: StreamSender,
}

/// Among its words: it wanted what it may not have.
const REFUSED: &str = "__refused__";

impl Watch for Listener {
    fn began(&mut self, chat: &Chat, message: Uuid) {
        self.stop.0.at.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert((chat.id, message));
        self.own.push(message);
    }

    fn heard(&mut self, entry: &Entry) {
        if let Some(news) = taken_up(entry, &self.own) {
            (self.tell)(news);
        }
    }

    fn stands(&mut self, chat: &Chat) {
        (self.tell)(stands(chat, &self.own));
    }

    fn gave_back(&mut self, waiting: Vec<Waiting>) {
        (self.tell)(News::GaveBack(waiting));
    }

    fn asked(&mut self, _: &Question) -> Option<Reply> {
        None
    }

    fn turned_down(&mut self) {
        // Whoever stopped listening needs no answer.
        let _ = self.tx.send(Ok(PipelineEvent { error: Some(REFUSED.into()), ..keepalive_event() }));
    }

    fn stays(&self) -> bool {
        false
    }
}

/// The ask itself is on its way, not waiting.
pub(super) fn stands(chat: &Chat, own: &[Uuid]) -> News {
    let mut chat = chat.clone();
    chat.waiting.retain(|waiting| !own.contains(&waiting.id));
    News::Stands(Box::new(chat))
}

/// `entry` when it is a message of the person's that came later than `own`.
pub(super) fn taken_up(entry: &Entry, own: &[Uuid]) -> Option<News> {
    match &entry.event {
        ChatEvent::You { id, text, files, .. } if !own.contains(id) => {
            Some(News::TookUp { words: text.clone(), files: files.clone() })
        }
        _ => None,
    }
}

pub(super) fn suggest_on(
    host: Arc<dyn Host>,
    mut helper: Helper,
    ask: Ask,
    told: Told,
    stop: &Stop,
    tell: &Tell,
) -> Result<Answer, String> {
    const FAILED: &str = "This command failed in my terminal. Why, and what puts it right?";
    const AGAIN: &str = "You can't run that here, and I got no answer. Don't run anything: say it with what you know already, \
or look at files with your own tools for that. Answer now, in the same form.";
    helper.anew = ask.anew;
    let hidden = told.hidden;
    let query = ask.query(FAILED, FORM);
    let first = say(&host, &helper, query, &ask.attached(), &told, stop, tell, true)?;
    helper.anew = false;
    let nothing = || said_nothing(helper.name());
    let mut offer = match first {
        Some(offer) => offer,
        // Many give up once something is turned down.
        None => say(&host, &helper, AGAIN.to_string(), &[], &Told::default(), stop, tell, true)?.ok_or_else(nothing)?,
    };
    let top = project_of(&ask.folder);
    let mut changes = Vec::new();
    if let What::Edit(edits) = &offer.what {
        match prepare(&ask.folder, &top, edits) {
            Ok(fits) => changes = fits,
            Err(why) => {
                // It can look again and get it right.
                let query = format!("That change can't be made: {why}\nLook at the file and answer again, in the same form.");
                offer = say(&host, &helper, query, &[], &Told::default(), stop, tell, false)?.ok_or_else(nothing)?;
                if let What::Edit(edits) = &offer.what {
                    changes = prepare(&ask.folder, &top, edits)?;
                }
            }
        }
    }
    Ok(Answer { offer, changes, hidden })
}

pub(super) fn message(query: String, images: &[MessageAttachment], told: &Told) -> StreamLaunchRequest {
    StreamLaunchRequest {
        model_name: String::new(),
        system: told.packed(),
        query,
        history: vec![SessionMessage { role: "user".into(), content: String::new(), attachments: images.to_vec() }],
        mode: String::new(),
        allowed_tools: None,
        run_id: None,
        mcp_loaded_tools: Vec::new(),
        resume: None,
    }
}

/// `agent` worked and had nothing to say.
pub(super) fn said_nothing(agent: &str) -> String {
    crate::i18n::translate_fmt(
        "terminal.suggest.nothing",
        "{agent} had no answer. Try again, or ask in other words.",
        &[("agent", agent)],
    )
}

/// One message and the whole answer to it, also to what the person adds
/// meanwhile; `None`: it said nothing. `aloud`: its words are for the card.
#[allow(clippy::too_many_arguments)]
fn say(
    host: &Arc<dyn Host>,
    helper: &Helper,
    query: String,
    images: &[MessageAttachment],
    told: &Told,
    stop: &Stop,
    tell: &Tell,
    aloud: bool,
) -> Result<Option<Offer>, String> {
    let request = message(query, images, told);
    let (tx, rx) = std::sync::mpsc::channel();
    let (on, who) = (host.clone(), helper.clone());
    let listens = Listener { tell: tell.clone(), own: Vec::new(), stop: stop.clone(), tx: tx.clone() };
    crate::bg::detach(move || launch_watched(on, who, request, tx, Some(Box::new(listens))));
    let mut said = String::new();
    // It did something since it last spoke.
    let mut moved = false;
    // It wanted what it may not have, and said nothing since.
    let mut refused = false;
    let mut until = Instant::now() + LONGEST;
    loop {
        if stop.is_set() {
            return Err(String::new());
        }
        match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(Ok(event)) => match event.kind {
                AgentEventKind::TextDelta if event.error.as_deref() == Some(REFUSED) => refused = true,
                AgentEventKind::TextDelta => {
                    if let Some(id) = event.error.as_deref().and_then(|mark| mark.strip_prefix("__task_id__")) {
                        stop.began(id.to_string());
                    }
                    let text = event.text.as_deref().unwrap_or_default();
                    // What it says before looking around isn't the answer,
                    // unless it says nothing after it.
                    let anew = said.is_empty() || (moved && !text.trim().is_empty());
                    if anew {
                        said.clear();
                        moved = false;
                    }
                    said += text;
                    if !text.trim().is_empty() {
                        refused = false;
                    }
                    if aloud && !text.is_empty() {
                        tell(News::Said { words: text.to_string(), anew });
                    }
                }
                AgentEventKind::ToolCall => moved = true,
                // It may take up more; what it says then is the answer.
                AgentEventKind::Done => {
                    moved = true;
                    until = Instant::now() + LONGEST;
                }
                _ => {}
            },
            Ok(Err(error)) => return Err(error.to_string()),
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                stop.now();
                return Err(crate::i18n::translate_fmt(
                    "terminal.suggest.too-long",
                    "{agent} took too long. Try again.",
                    &[("agent", helper.name())],
                ));
            }
        }
    }
    if stop.is_set() {
        return Err(String::new());
    }
    // What it said before it was turned down only announced that.
    Ok(read(&said).filter(|_| !refused))
}

const LONGEST: Duration = Duration::from_secs(180);

#[cfg(test)]
mod tests {
    use dragent_host::chat::{Access, ChatEvent, ChatRequest, TurnEnd};

    use super::super::turn_tests::{asks, helper, until, Fake};
    use super::*;

    fn ask(folder: &std::path::Path, anew: bool) -> Ask {
        Ask { pane: Uuid::from_u128(5), folder: folder.into(), words: None, failures: Vec::new(), images: Vec::new(), files: Vec::new(), bare: false, anew, jobs: Vec::new(), leads: false }
    }

    fn unheard() -> Tell {
        Arc::new(|_| ())
    }

    fn alone(folder: &std::path::Path) -> Helper {
        Helper { access: Access::Plan, alone: true, folder: folder.into(), ..helper("claude") }
    }

    fn answers(host: &Fake, text: &str) {
        host.say(ChatEvent::TurnStarted);
        host.say(ChatEvent::Text { reply: format!("{}", host.sends()), text: text.into() });
        host.say(ChatEvent::TurnEnded { end: TurnEnd::Finished });
    }

    #[test]
    fn only_the_last_words_are_the_answer_and_a_follow_up_goes_on() {
        let host = Fake::new(|host, _| {
            host.say(ChatEvent::Text { reply: "1".into(), text: "Let me look.".into() });
            host.say(ChatEvent::Tool(serde_json::from_value(serde_json::json!({
                "id": "t1", "title": "Read package.json", "kind": "read", "status": "done",
            })).unwrap()));
            host.say(ChatEvent::Text { reply: "2".into(), text: "The port was taken.\n```sh\nkill 12\n```".into() });
            host.say(ChatEvent::TurnEnded { end: TurnEnd::Finished });
        });
        let folder = tempfile::tempdir().unwrap();
        let go = |anew| suggest_on(host.clone(), alone(folder.path()), ask(folder.path(), anew), Told::default(), &Stop::default(), &unheard());
        let found = go(true).unwrap();
        assert_eq!((found.offer.title.as_str(), &found.offer.what), ("The port was taken", &What::Run("kill 12".into())));
        assert!(host.sent().contains("```change path/to/file"), "it is told the form");
        go(false).unwrap();
        let made = |request: &ChatRequest| matches!(request, ChatRequest::Create(_));
        assert_eq!(host.count(made), 1, "the same chat");
        go(true).unwrap();
        assert_eq!(host.count(made), 2, "a new matter has a new one");
        assert_eq!(host.chats.lock().unwrap().len(), 2, "what the first one did can still be undone");
        go(false).unwrap();
        assert_eq!(host.count(made), 2, "the newest one goes on");
    }

    #[test]
    fn an_answer_followed_by_a_last_look_is_still_the_answer() {
        let host = Fake::new(|host, _| {
            host.say(ChatEvent::Text { reply: "1".into(), text: "The port was taken.".into() });
            host.say(ChatEvent::Tool(serde_json::from_value(serde_json::json!({
                "id": "t1", "title": "Tidy up", "kind": "other", "status": "done",
            })).unwrap()));
            host.say(ChatEvent::TurnEnded { end: TurnEnd::Finished });
        });
        let folder = tempfile::tempdir().unwrap();
        let stop = Stop::default();
        let found = suggest_on(host.clone(), alone(folder.path()), ask(folder.path(), true), Told::default(), &stop, &unheard());
        assert_eq!(found.unwrap().offer.title, "The port was taken");
        // It only looked, and can still be gone back to.
        let (chat, message) = stop.at().unwrap();
        assert_eq!(chat, host.chats.lock().unwrap()[0].id);
        let sent = |request: &ChatRequest| matches!(request, ChatRequest::Send { id, .. } if *id == message);
        assert_eq!(host.count(sent), 1);
    }

    #[test]
    fn a_change_that_does_not_fit_is_asked_for_once_more() {
        let host = Fake::new(|host, _| {
            let old = if host.sends() == 1 { "prnt(1)" } else { "print(1" };
            answers(host, &format!("Close it\n```change a.py\n<<<<<<<\n{old}\n=======\nprint(1)\n>>>>>>>\n```"));
        });
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("a.py"), "print(1\n").unwrap();
        let found = suggest_on(host.clone(), alone(folder.path()), ask(folder.path(), true), Told::default(), &Stop::default(), &unheard()).unwrap();
        assert_eq!(host.sends(), 2);
        assert!(host.sent().contains("aren't in the file"));
        assert_eq!(found.changes[0].after, "print(1)\n");
        assert_eq!(std::fs::read_to_string(folder.path().join("a.py")).unwrap(), "print(1\n", "only suggested");
    }

    /// Says what it is about to do, and asks to run `command`.
    fn wants(host: &Fake, command: &str) {
        host.say(ChatEvent::Text { reply: "1".into(), text: "Let me look at the folder.".into() });
        let choice = |id: &str, kind: &str| dragent_host::chat::Choice { id: id.into(), name: id.into(), kind: kind.into() };
        let tool = serde_json::json!({ "id": "t1", "title": command, "kind": "execute", "status": "waiting" });
        host.say(ChatEvent::Asked(Question {
            id: "q1".into(),
            tool: Some(serde_json::from_value(tool).unwrap()),
            choices: vec![choice("Allow", "allow_once"), choice("Deny", "reject_once")],
            form: None,
        }));
    }

    #[test]
    fn it_may_look_around() {
        let host = Fake::new(|host, _| wants(host, "ls -la"));
        let folder = tempfile::tempdir().unwrap();
        let (on, at) = (host.clone(), folder.path().to_path_buf());
        let asked = std::thread::spawn(move || suggest_on(on, alone(&at), ask(&at, true), Told::default(), &Stop::default(), &unheard()));
        until(|| host.count(|request| matches!(request, ChatRequest::Answer { choice, .. } if choice == "Allow")) == 1);
        answers(&host, "It is called server.\n```sh\ncd server\n```");
        assert_eq!(asked.join().unwrap().unwrap().offer.what, What::Run("cd server".into()));
        assert_eq!(host.sends(), 1);
    }

    #[test]
    fn one_that_gives_up_when_turned_down_is_asked_once_more() {
        let host = Fake::new(|host, _| match host.sends() {
            1 => {
                wants(host, "npm run build");
                host.say(ChatEvent::TurnEnded { end: TurnEnd::Finished });
            }
            _ => answers(host, "It is called server.\n```sh\ncd server\n```"),
        });
        let folder = tempfile::tempdir().unwrap();
        let go = |host: &Arc<Fake>| suggest_on(host.clone(), alone(folder.path()), ask(folder.path(), true), Told::default(), &Stop::default(), &unheard());
        assert_eq!(go(&host).unwrap().offer.title, "It is called server", "not what it announced");
        assert_eq!(host.sends(), 2);
        until(|| host.count(|request| matches!(request, ChatRequest::Answer { choice, .. } if choice == "Deny")) == 1);
        let mute = Fake::new(|host, _| {
            wants(host, "npm run build");
            host.say(ChatEvent::TurnEnded { end: TurnEnd::Finished });
        });
        assert_eq!(go(&mute).unwrap_err(), said_nothing("Claude Code"));
        assert_eq!(mute.sends(), 2, "never on and on");
    }

    #[test]
    fn a_question_is_turned_down_and_stopping_stops() {
        let host = Fake::new(asks);
        let folder = tempfile::tempdir().unwrap();
        let stop = Stop::default();
        let (on, with, at) = (host.clone(), stop.clone(), folder.path().to_path_buf());
        let asked = std::thread::spawn(move || suggest_on(on, alone(&at), ask(&at, true), Told::default(), &with, &unheard()));
        let denied = |request: &ChatRequest| matches!(request, ChatRequest::Answer { choice, .. } if choice == "Deny");
        until(|| host.count(denied) == 1);
        stop.now();
        assert!(asked.join().unwrap().is_err());
        until(|| host.count(|request| matches!(request, ChatRequest::Stop { .. })) > 0);
    }
}
