//! Turns a conversation into the lines the chat view draws.
//!
//! A conversation is a flat list of [`Entry`]s: your messages, the agent's
//! replies, its steps (tool calls, thoughts), cards that need you (approvals,
//! questions, plans), and turn ends. [`layout`] groups them into turns and
//! decides what each turn shows: your message, the agent's output in order
//! (replies in full, steps on the guide line, back-to-back steps under one
//! tally), the turn timer (last while the turn runs so it stays above the
//! message box, under your message once it's done), and a card listing the
//! files the turn touched.
//!
//! Pure data, no UI, so the rules are unit tested here; the phone follows the
//! same rules.

use std::collections::{HashMap, HashSet};

/// What kind of work a step is: picks its icon and how it is counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StepKind {
    Read,
    Edit,
    Delete,
    Search,
    Execute,
    Fetch,
    Think,
    Agent,
    Plan,
    Other,
}

/// One tool call (or thought) as a line on the guide.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub id: String,
    pub kind: StepKind,
    /// "Read", "Edited", "Searched", "Running"…: what happened, or is happening.
    pub verb: Option<String>,
    /// A file the step read or changed, shown as a chip (its name).
    pub file: Option<String>,
    /// The rest of the line: a command (mono), a query, a URL, a description.
    pub label: String,
    /// The label is a command, set in a monospace face.
    pub mono: bool,
    /// What opens under the line when there is more than it shows.
    pub detail: Option<String>,
    pub added: Option<u32>,
    pub removed: Option<u32>,
    pub running: bool,
    pub failed: bool,
    /// When the step started (Unix ms), for a running step's seconds.
    pub started_at: Option<i64>,
}

/// What to say under a message of yours.
#[derive(Clone, Debug, PartialEq)]
pub enum YouNote {
    Sending,
    /// Not sent, and why.
    Failed(String),
    /// Waiting its turn.
    Queued,
    /// It joined the turn that was already running.
    Steered,
    /// For a subagent, passed on by the agent that has the chat.
    ToAgent { call: String, title: String, steered: bool },
    /// Not yours: a team, another agent or an automation wrote it.
    From { name: String, steered: bool },
}

impl YouNote {
    /// It joined a running turn, so it starts none.
    pub fn joined(&self) -> bool {
        matches!(self, YouNote::Steered | YouNote::ToAgent { steered: true, .. } | YouNote::From { steered: true, .. })
    }
}

/// A row of the conversation, before layout. `C` is a card only the caller
/// knows how to draw (an approval, a question, a plan).
#[derive(Clone, Debug)]
pub enum Entry<C> {
    You {
        id: String,
        text: String,
        at: Option<i64>,
        note: Option<YouNote>,
    },
    Reply {
        id: String,
        text: String,
        at: Option<i64>,
        streaming: bool,
    },
    Step {
        step: Step,
        at: Option<i64>,
    },
    Card {
        id: String,
        card: C,
        at: Option<i64>,
    },
    /// The agent finished a turn; `duration_ms` when it said how long it took.
    End {
        id: String,
        at: Option<i64>,
        duration_ms: Option<i64>,
    },
    /// The agent began a turn itself, with nothing sent to it.
    Woke {
        id: String,
        at: Option<i64>,
    },
}

impl<C> Entry<C> {
    pub(super) fn at(&self) -> Option<i64> {
        match self {
            Entry::You { at, .. }
            | Entry::Reply { at, .. }
            | Entry::Step { at, .. }
            | Entry::Card { at, .. }
            | Entry::Woke { at, .. }
            | Entry::End { at, .. } => *at,
        }
    }

    pub(super) fn id(&self) -> &str {
        match self {
            Entry::Step { step, .. } => &step.id,
            Entry::You { id, .. }
            | Entry::Reply { id, .. }
            | Entry::Card { id, .. }
            | Entry::Woke { id, .. }
            | Entry::End { id, .. } => id,
        }
    }
}

/// A file a finished turn changed, with its line counts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: String,
    pub name: String,
    pub added: u32,
    pub removed: u32,
}

/// A turn's timing line: what is happening while it runs, then how long it took.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clock {
    pub started_at: Option<i64>,
    pub completed_at: Option<i64>,
    pub running: bool,
    /// Held on something only you can answer.
    pub waiting: bool,
    /// What the agent is doing now, while the turn runs.
    pub now: Option<Activity>,
    /// Set for a finished turn that says how long it "Worked".
    pub fold: Option<Fold>,
}

/// "Reading tour.ts", and since when.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Activity {
    pub label: String,
    pub since: Option<i64>,
    /// The running step's kind, for its icon.
    pub kind: Option<StepKind>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fold {
    /// There is work to show or hide.
    pub hides: bool,
    pub open: bool,
}

/// How to lay a conversation out.
#[derive(Clone, Copy, Debug, Default)]
pub struct Options<'a> {
    /// The agent is on the latest turn.
    pub working: bool,
    /// And is held on something only you can answer.
    pub waiting: bool,
    /// Fold a finished turn's work under "Worked for …".
    pub fold: bool,
    /// Every finished turn has an [`Entry::End`], so one without it was cut
    /// off and gets no time.
    pub ended_only: bool,
    /// Keys of the lines the person opened.
    pub open: Option<&'a HashSet<String>>,
    /// A turn is running: a message still being sent waits below it.
    pub hold_sending: bool,
}

