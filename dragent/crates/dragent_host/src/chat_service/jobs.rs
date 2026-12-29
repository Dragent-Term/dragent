//! Subagents and background work of a chat, put together from the pieces the
//! agent reports.

use std::collections::HashMap;

use dragent_acp::{JobKind, JobPatch, JobState};

use super::live::now_ms;
use crate::chat::Job;

/// Finished ones kept to tell late news of them from new work.
const KEEP: usize = 200;

#[derive(Default)]
pub struct Jobs {
    known: Vec<Job>,
    /// A model named before its subagent was announced, by call.
    models: HashMap<String, String>,
}

impl Jobs {
    /// Take in news; the job as it is now, when that changed.
    pub fn take(&mut self, patch: JobPatch) -> Option<Job> {
        let at = self.known.iter().rposition(|job| match &patch.id {
            Some(id) => job.id == *id,
            None => job.call.is_some() && job.call == patch.call,
        });
        let at = match (at, &patch.id, patch.kind) {
            (Some(at), _, _) => at,
            (None, Some(id), Some(kind)) => {
                self.known.push(Job {
                    id: id.clone(),
                    call: patch.call.clone(),
                    kind,
                    title: String::new(),
                    doing: None,
                    role: None,
                    model: patch.call.as_ref().and_then(|call| self.models.remove(call)),
                    tokens: 0,
                    steps: 0,
                    background: false,
                    state: JobState::Running,
                    started_ms: now_ms(),
                    ended_ms: None,
                    summary: None,
                    phases: Vec::new(),
                });
                if self.known.len() > KEEP {
                    let done = self.known.iter().position(|job| !job.running());
                    done.map(|at| self.known.remove(at));
                }
                let at = self.known.len() - 1;
                change(&mut self.known[at], patch);
                return Some(self.known[at].clone());
            }
            _ => {
                if let (Some(call), Some(model)) = (patch.call, patch.model) {
                    self.models.insert(call, model);
                }
                return None;
            }
        };
        let before = self.known[at].clone();
        change(&mut self.known[at], patch);
        (self.known[at] != before).then(|| self.known[at].clone())
    }

    /// `running` is everything still in the background: the rest ended.
    pub fn only(&mut self, running: &[String]) -> Vec<Job> {
        self.end(JobState::Done, |job| job.background && !running.contains(&job.id))
    }

    /// The agent is gone, and what it ran with it.
    pub fn all_over(&mut self) -> Vec<Job> {
        self.end(JobState::Stopped, |_| true)
    }

    fn end(&mut self, state: JobState, which: impl Fn(&Job) -> bool) -> Vec<Job> {
        let ended = self.known.iter_mut().filter(|job| job.running() && which(job));
        ended
            .map(|job| {
                job.state = state;
                job.ended_ms = Some(now_ms());
                job.clone()
            })
            .collect()
    }

    pub fn any_running(&self) -> bool {
        self.known.iter().any(Job::running)
    }

    pub fn is_running(&self, id: &str) -> bool {
        self.known.iter().any(|job| job.id == id && job.running())
    }
}

fn change(job: &mut Job, patch: JobPatch) {
    fn set<T>(held: &mut T, new: Option<T>) {
        if let Some(new) = new {
            *held = new;
        }
    }
    let told_kind = patch.kind.unwrap_or(job.kind);
    if told_kind != JobKind::Other {
        job.kind = told_kind;
    }
    set(&mut job.title, patch.title);
    set(&mut job.background, patch.background);
    set(&mut job.tokens, patch.tokens);
    set(&mut job.steps, patch.steps);
    set(&mut job.phases, patch.phases);
    job.call = job.call.take().or(patch.call);
    job.doing = patch.doing.or(job.doing.take());
    job.role = patch.role.or(job.role.take());
    job.model = patch.model.or(job.model.take());
    job.summary = patch.summary.or(job.summary.take());
    let Some(state) = patch.state else { return };
    // "Done" from the list of what still runs is only a guess.
    match state {
        JobState::Running if !job.running() => {
            (job.ended_ms, job.summary) = (None, None);
        }
        JobState::Running => {}
        _ => job.ended_ms = job.ended_ms.or_else(|| Some(now_ms())),
    }
    job.state = state;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn news(id: &str) -> JobPatch {
        JobPatch {
            id: Some(id.into()),
            kind: Some(JobKind::Command),
            background: Some(true),
            ..JobPatch::default()
        }
    }

    #[test]
    fn a_job_is_told_of_only_when_it_changed() {
        let mut jobs = Jobs::default();
        let model = JobPatch { call: Some("c".into()), model: Some("Haiku".into()), ..JobPatch::default() };
        assert_eq!(jobs.take(model.clone()), None, "not announced yet");
        let started = JobPatch { call: Some("c".into()), title: Some("Look".into()), ..news("a") };
        assert_eq!(jobs.take(started).unwrap().model.as_deref(), Some("Haiku"));
        assert_eq!(jobs.take(model), None, "nothing new");
        let doing = JobPatch { id: Some("a".into()), doing: Some("Reading".into()), ..JobPatch::default() };
        let job = jobs.take(doing).unwrap();
        assert_eq!((job.title.as_str(), job.doing.as_deref()), ("Look", Some("Reading")));
        assert_eq!(jobs.take(JobPatch { id: Some("x".into()), ..JobPatch::default() }), None);
    }

    #[test]
    fn what_is_missing_from_the_running_list_has_ended() {
        let mut jobs = Jobs::default();
        jobs.take(news("a"));
        jobs.take(news("b"));
        jobs.take(JobPatch { background: Some(false), ..news("waited-for") });
        let ended = jobs.only(&["b".into()]);
        assert_eq!(ended.iter().map(|j| j.id.as_str()).collect::<Vec<_>>(), ["a"]);
        // The agent's own word comes after and wins.
        let stopped = JobPatch { id: Some("a".into()), state: Some(JobState::Stopped), ..JobPatch::default() };
        assert_eq!(jobs.take(stopped).unwrap().state, JobState::Stopped);
        assert_eq!(jobs.all_over().len(), 2);
        assert!(!jobs.any_running());
    }

    #[test]
    fn a_subagent_spoken_to_again_runs_again() {
        let mut jobs = Jobs::default();
        jobs.take(news("a"));
        let state = |state| JobPatch { state: Some(state), ..news("a") };
        assert!(jobs.take(state(JobState::Done)).unwrap().ended_ms.is_some());
        let again = jobs.take(state(JobState::Running)).unwrap();
        assert!(again.running() && again.ended_ms.is_none());
    }
}
