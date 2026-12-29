//! Putting a message aside, and the chords of the waiting messages.

use super::*;
use crate::console::mention_popup::MentionKind;
use crate::workspace::input_editor::chips::KeptChip;

fn login_chip() -> KeptChip {
    KeptChip {
        start: 4,
        label: "Login".into(),
        path: "dragent://chat/00000000-0000-0000-0000-000000000007".into(),
        is_dir: false,
        kind: MentionKind::Chat,
    }
}

#[test]
fn a_message_put_aside_comes_back_whole_and_several_are_listed() {
    run(|mut screen| async move {
        screen.act(ComposerAction::PutAside);
        screen.until(|view| view.notice.is_some()).await;
        assert_eq!(screen.text(), "", "nothing is there yet");

        let file = std::env::temp_dir().join(format!("aside-{}.txt", std::process::id()));
        std::fs::write(&file, "x").unwrap();
        let chips = vec![login_chip()];
        screen.with(|view, ctx| {
            view.put_text_with_chips("Ask Login first", chips.clone(), ctx);
            view.attach(vec![file.clone()], ctx);
            view.quote("some words", ctx);
        });
        screen.act(ComposerAction::PutAside);
        assert_eq!(screen.text(), "");
        assert!(screen.read(|view, _| view.goes_bare()));
        screen
            .until(|view| view.notice.as_ref().is_some_and(|n| n.contains("aside")))
            .await;

        screen.act(ComposerAction::PutAside);
        screen.until(|view| !view.goes_bare()).await;
        assert_eq!(screen.text(), "Ask Login first");
        let draft = screen.read(|view, app| view.draft(app));
        assert_eq!(draft.chips, chips);
        assert!(draft.text.starts_with("Ask [Login](dragent://chat/"));
        assert_eq!(
            (draft.files, draft.quotes),
            (vec![file.clone()], vec!["some words".into()])
        );
        screen.with(|view, ctx| view.take_draft(ctx));

        for words in ["older", "newer"] {
            screen.type_text(words);
            screen.with(|view, _| view.notice = None);
            screen.act(ComposerAction::PutAside);
            screen.until(|view| view.notice.is_some()).await;
            Timer::after(Duration::from_millis(5)).await;
        }
        screen.act(ComposerAction::PutAside);
        screen.until(|view| view.menu.is_some()).await;
        screen.press("down");
        screen.press("enter");
        for _ in 0..200 {
            if screen.text() == "older" {
                break;
            }
            Timer::after(Duration::from_millis(10)).await;
        }
        assert_eq!(screen.text(), "older");
        // The other one is still there.
        screen.with(|view, ctx| view.put_text("", ctx));
        screen.act(ComposerAction::PutAside);
        for _ in 0..200 {
            if screen.text() == "newer" {
                break;
            }
            Timer::after(Duration::from_millis(10)).await;
        }
        assert_eq!(screen.text(), "newer");
        let _ = std::fs::remove_file(file);
    });
}

#[test]
fn copying_and_pasting_keeps_the_chips_and_gives_others_the_link() {
    run(|mut screen| async move {
        screen.with(|view, ctx| {
            view.put_text_with_chips("Ask Login first", vec![login_chip()], ctx);
            let editor = view.editor.clone();
            ctx.update_view(&editor, |editor, ectx| {
                editor.select_all(ectx);
                editor.copy_selection(ectx);
            });
            assert!(ctx
                .clipboard()
                .read()
                .plain_text
                .starts_with("Ask [Login](dragent://"));
            view.put_text("Then: ", ctx);
            ctx.update_view(&editor, |editor, ectx| editor.paste_clipboard(ectx));
        });
        assert_eq!(screen.text(), "Then: Ask Login first");
        let draft = screen.read(|view, app| view.draft(app));
        assert_eq!(
            draft.chips,
            vec![KeptChip {
                start: 10,
                ..login_chip()
            }]
        );
    });
}

#[test]
fn option_up_edits_the_newest_waiting_message_only_from_the_start() {
    run(|mut screen| async move {
        let list = vec![waiting(1, "one"), waiting(2, "two")];
        screen.set(with_waiting(state(true, true), list));
        screen.type_text("typed");
        screen.press("alt-up");
        assert!(screen.read(|view, _| view.editing.is_none()));
        screen.with(|view, ctx| view.put_text("", ctx));
        screen.press("alt-up");
        let editing = screen.read(|view, _| view.editing.as_ref().map(|edit| edit.id));
        assert_eq!(editing, Some(Uuid::from_u128(2)));
    });
}

#[test]
fn the_oldest_waiting_message_goes_while_another_is_being_typed() {
    run(|mut screen| async move {
        let list = || vec![waiting(1, "one"), waiting(2, "two")];
        screen.set(with_waiting(state(true, true), list()));
        screen.type_text("typed");
        screen.act(ComposerAction::SendOldest);
        assert_eq!(
            screen.heard(),
            vec![ComposerEvent::SteerWaiting {
                id: Uuid::from_u128(1)
            }]
        );
        assert_eq!(screen.text(), "typed");

        screen.set(with_waiting(state(true, false), list()));
        screen.act(ComposerAction::SendOldest);
        assert_eq!(screen.heard(), vec![]);
        assert!(
            screen.read(|view, _| view.notice.is_some()),
            "it says why not"
        );

        let mut held = with_waiting(state(false, true), list());
        held.chat.as_mut().unwrap().paused = Some("Stopped".into());
        screen.set(held);
        screen.act(ComposerAction::SendOldest);
        assert_eq!(screen.heard(), vec![ComposerEvent::ResumeWaiting]);
    });
}

#[test]
fn long_words_can_be_pasted_as_they_are() {
    run(|mut screen| async move {
        let long = "word ".repeat(9_000);
        let content = ClipboardContent::plain_text(long.clone());
        screen.with(|_, ctx| ctx.clipboard().write(content));
        screen.press(if cfg!(target_os = "macos") {
            "cmd-shift-V"
        } else {
            "ctrl-shift-V"
        });
        assert_eq!(screen.text(), long);
        assert!(screen.read(|view, _| view.attachments.is_empty()));
        let huge = "x".repeat(super::super::draft::LONGEST_MESSAGE);
        screen.with(|_, ctx| ctx.clipboard().write(ClipboardContent::plain_text(huge)));
        screen.act(ComposerAction::PasteWords);
        assert_eq!(screen.text(), long);
        assert!(screen.read(|view, _| view.notice.is_some()));
    });
}
