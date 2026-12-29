//! One question to an agent, answered in words and forgotten: a commit
//! message, a title. It gets an empty folder and none of Dragent's tools, may
//! only read, files with secrets and logins are closed to it, and whatever it
//! asks to do is turned down.

use super::*;
use dragent_acp::StopReason;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Aside {
    /// The agent's CLI name.
    pub agent: String,
    /// "system", or an account profile's id.
    pub account: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub question: String,
    pub wait: Duration,
}

/// Claude Code's small model, for what needs no thinking.
const SMALL: [(&str, &str); 1] = [("claude", "haiku")];

impl Aside {
    /// A short question, for the least of the plan: a small model where the
    /// agent is known to have one, else `model` thinking as little as it can.
    pub fn quick(agent: &str, account: &str, model: Option<String>, question: String) -> Self {
        let small = SMALL.iter().find(|(of, _)| *of == agent).map(|(_, model)| model.to_string());
        Self {
            agent: agent.into(),
            account: account.into(),
            effort: small.is_none().then(|| "low".to_string()),
            model: small.or(model),
            question,
            wait: Duration::from_secs(40),
        }
    }
}

/// The agent goes however this ends.
struct Running(Arc<dyn ChatDriver>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.shutdown();
    }
}

/// Ask, and wait for the whole answer. Starts a program: background threads
/// only. The error is a sentence for the person.
pub fn ask(starter: &dyn StartAgent, aside: &Aside) -> Result<String, String> {
    let folder = std::env::temp_dir().join("dragent-aside");
    std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    let agent = name(&aside.agent);
    let access = Access::Plan.for_agent(&aside.agent);
    let launch = Launch {
        chat: Uuid::nil(),
        agent: aside.agent.clone(),
        account: aside.account.clone(),
        folder: folder.clone(),
        access,
        closed: Closing { files: true, logins: true },
        model: aside.model.clone(),
        effort: aside.effort.clone(),
    };
    let why = |error: StartError| match error {
        StartError::NotInstalled(why) | StartError::SignIn(why) | StartError::Other(why) => why,
    };
    let until = Instant::now() + aside.wait;
    let driver = Running(starter.start_alone(&launch).map_err(why)?);
    let driver = &driver.0;
    let events = driver.take_events().ok_or("The agent has nothing to say.")?;
    let mut session = driver.open(&folder, None).map_err(|error| match error.needs_login() {
        true => sign_in_reason(&aside.agent, error.message),
        false => format!("{agent} stopped while starting: {}", dragent_acp::plain_words(&error.message)),
    })?;
    if !set(driver.as_ref(), &mut session, aside, access) {
        return Err(format!("{agent} couldn't be kept to reading only."));
    }
    let failed = |error: dragent_acp::RpcError| dragent_acp::plain_words(&error.message);
    driver.send(&session.id, 1, &aside.question, &[]).map_err(failed)?;
    let mut said = Answer::default();
    loop {
        let left = until.saturating_duration_since(Instant::now());
        match events.recv_timeout(left) {
            Ok(Event::Update { update, .. }) => said.hear(update),
            Ok(Event::Permission(request)) => {
                let no = request.options.iter().find(|option| option.kind.starts_with("reject"));
                let _ = match request.form {
                    Some(_) => driver.answer_form(&request.request, None),
                    None => driver.answer_permission(&request.request, no.map(|option| option.id.as_str())),
                };
            }
            Ok(Event::TurnEnded { result, .. }) => {
                let said = said.words();
                return match result.map_err(failed)? {
                    StopReason::EndTurn if !said.is_empty() => Ok(said),
                    _ => Err(format!("{agent} gave no answer. Try again.")),
                };
            }
            Ok(Event::Exited) | Err(RecvTimeoutError::Disconnected) => {
                let last = driver.error_output().filter(|words| !words.trim().is_empty());
                return Err(match last {
                    Some(words) => dragent_acp::plain_words(&words),
                    None => format!("{agent} stopped running."),
                });
            }
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) => {
                return Err(format!("{agent} took too long to answer. Try again."));
            }
        }
    }
}

/// Its last words: what it says before looking at something isn't the answer.
#[derive(Default)]
struct Answer {
    text: String,
    moved: bool,
}

impl Answer {
    fn hear(&mut self, update: Update) {
        match update {
            Update::AgentText { text, .. } => {
                if std::mem::take(&mut self.moved) {
                    self.text.clear();
                }
                self.text += &text;
            }
            Update::Proposed(plan) if self.text.trim().is_empty() => self.text = plan,
            Update::ToolCall(_) => self.moved = true,
            _ => {}
        }
    }

    fn words(&self) -> String {
        self.text.trim().to_string()
    }
}

/// What it was started with may have been too early to tell. False when it
/// can't be held to `access`. Another model than asked for is no harm.
fn set(driver: &dyn ChatDriver, session: &mut dragent_acp::Session, aside: &Aside, access: Access) -> bool {
    let (id, options) = (session.id.clone(), &mut session.options);
    let to = |options: &mut SessionOptions, picker: Option<dragent_acp::Picker>, want: &str| {
        let Some(picker) = picker.filter(|picker| picker.current != want) else {
            return true;
        };
        if !picker.choices.is_empty() && !picker.choices.iter().any(|choice| choice.id == want) {
            return false;
        }
        match driver.set_option(&id, &picker.via, want) {
            Ok(Some(new)) => *options = new,
            Ok(None) => {}
            Err(_) => return false,
        }
        true
    };
    if let Some(model) = &aside.model {
        let picker = options.model.clone();
        to(options, picker, model);
    }
    if let Some(effort) = &aside.effort {
        let picker = options.effort.clone();
        to(options, picker, effort);
    }
    match mode_for(options, access) {
        Some(mode) => {
            let picker = options.mode.clone();
            to(options, picker, &mode)
        }
        None => true,
    }
}