#[derive(Clone, Debug)]
pub enum Line<C> {
    You {
        key: String,
        id: String,
        text: String,
        at: Option<i64>,
        note: Option<YouNote>,
        turn_start: bool,
        /// Sent on a later day than what is above it.
        new_day: bool,
    },
    /// The agent went on by itself from here.
    Woke {
        key: String,
        turn_start: bool,
    },
    Clock {
        key: String,
        clock: Clock,
    },
    Reply {
        key: String,
        id: String,
        text: String,
        streaming: bool,
        /// The turn's last reply, settled: it gets Copy and its time.
        last_reply: bool,
        at: Option<i64>,
        /// Right under work (steps or the timer): sits closer.
        after_work: bool,
    },
    /// Back-to-back steps under one tally.
    Run {
        key: String,
        steps: Vec<Step>,
        active: bool,
    },
    /// A step on its own.
    Step {
        key: String,
        step: Step,
    },
    Card {
        key: String,
        card: C,
    },
    Changes {
        key: String,
        /// What names the turn: its first message, or its number.
        turn_id: String,
        files: Vec<ChangedFile>,
    },
}

impl<C> Line<C> {
    pub fn key(&self) -> &str {
        match self {
            Line::You { key, .. }
            | Line::Woke { key, .. }
            | Line::Clock { key, .. }
            | Line::Reply { key, .. }
            | Line::Run { key, .. }
            | Line::Step { key, .. }
            | Line::Card { key, .. }
            | Line::Changes { key, .. } => key,
        }
    }
}

/// Lay `entries` out as lines, keeping every step listed. `working`: the
/// agent is on the latest turn; `waiting`: and is held on something only you
/// can answer.
pub fn layout<C: Clone>(entries: &[Entry<C>], working: bool, waiting: bool) -> Vec<Line<C>> {
    layout_with(
        entries,
        &[],
        Options {
            working,
            waiting,
            ..Options::default()
        },
    )
}

fn note_of<C>(entry: &Entry<C>) -> Option<&YouNote> {
    match entry {
        Entry::You { note, .. } => note.as_ref(),
        _ => None,
    }
}

/// What starts a turn: a message, unless it joined a running one.
fn starts_turn<C>(entry: &Entry<C>) -> bool {
    matches!(entry, Entry::Woke { .. })
        || matches!(entry, Entry::You { note, .. } if !note.as_ref().is_some_and(YouNote::joined))
}

/// [`layout`] with folding. `pending` are messages not in the log yet; they
/// read as if they followed `entries`.
pub fn layout_with<C: Clone>(
    entries: &[Entry<C>],
    pending: &[Entry<C>],
    options: Options<'_>,
) -> Vec<Line<C>> {
    layout_of(entries.iter().chain(pending), options)
}

