use super::*;
use crate::chat::layout::{layout_with, Entry, Options, Step, YouNote};

fn step(id: &str, failed: bool, running: bool) -> Entry<&'static str> {
    let step = Step {
        id: id.into(),
        kind: StepKind::Execute,
        verb: None,
        file: None,
        label: id.into(),
        mono: true,
        detail: None,
        added: None,
        removed: None,
        running,
        failed,
        started_at: None,
    };
    Entry::Step { step, at: Some(2) }
}

fn you(id: &str, note: Option<YouNote>) -> Entry<&'static str> {
    Entry::You {
        id: id.into(),
        text: id.into(),
        at: Some(1),
        note,
    }
}

fn reply(id: &str) -> Entry<&'static str> {
    Entry::Reply {
        id: id.into(),
        text: id.into(),
        at: Some(3),
        streaming: false,
    }
}

fn card(card: &'static str) -> Entry<&'static str> {
    Entry::Card {
        id: card.into(),
        card,
        at: Some(3),
    }
}

fn end(id: &str) -> Entry<&'static str> {
    Entry::End {
        id: id.into(),
        at: Some(9),
        duration_ms: Some(8),
    }
}

/// A finished turn and one at work, as `shown` lists them.
fn listed(shown: WorkShown, open: &[&str]) -> Vec<String> {
    let entries = [
        you("a", None),
        step("s1", false, false),
        reply("way"),
        card("tasks"),
        reply("answer"),
        end("e1"),
        you("b", None),
        step("s2", false, false),
        step("s3", true, false),
        step("s4", false, true),
        you("more", Some(YouNote::Steered)),
        reply("sofar"),
        card("ask"),
        step("s5", false, false),
    ];
    let open = open.iter().map(|key| key.to_string()).collect();
    let options = Options {
        working: true,
        fold: true,
        ended_only: true,
        open: Some(&open),
        ..Options::default()
    };
    let mut lines = layout_with(&entries, &[], options);
    trim(&mut lines, shown, |card| *card == "tasks");
    lines
        .iter()
        .map(|line| match line {
            Line::Run { steps, .. } => steps
                .iter()
                .map(|step| step.id.as_str())
                .collect::<Vec<_>>()
                .join("+"),
            Line::Clock { clock, .. } => match clock.fold {
                Some(fold) if fold.hides => "clock…".into(),
                _ => "clock".into(),
            },
            other => other.key().to_string(),
        })
        .collect()
}

#[test]
fn each_choice_hides_more_and_never_what_waits_for_the_person() {
    let first = ["you:a", "clock…", "card:tasks", "reply:answer"];
    let all = [
        &first[..],
        &[
            "you:b",
            "s2+s3+s4",
            "you:more",
            "reply:sofar",
            "card:ask",
            "step:s5",
            "clock",
        ],
    ]
    .concat();
    assert_eq!(listed(WorkShown::All, &[]), all);
    let done = [
        &first[..],
        &[
            "you:b",
            "s3+s4",
            "you:more",
            "reply:sofar",
            "card:ask",
            "clock",
        ],
    ]
    .concat();
    assert_eq!(listed(WorkShown::HideDone, &[]), done);
    let none = [
        &first[..],
        &["you:b", "you:more", "reply:sofar", "card:ask", "clock"],
    ]
    .concat();
    assert_eq!(listed(WorkShown::Hide, &[]), none);
    assert_eq!(
        listed(WorkShown::AnswersOnly, &[]),
        [
            "you:a",
            "clock…",
            "reply:answer",
            "you:b",
            "you:more",
            "card:ask",
            "clock"
        ]
    );
}

#[test]
fn a_turn_opened_by_hand_shows_all_of_its_work() {
    let lines = listed(WorkShown::AnswersOnly, &["clock:a"]);
    assert_eq!(
        lines[..6],
        [
            "you:a",
            "clock…",
            "step:s1",
            "reply:way",
            "card:tasks",
            "reply:answer"
        ]
    );
    assert_eq!(lines[6..], ["you:b", "you:more", "card:ask", "clock"]);
}
