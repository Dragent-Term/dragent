//! The chat on a paired phone. The phone draws it with the view it has for
//! Dragent's own agent, so the chat is put in that view's rows, and what the
//! phone asks is done as the same click here would do it. Everything goes
//! through `realtime::phone_agent`, inside the encrypted channel.

use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::time::Duration;

use dragent_host::chat::{Choice, Question, Waiting};
use serde_json::{json, Value};
use uuid::Uuid;
use warpui::r#async::Timer;
use warpui::ViewContext;
use web_time::Instant;

use super::state::ChatTab;
use super::view::ChatTabView;
use crate::chat::composer::ComposerEvent;
use crate::chat::form::options;
use crate::chat::from_events::{Ask, ChatCard, Conversation};
use crate::chat::layout::{Entry, Step, StepKind, YouNote};
use crate::chat::step_detail::{Body, Diff, DiffRow, RowKind};
use crate::realtime::phone_agent::{self, Command, Snapshot, MAX_BLOCKS};

/// The least time between two of them while the agent writes.
const PUBLISH_EVERY: Duration = Duration::from_millis(120);
/// Lines of a command's output worth sending.
const OUTPUT_LINES: usize = 80;

#[derive(Default)]
pub(super) struct Phone {
    published: Option<Instant>,
    /// The last change is still to be sent.
    due: bool,
}

/// A number a phone can hold exactly, the same every time for `key`.
fn number(key: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish() >> 11
}

/// How a phone names what it answers: part `at` of `question`.
fn reference(question: &Question, at: usize) -> Uuid {
    let half = |salt: &str| {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (salt, &question.id, at).hash(&mut hasher);
        hasher.finish()
    };
    Uuid::from_u64_pair(half("a"), half("b"))
}

fn note(words: impl Into<String>) -> Value {
    json!({"kind": "system_note", "text": words.into()})
}

fn diff_file(path: &str, diff: &Diff) -> Value {
    let lines: Vec<Value> = diff
        .rows
        .iter()
        .filter_map(|row| match row {
            DiffRow::Gap(_) => None,
            DiffRow::Line { kind, text, .. } => {
                let kind = match kind {
                    RowKind::Added => "add",
                    RowKind::Removed => "del",
                    RowKind::Context => "ctx",
                };
                Some(json!({"kind": kind, "text": text}))
            }
        })
        .take(phone_agent::MAX_DIFF_LINES)
        .collect();
    json!({"path": path, "added": diff.added, "removed": diff.removed, "lines": lines})
}

fn step(step: &Step, chat: &Conversation) -> Value {
    let detail = chat.detail(&step.id);
    if step.kind == StepKind::Think {
        let thought = match detail.map(|detail| detail.body) {
            Some(Body::Thought(text)) => text,
            _ => "",
        };
        return json!({"kind": "thinking", "content": thought, "complete": !step.running});
    }
    let status = match () {
        _ if step.running => "running",
        _ if step.failed => "error",
        _ => "done",
    };
    let what = match &step.file {
        Some(file) if step.label.is_empty() => file.clone(),
        Some(file) => format!("{file} {}", step.label),
        None => step.label.clone(),
    };
    let (name, args) = match &step.verb {
        Some(verb) => (verb.clone(), what),
        None => (what, String::new()),
    };
    let mut row = json!({"kind": "tool_step", "name": name, "args": args, "status": status});
    let Some(detail) = detail else { return row };
    row["duration_ms"] = json!(detail.took_ms);
    match detail.body {
        Body::Command { output, .. }
        | Body::Output { output, .. }
        | Body::Agent { output, .. }
        | Body::Mcp { output, .. }
        | Body::Browser { output, .. } => {
            let (tail, above) = output.tail(OUTPUT_LINES);
            row["result"] = json!(if above > 0 { format!("…\n{tail}") } else { tail.to_string() });
        }
        Body::Diff { path, diff } => row["diff"] = json!({"files": [diff_file(path, diff)]}),
        Body::Thought(_) => {}
        Body::Read { lines, .. } => {
            row["result"] = json!(first_lines(lines.lines.iter().map(|line| line.text.as_str())));
        }
        Body::Search { files, .. } => {
            let lines = files.iter().flat_map(|file| {
                let found = file.matches.iter();
                std::iter::once(file.path.clone())
                    .chain(found.map(|found| format!("  {}: {}", found.line, found.text)))
            });
            row["result"] = json!(first_lines(lines));
        }
        Body::Paths { files } => row["result"] = json!(first_lines(files.iter())),
        Body::Web { search } => {
            let hits = search.hits.iter().map(|hit| format!("{}\n{}", hit.title, hit.url));
            row["result"] = json!(first_lines(hits));
        }
        Body::Page { text, .. } => row["result"] = json!(first_lines(text.lines())),
    }
    row
}

