use std::cell::RefCell;
use std::rc::Rc;

use dragent_host::chat::*;
use uuid::Uuid;
use warpui::{App, UpdateView, ViewAsRef};

use super::acts::Act;
use super::state::News;
use super::tests::{chat, entry, reply, turns, you};
use super::view_tests::Screen;
use super::ChatTabEvent;
use crate::chat::actions::ChatAction;
use crate::chat::message::asking_key;

pub(super) fn ended(seq: u64, turn: u64) -> Entry {
    let end = TurnEnd::Finished;
    entry(seq, turn, ChatEvent::TurnEnded { end })
}

fn typed(screen: &mut Screen) -> String {
    screen.with(|view, ctx| view.message_box.as_ref(ctx).draft(ctx).text)
}

fn asked_for(screen: &Screen, wanted: impl Fn(&ChatRequest) -> bool) -> usize {
    screen.host.requests().iter().filter(|r| wanted(r)).count()
}

#[test]
fn going_back_empties_the_chat_and_hands_the_message_back() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let first = Uuid::from_u128(100);
        let mut screen = Screen::open(app, turns(1), None);
        screen.until("loaded", |view, _| view.loaded()).await;
        screen.with(|view, ctx| view.type_for_test("and be quick", ctx));
        let back = |screen: &mut Screen| {
            screen.with(|view, ctx| {
                let action = ChatAction::GoBack { id: first.to_string() };
                view.act(Act::Row(action), ctx)
            })
        };
        // Not while the agent works.
        screen.with(|view, ctx| view.hear_news(News::Chat(chat(ChatState::Working)), ctx));
        back(&mut screen);
        screen.with(|view, ctx| view.hear_news(News::Chat(chat(ChatState::Idle)), ctx));
        assert_eq!(asked_for(&screen, |r| matches!(r, ChatRequest::GoBack { .. })), 0);

        back(&mut screen);
        screen
            .until("asked", |_, host| {
                host.requests()
                    .iter()
                    .any(|r| matches!(r, ChatRequest::GoBack { to, .. } if *to == first))
            })
            .await;
        for _ in 0..200 {
            if typed(&mut screen) != "and be quick" {
                break;
            }
            warpui::r#async::Timer::after(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(typed(&mut screen), "Next\n\nand be quick");
        let row = format!("you:{first}");
        assert!(screen.with(|view, _| view.has_row(&row)));
        let gone = entry(5, 2, ChatEvent::WentBack { to: first });
        screen.with(|view, ctx| view.hear_news(News::Entries(vec![gone]), ctx));
        assert!(!screen.with(|view, _| view.has_row(&row)));
        assert!(screen.with(|view, _| view.chat.is_blank()));
    });
}

#[test]
fn a_branch_is_made_once_and_opens_in_its_own_tab() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = Screen::open(app, turns(2), None);
        screen.until("loaded", |view, _| view.loaded()).await;
        let heard: Rc<RefCell<Vec<ChatTabEvent>>> = Default::default();
        let (tab, kept) = (screen.tab.clone(), heard.clone());
        screen.app.update(|ctx| {
            ctx.subscribe_to_view(&tab, move |_, event, _| kept.borrow_mut().push(event.clone()))
        });
        screen.with(|view, ctx| {
            for _ in 0..2 {
                view.act(Act::Row(ChatAction::Branch { turn: 1 }), ctx);
            }
        });
        let opened = heard.clone();
        screen
            .until("opened", move |_, _| {
                opened.borrow().iter().any(|event| {
                    matches!(event, ChatTabEvent::OpenChat(at, None) if at.chat == Some(Uuid::from_u128(2)))
                })
            })
            .await;
        assert_eq!(asked_for(&screen, |r| matches!(r, ChatRequest::Branch { turn: 1, .. })), 1);
    });
}

#[test]
fn highlighted_words_become_a_quote() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = Screen::open(app, turns(1), None);
        screen.until("loaded", |view, _| view.loaded()).await;
        screen.with(|view, ctx| {
            view.type_for_test("Look:", ctx);
            view.quote("the page\nis measured", ctx)
        });
        assert_eq!(typed(&mut screen), "Look:", "the quote is a chip, not typed");
        screen.with(|view, ctx| view.message_box.update(ctx, |held, ctx| held.send(false, ctx)));
        screen
            .until("sent", |_, host| {
                host.requests().iter().any(|r| {
                    matches!(r, ChatRequest::Send { text, .. }
                        if text == "> the page\n> is measured\n\nLook:")
                })
            })
            .await;
    });
}

