use std::cell::RefCell;
use std::rc::Rc;

use dragent_host::chat::*;
use uuid::Uuid;
use warpui::App;

use super::looked::testing::FRONT;
use super::state::{ChatTab, Happened, News, Page};
use super::tests::{chat, entry, turns, you};
use super::view_tests::Screen;
use super::ChatTabEvent;

fn seen_up_to(screen: &Screen) -> Vec<u64> {
    let requests = screen.host.requests();
    let seqs = requests.iter().filter_map(|request| match request {
        ChatRequest::MarkSeen { seq, .. } => Some(*seq),
        _ => None,
    });
    seqs.collect()
}

fn turn(first: u64, turn: u64) -> Vec<Entry> {
    let end = ChatEvent::TurnEnded {
        end: TurnEnd::Finished,
    };
    vec![
        entry(first, turn, you(500 + u128::from(first), "Go on")),
        entry(first + 1, turn, ChatEvent::TurnStarted),
        entry(first + 2, turn, end),
    ]
}

#[test]
fn a_chat_is_seen_once_its_end_is_in_front_of_the_person() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        FRONT.set(Some(false));
        let mut screen = Screen::open(app, turns(1), None);
        screen.until("loaded", |view, _| view.loaded()).await;
        let news: Rc<RefCell<usize>> = Default::default();
        let (tab, count) = (screen.tab.clone(), news.clone());
        screen.app.update(|ctx| {
            ctx.subscribe_to_view(&tab, move |_, event, _| {
                if matches!(event, ChatTabEvent::Happened(Happened::Seen)) {
                    *count.borrow_mut() += 1;
                }
            })
        });
        // The window is behind another one.
        screen.with(|view, ctx| view.hear_news(News::Chat(chat(ChatState::Idle)), ctx));
        assert!(seen_up_to(&screen).is_empty());

        FRONT.set(Some(true));
        screen.with(|view, ctx| view.window_came_forward(ctx));
        screen
            .until("told", |_, host| !host.requests().is_empty())
            .await;
        for _ in 0..200 {
            if !seen_up_to(&screen).is_empty() {
                break;
            }
            warpui::r#async::Timer::after(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!((seen_up_to(&screen), *news.borrow()), (vec![4], 1));

        // Not while the agent works, and then once.
        screen.with(|view, ctx| {
            view.hear_news(News::Chat(chat(ChatState::Working)), ctx);
            view.hear_news(News::Entries(turn(5, 2)), ctx);
        });
        assert_eq!(*news.borrow(), 1);
        screen.with(|view, ctx| {
            for _ in 0..3 {
                view.hear_news(News::Chat(chat(ChatState::Idle)), ctx);
            }
        });
        for _ in 0..200 {
            if seen_up_to(&screen).len() > 1 {
                break;
            }
            warpui::r#async::Timer::after(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!((seen_up_to(&screen), *news.borrow()), (vec![4, 7], 2));

        // A chat behind another tab isn't seen.
        screen.with(|view, ctx| {
            view.set_active(false, ctx);
            view.hear_news(News::Entries(turn(8, 3)), ctx);
        });
        warpui::r#async::Timer::after(std::time::Duration::from_millis(50)).await;
        assert_eq!(seen_up_to(&screen), [4, 7]);
        FRONT.set(None);
    });
}

#[test]
fn what_was_seen_elsewhere_is_no_news_here() {
    let page = || {
        let entries = turns(2).into_iter().map(std::sync::Arc::new).collect();
        News::Loaded(Page::new("claude", entries, false))
    };
    let record = |seen| {
        let mut chat = chat(ChatState::Idle);
        chat.more.seen_seq = Some(seen);
        News::Chat(chat)
    };
    // The saved tab knew less than the chat's record.
    let mut tab = ChatTab::reopened(Uuid::from_u128(1), "claude", 4);
    assert_eq!(tab.take(page()), [Happened::EndedBefore { failed: false }]);
    assert_eq!(tab.take(record(8)), [Happened::Seen]);
    assert_eq!(tab.seen(), 8);
    // Neither does an older record take anything back.
    assert!(tab.take(record(4)).is_empty());
    assert_eq!(tab.seen(), 8);

    let mut tab = ChatTab::reopened(Uuid::from_u128(1), "claude", 0);
    tab.take(page());
    // The second turn is still news.
    assert!(tab.take(record(4)).is_empty());
    assert_eq!(tab.seen(), 4);
}