/// [`layout_with`] of rows that live in more than one place.
pub fn layout_of<'e, C: Clone + 'e>(
    entries: impl Iterator<Item = &'e Entry<C>>,
    options: Options<'_>,
) -> Vec<Line<C>> {
    let Options {
        working, waiting, ..
    } = options;
    // Split into turns: each starts at a run of your messages. Messages that
    // haven't reached the agent stay at the very end.
    let mut turns: Vec<Vec<&Entry<C>>> = Vec::new();
    let mut current: Vec<&Entry<C>> = Vec::new();
    let mut held: Vec<&Entry<C>> = Vec::new();
    let mut saw_agent = false;
    for entry in entries {
        let note = note_of(entry);
        if matches!(note, Some(YouNote::Queued | YouNote::Failed(_)))
            || (options.hold_sending && matches!(note, Some(YouNote::Sending)))
        {
            held.push(entry);
            continue;
        }
        if starts_turn(entry) {
            if saw_agent {
                turns.push(std::mem::take(&mut current));
                saw_agent = false;
            }
        } else {
            saw_agent = true;
        }
        current.push(entry);
    }
    if !current.is_empty() {
        turns.push(current);
    }

    let mut lines: Vec<Line<C>> = Vec::new();
    let mut last_day: Option<i64> = None;
    let count = turns.len();
    for (turn_index, turn) in turns.into_iter().enumerate() {
        let latest = turn_index + 1 == count;
        let yours: Vec<&Entry<C>> = turn.iter().copied().filter(|e| starts_turn(*e)).collect();
        let work: Vec<&Entry<C>> = turn.iter().copied().filter(|e| !starts_turn(*e)).collect();
        let ended = work.iter().any(|e| matches!(e, Entry::End { .. }));
        let running = latest && working && !ended;
        let sending = yours
            .iter()
            .any(|e| matches!(note_of(*e), Some(YouNote::Sending)));
        let start = yours
            .iter()
            .find_map(|e| e.at())
            .or_else(|| work.iter().find_map(|e| e.at()));
        let completed_at = if running {
            None
        } else {
            let duration = work.iter().find_map(|e| match e {
                Entry::End {
                    duration_ms: Some(ms),
                    ..
                } => Some(*ms),
                _ => None,
            });
            match (duration, start) {
                (Some(ms), Some(start)) => Some(start + ms),
                _ => work.iter().filter_map(|e| e.at()).max(),
            }
        };

        let turn_has_lines = !lines.is_empty();
        let new_day = options.ended_only && turn_has_lines && is_later_day(last_day, start);
        last_day = start.or(last_day);
        for (index, entry) in yours.iter().enumerate() {
            if let Entry::Woke { id, .. } = entry {
                lines.push(Line::Woke {
                    key: format!("woke:{id}"),
                    turn_start: index == 0 && turn_has_lines,
                });
            }
            if let Entry::You { id, text, at, note } = entry {
                lines.push(Line::You {
                    key: format!("you:{id}"),
                    id: id.clone(),
                    text: text.clone(),
                    at: *at,
                    note: note.clone(),
                    turn_start: index == 0 && turn_has_lines,
                    new_day: index == 0 && new_day,
                });
            }
        }
        if yours.is_empty() && work.is_empty() {
            continue;
        }
        let turn_id = || {
            yours
                .first()
                .or(work.first())
                .map(|e| e.id().to_string())
                .unwrap_or_else(|| turn_index.to_string())
        };
        let clock_live = running || (latest && sending && work.is_empty());
        let folding = options.fold && !clock_live && ended;
        let worked = folding || (options.ended_only && !clock_live && ended);
        let cut_off = options.ended_only && !clock_live && !ended;
        let clock_key = format!("clock:{}", turn_id());
        let fold = worked.then(|| Fold {
            hides: false,
            open: options.open.is_some_and(|open| open.contains(&clock_key)),
        });
        let mut clock = (clock_live || !(work.is_empty() || cut_off)).then(|| Line::Clock {
            key: clock_key,
            clock: Clock {
                started_at: start,
                completed_at,
                running: clock_live,
                waiting: running && waiting,
                now: running.then(|| activity(&work, waiting, start)),
                fold,
            },
        });
        // Running: the live line goes last so it sits just above the message box
        // and never scrolls away while output streams in. Finished: it moves
        // up under your message as the turn's duration.
        let mut clock_at = None;
        if !clock_live {
            if let Some(line) = clock.take() {
                clock_at = Some(lines.len());
                lines.push(line);
            }
        }
        let work_from = lines.len();

        let mut open_run: Option<usize> = None;
        let mut last_reply_at: Option<usize> = None;
        let mut files: Vec<ChangedFile> = Vec::new();
        let mut file_index: HashMap<String, usize> = HashMap::new();
        let end_run = |lines: &mut Vec<Line<C>>, open_run: &mut Option<usize>| {
            if let Some(at) = open_run.take() {
                if let Line::Run { steps, .. } = &lines[at] {
                    if steps.len() == 1 {
                        let step = steps[0].clone();
                        lines[at] = Line::Step {
                            key: format!("step:{}", step.id),
                            step,
                        };
                    }
                }
            }
        };
        for entry in &work {
            match entry {
                Entry::Step { step, .. } => {
                    if step.kind == StepKind::Edit
                        && !step.failed
                        && (step.added.is_some() || step.removed.is_some())
                    {
                        if let Some(name) = &step.file {
                            let path = step.detail.clone().unwrap_or_else(|| name.clone());
                            let at = *file_index.entry(path.clone()).or_insert_with(|| {
                                files.push(ChangedFile {
                                    path: path.clone(),
                                    name: name.clone(),
                                    added: 0,
                                    removed: 0,
                                });
                                files.len() - 1
                            });
                            files[at].added += step.added.unwrap_or(0);
                            files[at].removed += step.removed.unwrap_or(0);
                        }
                    }
                    // A subagent stands on its own: it opens to its conversation.
                    if step.kind == StepKind::Agent {
                        end_run(&mut lines, &mut open_run);
                        lines.push(Line::Step {
                            key: format!("step:{}", step.id),
                            step: step.clone(),
                        });
                        continue;
                    }
                    match open_run {
                        Some(at) => {
                            if let Line::Run { steps, .. } = &mut lines[at] {
                                steps.push(step.clone());
                            }
                        }
                        None => {
                            lines.push(Line::Run {
                                key: format!("run:{}", step.id),
                                steps: vec![step.clone()],
                                active: false,
                            });
                            open_run = Some(lines.len() - 1);
                        }
                    }
                }
                Entry::End { .. } | Entry::Woke { .. } => {}
                Entry::Reply {
                    id,
                    text,
                    at,
                    streaming,
                } => {
                    end_run(&mut lines, &mut open_run);
                    let after_work = matches!(
                        lines.last(),
                        Some(Line::Run { .. } | Line::Step { .. } | Line::Clock { .. })
                    );
                    lines.push(Line::Reply {
                        key: format!("reply:{id}"),
                        id: id.clone(),
                        text: text.clone(),
                        streaming: *streaming,
                        last_reply: false,
                        at: *at,
                        after_work,
                    });
                    last_reply_at = Some(lines.len() - 1);
                }
                Entry::Card { id, card, .. } => {
                    end_run(&mut lines, &mut open_run);
                    lines.push(Line::Card {
                        key: format!("card:{id}"),
                        card: card.clone(),
                    });
                }
                Entry::You { id, text, at, note } => {
                    end_run(&mut lines, &mut open_run);
                    lines.push(Line::You {
                        key: format!("you:{id}"),
                        id: id.clone(),
                        text: text.clone(),
                        at: *at,
                        note: note.clone(),
                        turn_start: false,
                        new_day: false,
                    });
                }
            }
        }
        if running {
            if let Some(at) = open_run {
                if at + 1 == lines.len() {
                    if let Line::Run { active, .. } = &mut lines[at] {
                        *active = true;
                    }
                }
            }
        }
        end_run(&mut lines, &mut open_run);
        if let Some(line) = clock {
            lines.push(line);
        }

        if !running {
            if let Some(at) = last_reply_at {
                if let Line::Reply {
                    streaming: false,
                    last_reply,
                    ..
                } = &mut lines[at]
                {
                    *last_reply = true;
                }
            }
            if !files.is_empty() {
                let card = Line::Changes {
                    key: format!("changes:{}", turn_id()),
                    turn_id: turn_id(),
                    files,
                };
                match last_reply_at {
                    Some(at) => lines.insert(at + 1, card),
                    None => lines.push(card),
                }
            }
        }
        if let (true, Some(clock_at)) = (folding, clock_at) {
            fold_work(&mut lines, work_from, clock_at);
        }
    }
    for entry in held {
        if let Entry::You { id, text, at, note } = entry {
            lines.push(Line::You {
                key: format!("you:{id}"),
                id: id.clone(),
                text: text.clone(),
                at: *at,
                note: note.clone(),
                turn_start: !lines.is_empty(),
                new_day: false,
            });
        }
    }
    lines
}