#[test]
fn finding_reads_the_whole_chat_and_opens_what_is_folded() {
    let find = if cfg!(target_os = "macos") { "cmd-f" } else { "ctrl-f" };
    App::test(dragent_assets::DragentAssets, |app| async move {
        // The words are in the very first turn, in a reply its fold hides.
        let mut log = vec![
            entry(1, 1, you(1, "Why does it jump?")),
            entry(2, 1, ChatEvent::TurnStarted),
            entry(3, 1, reply("a", "Reading the **needle**-shaped tour.")),
            entry(4, 1, reply("b", "Done: the fonts were late.")),
            ended(5, 1),
        ];
        log.extend(turns(150).into_iter().map(|held| Entry {
            seq: held.seq + 5,
            turn: held.turn + 1,
            ..held
        }));
        let mut screen = Screen::open(app, log, None);
        screen.until("loaded", |view, _| view.loaded()).await;
        screen.with(|view, ctx| view.focus_for_test(ctx));
        screen.press(find);
        screen.until("open", |view, _| view.control.find_field().is_some()).await;
        let field = screen.with(|view, _| view.control.find_field()).expect("the bar is open");
        screen.with(|_, ctx| field.update(ctx, |field, ctx| field.insert_text_at_cursor("NEEDLE", ctx)));
        screen
            .until("found", |view, _| view.control.at.is_some())
            .await;
        let row = screen.with(|view, _| view.control.at.clone()).unwrap();
        assert_eq!(row, ("reply:1:a".to_string(), 0));
        assert!(screen.with(|view, _| view.has_row("reply:1:a")), "its fold opened");
        let place = screen.with(|view, _| view.address().reading).expect("it went there");
        assert!(place.row.starts_with("reply:1:a") || place.row.starts_with("you:"), "{place:?}");

        // Enter in the bar moves on; it doesn't send anything.
        screen.press("enter");
        assert_eq!(asked_for(&screen, |r| matches!(r, ChatRequest::Send { .. })), 0);
        screen.press("escape");
        screen.until("closed", |view, _| view.control.find_field().is_none()).await;
        // Typing goes to the message again.
        assert!(screen.with(|view, ctx| view.message_box.as_ref(ctx).has_focus(ctx)));
    });
}

#[test]
fn fast_toggles_from_the_box_and_snooze_asks_the_host() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = Screen::open(app, turns(1), None);
        screen.until("loaded", |view, _| view.loaded()).await;
        let mut now = chat(ChatState::Idle);
        now.more.can_go_fast = true;
        screen.with(|view, ctx| view.hear_news(News::Chat(now), ctx));
        screen.with(|view, ctx| view.focus_for_test(ctx));
        screen.with(|view, ctx| view.type_for_test("/fast", ctx));
        screen.press("enter");
        screen
            .until("fast on asked", |_, host| {
                host.requests().iter().any(|r| matches!(r, ChatRequest::SetFast { fast: true, .. }))
            })
            .await;

        let mut on = chat(ChatState::Idle);
        on.more.can_go_fast = true;
        on.more.fast = true;
        screen.with(|view, ctx| view.hear_news(News::Chat(on), ctx));
        screen.with(|view, ctx| view.type_for_test("/fast", ctx));
        screen.press("enter");
        screen
            .until("fast off asked", |_, host| {
                host.requests().iter().any(|r| matches!(r, ChatRequest::SetFast { fast: false, .. }))
            })
            .await;

        let heard: Rc<RefCell<Vec<ChatTabEvent>>> = Default::default();
        let (tab, kept) = (screen.tab.clone(), heard.clone());
        screen.app.update(|ctx| {
            ctx.subscribe_to_view(&tab, move |_, event, _| kept.borrow_mut().push(event.clone()))
        });
        let before = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as i64);
        screen.with(|view, ctx| view.type_for_test("/snooze 2h", ctx));
        screen.press("enter");
        // The workspace puts it away, and closes its tab once that is done.
        let snoozed = heard.clone();
        let when = move || {
            snoozed.borrow().iter().find_map(|event| match event {
                ChatTabEvent::Snoozed { until_ms } => Some(*until_ms),
                _ => None,
            })
        };
        let asked = when.clone();
        screen.until("snoozed event", move |_, _| asked().is_some()).await;
        let until = when().expect("a snooze was asked for");
        assert!(
            until > before + 7_200_000 - 60_000 && until <= before + 7_200_000 + 60_000,
            "until {until}, before {before}"
        );
    });
}

