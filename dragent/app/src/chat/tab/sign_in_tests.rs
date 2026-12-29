//! An agent that isn't signed in, up to its message going out after all.

use std::cell::RefCell;
use std::rc::Rc;

use dragent_host::chat::*;
use dragent_host::provider_accounts::Probe;
use warpui::App;

use super::acts::Act;
use super::state::News;
use super::tests::{chat, turns, FakeHost};
use super::view::ChatTabEvent;
use super::view_tests::Screen;
use crate::chat::composer::ComposerEvent;

fn continued(host: &FakeHost) -> usize {
    let requests = host.requests();
    let all = requests.iter();
    all.filter(|request| matches!(request, ChatRequest::Continue { .. }))
        .count()
}

#[test]
fn signing_in_is_asked_for_and_then_the_message_goes_out() {
    App::test((), |app| async move {
        let mut screen = Screen::open(app, turns(1), None);
        screen
            .until("the chat to load", |view, _| view.has_words())
            .await;
        let asked: Rc<RefCell<Vec<ChatTabEvent>>> = Rc::default();
        let (seen, tab) = (asked.clone(), screen.tab.clone());
        screen.app.update(|ctx| {
            ctx.subscribe_to_view(&tab, move |_, event, _| {
                seen.borrow_mut().push(event.clone())
            })
        });

        // Signed in, but nobody waited for it.
        screen.with(|view, ctx| view.signed_in(ctx));
        assert_eq!(continued(&screen.host), 0);

        screen.with(|view, ctx| {
            view.hear_news(News::Chat(chat(ChatState::NeedsSignIn)), ctx);
            view.act(Act::Repair, ctx);
        });
        let found = asked.clone();
        screen
            .until("a sign-in to be asked for", move |_, _| {
                found
                    .borrow()
                    .iter()
                    .any(|event| matches!(event, ChatTabEvent::SignIn { .. }))
            })
            .await;
        let wants = ChatTabEvent::SignIn {
            agent: "claude".into(),
            account: None,
            command: "claude auth login".into(),
            before: Some(Probe::default()),
        };
        assert!(asked.borrow().contains(&wants), "{:?}", asked.borrow());

        screen.with(|view, ctx| view.signed_in(ctx));
        screen
            .until("the message to go out", |_, host| continued(host) == 1)
            .await;
    });
}

#[test]
fn a_new_chat_says_at_once_that_its_agent_is_signed_out() {
    App::test((), |app| async move {
        let mut screen = Screen::open_new(app, FakeHost::default());
        screen
            .until("it to be known", |view, _| view.needs_sign_in())
            .await;
        screen.host.let_in();
        screen.with(|view, ctx| view.signed_in(ctx));
        screen
            .until("it to be let in", |view, _| !view.needs_sign_in())
            .await;
        let made = |request: &ChatRequest| matches!(request, ChatRequest::Create(_));
        assert!(
            !screen.host.requests().iter().any(made),
            "nothing starts by itself"
        );
    });
}

#[test]
fn an_agent_that_is_signed_out_is_picked_only_once_it_is_in() {
    App::test((), |app| async move {
        let host = FakeHost::default();
        host.shut_out(&["codex"]);
        let mut screen = Screen::open_new(app, host);
        // An earlier run may have left another agent as the last one used.
        screen.until("its choices", |view, _| view.choices.is_some()).await;
        screen.with(|view, ctx| view.from_box(ComposerEvent::Agent("claude".into()), ctx));
        screen
            .until("the menu to know", |view, _| view.box_state().signed_out_agents == ["codex"])
            .await;
        let asked: Rc<RefCell<Vec<ChatTabEvent>>> = Rc::default();
        let (seen, tab) = (asked.clone(), screen.tab.clone());
        screen.app.update(|ctx| {
            ctx.subscribe_to_view(&tab, move |_, event, _| seen.borrow_mut().push(event.clone()))
        });

        let pick = |view: &mut super::ChatTabView, ctx: &mut warpui::ViewContext<super::ChatTabView>| {
            view.from_box(ComposerEvent::SignInAgent("codex".into()), ctx)
        };
        screen.with(pick);
        screen
            .until("its sign-in to open", move |_, _| {
                asked.borrow().iter().any(|event| matches!(event, ChatTabEvent::SignIn { agent, .. } if agent == "codex"))
            })
            .await;
        // Closed without signing in: still the agent it was.
        screen.with(|view, ctx| view.signed_in(ctx));
        assert_eq!(screen.with(|view, _| view.agent().to_string()), "claude");

        screen.host.shut_out(&[]);
        screen.with(|view, ctx| view.signed_in(ctx));
        screen.until("the chat to be with it", |view, _| view.agent() == "codex").await;
        screen.with(|view, _| assert!(view.box_state().signed_out_agents.is_empty()));
    });
}

#[test]
fn a_new_chat_starts_at_the_level_its_box_shows() {
    App::test((), |app| async move {
        let host = FakeHost::default();
        host.let_in();
        let mut screen = Screen::open_new(app, host);
        screen.until("its choices", |view, _| view.choices.is_some()).await;
        let shown = screen.with(|view, _| view.box_state());
        assert!(shown.efforts.iter().all(|level| !level.id.is_empty()), "no level is called the default");
        let level = shown.effort.expect("a level is shown");
        screen.with(|view, ctx| {
            let send = ComposerEvent::Send { id: uuid::Uuid::new_v4(), text: "Hi".into(), files: Vec::new(), steer: false };
            view.from_box(send, ctx)
        });
        screen
            .until("the chat to be made", move |_, host| {
                host.requests().iter().any(|request| matches!(request, ChatRequest::Create(new) if new.effort.as_ref() == Some(&level)))
            })
            .await;
    });
}

#[test]
fn a_chat_refused_dragents_account_goes_on_once_it_has_one() {
    App::test((), |app| async move {
        let mut screen = Screen::open(app, turns(1), None);
        screen.until("the chat to load", |view, _| view.has_words()).await;
        let sent = |host: &FakeHost| {
            host.requests().iter().filter(|request| matches!(request, ChatRequest::Send { .. })).count()
        };
        // Nobody was refused; then somebody was, and said "Not now".
        screen.with(|view, ctx| view.has_account(ctx));
        screen.with(|view, ctx| {
            view.needs_account(ctx);
            view.act(Act::Account(false), ctx);
            view.has_account(ctx);
        });
        assert_eq!(sent(&screen.host), 0);

        let asked: Rc<RefCell<Vec<ChatTabEvent>>> = Rc::default();
        let (seen, tab) = (asked.clone(), screen.tab.clone());
        screen.app.update(|ctx| {
            ctx.subscribe_to_view(&tab, move |_, event, _| seen.borrow_mut().push(event.clone()))
        });
        screen.with(|view, ctx| {
            view.needs_account(ctx);
            view.act(Act::Account(true), ctx);
        });
        screen
            .until("the sign-in to open", move |_, _| asked.borrow().contains(&ChatTabEvent::DragentSignIn))
            .await;
        assert_eq!(sent(&screen.host), 0);
        screen.with(|view, ctx| view.has_account(ctx));
        screen.until("the agent to go on", move |_, host| sent(host) == 1).await;
    });
}