/// What reads from its start, cut to what the phone shows of a step.
fn first_lines<T: ToString>(lines: impl Iterator<Item = T>) -> String {
    let mut lines = lines.map(|line| line.to_string());
    let mut shown: Vec<String> = lines.by_ref().take(OUTPUT_LINES).collect();
    if lines.next().is_some() {
        shown.push("…".into());
    }
    shown.join("\n")
}

/// The question's part being answered on this computer, or else the first.
fn asked(ask: &Ask, chat: &ChatTab) -> Value {
    let question = &ask.question;
    let Some(form) = &question.form else {
        let name = json!(reference(question, 0).to_string());
        if let Some(plan) = &ask.plan {
            return json!({"kind": "plan_review", "ref": name, "content": plan, "status": "pending"});
        }
        let files: Vec<&str> = ask.diffs.iter().map(|(path, _)| path.as_str()).collect();
        let what = ask.command.clone().unwrap_or_else(|| files.join("\n"));
        let why = match &ask.reason {
            Some(reason) => format!("{}\n{reason}", ask.title),
            None => ask.title.clone(),
        };
        return json!({"kind": "approval", "ref": name, "command": what, "reason": why, "status": "pending"});
    };
    let open = chat.form().filter(|(open, ..)| open.id == question.id);
    let at = open.as_ref().map_or(0, |(_, _, filling)| filling.at);
    let Some(field) = form.fields.get(at) else {
        // A page to sign in on, which opens on this computer.
        return note(format!("{}: {}", ask.title, form.message));
    };
    if field.secret {
        let words = crate::i18n::translate_fmt(
            "chat.phone.secret",
            "{question} Answer this one on your computer: it is a password or key.",
            &[("question", &field.question)],
        );
        return note(words);
    }
    let choices = options(field);
    let picked: Vec<&str> = choices
        .iter()
        .filter(|option| open.as_ref().is_some_and(|(_, _, filling)| filling.is_picked(&option.value)))
        .map(|option| option.label.as_str())
        .collect();
    json!({
        "kind": "question",
        "ref": reference(question, at).to_string(),
        "header": field.title,
        "question": if field.question.is_empty() { &form.message } else { &field.question },
        "options": choices.iter().map(|option| &option.label).collect::<Vec<_>>(),
        "descriptions": choices.iter().map(|option| &option.about).collect::<Vec<_>>(),
        "picked": picked,
        "multi": field.many,
        "custom": field.other || choices.is_empty(),
        "index": at,
        "count": form.fields.len(),
        "status": "pending",
    })
}

fn card(card: &ChatCard, chat: &ChatTab) -> Value {
    match card {
        ChatCard::Ask(ask) => asked(ask, chat),
        ChatCard::Answered { choice, subject, allowed } => json!({
            "kind": "approval",
            "command": subject,
            "reason": choice,
            "status": if *allowed { "approved" } else { "rejected" },
        }),
        ChatCard::Replied(answers) => {
            let lines: Vec<String> = answers.iter().map(|(asked, said)| format!("{asked}: {said}")).collect();
            note(lines.join("\n"))
        }
        ChatCard::Plan(plan) => {
            let status = if plan.said.as_ref().is_some_and(|(_, go)| *go) { "approved" } else { "refining" };
            json!({"kind": "plan_review", "content": plan.text, "status": status})
        }
        ChatCard::Unanswered { subject } => json!({"kind": "approval", "command": subject, "reason": "", "status": "rejected"}),
        ChatCard::Note(words) | ChatCard::Divider(words) => note(words.clone()),
        ChatCard::Tasks(items) => {
            let items: Vec<Value> = items.iter().map(|item| json!({"content": item.text, "status": item.status})).collect();
            json!({"kind": "todos", "items": items})
        }
        ChatCard::Stopped { title, detail, can_continue: true } if detail.is_empty() => {
            json!({"kind": "turn_end", "status_note": title})
        }
        ChatCard::Stopped { title, detail, .. } if detail.is_empty() => json!({"kind": "error", "message": title}),
        ChatCard::Stopped { title, detail, .. } => json!({"kind": "error", "message": format!("{title}\n{detail}")}),
        ChatCard::Page(page) => note(page.title.clone()),
        ChatCard::Pull(pull) => note(pull.url.clone()),
        ChatCard::Worker(worker) => note(format!("{} · {}", worker.title, worker.doing)),
        ChatCard::TeamOver(over) => note(over.said.clone()),
        ChatCard::Limit { message, .. } => json!({"kind": "error", "message": message}),
        ChatCard::HandedOver { agent, .. } => note(format!("{agent} goes on from here")),
    }
}

