//! Setting an agent up out of sight: its maker's installer, then its own
//! sign-in, which opens the browser. It goes on when the screen that shows
//! it closes. Dragent never handles the sign-in itself.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use dragent_host::provider_accounts::{asks_for_code, find_sign_in_url, push_output, strip_ansi};
use dragent_pty::{Quiet, Said};

use super::world::{Installed, World};
use crate::i18n::{translate, translate_fmt};
use crate::workspace::PromptAgent;

/// How long the person may take in the browser.
const PATIENCE: Duration = Duration::from_secs(15 * 60);
/// How often an agent that can tell is asked whether it is signed in.
const LOOK: Duration = Duration::from_secs(4);
/// A sign-in with neither a link nor a code after this shows what it says.
const SILENT: Duration = Duration::from_secs(20);

/// What a sign-in wants of the person.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SigningIn {
    /// The page to sign in on. The agent opened it itself, or tried to.
    pub url: Option<String>,
    /// To be typed on that page.
    pub shows_code: Option<String>,
    /// The page gives a code to bring back.
    pub asks_code: bool,
    /// What it says, when none of this could be told from it.
    pub says: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    Looking,
    Missing,
    SignedOut,
    Installing,
    SigningIn(SigningIn),
    Ready,
    Failed {
        why: String,
        /// It needs Node.js, which isn't here.
        get_node: bool,
    },
}

impl Stage {
    pub fn busy(&self) -> bool {
        matches!(self, Stage::Installing | Stage::SigningIn(_))
    }
}

struct Job {
    /// Told apart from an earlier one of the same agent.
    number: u64,
    stage: Stage,
    /// It was here already when the set-up began.
    installed: bool,
    sign_in: Option<Arc<Quiet>>,
}

#[derive(Default)]
struct Jobs {
    all: BTreeMap<&'static str, Job>,
    next: u64,
    listeners: Vec<async_channel::Sender<()>>,
}

#[derive(Clone)]
pub(crate) struct Engine {
    jobs: Arc<Mutex<Jobs>>,
    world: Arc<dyn World>,
}

impl Engine {
    pub fn new(world: Arc<dyn World>) -> Self {
        Self { jobs: Arc::default(), world }
    }

    /// The one every screen shares.
    pub fn shared() -> Self {
        static SHARED: std::sync::OnceLock<Engine> = std::sync::OnceLock::new();
        SHARED.get_or_init(|| Engine::new(Arc::new(super::world::ThisComputer))).clone()
    }

    /// One where every agent stays at the stage it is given.
    pub(super) fn still(stages: impl IntoIterator<Item = (PromptAgent, Stage)>) -> Self {
        let engine = Engine::new(Arc::new(super::world::Nowhere));
        for (agent, stage) in stages {
            engine.start(agent, stage);
        }
        engine
    }

    pub(super) fn is_still(&self) -> bool {
        self.world.is_still()
    }

    fn jobs(&self) -> MutexGuard<'_, Jobs> {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Something arrives here after every change. Several may arrive as one.
    pub fn listen(&self) -> async_channel::Receiver<()> {
        let (sender, receiver) = async_channel::bounded(1);
        self.jobs().listeners.push(sender);
        receiver
    }

    fn tell(jobs: &mut Jobs) {
        jobs.listeners.retain(|one| !matches!(one.try_send(()), Err(async_channel::TrySendError::Closed(_))));
    }

    pub fn stage(&self, agent: PromptAgent) -> Stage {
        self.jobs().all.get(agent.command_key()).map_or(Stage::Looking, |job| job.stage.clone())
    }

    /// Whether only the sign-in is left, or was from the start.
    pub fn was_installed(&self, agent: PromptAgent) -> bool {
        self.jobs().all.get(agent.command_key()).is_some_and(|job| job.installed)
    }

    fn start(&self, agent: PromptAgent, stage: Stage) -> u64 {
        let mut jobs = self.jobs();
        jobs.next += 1;
        let number = jobs.next;
        jobs.all.insert(agent.command_key(), Job { number, stage, installed: false, sign_in: None });
        Self::tell(&mut jobs);
        number
    }