#[test]
fn tab_takes_the_suggested_next_message() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = Screen::open(app, turns(1), None);
        screen.until("loaded", |view, _| view.loaded()).await;
        screen.with(|view, ctx| view.hear_news(News::Chat(chat(ChatState::Idle)), ctx));
        let suggest = |seq| entry(seq, 1, ChatEvent::Suggested { text: "add a test".into() });
        screen.with(|view, ctx| view.hear_news(News::Entries(vec![suggest(5)]), ctx));
        screen.with(|view, ctx| view.focus_for_test(ctx));
        screen.press("tab");
        assert_eq!(typed(&mut screen), "add a test");
        // What the person typed is never replaced.
        screen.with(|view, ctx| view.clear_for_test(ctx));
        screen.with(|view, ctx| view.type_for_test("my own", ctx));
        screen.press("tab");
        assert_eq!(typed(&mut screen), "my own");
        // The next message makes it old news.
        let next = vec![entry(6, 2, you(7, "Go on")), entry(7, 2, ChatEvent::TurnStarted)];
        screen.with(|view, ctx| view.hear_news(News::Entries(next), ctx));
        assert!(screen.with(|view, _| view.chat.conversation().suggestion().is_none()));
    });
}

#[test]
fn going_back_offers_to_undo_the_files_first() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let first = Uuid::from_u128(100);
        let mut screen = Screen::open(app, turns(2), None);
        screen.until("loaded", |view, _| view.loaded()).await;
        screen.host.set_undoable(vec![
            UndoFile { path: "a.txt".into(), changed_since: false },
            UndoFile { path: "b.txt".into(), changed_since: true },
        ]);
        let key = asking_key(&first.to_string());
        screen.with(|view, ctx| view.act(Act::Row(ChatAction::Toggle(key)), ctx));
        let from = UndoFrom::Message { id: first };
        screen
            .until("asked", |_, host| {
                host.requests().iter().any(|r| matches!(r, ChatRequest::Undoable { from: asked, .. } if *asked == from))
            })
            .await;
        screen
            .until("the files are in", |view, _| {
                view.chat.undo().files(&from).len() == 2
            })
            .await;
        // Cancel keeps everything.
        screen.with(|view, ctx| {
            let key = asking_key(&first.to_string());
            view.act(Act::Row(ChatAction::Toggle(key)), ctx)
        });
        // Opened again, it looks again: the files may be others by now.
        screen.with(|view, ctx| {
            let key = asking_key(&first.to_string());
            view.act(Act::Row(ChatAction::Toggle(key)), ctx)
        });
        screen
            .until("asked again", |_, host| {
                host.requests()
                    .iter()
                    .filter(|r| matches!(r, ChatRequest::Undoable { .. }))
                    .count()
                    == 2
            })
            .await;
        // Undoing goes first, then going back.
        screen.with(|view, ctx| {
            view.act(
                Act::Row(ChatAction::GoBackUndo { id: first.to_string() }),
                ctx,
            )
        });
        screen
            .until("both asked", |_, host| {
                let asked = host.requests();
                let undo = asked.iter().position(|r| matches!(r, ChatRequest::Undo { .. }));
                let back = asked.iter().position(|r| matches!(r, ChatRequest::GoBack { .. }));
                matches!((undo, back), (Some(undo), Some(back)) if undo < back)
            })
            .await;
    });
}

