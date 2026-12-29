use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use dragent_host::chat::ChatRequest;
use dragent_host::conversations::{Conversation, ConversationKey, Mark};
use uuid::Uuid;
use warpui::r#async::Timer;
use warpui::{App, TypedActionView};

use super::super::agent_now::Pass;
use super::super::pane::WorkspacePane;
use super::super::WorkspaceAction;
use super::test_service::{chat, run_alone, Service, Services, Window};
use super::ChatListAction;

#[test]
fn rows_open_and_change() {
    run_alone("acts_tests::isolated_acts");
}

fn act(window: &mut Window, action: ChatListAction) {
    window.with(|view, ctx| view.handle_action(&WorkspaceAction::ChatList(action), ctx));
}

fn tabs_with(window: &mut Window, id: Uuid) -> usize {
    window.with(|view, ctx| {
        let panes = view.surfaces().flat_map(|(_, panes)| panes);
        let shows = |tab: &&super::super::view::PaneTab| match &tab.pane {
            WorkspacePane::Chat(chat) => chat.read(ctx, |chat, _| chat.chat_id() == Some(id)),
            _ => false,
        };
        panes.filter(shows).count()
    })
}

fn done(window: &mut Window) -> Vec<String> {
    window
        .shown()
        .done
        .into_iter()
        .map(|row| row.conversation.title)
        .collect()
}

#[test]
#[ignore = "run by rows_open_and_change in a private DRAGENT_HOME"]
fn isolated_acts() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let home = dragent_paths::home();
        let root = home.join("projects").join("shop");
        let file = home.join("service.json");
        let mut window = Window::open(app, &root).await;
        window.with(|view, _| view.workspace_trust.trust(&root.canonicalize().unwrap()));
        let here = Service::kept_in(&file);
        let mut first = chat(1, &root, "Fix the login", 30);
        first.more.ended_seq = Some(12);
        here.chats
            .lock()
            .unwrap()
            .extend([first, chat(2, &root, "Write the tests", 20)]);
        let agent = Uuid::from_u128(50);
        let services = Arc::new(Services {
            here: here.clone(),
            ..Default::default()
        });
        services.terminals.lock().unwrap().push(Conversation {
            key: ConversationKey::Terminal(agent),
            agent: "claude".into(),
            account: "system".into(),
            session: None,
            title: "In a terminal".into(),
            folder: root.clone(),
            updated_at_ms: 10,
            mark: Mark::Quiet,
            done: false,
            snoozed_until_ms: None,
            now: Default::default(),
        });
        window.use_services(&services, Duration::from_secs(5));
        window.read_again().await;
        let all = ["Fix the login", "Write the tests", "In a terminal"];
        assert_eq!(window.titles(), all);
        assert_eq!(window.shown().rows[0].conversation.mark, Mark::Unread);
        let (first, second) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let (login, tests) = (ConversationKey::Chat(first), ConversationKey::Chat(second));

        // At once, before the service has answered, and also after.
        here.hold(true);
        act(
            &mut window,
            ChatListAction::SetDone {
                row: tests,
                done: true,
            },
        );
        act(
            &mut window,
            ChatListAction::Rename {
                row: login,
                title: " The login ".into(),
            },
        );
        assert_eq!(
            (window.titles(), done(&mut window)),
            (
                vec!["The login".to_string(), "In a terminal".into()],
                vec!["Write the tests".to_string()],
            )
        );
        here.hold(false);
        let settled =
            |view: &super::super::view::WorkspaceView| view.chat_list.reader.pending.is_empty();
        window.until("the service has it", settled).await;
        assert_eq!(window.titles(), ["The login", "In a terminal"]);
        assert_eq!(done(&mut window), ["Write the tests"]);

        // Refused: the row is as it was, and the person is told plainly.
        here.refuses.store(true, Ordering::Relaxed);
        act(
            &mut window,
            ChatListAction::SetDone {
                row: login,
                done: true,
            },
        );
        assert_eq!(window.titles(), ["In a terminal"]);
        window.until("it was put right", settled).await;
        assert_eq!(window.titles(), ["The login", "In a terminal"]);
        let told = window.with(|view, _| view.error_notices.pop_front().unwrap().1);
        assert!(
            told.contains("The login") && !told.contains("rpc"),
            "{told}"
        );
        assert!(window.with(|view, _| view.error_notices.is_empty()));

        // An answer that didn't get through can be given again; one that did
        // is given once, however often the button is clicked.
        let allow = || ChatListAction::Allow {
            chat: first,
            folder: root.clone(),
            pass: Pass { question: "q".into(), choice: "yes".into() },
        };
        let answer = ChatRequest::Answer { chat: first, question: "q".into(), choice: "yes".into() };
        act(&mut window, allow());
        window.until("it is said", |view| !view.error_notices.is_empty()).await;
        window.with(|view, _| view.error_notices.clear());
        here.refuses.store(false, Ordering::Relaxed);
        act(&mut window, allow());
        act(&mut window, allow());
        for _ in 0..1000 {
            if here.asked(|request| *request == answer) == 2 {
                break;
            }
            Timer::after(Duration::from_millis(5)).await;
        }
        window.settled().await;
        assert_eq!(here.asked(|request| *request == answer), 2);
        assert!(window.with(|view, _| view.error_notices.is_empty()));

        // Quit and opened again: the service kept Done, unread and the name.
        let again = Service::kept_in(&file);
        let services = Arc::new(Services {
            here: again.clone(),
            ..Default::default()
        });
        window.with(|view, _| {
            view.chat_list.reader = Default::default();
        });
        window.use_services(&services, Duration::from_secs(5));
        window.read_again().await;
        assert_eq!(
            (window.titles(), done(&mut window)),
            (
                vec!["The login".to_string()],
                vec!["Write the tests".to_string()],
            )
        );
        assert_eq!(window.shown().rows[0].conversation.mark, Mark::Unread);

        // Clicked twice, it is open once, in front.
        act(&mut window, ChatListAction::Open(login));
        act(&mut window, ChatListAction::Open(tests));
        // The folder is looked at in the background.
        for _ in 0..1000 {
            if done_active(&mut window) == [true] && tabs_with(&mut window, first) == 1 {
                break;
            }
            Timer::after(Duration::from_millis(5)).await;
        }
        assert_eq!(done_active(&mut window), [true]);
        act(&mut window, ChatListAction::Open(login));
        assert_eq!(
            (
                tabs_with(&mut window, first),
                tabs_with(&mut window, second)
            ),
            (1, 1)
        );
        assert_eq!(
            (window.shown().rows[0].active, done_active(&mut window)),
            (true, vec![false])
        );

        // Asks first, then its tab goes too.
        act(&mut window, ChatListAction::Delete(login));
        let asked = |window: &mut Window| {
            window.with(|view, _| view.chat_delete_question(&view.theme).is_some())
        };
        assert!(asked(&mut window));
        act(&mut window, ChatListAction::DeleteCancelled);
        assert!(!asked(&mut window));
        assert_eq!(window.titles(), ["The login"]);
        act(&mut window, ChatListAction::Delete(login));
        act(&mut window, ChatListAction::DeleteConfirmed(login));
        assert!(!asked(&mut window) && window.titles().is_empty());
        window.until("the service has it", settled).await;
        window.settled().await;
        assert_eq!(
            again.asked(|request| matches!(request, ChatRequest::Delete { .. })),
            1
        );
        assert_eq!(
            (
                tabs_with(&mut window, first),
                tabs_with(&mut window, second)
            ),
            (0, 1)
        );
        assert!(window.titles().is_empty());

        // Put away: its tab closes, and it says until when.
        act(
            &mut window,
            ChatListAction::Snooze {
                row: tests,
                until_ms: Some(99),
            },
        );
        assert_eq!(
            window.shown().done[0].conversation.snoozed_until_ms,
            Some(99)
        );
        window.until("the service has it", settled).await;
        assert_eq!(tabs_with(&mut window, second), 0);
    });
}

