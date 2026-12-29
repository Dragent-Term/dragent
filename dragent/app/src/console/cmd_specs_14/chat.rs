//! `dragent chat`: what an agent can show in the chat it talks in.

use super::{cmd, flag, group, CommandSpec};

pub(super) const SUBS: &[CommandSpec] = &[
    cmd("guide", "What a reply can hold besides text", 100.0, &[]),
    cmd(
        "show",
        "Show an HTML page in the conversation (FILE)",
        96.0,
        &[flag(&["--title"], "The page's title (TITLE)", 90.0)],
    ),
    cmd(
        "preview",
        "Draw an HTML page out of sight (FILE)",
        92.0,
        &[
            flag(&["--width"], "The page's width in pixels (N)", 90.0),
            flag(&["--out"], "Where to save the picture (FILE)", 85.0),
        ],
    ),
    group("goal", "The goal this chat works towards", 88.0, GOAL_SUBS),
];

const GOAL_SUBS: &[CommandSpec] = &[
    cmd(
        "reached",
        "Say the goal is reached",
        100.0,
        &[flag(&["--note"], "What proves it (TEXT)", 90.0)],
    ),
    cmd(
        "stuck",
        "Say you can't go on without the person",
        96.0,
        &[flag(&["--note"], "What stops you (TEXT)", 90.0)],
    ),
];