#[test]
fn a_changes_card_offers_undo_once_it_knows_there_is_something() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let tool = dragent_host::chat::Tool {
            id: "t1".into(),
            title: "Edit a.txt".into(),
            kind: "edit".into(),
            status: ToolStatus::Running,
            name: "Edit".into(),
            files: vec!["a.txt".into()],
            changes: Vec::new(),
            parent: None,
            input: None,
        };
        let log = vec![
            entry(1, 1, you(1, "Fix it")),
            entry(2, 1, ChatEvent::TurnStarted),
            entry(3, 1, ChatEvent::Tool(tool)),
            entry(4, 1, ChatEvent::ToolUpdate {
                id: "t1".into(),
                title: None,
                status: Some(ToolStatus::Done),
                output: Some(String::new()),
                exit_code: None,
                changes: vec![FileChange {
                    path: "a.txt".into(),
                    diff: "@@ -1 +1 @@\n-old\n+new\n".into(),
                }],
                images: Vec::new(),
            }),
            entry(5, 1, ChatEvent::TurnEnded { end: TurnEnd::Finished }),
        ];
        let mut screen = Screen::open(app, log, None);
        screen.until("loaded", |view, _| view.loaded()).await;
        let turn_id = screen
            .with(|view, _| {
                view.chat.lines().into_iter().find_map(|line| match line {
                    crate::chat::layout::Line::Changes { turn_id, .. } => Some(turn_id),
                    _ => None,
                })
            })
            .expect("a changes card");
        assert_eq!(screen.with(|view, _| view.chat.turn_of(&turn_id)), Some(1));
        screen.host.set_undoable(vec![UndoFile { path: "a.txt".into(), changed_since: false }]);
        // Asked once, however often the pointer comes in.
        for _ in 0..2 {
            screen.with(|view, ctx| view.act(Act::Row(ChatAction::UndoAsk { turn: 1 }), ctx));
        }
        screen
            .until("asked", |_, host| {
                host.requests().iter().filter(|r| matches!(r, ChatRequest::Undoable { from: UndoFrom::Turn { turn: 1 }, .. })).count() == 1
            })
            .await;
        screen
            .until("known", |view, _| {
                !view.chat.undo().files(&UndoFrom::Turn { turn: 1 }).is_empty()
            })
            .await;
        screen.with(|view, ctx| view.act(Act::Row(ChatAction::Undo { turn: 1 }), ctx));
        screen
            .until("undone", |_, host| {
                host.requests()
                    .iter()
                    .any(|r| matches!(r, ChatRequest::Undo { from: UndoFrom::Turn { turn: 1 }, .. }))
            })
            .await;
    });
}

#[test]
fn a_message_can_be_said_in_a_new_chat_instead() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let first = Uuid::from_u128(100);
        let mut screen = Screen::open(app, turns(1), None);
        screen.until("loaded", |view, _| view.loaded()).await;
        let events: Rc<RefCell<Vec<ChatTabEvent>>> = Default::default();
        let (tab, kept) = (screen.tab.clone(), events.clone());
        screen.app.update(|ctx| ctx.subscribe_to_view(&tab, move |_, event, _| kept.borrow_mut().push(event.clone())));
        screen.with(|view, ctx| view.act(Act::Row(ChatAction::SayAfresh { id: first.to_string() }), ctx));
        assert!(events.borrow().iter().any(|event| matches!(event, ChatTabEvent::NewChatSaying { text, .. } if text == "Next")));
        assert_eq!(asked_for(&screen, |r| matches!(r, ChatRequest::GoBack { .. })), 0, "this one stays");
        assert!(screen.with(|view, _| view.has_row(&format!("you:{first}"))));
    });
}

#[test]
fn letters_go_to_the_message_after_escape_left_it() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = Screen::open(app, turns(2), None);
        screen.until("loaded", |view, _| view.loaded()).await;
        screen.with(|view, ctx| view.message_box.update(ctx, |message, ctx| message.focus(ctx)));
        screen.press("escape");
        assert!(screen.with(|view, ctx| view.message_box.as_ref(ctx).was_left(ctx)));
        screen.press("a");
        for _ in 0..200 {
            if typed(&mut screen) == "a" {
                return;
            }
            warpui::r#async::Timer::after(std::time::Duration::from_millis(5)).await;
        }
        panic!("the letter never reached the message");
    });
}
