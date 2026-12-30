//! What goes on beside a turn the person started: turns the agent begins
//! itself, background work, and answers to its forms.

use dragent_acp::{RpcError, StopReason};

use super::*;
use crate::chat::Answers;

/// How long a turn's thread may take to finish once its turn has ended.
const WINDING_DOWN: Duration = Duration::from_secs(5);

impl LiveChat {
    /// Wait out the moment in which a turn has ended, and shows so, while its
    /// thread is still finishing: what is asked then isn't too early. Returns
    /// at once when there is a turn to stop, or one to come.
    pub(super) fn settle(&self) {
        let asked = Instant::now();
        while asked.elapsed() < WINDING_DOWN {
            let inner = self.lock();
            if !inner.worker || inner.turn.is_some() || inner.has_next() {
                return;
            }
            drop(inner);
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

/// How a turn ended, with a missing sign-in said in plain words.
pub(super) fn plain_end(
    agent: String,
    result: Result<StopReason, RpcError>,
    last_words: Option<String>,
) -> (TurnEnd, ChatState) {
    let (end, state) = turn_end(result, last_words);
    match (end, state) {
        (TurnEnd::Failed { reason }, ChatState::NeedsSignIn) => (
            TurnEnd::Failed { reason: sign_in_reason(&agent, reason) },
            ChatState::NeedsSignIn,
        ),
        other => other,
    }
}

/// What to say when `agent` isn't let in. A refused key is said as it was:
/// signing in may not be what is wrong.
pub(super) fn sign_in_reason(agent: &str, said: String) -> String {
    match dragent_acp::plain_error(&said).kind {
        dragent_acp::ErrorKind::Key => said,
        _ => dragent_acp::sign_in_words(agent),
    }
}

impl Inner {
    /// The agent wasn't let in during `turn`. It goes, as it would keep the
    /// old sign-in, and what it was sent is kept to be sent again; what it
    /// had already begun is taken up instead.
    pub(super) fn keep_for_sign_in(&mut self, turn: &Turn) {
        self.drop_agent();
        if self.log().is_ok_and(|log| log.used_tools(turn.number)) {
            self.saved.cut_off = true;
        } else if turn.message.is_some() {
            self.saved.undelivered = turn.message;
        }
    }

    /// Another message while the agent isn't let in is another try: the one
    /// it never got goes before it. Whether there is such a one.
    pub(super) fn tries_held_first(&mut self) -> bool {
        let held = self.saved.undelivered.is_some() && self.let_in(false);
        self.continue_asked |= held;
        held
    }

    /// A message is on its way to a turn that its thread hasn't begun yet. One
    /// sent now waits behind it, as it would once the turn runs.
    pub(super) fn about_to_begin(&self) -> bool {
        let waiting = &self.chat().waiting;
        let sent_now = |id: &Uuid| waiting.iter().any(|message| message.id == *id);
        self.worker
            && (self.continue_asked
                || self.first.iter().any(sent_now)
                || (self.chat().paused.is_none() && !waiting.is_empty()))
    }

    /// The person signed in, or installed the agent: messages that waited for
    /// that may go. Whether the chat was held up by it. With `nothing` to
    /// send again, the next message finds out whether it worked.
    pub(super) fn let_in(&mut self, nothing: bool) -> bool {
        if !matches!(self.chat().state, ChatState::NeedsSignIn | ChatState::NotInstalled) {
            return false;
        }
        self.saved.chat.paused = None;
        if nothing {
            self.saved.chat.state = ChatState::Idle;
            self.save();
            self.changed();
        }
        true
    }

    /// The agent works although nothing was sent: background work finished.
    pub(super) fn begin_own(&mut self) {
        // With a turn running it is all part of that one.
        if self.turn.is_some() || self.deleted {
            return;
        }
        let number = match self.log() {
            Ok(log) => log.newest_turn() + 1,
            Err(error) => return self.cannot_save(&error),
        };
        self.saved.chat.state = ChatState::Working;
        self.save();
        self.undo.note_before(number);
        self.turn = Some(Turn {
            number,
            own: true,
            sent: true,
            stopping: None,
            message: None,
        });
        if self.record(number, vec![ChatEvent::TurnStarted]) {
            self.changed();
        }
    }

    pub(super) fn end_own(&mut self, result: Result<StopReason, RpcError>) {
        let Some(turn) = self.turn.as_ref().filter(|turn| turn.own) else {
            return;
        };
        if turn.stopping.is_some() {
            return self.stop_now();
        }
        let last_words = self.agent.as_ref().and_then(|agent| agent.driver.error_output());
        let (end, state) = plain_end(self.chat().agent.clone(), result, last_words);
        self.end_turn(end, state);
    }

    /// These services wait for the person to sign in.
    pub(super) fn wait_for_sign_ins(&mut self, services: Vec<String>) {
        if self.saved.chat.sign_ins != services && !self.deleted {
            self.saved.chat.sign_ins = services;
            // The chat itself didn't move on: it keeps its place in lists.
            let chat = self.chat().clone();
            self.tell(ChatNews::Chat(chat), 0);
        }
    }

    /// The agent is going or gone: so is what it ran.
    pub(super) fn jobs_over(&mut self) {
        let over = self.translator.jobs.all_over();
        if over.is_empty() || self.deleted {
            return;
        }
        let turn = self.turn_to_log();
        self.record(turn, over.into_iter().map(ChatEvent::Job).collect());
    }
}

/// What the log keeps of the answers: words for the person, no secrets.
fn shown(form: &Form, answers: &Answers) -> Vec<(String, String)> {
    let label = |field: &crate::chat::Field, value: &String| {
        let option = field.options.iter().find(|option| option.value == *value);
        option.map_or_else(|| value.clone(), |option| option.label.clone())
    };
    form.fields
        .iter()
        .filter_map(|field| {
            let given = answers.get(&field.id)?;
            let words = match field.secret {
                true => "••••••".to_string(),
                false => given.iter().map(|value| label(field, value)).collect::<Vec<_>>().join(", "),
            };
            let title = if field.title.is_empty() { &field.question } else { &field.title };
            Some((title.clone(), words))
        })
        .collect()
}

impl LiveChat {
    /// The agent asks before going on.
    pub(super) fn asked(&self, mut inner: MutexGuard<'_, Inner>, request: PermissionRequest) {
        let turn = inner
            .turn
            .as_ref()
            .filter(|turn| turn.stopping.is_none())
            .map(|turn| turn.number);
        let Some(turn) = turn else {
            let driver = inner.agent.as_ref().map(|agent| agent.driver.clone());
            drop(inner);
            if let Some(driver) = driver {
                let _ = driver.answer_permission(&request.request, None);
            }
            return;
        };
        let granted = Granted::of(&request);
        if let Some(choice) = granted.under(inner.chat().access) {
            let agent = inner.agent.as_ref().map(|agent| (agent.number, agent.driver.clone()));
            drop(inner);
            if let Some((number, driver)) = agent {
                self.pass_on(number, &*driver, &request.request, &choice);
            }
            return;
        }
        let choices: Vec<Choice> = request
            .options
            .into_iter()
            .map(|o| Choice {
                id: o.id,
                name: o.name,
                kind: o.kind,
            })
            .collect();
        let id = Uuid::new_v4().to_string();
        let question = Question {
            id: id.clone(),
            tool: Some(translate::tool(request.tool)),
            choices: choices.clone(),
            form: request.form.clone(),
        };
        // A question brings a snoozed chat back, and one moved to Done.
        inner.saved.chat.more.snoozed_until_ms = None;
        inner.back_from_done();
        let mut events: Vec<ChatEvent> = inner.translator.flush().into_iter().collect();
        events.push(ChatEvent::Asked(question));
        // Known before it is shown: an answer may come at once.
        inner.questions.insert(
            id,
            Asked {
                request: request.request,
                choices,
                form: request.form,
                granted,
            },
        );
        if inner.record(turn, events) {
            inner.saved.chat.state = ChatState::NeedsYou;
            inner.changed();
        }
    }

    /// Answer a question that has a form; `None`: the person won't.
    pub fn reply(&self, question: &str, answers: Option<Answers>) -> Result<(), String> {
        let mut inner = self.lock();
        let Some(asked) = inner.questions.get(question) else {
            return Err(match inner.log()?.was_answered(question) {
                true => "This question was already answered.",
                false => "The agent is no longer waiting for this answer.",
            }
            .into());
        };
        let Some(form) = &asked.form else {
            return Err("This question takes one of its choices.".into());
        };
        if let Some(answers) = &answers {
            let missing = |field: &&crate::chat::Field| {
                field.required
                    && answers
                        .get(&field.id)
                        .is_none_or(|given| given.iter().all(|value| value.trim().is_empty()))
            };
            if form.fields.iter().find(missing).is_some() {
                return Err("Answer every question first.".into());
            }
        }
        let event = ChatEvent::Replied {
            question: question.into(),
            answers: answers.as_ref().map(|answers| shown(form, answers)),
        };
        let request = asked.request.clone();
        inner.questions.remove(question);
        let turn = inner.turn_to_log();
        if !inner.record(turn, vec![event]) {
            return Err("The answer couldn't be saved, so the agent was stopped.".into());
        }
        if inner.questions.is_empty() && inner.chat().state == ChatState::NeedsYou {
            inner.saved.chat.state = ChatState::Working;
        }
        inner.changed();
        let driver = inner.agent.as_ref().map(|agent| agent.driver.clone());
        drop(inner);
        match driver {
            Some(driver) => driver
                .answer_form(&request, answers.as_ref())
                .map_err(|error| format!("The answer didn't reach the agent: {error}")),
            None => Ok(()),
        }
    }

    /// Begin signing in to `service`; the page to open for it.
    pub fn sign_in(&self, service: &str) -> Result<String, String> {
        let (driver, session) = {
            let inner = self.lock();
            match &inner.agent {
                Some(agent) if inner.chat().sign_ins.iter().any(|held| held == service) => {
                    (agent.driver.clone(), agent.session.clone())
                }
                _ => return Err("The agent isn't waiting for this sign-in any more.".into()),
            }
        };
        driver.sign_in(&session, service).map_err(|error| format!("The sign-in couldn't be started: {error}"))
    }

    pub fn stop_job(&self, job: &str) -> Result<(), String> {
        let (driver, session) = {
            let inner = self.lock();
            match &inner.agent {
                Some(agent) if inner.translator.jobs.is_running(job) => {
                    (agent.driver.clone(), agent.session.clone())
                }
                _ => return Err("It has already finished.".into()),
            }
        };
        driver.stop_job(&session, job).map_err(|error| format!("It couldn't be stopped: {error}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::{Field, FieldOption};

    #[test]
    fn a_secret_never_reaches_the_log() {
        let form = Form {
            fields: vec![
                Field { id: "k".into(), title: "Key".into(), secret: true, ..Field::default() },
                Field {
                    id: "s".into(),
                    title: "Size".into(),
                    options: vec![FieldOption { value: "l".into(), label: "Large".into(), about: String::new() }],
                    ..Field::default()
                },
            ],
            ..Form::default()
        };
        let answers = Answers::from([("k".into(), vec!["hunter2".into()]), ("s".into(), vec!["l".into()])]);
        let shown = shown(&form, &answers);
        assert!(!format!("{shown:?}").contains("hunter2"));
        assert_eq!(shown[1], ("Size".into(), "Large".into()));
    }
}
