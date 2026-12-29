//! The box in its small form, on a terminal's card.

use super::super::menu::{self, Menu};
use super::super::view::Stop;
use super::super::{slash, Compact};
use super::*;
use dragent_host::chat::AgentCommand;

fn small(working: bool) -> ComposerState {
    let command = |name: &str| AgentCommand {
        name: name.into(),
        about: String::new(),
        hint: None,
        skill: false,
    };
    ComposerState {
        steer_on_enter: true,
        commands: vec![command("review"), command("clear")],
        models: Vec::new(),
        efforts: Vec::new(),
        compact: Some(Compact::default()),
        ..state(working, true)
    }
}

#[test]
fn it_offers_nothing_that_settings_decides() {
    run(|mut screen| async move {
        screen.set(small(true));
        let stops = screen.read(|view, app| view.stops(app));
        assert!(
            !stops
                .iter()
                .any(|stop| matches!(stop, Stop::Menu(_) | Stop::Context)),
            "{stops:?}"
        );
        assert!(stops.contains(&Stop::Attach) && stops.contains(&Stop::StopTurn));
        for menu in [Menu::Agent, Menu::Access, Menu::Snooze, Menu::Project] {
            assert!(!menu::available(&small(true), menu), "{menu:?}");
        }
    });
}

#[test]
fn slash_has_the_agents_commands_alone_and_they_are_sent_to_it() {
    let names: Vec<_> = slash::entries(&small(false))
        .into_iter()
        .map(|entry| entry.name)
        .collect();
    assert_eq!(
        names,
        ["review", "clear"],
        "also one with the name of a command of the chat's"
    );
    run(|mut screen| async move {
        screen.set(small(false));
        screen.type_text("/clear the cache folder");
        screen.press("enter");
        assert_eq!(
            screen.sent(),
            vec![("/clear the cache folder".to_string(), false, Vec::new())]
        );
    });
}

#[test]
fn enter_steers_and_the_other_chord_is_the_cards() {
    run(|mut screen| async move {
        screen.set(small(true));
        screen.type_text("use pnpm");
        screen.press(PRIMARY);
        assert_eq!(screen.heard(), vec![], "the card may have a button for it");
        assert_eq!(screen.text(), "use pnpm");
        screen.press("enter");
        assert_eq!(
            screen.sent(),
            vec![("use pnpm".to_string(), true, Vec::new())]
        );
        // Given up by the card, it waits for the work to end.
        screen.type_text("then test");
        let key = warpui_core::keymap::Keystroke::parse(PRIMARY).unwrap();
        screen.act(ComposerAction::Key(key));
        assert_eq!(
            screen.sent(),
            vec![("then test".to_string(), false, Vec::new())]
        );
    });
}

#[test]
fn what_comes_back_goes_before_what_was_typed_since() {
    run(|mut screen| async move {
        screen.set(small(false));
        screen.type_text("and this");
        screen.with(|view, ctx| view.put_back("> npm test\n\nwhy?", vec!["/a.txt".into()], ctx));
        let draft = screen.read(|view, app| view.draft(app));
        assert_eq!(
            (draft.text.as_str(), draft.quotes),
            ("why?\n\nand this", vec!["npm test".to_string()])
        );
        assert_eq!(draft.files, [std::path::PathBuf::from("/a.txt")]);
        screen.with(|view, _| drop(view.attachments.take()));
    });
}
