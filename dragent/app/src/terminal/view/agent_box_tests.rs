//! The box to the terminal's agent, through the real terminal view.

use dragent_host::chat::{Chat, Waiting};
use uuid::Uuid;
use warpui::{App, UpdateView, ViewHandle};

use super::actions::{SuggestAct, TerminalAction};
use super::terminal_copy_tests::{act, with_terminal};
use super::TerminalView;
use crate::agent::terminal_helper::News;
use crate::chat::composer::Draft;
use crate::terminal::suggestion::offer::{Offer, What};
use crate::terminal::suggestion::{Answer, Stage, Suggestion};

fn show(app: &mut App, terminal: &ViewHandle<TerminalView>, stage: Stage) {
    terminal.update(app, |view, _| {
        view.suggestion_turns = 1;
        view.suggestion = Some(Suggestion {
            turn: 1,
            works: true,
            words: Some("fix it".into()),
            ..Suggestion::new(None, stage)
        });
    });
}

fn types(app: &mut App, terminal: &ViewHandle<TerminalView>, words: &str) {
    terminal.update(app, |view, ctx| {
        ctx.update_view(&view.agent_box, |agent_box, ctx| {
            agent_box.insert_text(words, ctx)
        });
    });
}

fn draft(app: &App, terminal: &ViewHandle<TerminalView>) -> Draft {
    terminal.read(app, |view, app| {
        view.agent_box
            .read(app, |agent_box, app| agent_box.draft(app))
    })
}

fn hears(app: &mut App, terminal: &ViewHandle<TerminalView>, news: News) {
    terminal.update(app, |view, ctx| view.hear(1, news, ctx));
}

fn stage(app: &App, terminal: &ViewHandle<TerminalView>) -> Option<Stage> {
    terminal.read(app, |view, _| {
        view.suggestion.as_ref().map(|card| card.stage.clone())
    })
}

fn waits(words: &str) -> Waiting {
    Waiting {
        id: Uuid::new_v4(),
        text: words.into(),
        files: vec!["/shot.png".into()],
        from: None,
    }
}

fn chat(waiting: Vec<Waiting>) -> News {
    let mut chat: Chat = crate::chat::composer::tests::chat();
    chat.waiting = waiting;
    News::Stands(Box::new(chat))
}

fn answer() -> News {
    let offer = Offer {
        title: "Done".into(),
        text: "Done".into(),
        what: What::Words,
    };
    News::Over(Ok(Answer {
        offer,
        changes: Vec::new(),
        hidden: 0,
    }))
}

#[test]
fn closing_the_card_keeps_what_was_written() {
    with_terminal(|mut app, terminal| async move {
        show(&mut app, &terminal, Stage::Asking);
        types(&mut app, &terminal, "why is this slow");
        act(
            &mut app,
            &terminal,
            TerminalAction::Suggest(SuggestAct::Close),
        );
        assert_eq!(stage(&app, &terminal), None);
        assert_eq!(draft(&app, &terminal).text, "why is this slow");
    });
}

#[test]
fn a_dropped_file_goes_to_the_open_box_and_else_where_it_always_did() {
    with_terminal(|mut app, terminal| async move {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("notes.txt");
        std::fs::write(&file, "hello").unwrap();
        let dropped = || TerminalAction::AttachDroppedFiles {
            paths: vec![file.display().to_string()],
        };
        let pending = |app: &App| terminal.read(app, |view, _| view.pending_attachments.len());
        act(&mut app, &terminal, dropped());
        assert_eq!((pending(&app), draft(&app, &terminal).files.len()), (1, 0));
        show(&mut app, &terminal, Stage::Asking);
        act(&mut app, &terminal, dropped());
        assert_eq!(
            (pending(&app), draft(&app, &terminal).files),
            (1, vec![file.clone()])
        );
    });
}

#[test]
fn the_card_stays_at_work_while_a_message_waits_and_settles_when_it_is_removed() {
    with_terminal(|mut app, terminal| async move {
        show(&mut app, &terminal, Stage::Looking);
        hears(&mut app, &terminal, chat(vec![waits("then this")]));
        hears(&mut app, &terminal, answer());
        assert_eq!(
            stage(&app, &terminal),
            Some(Stage::Looking),
            "more is to come"
        );
        hears(&mut app, &terminal, chat(Vec::new()));
        hears(&mut app, &terminal, News::End);
        assert_eq!(stage(&app, &terminal), None);
        let settled = terminal.read(&app, |view, _| {
            view.agent_did.last().map(|one| one.card.stage.clone())
        });
        assert_eq!(settled, Some(Stage::Ready));
    });
}

#[test]
fn what_it_took_up_is_kept_with_its_files_and_the_next_answer_counts() {
    with_terminal(|mut app, terminal| async move {
        show(&mut app, &terminal, Stage::Looking);
        let next = waits("like in the picture");
        hears(&mut app, &terminal, chat(vec![next.clone()]));
        hears(&mut app, &terminal, answer());
        hears(
            &mut app,
            &terminal,
            News::TookUp {
                words: next.text.clone(),
                files: next.files.clone(),
            },
        );
        hears(&mut app, &terminal, chat(Vec::new()));
        hears(&mut app, &terminal, answer());
        let added = terminal
            .read(&app, |view, _| {
                view.agent_did.last().map(|one| one.card.added.clone())
            })
            .unwrap();
        assert_eq!(
            (added[0].words.as_str(), &added[0].files),
            ("like in the picture", &next.files)
        );
    });
}

#[test]
fn what_never_reached_it_is_in_the_box_again_in_its_order() {
    with_terminal(|mut app, terminal| async move {
        show(&mut app, &terminal, Stage::Looking);
        types(&mut app, &terminal, "third");
        act(
            &mut app,
            &terminal,
            TerminalAction::Suggest(SuggestAct::Close),
        );
        hears(
            &mut app,
            &terminal,
            News::GaveBack(vec![waits("first"), waits("second")]),
        );
        let now = draft(&app, &terminal);
        assert_eq!(now.text, "first\n\nsecond\n\nthird");
        assert_eq!(now.files.len(), 1);
    });
}

#[test]
fn only_the_terminal_that_asked_shows_the_way_in_to_dragent() {
    with_terminal(|mut app, terminal| async move {
        show(&mut app, &terminal, Stage::Ready);
        let asked = Uuid::new_v4();
        terminal.update(&mut app, |view, ctx| {
            view.suggestion.as_mut().unwrap().work.at = Some((asked, Uuid::new_v4()));
            assert!(!view.needs_account(Uuid::new_v4(), ctx));
            assert!(!view.needs_account && view.render_account(ctx).is_none());
            assert!(view.needs_account(asked, ctx));
            assert!(view.render_account(ctx).is_some());
        });
        act(&mut app, &terminal, TerminalAction::SignInLater);
        terminal.update(&mut app, |view, ctx| assert!(view.render_account(ctx).is_none()));
    });
}
