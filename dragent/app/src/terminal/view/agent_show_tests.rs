//! What can be done in the blocks of a terminal's agent, through the real
//! terminal view.

use uuid::Uuid;
use warpui::geometry::vector::vec2f;
use warpui::{App, AppContext, Event, ReadView, TypedActionView, UpdateView, ViewHandle};
use warpui_core::presenter::DispatchedActionKind;

use super::actions::{BlockAct, TerminalAction};
use super::agent_back::How;
use super::terminal_copy_tests::with_terminal;
use super::TerminalView;
use crate::terminal::suggestion::offer::{Offer, What};
use crate::terminal::suggestion::settled::Settled;
use crate::terminal::suggestion::{Answer, Stage, Suggestion};

const CHAT: Uuid = Uuid::from_u128(1);

fn answered(turn: u64, asked: &str, answer: &str) -> Settled {
    let mut card = Suggestion::new(Some(crate::workspace::PromptAgent::Claude), Stage::Ready);
    (card.turn, card.words, card.works) = (turn, Some(asked.into()), true);
    card.work.say(answer, true);
    card.work.at = Some((CHAT, Uuid::from_u128(turn as u128 + 10)));
    card.work.folder = Some("/w".into());
    let offer = Offer {
        title: String::new(),
        text: answer.into(),
        what: What::Words,
    };
    card.answer = Some(Answer {
        offer,
        changes: Vec::new(),
        hidden: 0,
    });
    Settled {
        card,
        at_ms: turn as i64,
        took_ms: Some(1000),
    }
}

fn with_blocks(app: &mut App, terminal: &ViewHandle<TerminalView>) {
    terminal.update(app, |view, ctx| {
        view.agent_did
            .add(answered(1, "add a page", "The page is there."));
        let mut second = answered(2, "make it red\nand bold", "It is red now.");
        second.card.files = vec!["/shots/red.png".into()];
        view.agent_did.add(second);
        view.agent_did
            .add(answered(3, "test it", "All of it works."));
        view.rebuild_height_index(ctx);
        ctx.notify();
    });
}

fn act(app: &mut App, terminal: &ViewHandle<TerminalView>, turn: u64, act: BlockAct) {
    terminal.update(app, |view, ctx| {
        view.handle_action(&TerminalAction::OnBlock(turn, act), ctx)
    });
}

fn written(app: &App, terminal: &ViewHandle<TerminalView>) -> crate::chat::composer::Draft {
    terminal.read(app, |view, app| {
        view.agent_box.read(app, |held, app| held.draft(app))
    })
}

#[test]
fn going_back_leaves_what_came_before_and_hands_the_words_back() {
    with_terminal(|mut app, terminal| async move {
        with_blocks(&mut app, &terminal);
        terminal.update(&mut app, |view, ctx| {
            view.went_back_to(2, false, Err("No.".into()), ctx)
        });
        let gone = |app: &App| {
            terminal.read(app, |view, _| {
                [1, 2, 3].map(|turn| view.agent_card(turn).unwrap().gone)
            })
        };
        assert_eq!(gone(&app), [false; 3], "it didn't work: all of it stays");
        assert!(terminal.read(&app, |view, _| matches!(&view.agent_show.back.as_ref().unwrap().how, How::No { why, .. } if why == "No.")));
        assert!(written(&app, &terminal).is_empty());

        terminal.update(&mut app, |view, ctx| {
            view.went_back_to(2, false, Ok(()), ctx)
        });
        assert_eq!(gone(&app), [false, true, true]);
        let back = written(&app, &terminal);
        assert_eq!(back.text, "make it red\nand bold");
        assert_eq!(back.files, [std::path::PathBuf::from("/shots/red.png")]);
        assert!(terminal.read(&app, |view, _| view.agent_show.back.is_none()));
    });
}

#[test]
fn an_agent_at_work_is_not_taken_back() {
    with_terminal(|mut app, terminal| async move {
        with_blocks(&mut app, &terminal);
        terminal.update(&mut app, |view, _| {
            view.agent_did.get_mut(3).unwrap().card.work.busy = true
        });
        act(&mut app, &terminal, 1, BlockAct::AskBack);
        assert!(terminal.read(&app, |view, _| matches!(
            view.agent_show.back.as_ref().unwrap().how,
            How::No { afresh: false, .. }
        )));
        act(&mut app, &terminal, 1, BlockAct::Stay);
        assert!(terminal.read(&app, |view, _| view.agent_show.back.is_none()));
    });
}

#[test]
fn selected_words_get_a_bar_and_go_into_the_message() {
    with_terminal(|mut app, terminal| async move {
        with_blocks(&mut app, &terminal);
        let window = app.read(|ctx| terminal.window_id(ctx));
        let presenter = app.presenter(window).unwrap();
        let draw = |ctx: &mut AppContext| {
            let mut presenter = presenter.borrow_mut();
            let updated = [ctx.root_view_id(window).unwrap()].into_iter().collect();
            presenter.invalidate(
                warpui::WindowInvalidation {
                    updated,
                    ..Default::default()
                },
                ctx,
            );
            presenter.build_scene(vec2f(900.0, 700.0), 1.0, None, ctx);
        };
        app.update(draw);
        let send = |app: &mut App, event: Event| {
            app.update(|ctx| {
                let result = presenter.borrow_mut().dispatch_event(event, ctx);
                for sent in result.actions {
                    if let DispatchedActionKind::Typed(action) = sent.kind {
                        ctx.dispatch_typed_action_for_view(window, sent.view_id, action.as_ref());
                    }
                }
            });
        };
        let press = |position| Event::LeftMouseDown {
            position,
            modifiers: Default::default(),
            click_count: 1,
            is_first_mouse: false,
        };
        let (from, to) = (vec2f(60.0, 15.0), vec2f(200.0, 25.0));
        send(&mut app, press(from));
        // Tests lay out no letters, so nothing is under the pointer: what a
        // drag over words reports is said here.
        terminal.update(&mut app, |view, ctx| {
            super::agent_show::dragged_to(&view.agent_show.pressed, to);
            view.block_selectable_handle.clear();
            view.copy_highlighted("The page".into(), ctx);
        });
        let chosen = terminal.read(&app, |view, _| view.agent_show.chosen.clone());
        let chosen = chosen.expect("words of a block were selected");
        assert_eq!((chosen.turn, chosen.words.as_str()), (1, "The page"));
        assert_eq!(chosen.to - chosen.from, to - from);
        assert!(chosen.from.x() >= 0.0 && chosen.from.y() >= 0.0);
        // Drawn with its bar.
        app.update(draw);
        terminal.update(&mut app, |view, ctx| {
            view.is_remote = false;
            view.quote_to_agent(chosen.words.clone(), ctx)
        });
        for _ in 0..100 {
            if !written(&app, &terminal).is_empty() {
                break;
            }
            warpui::r#async::Timer::after(std::time::Duration::from_millis(10)).await;
        }
        // Nobody takes a quote where no agent is installed.
        let asks = terminal.read(&app, |view, _| view.suggests());
        assert_eq!(written(&app, &terminal).quotes.len(), usize::from(asks));
        assert!(
            terminal.read(&app, |view, _| view.quote_bar.is_none()),
            "one bar"
        );
        // Pressed elsewhere, the bar goes.
        app.update(draw);
        send(&mut app, press(vec2f(60.0, 500.0)));
        assert!(terminal.read(&app, |view, _| view.agent_show.chosen.is_none()));
    });
}
