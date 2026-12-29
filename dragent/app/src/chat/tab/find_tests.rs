use dragent_host::chat::*;
use uuid::Uuid;

use super::*;
use crate::chat::tab::tests::{entry, reply};

fn asked(seq: u64, turn: u64, text: &str) -> dragent_host::chat::Entry {
    let id = Uuid::from_u128(u128::from(seq));
    entry(seq, turn, ChatEvent::You { id, text: text.into(), files: Vec::new(), steered: false, from: None })
}

fn at(search: &Search) -> (String, usize) {
    let hit = search.at().expect("at a match");
    (hit.line.clone(), hit.nth)
}

#[test]
fn the_newest_match_comes_first_and_steps_go_round() {
    let log = [
        asked(1, 1, "Why does the tour jump?"),
        entry(2, 1, reply("a", "The **tour** starts early. A Tour waits now.")),
        asked(3, 2, "Thanks"),
    ];
    let conversation = Conversation::from_entries("Claude Code", &log);
    let mut search = Search::default();
    search.set_query("TOUR");
    search.read(&conversation);
    search.step(1);
    assert_eq!(at(&search), ("reply:1:a".into(), 1));
    assert_eq!(search.label(false).as_deref(), Some("3 of 3"));
    search.step(1);
    assert_eq!(at(&search), (format!("you:{}", Uuid::from_u128(1)), 0));
    search.step(-1);
    search.step(-1);
    assert_eq!(at(&search), ("reply:1:a".into(), 0));
    assert_eq!(search.label(false).as_deref(), Some("2 of 3"));

    // More of the reply arrives: the match being looked at stays the one.
    let mut more = log[..2].to_vec();
    more.push(entry(3, 1, reply("a", " One more tour.")));
    search.read(&Conversation::from_entries("Claude Code", &more));
    assert_eq!(at(&search), ("reply:1:a".into(), 0));
    assert_eq!(search.label(false).as_deref(), Some("2 of 4"));

    search.set_query("nowhere");
    search.read(&conversation);
    assert_eq!(search.step(1), None);
    assert_eq!(search.label(false).as_deref(), Some("No matches"));
}

#[test]
fn a_match_is_found_in_the_block_that_shows_it() {
    let mut search = Search::default();
    search.set_query("tour");
    let rows = [
        ("reply:1:a".into(), "The tour, the tour.".to_string()),
        ("reply:1:a#1".into(), "```\none\ntwo\ntour\n```".to_string()),
    ];
    assert_eq!(search.row_of(&rows, 1, 80), Some(("reply:1:a".into(), 1, 0)));
    assert_eq!(search.row_of(&rows, 2, 80), Some(("reply:1:a#1".into(), 0, 2)));
}