    /// Change job `number` of `agent`, unless it was stopped.
    fn change(&self, agent: PromptAgent, number: u64, change: impl FnOnce(&mut Job)) -> bool {
        let mut jobs = self.jobs();
        let Some(job) = jobs.all.get_mut(agent.command_key()).filter(|job| job.number == number) else {
            return false;
        };
        change(job);
        Self::tell(&mut jobs);
        true
    }

    /// Look how far `agents` are, one after the other, in the background.
    pub fn look(&self, agents: Vec<PromptAgent>) {
        let engine = self.clone();
        let wanted: Vec<_> = agents
            .into_iter()
            .filter(|agent| !self.stage(*agent).busy())
            .map(|agent| (agent, self.start(agent, Stage::Looking)))
            .collect();
        crate::bg::detach(move || {
            // Which are missing is known at once; asking the others takes a
            // moment each.
            let (here, missing): (Vec<_>, Vec<_>) =
                wanted.into_iter().partition(|(agent, _)| engine.world.installed(*agent) == Installed::Yes);
            for (agent, number) in missing {
                engine.change(agent, number, |job| job.stage = Stage::Missing);
            }
            for (agent, number) in here {
                engine.change(agent, number, |job| job.installed = true);
                let stage = match engine.world.lets_in(agent, false) {
                    Some(false) => Stage::SignedOut,
                    _ => Stage::Ready,
                };
                engine.change(agent, number, |job| job.stage = stage);
            }
        });
    }

    /// Install `agent` if it isn't there, and sign in if that is needed.
    pub fn begin(&self, agent: PromptAgent) {
        if self.stage(agent).busy() {
            return;
        }
        let number = self.start(agent, Stage::Installing);
        let engine = self.clone();
        crate::bg::detach(move || {
            if let Err((why, get_node)) = engine.set_up(agent, number) {
                engine.change(agent, number, |job| {
                    job.stage = Stage::Failed { why, get_node };
                    job.sign_in = None;
                });
            }
        });
    }

    /// Stop signing in. An install goes on: one stopped halfway leaves a
    /// broken program.
    pub fn stop(&self, agent: PromptAgent) {
        let mut jobs = self.jobs();
        jobs.next += 1;
        let number = jobs.next;
        let Some(job) = jobs.all.get_mut(agent.command_key()) else { return };
        if !matches!(job.stage, Stage::SigningIn(_)) {
            return;
        }
        job.number = number;
        job.stage = Stage::SignedOut;
        let sign_in = job.sign_in.take();
        Self::tell(&mut jobs);
        drop(jobs);
        if let Some(sign_in) = sign_in {
            sign_in.stop();
        }
    }

    /// Pass on what the person brought back from the page.
    pub fn answer(&self, agent: PromptAgent, words: &str) {
        let sign_in = self.jobs().all.get(agent.command_key()).and_then(|job| job.sign_in.clone());
        if let Some(sign_in) = sign_in {
            let typed = format!("{}\r", words.trim());
            crate::bg::detach(move || drop(sign_in.write(&typed)));
        }
    }

    fn set_up(&self, agent: PromptAgent, number: u64) -> Result<(), (String, bool)> {
        let plain = |why: String| (why, false);
        match self.world.installed(agent) {
            Installed::Yes => {}
            Installed::No { needs_node: true } => return Err((needs_node(agent), true)),
            Installed::No { .. } => {
                let ended = self.world.install(agent);
                // One left from before Dragent was closed may get in its way
                // and finish the work itself.
                if self.world.installed(agent) != Installed::Yes {
                    ended.map_err(plain)?;
                    let name = [("agent", agent.label())];
                    return Err(plain(translate_fmt(
                        "agent-setup.not-found-after",
                        "{agent} was installed, but Dragent can't find it. Quit Dragent, open it again and try once more.",
                        &name,
                    )));
                }
            }
        }
        if !self.change(agent, number, |job| job.installed = true) {
            return Ok(());
        }
        if self.world.lets_in(agent, true) == Some(false) {
            self.sign_in(agent, number)?;
        }
        if self.change(agent, number, |job| {
            job.stage = Stage::Ready;
            job.sign_in = None;
        }) {
            self.world.ready(agent);
        }
        Ok(())
    }

