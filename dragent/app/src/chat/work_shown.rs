//! How much of an agent's work a chat lists: every step, only those that need
//! a look, none, or just what was asked and answered.
//!
//! Nothing is lost by hiding it. A finished turn's "Worked for …" line opens
//! to all of it, and finding words looks through everything.

use super::layout::{Line, StepKind};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkShown {
    #[default]
    All,
    /// Steps that went well go as soon as they end.
    HideDone,
    /// No steps at all.
    Hide,
    /// Nor what the agent says on the way.
    AnswersOnly,
}

impl WorkShown {
    pub const ALL: [WorkShown; 4] = [
        WorkShown::All,
        WorkShown::HideDone,
        WorkShown::Hide,
        WorkShown::AnswersOnly,
    ];

    /// As chosen in Settings.
    pub fn chosen() -> WorkShown {
        crate::settings::AppSettings::global().chat_work_shown
    }

    pub fn label(self) -> String {
        use crate::i18n::translate;
        match self {
            WorkShown::All => translate("chat.work.all", "All steps"),
            WorkShown::HideDone => translate("chat.work.hide-done", "Hide steps that went well"),
            WorkShown::Hide => translate("chat.work.hide", "Hide all steps"),
            WorkShown::AnswersOnly => {
                translate("chat.work.answers-only", "Only messages and final answers")
            }
        }
    }
}

/// Take out of `lines` what `shown` hides. `on_the_way` tells the cards that
/// are part of the work; every other card stays, so whatever waits for the
/// person or went wrong is always there. A turn opened by hand is left whole.
pub fn trim<C>(lines: &mut Vec<Line<C>>, shown: WorkShown, on_the_way: impl Fn(&C) -> bool) {
    if shown == WorkShown::All {
        return;
    }
    let mut kept: Vec<Line<C>> = Vec::with_capacity(lines.len());
    // The turn's finished clock, among those kept.
    let mut clock_at: Option<usize> = None;
    let mut whole = false;
    for mut line in lines.drain(..) {
        let mut hid = false;
        match &mut line {
            Line::You { note, .. } if !note.as_ref().is_some_and(|note| note.joined()) => {
                (clock_at, whole) = (None, false);
            }
            Line::Woke { .. } => (clock_at, whole) = (None, false),
            Line::Clock { clock, .. } => {
                if let Some(fold) = clock.fold.filter(|_| !clock.running) {
                    (clock_at, whole) = (Some(kept.len()), fold.open);
                }
                // The step it would name is one of those hidden.
                if let (WorkShown::AnswersOnly, Some(now)) = (shown, &mut clock.now) {
                    if now.kind.take().is_some() {
                        now.label = crate::i18n::translate("chat.work.working", "Working");
                    }
                }
            }
            _ if whole => {}
            Line::Run { steps, .. } => {
                let had = steps.len();
                match shown {
                    WorkShown::HideDone => steps.retain(|step| step.running || step.failed),
                    _ => steps.clear(),
                }
                hid = steps.len() < had;
                if steps.is_empty() {
                    note_hidden(&mut kept, clock_at);
                    continue;
                }
                if let [step] = &steps[..] {
                    line = Line::Step {
                        key: format!("step:{}", step.id),
                        step: step.clone(),
                    };
                }
            }
            Line::Step { step, .. } => {
                let stays = shown == WorkShown::HideDone
                    // A subagent opens to a conversation of its own.
                    && (step.running || step.failed || step.kind == StepKind::Agent);
                if !stays {
                    note_hidden(&mut kept, clock_at);
                    continue;
                }
            }
            Line::Reply {
                last_reply,
                after_work,
                ..
            } => {
                if shown == WorkShown::AnswersOnly && !*last_reply {
                    note_hidden(&mut kept, clock_at);
                    continue;
                }
                *after_work = matches!(
                    kept.last(),
                    Some(Line::Run { .. } | Line::Step { .. } | Line::Clock { .. })
                );
            }
            Line::Card { card, .. } => {
                if shown == WorkShown::AnswersOnly && on_the_way(card) {
                    note_hidden(&mut kept, clock_at);
                    continue;
                }
            }
            Line::You { .. } | Line::Changes { .. } => {}
        }
        if hid {
            note_hidden(&mut kept, clock_at);
        }
        kept.push(line);
    }
    *lines = kept;
}

/// The turn's clock opens to what was hidden under it.
fn note_hidden<C>(kept: &mut [Line<C>], clock_at: Option<usize>) {
    if let Some(Line::Clock { clock, .. }) = clock_at.and_then(|at| kept.get_mut(at)) {
        if let Some(fold) = &mut clock.fold {
            fold.hides = true;
        }
    }
}

#[cfg(test)]
#[path = "work_shown_tests.rs"]
mod tests;