/// The local day of `at_ms`.
pub fn day_of(at_ms: i64) -> Option<chrono::NaiveDate> {
    use chrono::TimeZone;
    let time = chrono::Local.timestamp_millis_opt(at_ms).single()?;
    Some(time.date_naive())
}

fn is_later_day(before: Option<i64>, at: Option<i64>) -> bool {
    match (before.and_then(day_of), at.and_then(day_of)) {
        (Some(before), Some(day)) => day > before,
        _ => false,
    }
}

/// What a finished turn hides: its steps and the replies before the answer.
/// Cards, your messages, the files card and the subagents stay: each of those
/// opens to a conversation of its own.
fn fold_work<C>(lines: &mut Vec<Line<C>>, from: usize, clock_at: usize) {
    let hidden = |line: &Line<C>| match line {
        Line::Run { .. } => true,
        Line::Step { step, .. } => step.kind != StepKind::Agent,
        Line::Reply { last_reply, .. } => !*last_reply,
        _ => false,
    };
    if !lines[from..].iter().any(hidden) {
        return;
    }
    let mut open = false;
    if let Line::Clock {
        clock: Clock {
            fold: Some(fold), ..
        },
        ..
    } = &mut lines[clock_at]
    {
        fold.hides = true;
        open = fold.open;
    }
    if !open {
        let work = lines.split_off(from);
        lines.extend(work.into_iter().filter(|line| !hidden(line)));
    }
}

/// What to say on the live line.
fn activity<C>(work: &[&Entry<C>], waiting: bool, start: Option<i64>) -> Activity {
    let last_at = work.iter().rev().find_map(|e| e.at()).or(start);
    if waiting {
        return Activity {
            label: crate::i18n::translate(crate::chat::ids::CLOCK_WAITING, "Waiting for you"),
            since: last_at,
            kind: None,
        };
    }
    let running = work.iter().rev().find_map(|e| match e {
        Entry::Step { step, .. } if step.running => Some(step),
        _ => None,
    });
    if let Some(step) = running {
        return Activity {
            label: step_activity(step),
            since: step.started_at.or(last_at),
            kind: Some(step.kind),
        };
    }
    let writing = matches!(
        work.last(),
        Some(Entry::Reply {
            streaming: true,
            ..
        })
    );
    Activity {
        label: if writing {
            crate::i18n::translate(crate::chat::ids::VERB_WRITING, "Writing")
        } else {
            crate::i18n::translate(crate::terminal::ids::BLOCK_THINKING, "Thinking")
        },
        since: last_at,
        kind: None,
    }
}

fn step_activity(step: &Step) -> String {
    let subject = || match &step.file {
        Some(file) => file.clone(),
        None => first_line(&step.label, 60),
    };
    match (step.kind, &step.verb) {
        (StepKind::Think, _) => {
            crate::i18n::translate(crate::terminal::ids::BLOCK_THINKING, "Thinking")
        }
        // Said in words already.
        (StepKind::Execute, None) if !step.mono => subject(),
        (StepKind::Execute, _) => crate::i18n::translate_fmt(
            "chat.activity.running",
            "Running {subject}",
            &[("subject", &subject())],
        ),
        (StepKind::Agent, _) => crate::i18n::translate_fmt(
            "chat.activity.working-on",
            "Working on {subject}",
            &[("subject", &subject())],
        ),
        (StepKind::Plan, _) => {
            if step.file.is_none() {
                super::steps::verb_label(&step.label)
            } else {
                subject()
            }
        }
        (_, Some(verb)) => format!("{} {}", super::steps::verb_label(verb), subject())
            .trim_end()
            .to_string(),
        (_, None) => crate::i18n::translate_fmt(
            "chat.activity.using",
            "Using {subject}",
            &[("subject", &subject())],
        ),
    }
}

