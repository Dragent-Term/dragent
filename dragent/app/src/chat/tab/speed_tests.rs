//! A very long chat stays quick: opening it, a very long reply arriving in it,
//! and scrolling and typing meanwhile.

use std::sync::Arc;
use std::time::Duration;

use dragent_host::chat::*;
use uuid::Uuid;
use warpui::App;

use super::state::{News, Page};
use super::tests::{entry, reply};
use super::view_tests::Screen;
use crate::test_clock::Worked;

/// `count` entries of ordinary work: a message, a command and its output, a
/// file edited, an answer of a few paragraphs.
fn work(count: u64) -> Vec<Entry> {
    let answer = "The tour starts too early: it measures the page before the fonts are in.\n\n\
        - `tour.ts` waits for them now\n- the test covers a slow font\n\n\
        ```ts\nawait document.fonts.ready;\nstart(tour);\n```\n\nThat fixes the jump you saw.";
    (0..count)
        .map(|n| {
            let (seq, turn) = (n + 1, n / 10 + 1);
            let tool = |id: String, kind: &str, status| {
                ChatEvent::Tool(Tool {
                    id,
                    title: "pnpm test tour".into(),
                    kind: kind.into(),
                    status,
                    name: "Bash".into(),
                    files: Vec::new(),
                    changes: Vec::new(),
                    parent: None,
                    input: None,
                })
            };
            let done = |id: String| ChatEvent::ToolUpdate {
                id,
                title: None,
                status: Some(ToolStatus::Done),
                output: Some("ok 12 tests passed\n".repeat(12)),
                exit_code: Some(0),
                changes: Vec::new(),
                images: Vec::new(),
            };
            let event = match n % 10 {
                0 => ChatEvent::You {
                    id: Uuid::from_u128(1000 + u128::from(n)),
                    text: "Why does the tour jump on the first page?".into(),
                    files: Vec::new(),
                    steered: false,
                    from: None,
                },
                1 => ChatEvent::TurnStarted,
                2 => tool(format!("a{turn}"), "execute", ToolStatus::Running),
                3 => done(format!("a{turn}")),
                4 => reply("first", "Now the fix."),
                5 => tool(format!("b{turn}"), "read", ToolStatus::Running),
                6 => done(format!("b{turn}")),
                7 | 8 => reply("last", answer),
                _ => ChatEvent::TurnEnded {
                    end: TurnEnd::Finished,
                },
            };
            entry(seq, turn, event)
        })
        .collect()
}

fn middle(mut times: Vec<Duration>) -> Duration {
    times.sort();
    times[times.len() / 2]
}

#[test]
fn a_very_long_chat_stays_quick_while_a_very_long_reply_arrives() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = Screen::open(app, Vec::new(), None);
        screen.until("loaded", |view, _| view.loaded()).await;
        let mut seq = 5_000;
        let log: Vec<_> = work(seq).into_iter().map(Arc::new).collect();
        let before = Worked::now();
        let page = Page::new("claude", log, false);
        let read = before.elapsed();
        let before = Worked::now();
        screen.with(|view, ctx| view.hear_news(News::Loaded(page), ctx));
        let opened = before.elapsed();

        let turn = 9_000;
        seq += 1;
        let start = entry(seq, turn, ChatEvent::TurnStarted);
        screen.with(|view, ctx| view.hear_news(News::Entries(vec![start]), ctx));
        let section = "A paragraph of a dozen words that says nothing much at all here.\n\n\
            ```rust\nlet value = compute(input);\n```\n\n";
        let (mut heard, mut drawn) = (Vec::new(), Vec::new());
        // 20,000 words, 32 at a time.
        for _ in 0..625 {
            seq += 1;
            let news = News::Entries(vec![entry(seq, turn, reply("long", &section.repeat(2)))]);
            let before = Worked::now();
            let tab = screen.tab.clone();
            tab.update(&mut screen.app, |view, ctx| view.hear_news(news, ctx));
            heard.push(before.elapsed());
            let before = Worked::now();
            screen.draw();
            drawn.push(before.elapsed());
        }
        let of = |times: &[Duration]| (middle(times[..60].to_vec()), middle(times[565..].to_vec()));
        let mut scrolled = Vec::new();
        for by in 0..40 {
            let before = Worked::now();
            screen.scroll(if by < 30 { 900.0 } else { -900.0 });
            scrolled.push(before.elapsed());
        }
        let mut typed = Vec::new();
        for _ in 0..20 {
            let before = Worked::now();
            screen.with(|view, ctx| view.type_for_test("a", ctx));
            typed.push(before.elapsed());
        }
        // Generous, for a busy machine: a cost that grows with the chat or the
        // reply would pass these many times over.
        let slack = Duration::from_millis(30);
        for (what, times) in [("take in", &heard), ("draw", &drawn)] {
            let (first, last) = of(times);
            assert!(
                last < first * 4 + slack,
                "{what}: {first:?}, later {last:?}"
            );
        }
        for (what, time) in [("scroll", middle(scrolled)), ("type", middle(typed))] {
            assert!(time < Duration::from_millis(100), "{what}: {time:?}");
        }
        assert!(
            read + opened < Duration::from_secs(5),
            "{read:?} {opened:?}"
        );
    });
}
