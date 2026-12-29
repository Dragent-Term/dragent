//! `dragent work`: what an agent on a work item task says and asks.

use super::{cmd, CommandSpec, flag};

pub(super) const WORK_SUBS: &[CommandSpec] = &[
    cmd("status", "The task, and what makes it done", 100.0, &[]),
    cmd(
        "ask",
        "Ask the work item's lead; waits for the answer (QUESTION)",
        96.0,
        &[],
    ),
    cmd(
        "report",
        "Tell the lead something that affects the plan (TEXT)",
        92.0,
        &[],
    ),
    cmd(
        "message",
        "Tell another role something (ROLE TEXT)",
        88.0,
        &[],
    ),
    cmd(
        "handoff",
        "Hand another role something to take over (ROLE TEXT)",
        84.0,
        &[],
    ),
    cmd("knowledge", "What the team has recorded", 86.0, &[]),
    cmd(
        "note",
        "Record a decision, discovery or limitation (TEXT)",
        86.0,
        &[flag(&["--kind"], "The kind of note", 80.0)],
    ),
    cmd(
        "submit",
        "Finish the task (alias: done)",
        94.0,
        &[
            flag(&["--summary"], "What you changed, how you checked it", 95.0),
            flag(
                &["--summary-file"],
                "Read the summary from FILE (- for stdin)",
                85.0,
            ),
        ],
    ),
    cmd("help", "Help for the work command", 70.0, &[]),
];