/// "6 commands · 3 edits · 2 reads": a tally of what a group of steps did.
pub fn run_summary(steps: &[Step]) -> String {
    const ORDER: &[(&[StepKind], (&str, &str), (&str, &str))] = &[
        (
            &[StepKind::Execute],
            (crate::chat::ids::TALLY_COMMAND_ONE, "{count} command"),
            (crate::chat::ids::TALLY_COMMAND_OTHER, "{count} commands"),
        ),
        (
            &[StepKind::Edit, StepKind::Delete],
            (crate::chat::ids::TALLY_EDIT_ONE, "{count} edit"),
            (crate::chat::ids::TALLY_EDIT_OTHER, "{count} edits"),
        ),
        (
            &[StepKind::Read],
            (crate::chat::ids::TALLY_READ_ONE, "{count} file read"),
            (crate::chat::ids::TALLY_READ_OTHER, "{count} files read"),
        ),
        (
            &[StepKind::Search],
            (crate::chat::ids::TALLY_SEARCH_ONE, "{count} search"),
            (crate::chat::ids::TALLY_SEARCH_OTHER, "{count} searches"),
        ),
        (
            &[StepKind::Fetch],
            (crate::chat::ids::TALLY_FETCH_ONE, "{count} fetch"),
            (crate::chat::ids::TALLY_FETCH_OTHER, "{count} fetches"),
        ),
        (
            &[StepKind::Agent, StepKind::Plan, StepKind::Other],
            (crate::chat::ids::TALLY_OTHER_ONE, "{count} other step"),
            (crate::chat::ids::TALLY_OTHER_OTHER, "{count} other steps"),
        ),
    ];
    let parts: Vec<String> = ORDER
        .iter()
        .filter_map(|(kinds, one, many)| {
            let count = steps.iter().filter(|s| kinds.contains(&s.kind)).count();
            (count > 0).then(|| {
                let count_s = count.to_string();
                let (key, english) = if count == 1 { *one } else { *many };
                crate::i18n::translate_fmt(key, english, &[("count", count_s.as_str())])
            })
        })
        .collect();
    // A group made only of thoughts has nothing to count.
    if parts.is_empty() {
        crate::i18n::translate(crate::chat::ids::TALLY_REASONING, "Reasoning").into()
    } else {
        parts.join(" · ")
    }
}

/// The kind most of a run's steps are (its icon).
pub fn dominant_kind(steps: &[Step]) -> StepKind {
    let mut counts: Vec<(StepKind, usize)> = Vec::new();
    for step in steps.iter().filter(|s| s.kind != StepKind::Think) {
        match counts.iter_mut().find(|(k, _)| *k == step.kind) {
            Some((_, n)) => *n += 1,
            None => counts.push((step.kind, 1)),
        }
    }
    counts
        .into_iter()
        .fold(
            (StepKind::Other, 0),
            |best, c| if c.1 > best.1 { c } else { best },
        )
        .0
}

/// "9s", "1m 24s", "1h 5m".
fn span(seconds: i64) -> String {
    match seconds {
        ..60 => crate::i18n::translate_fmt(
            crate::chat::ids::CLOCK_SECONDS,
            "{seconds}s",
            &[("seconds", &seconds.to_string())],
        ),
        60..3600 => crate::i18n::translate_fmt(
            crate::chat::ids::CLOCK_MINUTES_SECONDS,
            "{minutes}m {seconds}s",
            &[
                ("minutes", &(seconds / 60).to_string()),
                ("seconds", &(seconds % 60).to_string()),
            ],
        ),
        _ => crate::i18n::translate_fmt(
            "chat.clock.hours-minutes",
            "{hours}h {minutes}m",
            &[
                ("hours", &(seconds / 3600).to_string()),
                ("minutes", &(seconds % 3600 / 60).to_string()),
            ],
        ),
    }
}

/// How long a finished command took: "340ms", "1.2s", "1m 24s".
pub fn duration_words(ms: i64) -> String {
    match ms.max(0) {
        ms @ ..1000 => crate::i18n::translate_fmt(
            "chat.clock.milliseconds",
            "{ms}ms",
            &[("ms", &ms.to_string())],
        ),
        ms @ 1000..10_000 => crate::i18n::translate_fmt(
            "chat.clock.tenths",
            "{seconds}.{tenths}s",
            &[
                ("seconds", &(ms / 1000).to_string()),
                ("tenths", &(ms % 1000 / 100).to_string()),
            ],
        ),
        ms => span(ms / 1000),
    }
}

/// "Working · 12s" while running, "Done in 1m 3s" after ("Worked for …" when
/// the turn folds), "Waiting for you" when held.
pub fn clock_label(clock: &Clock, now_ms: i64) -> Option<String> {
    if clock.waiting {
        return Some(crate::i18n::translate(
            crate::chat::ids::CLOCK_WAITING,
            "Waiting for you",
        ));
    }
    let done = |seconds: Option<i64>| match (seconds, clock.fold) {
        (Some(seconds), Some(_)) if seconds > 0 => Some(crate::i18n::translate_fmt(
            "chat.clock.worked-for",
            "Worked for {span}",
            &[("span", &span(seconds))],
        )),
        (Some(seconds), None) if seconds > 0 => Some(crate::i18n::translate_fmt(
            crate::chat::ids::CLOCK_DONE,
            "Done in {span}",
            &[("span", &span(seconds))],
        )),
        // Something to open still needs a line to click.
        (_, Some(fold)) if fold.hides => {
            Some(crate::i18n::translate("chat.clock.worked", "Worked"))
        }
        _ => None,
    };
    let Some(start) = clock.started_at else {
        return if clock.running {
            Some(crate::i18n::translate(crate::chat::ids::CLOCK_WORKING, "Working").into())
        } else {
            done(None)
        };
    };
    let end = if clock.running {
        Some(now_ms)
    } else {
        clock.completed_at
    };
    let Some(end) = end else {
        return if clock.running {
            Some(crate::i18n::translate(
                crate::chat::ids::CLOCK_WORKING,
                "Working",
            ))
        } else {
            done(None)
        };
    };
    let seconds = ((end - start) / 1000).max(0);
    if clock.running {
        Some(crate::i18n::translate_fmt(
            crate::chat::ids::CLOCK_WORKING_ELAPSED,
            "Working · {span}",
            &[("span", &span(seconds))],
        ))
    } else {
        done(Some(seconds))
    }
}