/// The conversation as the phone's rows, newest last.
pub(super) fn snapshot(chat: &ChatTab) -> Snapshot {
    let conversation = chat.conversation();
    let mut taken = HashSet::new();
    let mut rows = Vec::new();
    let mut add = |key: &str, at: Option<i64>, mut value: Value| {
        // Two rows of one name would make the phone give up on all of them.
        let id = number(key);
        if taken.insert(id) {
            value["id"] = json!(id);
            value["ts_ms"] = json!(at.unwrap_or(0));
            rows.push((id, value));
        }
    };
    let all = conversation.rows();
    for entry in &all[all.len().saturating_sub(MAX_BLOCKS)..] {
        let (key, at, value) = match entry {
            Entry::You { id, text, at, note } => {
                let mut value = json!({"kind": "user_query", "text": text});
                if let Some(YouNote::From { name, .. }) = note {
                    let name = crate::chat::passed_on::guest(name).unwrap_or_else(|| name.clone());
                    value["author"] = json!({"display_name": name});
                }
                (id, at, value)
            }
            Entry::Reply { id, text, at, streaming } => {
                (id, at, json!({"kind": "agent_message", "text": text, "streaming": streaming}))
            }
            Entry::Step { step: held, at } => (&held.id, at, step(held, conversation)),
            Entry::Card { id, card: held, at } => (id, at, card(held, chat)),
            Entry::End { id, at, duration_ms } => (id, at, json!({"kind": "turn_end", "duration_ms": duration_ms})),
            Entry::Woke { .. } => continue,
        };
        add(key, *at, value);
    }
    for ask in conversation.asks() {
        add(&format!("ask:{}", ask.question.id), None, asked(ask, chat));
    }
    for Waiting { id, text, .. } in chat.chat().into_iter().flat_map(|chat| &chat.waiting) {
        add(&format!("waiting:{id}"), None, json!({"kind": "queued", "ref": id.to_string(), "text": text}));
    }
    if let Some(trouble) = chat.trouble() {
        add("trouble", None, json!({"kind": "error", "message": trouble}));
    }
    phone_agent::bounded(rows, chat.working(), all.len() > MAX_BLOCKS)
}

/// The open question a phone means, and its part.
fn question_named(chat: &ChatTab, name: Uuid) -> Option<(&Question, usize)> {
    let mut open = chat.conversation().asks().iter().map(|ask| &ask.question);
    open.find_map(|question| {
        let parts = question.form.as_ref().map_or(1, |form| form.fields.len());
        (0..parts).find(|at| reference(question, *at) == name).map(|at| (question, at))
    })
}

/// Which of a question's choices `wanted` stands for, the first kind first.
fn choice<'a>(question: &'a Question, wanted: &[&str]) -> Option<&'a Choice> {
    wanted.iter().find_map(|kind| question.choices.iter().find(|choice| choice.kind == *kind))
}

impl ChatTabView {
    pub(super) fn listen_to_phone(&self, ctx: &mut ViewContext<Self>) {
        ctx.spawn_stream_local(
            phone_agent::register(self.pane_uuid()),
            |view, command, ctx| view.from_phone(command, ctx),
            |_, _| {},
        );
    }

