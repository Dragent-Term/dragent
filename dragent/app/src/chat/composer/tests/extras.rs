//! Suggestions, comments on quotes, other models, and formatting.

use super::*;
use crate::chat::composer::Other;

fn suggesting(words: &str) -> ComposerState {
    ComposerState {
        suggestion: Some(words.into()),
        ..state(false, true)
    }
}

#[test]
fn a_suggestion_is_taken_by_tab_or_right_and_dropped_by_escape() {
    run(|mut screen| async move {
        for key in ["tab", "right"] {
            screen.set(suggesting("Run the tests"));
            screen.press(key);
            assert_eq!(screen.text(), "Run the tests", "{key}");
            assert_eq!(screen.heard(), vec![], "it is not sent");
            screen.with(|view, ctx| view.put_text("", ctx));
        }
        screen.press("escape");
        screen.press("tab");
        assert_eq!(screen.text(), "", "that one was put away");

        screen.set(suggesting("Commit it"));
        screen.with(|view, ctx| view.focus(ctx));
        screen.type_text("mine");
        screen.press("right");
        assert_eq!(screen.text(), "mine", "never over what is typed");
    });
}

#[test]
fn a_comment_is_written_on_a_quote_and_goes_with_it() {
    run(|mut screen| async move {
        screen.set(state(false, true));
        screen.with(|view, ctx| view.quote("All tests pass", ctx));
        screen.act(ComposerAction::CommentQuote(0));
        screen.with(|view, ctx| {
            ctx.update_view(&view.edit_editor, |field, ctx| {
                field.set_text("Which ones?", ctx)
            })
        });
        screen.press("enter");
        assert!(screen.read(|view, _| view.commenting.is_none()));
        assert_eq!(screen.heard(), vec![], "Enter keeps the comment");
        screen.press("enter");
        let sent = screen.heard();
        let [ComposerEvent::Send { text, .. }] = &sent[..] else {
            panic!("{sent:?}");
        };
        assert!(text.contains("All tests pass") && text.contains("Which ones?"));
    });
}

#[test]
fn other_models_get_the_same_message_once() {
    run(|mut screen| async move {
        let mut now = state(false, true);
        now.can_ask_others = true;
        now.model = Some("opus".into());
        screen.set(now);
        let other = |agent: &str, model: &str| Other {
            agent: agent.into(),
            model: Some(model.into()),
            name: model.into(),
        };
        screen.act(ComposerAction::ToggleOther(other("codex", "gpt-6")));
        // The one the box is on answers here already.
        screen.with(|view, _| view.others.push(other("claude", "opus")));
        screen.with(|view, ctx| view.focus(ctx));
        screen.type_text("Why?");
        screen.press("enter");
        let sent = screen.heard();
        assert!(sent.contains(&ComposerEvent::AlsoAsk {
            to: vec![other("codex", "gpt-6")],
            text: "Why?".into(),
            files: vec![],
        }));
        let to_this_chat = sent
            .iter()
            .filter(|event| matches!(event, ComposerEvent::Send { .. }));
        assert_eq!(to_this_chat.count(), 1);
        assert!(screen.read(|view, _| view.others.is_empty()));
    });
}

#[test]
fn a_new_line_goes_on_with_the_list_and_the_message_is_as_typed() {
    run(|mut screen| async move {
        screen.set(ComposerState {
            live_formatting: true,
            ..state(false, true)
        });
        screen.type_text("1. **one**");
        screen.press("shift-enter");
        screen.type_text("two");
        assert_eq!(screen.text(), "1. **one**\n2. two");
        screen.press("shift-enter");
        screen.press("shift-enter");
        assert_eq!(
            screen.text(),
            "1. **one**\n2. two\n",
            "an empty item ends it"
        );
        screen.type_text("done");
        screen.press("enter");
        let sent = screen.heard();
        assert!(
            matches!(&sent[..], [ComposerEvent::Send { text, .. }]
                if text == "1. **one**\n2. two\ndone"),
            "{sent:?}"
        );

        screen.set(state(false, true));
        screen.type_text("- a");
        screen.press("shift-enter");
        assert_eq!(screen.text(), "- a\n", "not when it is switched off");
    });
}