/// "12s", "1m 3s": how long a step has been running.
pub fn running_time(started_at: i64, now_ms: i64) -> String {
    span(((now_ms - started_at) / 1000).max(0))
}

/// The first non-empty line of `text`, cut to `max` characters.
pub fn first_line(text: &str, max: usize) -> String {
    let line = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    if line.chars().count() > max {
        let cut: String = line.chars().take(max.saturating_sub(1)).collect();
        format!("{cut}…")
    } else {
        line.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn german_words_in_the_chat_tab() {
        let _guard = crate::i18n::test_lock().lock().unwrap();
        crate::i18n::set_main_ui_language("de");
        // The tally a finished run of steps shows in the tab ("2 edits").
        let steps = vec![step("a", StepKind::Edit), step("b", StepKind::Edit)];
        assert_eq!(run_summary(&steps), "2 Änderungen");
        // The step verb as drawn beside its file.
        assert_ne!(super::super::steps::verb_label("Edited"), "Edited");
        assert_ne!(super::super::steps::verb_label("Writing"), "Writing");
        crate::i18n::set_main_ui_language("en");
    }

    fn step(id: &str, kind: StepKind) -> Step {
        Step {
            id: id.into(),
            kind,
            verb: None,
            file: None,
            label: id.into(),
            mono: false,
            detail: None,
            added: None,
            removed: None,
            running: false,
            failed: false,
            started_at: None,
        }
    }
    fn you(id: &str, at: Option<i64>) -> Entry<()> {
        Entry::You {
            id: id.into(),
            text: id.into(),
            at,
            note: None,
        }
    }
    fn reply(id: &str, at: Option<i64>) -> Entry<()> {
        Entry::Reply {
            id: id.into(),
            text: id.into(),
            at,
            streaming: false,
        }
    }
    fn work(id: &str, kind: StepKind) -> Entry<()> {
        Entry::Step {
            step: step(id, kind),
            at: None,
        }
    }
    fn shape(lines: &[Line<()>]) -> Vec<String> {
        lines
            .iter()
            .map(|line| match line {
                Line::Run { steps, active, .. } => {
                    format!("run({}{})", steps.len(), if *active { "*" } else { "" })
                }
                Line::Step { step, .. } => format!("step:{}", step.id),
                Line::Reply { id, last_reply, .. } => {
                    format!("reply:{id}{}", if *last_reply { "!" } else { "" })
                }
                Line::You { id, .. } => format!("you:{id}"),
                Line::Changes { files, .. } => format!("changes({})", files.len()),
                Line::Clock { .. } => "clock".into(),
                Line::Woke { .. } => "woke".into(),
                Line::Card { .. } => "card".into(),
            })
            .collect()
    }

    #[test]
    fn a_turn_the_agent_began_itself_runs_on_its_own() {
        let end = Entry::End { id: "end".into(), at: Some(2), duration_ms: Some(1) };
        let woke = Entry::Woke { id: "2".into(), at: Some(5) };
        let entries = [you("a", Some(1)), reply("r", Some(2)), end, woke, work("c", StepKind::Execute)];
        let options = Options { working: true, ended_only: true, fold: true, ..Options::default() };
        let lines = layout_with(&entries, &[], options);
        assert_eq!(shape(&lines), ["you:a", "clock", "reply:r!", "woke", "step:c", "clock"]);
        assert!(matches!(lines.last(), Some(Line::Clock { clock, .. }) if clock.running));
    }

    #[test]
    fn subagents_stand_on_their_own() {
        let entries = [you("a", None), work("r", StepKind::Read), work("one", StepKind::Agent), work("two", StepKind::Agent)];
        assert_eq!(shape(&layout(&entries, true, false)), ["you:a", "step:r", "step:one", "step:two", "clock"]);
    }

    #[test]
    fn a_finished_turn_keeps_its_subagents_in_sight() {
        let end = Entry::End { id: "end".into(), at: Some(9), duration_ms: Some(9) };
        let entries = [you("a", Some(1)), work("r", StepKind::Read), work("one", StepKind::Agent), reply("r", Some(8)), end];
        let options = Options { ended_only: true, fold: true, ..Options::default() };
        assert_eq!(shape(&layout_with(&entries, &[], options)), ["you:a", "clock", "step:one", "reply:r!"]);
    }

    #[test]
    fn a_turn_on_a_later_day_says_so_once() {
        const DAY: i64 = 86_400_000;
        let end = |id: &str, at| Entry::<()>::End { id: id.into(), at: Some(at), duration_ms: None };
        let entries = [
            you("a", Some(DAY)),
            end("1", DAY + 1),
            you("b", Some(DAY + 2)),
            end("2", DAY + 3),
            you("c", Some(3 * DAY)),
            you("d", Some(3 * DAY + 1)),
        ];
        let options = Options { ended_only: true, ..Options::default() };
        let days: Vec<bool> = layout_with(&entries, &[], options)
            .iter()
            .filter_map(|line| match line {
                Line::You { new_day, .. } => Some(*new_day),
                _ => None,
            })
            .collect();
        assert_eq!(days, [false, false, true, false]);
    }

    #[test]
    fn a_finished_turn_groups_steps_and_marks_its_last_reply() {
        let lines = layout(
            &[
                you("q", None),
                reply("a1", None),
                work("1", StepKind::Read),
                work("2", StepKind::Execute),
                reply("a2", None),
                work("3", StepKind::Execute),
                reply("a3", None),
            ],
            false,
            false,
        );
        assert_eq!(
            shape(&lines),
            [
                "you:q",
                "clock",
                "reply:a1",
                "run(2)",
                "reply:a2",
                "step:3",
                "reply:a3!"
            ]
        );
    }

    #[test]
    fn while_working_the_trailing_run_is_active_and_the_timer_is_last() {
        let lines = layout(
            &[
                you("q", None),
                work("1", StepKind::Execute),
                work("2", StepKind::Execute),
            ],
            true,
            false,
        );
        assert_eq!(shape(&lines), ["you:q", "run(2*)", "clock"]);
        let entries = [
            you("q", Some(1_000)),
            reply("a1", Some(2_000)),
            work("1", StepKind::Execute),
            reply("a2", Some(9_000)),
        ];
        assert_eq!(
            shape(&layout(&entries, true, false)),
            ["you:q", "reply:a1", "step:1", "reply:a2", "clock"]
        );
        assert_eq!(
            shape(&layout(&entries, false, false)),
            ["you:q", "clock", "reply:a1", "step:1", "reply:a2!"]
        );
    }

    #[test]
    fn a_finished_turn_that_changed_files_lists_them_after_its_last_reply() {
        let edit = |id: &str, path: &str, added: u32, removed: u32| Entry::Step {
            step: Step {
                file: Some(path.rsplit('/').next().unwrap().into()),
                detail: Some(path.into()),
                added: Some(added),
                removed: Some(removed),
                ..step(id, StepKind::Edit)
            },
            at: None,
        };
        let lines = layout(
            &[
                you("q", None),
                edit("1", "/x/a.ts", 3, 1),
                edit("2", "/x/a.ts", 2, 0),
                edit("3", "/x/b.ts", 10, 0),
                reply("done", None),
            ],
            false,
            false,
        );
        assert_eq!(
            shape(&lines),
            ["you:q", "clock", "run(3)", "reply:done!", "changes(2)"]
        );
        let Line::Changes { files, .. } = &lines[4] else {
            panic!()
        };
        let view: Vec<_> = files
            .iter()
            .map(|f| (f.name.as_str(), f.added, f.removed))
            .collect();
        assert_eq!(view, [("a.ts", 5, 1), ("b.ts", 10, 0)]);
    }

    #[test]
    fn the_timer_reads_plainly() {
        let lines = layout(
            &[you("q", Some(1_000)), reply("a", Some(64_000))],
            false,
            false,
        );
        let Line::Clock { clock, .. } = &lines[1] else {
            panic!()
        };
        assert_eq!(clock_label(clock, 0).as_deref(), Some("Done in 1m 3s"));
        let live = layout(&[you("q", Some(1_000))], true, false);
        let Line::Clock { clock, .. } = &live[1] else {
            panic!()
        };
        assert_eq!(clock_label(clock, 13_500).as_deref(), Some("Working · 12s"));
        let held = layout(&[you("q", Some(1_000)), reply("a", None)], true, true);
        let Line::Clock { clock, .. } = &held[2] else {
            panic!()
        };
        assert_eq!(
            clock_label(clock, 5_000).as_deref(),
            Some("Waiting for you")
        );
    }

    #[test]
    fn a_group_is_tallied_by_what_it_did() {
        let steps = [
            step("1", StepKind::Execute),
            step("2", StepKind::Execute),
            step("3", StepKind::Edit),
            step("4", StepKind::Read),
        ];
        assert_eq!(run_summary(&steps), "2 commands · 1 edit · 1 file read");
        assert_eq!(run_summary(&[step("t", StepKind::Think)]), "Reasoning");
        assert_eq!(dominant_kind(&steps), StepKind::Execute);
        assert_eq!(first_line("\n  hello\nworld", 120), "hello");
        assert_eq!(first_line("abcdef", 4), "abc…");
    }

    fn finished(id: &str, ms: i64) -> Entry<()> {
        Entry::End {
            id: id.into(),
            at: Some(ms),
            duration_ms: Some(ms),
        }
    }
    fn folded<'a>(open: Option<&'a HashSet<String>>) -> Options<'a> {
        Options {
            fold: true,
            open,
            ..Options::default()
        }
    }
    fn failed(id: &str) -> Entry<()> {
        Entry::Step {
            step: Step {
                failed: true,
                ..step(id, StepKind::Execute)
            },
            at: None,
        }
    }

    #[test]
    fn a_finished_turn_folds_to_its_answer_and_cards() {
        let entries = [
            you("q", Some(1)),
            reply("a1", None),
            work("1", StepKind::Read),
            failed("2"),
            Entry::Card {
                id: "asked".into(),
                card: (),
                at: None,
            },
            work("3", StepKind::Execute),
            reply("a2", None),
            finished("end", 84_000),
        ];
        let shut = layout_with(&entries, &[], folded(None));
        assert_eq!(
            shape(&shut),
            ["you:q", "clock", "card", "reply:a2!"]
        );
        let Line::Clock { clock, key } = &shut[1] else {
            panic!()
        };
        assert_eq!(
            clock.fold,
            Some(Fold {
                hides: true,
                open: false
            })
        );
        assert_eq!(clock_label(clock, 0).as_deref(), Some("Worked for 1m 24s"));
        let open = HashSet::from([key.clone()]);
        let lines = layout_with(&entries, &[], folded(Some(&open)));
        assert_eq!(
            shape(&lines),
            [
                "you:q",
                "clock",
                "reply:a1",
                "run(2)",
                "card",
                "step:3",
                "reply:a2!"
            ]
        );
        // Turned off, nothing folds, and it still says how long it worked.
        let off = layout_with(
            &entries,
            &[],
            Options {
                fold: false,
                ended_only: true,
                ..folded(None)
            },
        );
        assert_eq!(shape(&off).len(), 7);
        let Line::Clock { clock, .. } = &off[1] else {
            panic!()
        };
        assert_eq!(clock_label(clock, 0).as_deref(), Some("Worked for 1m 24s"));
    }

    #[test]
    fn a_turn_that_was_cut_off_or_is_running_does_not_fold() {
        let entries = [
            you("q", Some(1)),
            work("1", StepKind::Read),
            work("2", StepKind::Read),
            reply("a", None),
        ];
        assert_eq!(
            shape(&layout_with(&entries, &[], folded(None))),
            ["you:q", "clock", "run(2)", "reply:a!"]
        );
        // Where every finished turn is marked, a cut-off one claims no time.
        let cut_off = layout_with(
            &entries,
            &[],
            Options {
                ended_only: true,
                ..folded(None)
            },
        );
        assert_eq!(shape(&cut_off), ["you:q", "run(2)", "reply:a!"]);
        let running = layout_with(
            &entries,
            &[],
            Options {
                working: true,
                ..folded(None)
            },
        );
        assert_eq!(shape(&running), ["you:q", "run(2)", "reply:a", "clock"]);
    }

    #[test]
    fn a_message_that_joins_a_turn_stays_inside_it_and_waiting_ones_go_last() {
        let steer = Entry::You {
            id: "s".into(),
            text: "also".into(),
            at: None,
            note: Some(YouNote::Steered),
        };
        let queued = Entry::You {
            id: "w".into(),
            text: "later".into(),
            at: None,
            note: Some(YouNote::Queued),
        };
        let entries = [
            you("q", None),
            work("1", StepKind::Read),
            steer,
            work("2", StepKind::Read),
        ];
        let lines = layout_with(
            &entries,
            &[queued],
            Options {
                working: true,
                ..Options::default()
            },
        );
        assert_eq!(
            shape(&lines),
            ["you:q", "step:1", "you:s", "step:2", "clock", "you:w"]
        );
    }

    #[test]
    fn the_live_line_says_what_is_happening() {
        let now = |entries: &[Entry<()>], waiting| {
            let lines = layout(entries, true, waiting);
            lines
                .iter()
                .find_map(|l| match l {
                    Line::Clock { clock, .. } => clock.now.clone(),
                    _ => None,
                })
                .unwrap()
        };
        let read = Entry::Step {
            step: Step {
                running: true,
                verb: Some("Reading".into()),
                file: Some("tour.ts".into()),
                started_at: Some(5),
                ..step("r", StepKind::Read)
            },
            at: Some(5),
        };
        assert_eq!(
            now(&[you("q", Some(1)), read.clone()], false),
            Activity {
                label: "Reading tour.ts".into(),
                since: Some(5),
                kind: Some(StepKind::Read)
            }
        );
        assert_eq!(
            now(&[you("q", Some(1)), read], true).label,
            "Waiting for you"
        );
        assert_eq!(
            now(&[you("q", Some(1))], false),
            Activity {
                label: "Thinking".into(),
                since: Some(1),
                kind: None
            }
        );
        let command = Entry::Step {
            step: Step {
                running: true,
                label: "pnpm test".into(),
                mono: true,
                ..step("c", StepKind::Execute)
            },
            at: None,
        };
        assert_eq!(
            now(&[you("q", None), command], false).label,
            "Running pnpm test"
        );
        let streaming = Entry::Reply {
            id: "a".into(),
            text: "a".into(),
            at: None,
            streaming: true,
        };
        assert_eq!(now(&[you("q", None), streaming], false).label, "Writing");
    }

    #[test]
    fn times_read_plainly() {
        assert_eq!(running_time(0, 9_400), "9s");
        assert_eq!(running_time(0, 84_000), "1m 24s");
        assert_eq!(running_time(0, 3_900_000), "1h 5m");
        assert_eq!(duration_words(340), "340ms");
        assert_eq!(duration_words(1_240), "1.2s");
        assert_eq!(duration_words(42_000), "42s");
    }
}
