//! Sharing a chat from its tab: the command, the panel, and what a guest tab
//! refuses to do.

use std::cell::RefCell;
use std::rc::Rc;

use dragent_host::chat::ChatRequest;
use uuid::Uuid;
use warpui::{App, ReadView, UpdateView};

use super::acts::Act;
use super::tests::turns;
use super::view_tests::Screen;
use super::ChatTabEvent;
use crate::chat::actions::ChatAction;
use crate::chat::composer::ComposerEvent;
use crate::realtime::chat_share::keys::GuestAccess;
use dragent_session_protocol::TerminalDelta;

fn asked_for(screen: &Screen, wanted: impl Fn(&ChatRequest) -> bool) -> usize {
    screen.host.requests().iter().filter(|r| wanted(r)).count()
}

#[test]
fn slash_share_opens_and_closes_the_panel() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = Screen::open(app, turns(1), None);
        screen.until("loaded", |view, _| view.loaded()).await;
        screen.with(|view, ctx| view.focus_for_test(ctx));
        screen.with(|view, ctx| view.type_for_test("/share", ctx));
        screen.press("enter");
        screen
            .until("the panel", |view, _| view.share.panel_open())
            .await;
        assert!(!screen.with(|view, _| view.share.has_owner()));
        screen.with(|view, ctx| view.type_for_test("/share", ctx));
        screen.press("enter");
        screen
            .until("the panel closed", |view, _| !view.share.panel_open())
            .await;
    });
}

#[test]
fn a_guest_cannot_use_the_owners_controls() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = Screen::open(app, turns(1), None);
        screen.until("loaded", |view, _| view.loaded()).await;
        screen.with(|view, ctx| view.become_guest_for_test(GuestAccess::Read, ctx));
        let heard: Rc<RefCell<Vec<ChatTabEvent>>> = Default::default();
        let (tab, kept) = (screen.tab.clone(), heard.clone());
        screen.app.update(|ctx| {
            ctx.subscribe_to_view(&tab, move |_, event, _| {
                kept.borrow_mut().push(event.clone())
            })
        });

        // Sending does nothing in a read-only guest tab.
        screen.with(|view, ctx| {
            view.from_box(
                ComposerEvent::Send {
                    id: Uuid::new_v4(),
                    text: "let me in".into(),
                    files: Vec::new(),
                    steer: false,
                },
                ctx,
            )
        });
        assert_eq!(
            asked_for(&screen, |r| matches!(r, ChatRequest::Send { .. })),
            0
        );

        // Answering an approval is refused.
        screen.with(|view, ctx| {
            view.act(
                Act::Row(ChatAction::Answer {
                    question: "q".into(),
                    choice: "allow".into(),
                }),
                ctx,
            )
        });
        assert_eq!(
            asked_for(&screen, |r| matches!(r, ChatRequest::Answer { .. })),
            0
        );

        // Opening a local file has no effect.
        screen.with(|view, ctx| {
            view.act(
                Act::Row(ChatAction::OpenFile(std::path::PathBuf::from(
                    "/etc/passwd",
                ))),
                ctx,
            )
        });
        assert!(
            !heard
                .borrow()
                .iter()
                .any(|event| matches!(event, ChatTabEvent::OpenFile { .. })),
            "a guest never opens a local path"
        );

        // A guest cannot open the share panel either.
        screen.with(|view, ctx| view.open_share(ctx));
        assert!(!screen.with(|view, _| view.share.panel_open()));
        assert!(screen.with(|view, _| view.notice.is_some()));
    });
}

#[test]
fn an_old_app_is_told_plainly_to_update_or_open_in_the_app() {
    let TerminalDelta::OutputChunk { data_base64, .. } = super::share::old_app_notice() else {
        panic!("a plain output chunk");
    };
    use base64::Engine as _;
    let words = String::from_utf8(
        base64::engine::general_purpose::STANDARD
            .decode(data_base64)
            .unwrap(),
    )
    .unwrap();
    assert!(words.contains("Dragent"), "{words}");
    assert!(words.to_ascii_lowercase().contains("update"), "{words}");
    assert!(
        words.to_ascii_lowercase().contains("shared chat"),
        "{words}"
    );
    assert_eq!(
        super::share::LINK_ACCESS,
        crate::realtime::rest::ACCESS_EDIT
    );
}