    /// Run the agent's own sign-in until it is signed in.
    fn sign_in(&self, agent: PromptAgent, number: u64) -> Result<(), (String, bool)> {
        let plain = |why: String| (why, false);
        let (quiet, heard) = self.world.sign_in(agent).map_err(plain)?;
        let quiet = Arc::new(quiet);
        let going = self.change(agent, number, |job| {
            job.sign_in = Some(quiet.clone());
            job.stage = Stage::SigningIn(SigningIn::default());
        });
        if !going {
            return Ok(());
        }
        let (began, mut looked) = (Instant::now(), Instant::now());
        let mut output = String::new();
        let mut pressed = false;
        let ended = loop {
            match heard.recv_timeout(Duration::from_millis(500)) {
                Ok(Said::Output(text)) => push_output(&mut output, &text),
                Ok(Said::Ended(well)) => break Some(well),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break Some(false),
            }
            let clean = strip_ansi(&output);
            if !pressed && waits_for_enter(&clean) {
                pressed = true;
                let _ = quiet.write("\r");
            }
            let now = read(&clean, began.elapsed());
            let same = self.stage(agent) == Stage::SigningIn(now.clone());
            if !same && !self.change(agent, number, |job| job.stage = Stage::SigningIn(now)) {
                return Ok(());
            }
            if self.jobs().all.get(agent.command_key()).is_none_or(|job| job.number != number) {
                return Ok(());
            }
            if began.elapsed() > PATIENCE {
                return Err(plain(translate("agent-setup.took-long", "Nobody signed in, so it stopped waiting. Try again when you're ready.")));
            }
            // Some keep running after the person signed in.
            if looked.elapsed() > LOOK && self.world.can_tell(agent) {
                looked = Instant::now();
                if self.world.lets_in(agent, true) == Some(true) {
                    break None;
                }
            }
        };
        // Its last words may follow its end.
        while let Ok(Said::Output(text)) = heard.recv_timeout(Duration::from_millis(100)) {
            push_output(&mut output, &text);
        }
        match (ended, self.world.lets_in(agent, true)) {
            (None, _) | (_, Some(true)) | (Some(true), None) => Ok(()),
            _ => Err(plain(why_not(agent, &strip_ansi(&output)))),
        }
    }
}

fn needs_node(agent: PromptAgent) -> String {
    translate_fmt(
        "agent-setup.needs-node",
        "{agent} runs on Node.js, which isn't on this computer yet. Install Node.js, then try again.",
        &[("agent", agent.label())],
    )
}

/// It only waits for a key to open the browser.
fn waits_for_enter(clean: &str) -> bool {
    let last = clean.trim_end().lines().last().unwrap_or_default().to_lowercase();
    ["press enter", "press return", "press any key"].iter().any(|words| last.contains(words)) && !asks_for_code(&last)
}

fn read(clean: &str, since: Duration) -> SigningIn {
    let url = find_sign_in_url(clean);
    let shows_code = code_to_type(clean);
    let asks_code = asks_for_code(clean);
    let untold = url.is_none() && shows_code.is_none() && !asks_code && since > SILENT;
    let says = untold.then(|| last_lines(clean, 6)).filter(|text| !text.is_empty());
    SigningIn { url, shows_code, asks_code, says }
}

/// A code such as `ABCD-1234`, to be typed on the page.
fn code_to_type(clean: &str) -> Option<String> {
    let about = clean.to_lowercase().contains("code");
    let is_code = |word: &&str| {
        let half = |part: &str| (3..=6).contains(&part.len()) && part.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
        word.split_once('-').is_some_and(|(one, two)| half(one) && half(two))
    };
    let mut words = clean.split(|c: char| c.is_whitespace() || "()[]\"'`:,.".contains(c));
    words.find(is_code).filter(|_| about).map(str::to_string)
}

fn last_lines(clean: &str, count: usize) -> String {
    let lines: Vec<_> = clean.lines().map(str::trim_end).filter(|line| !line.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(count)..].join("\n")
}

/// Why a sign-in ended without one.
fn why_not(agent: PromptAgent, clean: &str) -> String {
    let name = [("agent", agent.label())];
    let said = clean.lines().rev().map(str::trim).find(|line| {
        let lower = line.to_lowercase();
        ["error", "failed", "denied", "expired", "invalid", "couldn't", "could not"].iter().any(|sign| lower.contains(sign))
    });
    match said {
        Some(said) => said.chars().take(300).collect(),
        None => translate_fmt("agent-setup.not-signed-in", "The sign-in ended before {agent} was signed in. Try again.", &name),
    }
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