    /// The chat changed: a phone that has it open is told, not too often.
    pub(super) fn tell_phone(&mut self, ctx: &mut ViewContext<Self>) {
        if self.phone.due || !phone_agent::watched(self.pane_uuid()) {
            return;
        }
        let wait = self.phone.published.map_or(Duration::ZERO, |at| PUBLISH_EVERY.saturating_sub(at.elapsed()));
        if wait.is_zero() {
            return self.publish();
        }
        self.phone.due = true;
        ctx.spawn(Timer::after(wait), |view, _, _| {
            view.phone.due = false;
            view.publish();
        });
    }

    fn publish(&mut self) {
        self.phone.published = Some(Instant::now());
        phone_agent::publish(self.pane_uuid(), snapshot(&self.chat));
    }

    fn from_phone(&mut self, command: Command, ctx: &mut ViewContext<Self>) {
        match command {
            Command::Refresh => {}
            Command::Submit(text) => {
                let send = ComposerEvent::Send { id: Uuid::new_v4(), text, files: Vec::new(), steer: false };
                self.from_box(send, ctx);
            }
            Command::Stop => self.from_box(ComposerEvent::Stop, ctx),
            Command::Approve(name) | Command::ApprovePlan(name) => self.choose_from_phone(name, &["allow_once", "allow_always"], ctx),
            Command::ApproveAlways(name) => self.choose_from_phone(name, &["allow_always", "allow_once"], ctx),
            Command::Reject(name) | Command::RefinePlan(name) => {
                self.choose_from_phone(name, &["reject_once", "reject_always"], ctx)
            }
            Command::Answer { id, option } => self.fill_from_phone(id, ctx, |view, ctx| {
                let picked = view.chat.form().and_then(|(_, form, filling)| {
                    let all = options(filling.field(form)?);
                    all.iter().position(|held| held.label == option)
                });
                if let Some(at) = picked {
                    view.pick_option(at, ctx);
                }
            }),
            Command::ConfirmAnswer(id) => self.fill_from_phone(id, ctx, |view, ctx| view.next_part(ctx)),
            Command::AnswerText { id, text } => self.fill_from_phone(id, ctx, |view, ctx| {
                view.chat.fill(|form, filling| filling.write(form, &text));
                view.next_part(ctx);
            }),
            Command::CancelQueued(id) => self.from_box(ComposerEvent::RemoveWaiting { id }, ctx),
            Command::Models(reply) => reply.send(self.models_for_phone()),
            Command::SetModel { id, reply, .. } => {
                // The first row stands for the agent's own default.
                let known = self.box_state().models.iter().any(|model| model.id == id);
                if known {
                    self.from_box(ComposerEvent::Model(id), ctx);
                }
                reply.send(self.models_for_phone());
            }
        }
        // It sees what came of it at once.
        self.publish();
    }

    fn choose_from_phone(&mut self, name: Uuid, wanted: &[&str], ctx: &mut ViewContext<Self>) {
        let found = question_named(&self.chat, name)
            .and_then(|(question, _)| Some((question.id.clone(), choice(question, wanted)?.id.clone())));
        if let Some((question, choice)) = found {
            self.answer(&question, &choice, ctx);
            self.settle(ctx);
        }
    }

    /// Do `what` while part `name` of a form is the one being answered.
    fn fill_from_phone(&mut self, name: Uuid, ctx: &mut ViewContext<Self>, what: impl FnOnce(&mut Self, &mut ViewContext<Self>)) {
        let now = self.chat.form().map(|(question, _, filling)| reference(question, filling.at));
        if now == Some(name) {
            what(self, ctx);
        }
    }

    fn models_for_phone(&self) -> Value {
        let state = self.box_state();
        json!({
            "available": !state.models.is_empty(),
            "current": {"id": state.model.unwrap_or_default(), "effort": null},
            "choices": state
                .models
                .iter()
                .filter(|model| !model.id.is_empty())
                .take(300)
                .map(|model| json!({"id": model.id, "label": model.name, "effort": null}))
                .collect::<Vec<_>>(),
        })
    }
}

impl Drop for ChatTabView {
    fn drop(&mut self) {
        phone_agent::unregister(self.pane_uuid());
    }
}

#[cfg(test)]
#[path = "phone_tests.rs"]
mod tests;