fn done_active(window: &mut Window) -> Vec<bool> {
    window.shown().done.iter().map(|row| row.active).collect()
}

#[test]
fn a_row_is_named_anew() {
    run_alone("acts_tests::isolated_names");
}

#[test]
#[ignore = "run by a_row_is_named_anew in a private DRAGENT_HOME"]
fn isolated_names() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let root = dragent_paths::home().join("projects").join("shop");
        let mut window = Window::open(app, &root).await;
        let here = Service::with(vec![chat(1, &root, "hey", 30)]);
        let services = Arc::new(Services { here: here.clone(), ..Default::default() });
        let agent = Uuid::from_u128(50);
        services.terminals.lock().unwrap().push(Conversation {
            key: ConversationKey::Terminal(agent),
            agent: "claude".into(),
            account: "system".into(),
            session: None,
            title: "In a terminal".into(),
            folder: root.clone(),
            updated_at_ms: 10,
            mark: Mark::Quiet,
            done: false,
            snoozed_until_ms: None,
            now: Default::default(),
        });
        window.use_services(&services, Duration::from_secs(5));
        window.read_again().await;

        here.hold(true);
        act(&mut window, ChatListAction::NameAgain(ConversationKey::Chat(Uuid::from_u128(1))));
        assert_eq!(window.titles(), ["Naming…", "In a terminal"], "the row says it waits");
        here.hold(false);
        window.until("it was named", |view| view.chat_list.reader.pending.is_empty()).await;
        window.read_again().await;
        assert_eq!(window.titles(), ["Named anew", "In a terminal"]);

        // Nothing to go by: the title stays, and the person is told.
        act(&mut window, ChatListAction::NameAgain(ConversationKey::Terminal(agent)));
        window.until("it was refused", |view| view.chat_list.reader.pending.is_empty()).await;
        assert_eq!(window.titles(), ["Named anew", "In a terminal"]);
    });
}
