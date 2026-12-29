//! The whole tab in a window, on a made-up host: drawn, scrolled and typed
//! into as a person would.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use dragent_host::chat::*;
use uuid::Uuid;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::platform::WindowStyle;
use warpui::presenter::DispatchedActionKind;
use warpui::r#async::Timer;
use warpui::{App, Presenter, ReadView, UpdateView, ViewContext, ViewHandle, WindowId};
use warpui_core::fonts::Cache as FontCache;
use warpui_core::SingletonEntity;

use super::tests::{entry, question, reply, turns, FakeHost};
use super::view::Opening;
use super::{Address, ChatTabView, Reading};
use crate::chat::composer::ComposerEvent;
use crate::theme::Theme;

pub(super) struct Screen {
    pub(super) app: App,
    window: WindowId,
    pub(super) tab: ViewHandle<ChatTabView>,
    presenter: Rc<RefCell<Presenter>>,
    pub(super) host: Arc<FakeHost>,
    /// How wide [`Self::draw`] draws the chat; the window draws itself 1024 wide.
    pub(super) width: f32,
}

impl Screen {
    pub(super) fn open(app: App, log: Vec<Entry>, reading: Option<Reading>) -> Self {
        Self::open_with(app, FakeHost::with(log), reading)
    }

    pub(super) fn open_with(app: App, host: FakeHost, reading: Option<Reading>) -> Self {
        Self::open_chat(app, host, reading, Some(Uuid::from_u128(1)))
    }

    /// A chat in which nothing was said yet.
    pub(super) fn open_new(app: App, host: FakeHost) -> Self {
        Self::open_chat(app, host, None, None)
    }

    pub(super) fn open_chat(mut app: App, host: FakeHost, reading: Option<Reading>, chat: Option<Uuid>) -> Self {
        let host = Arc::new(host);
        let given = host.clone();
        let (window, tab) = app.add_window(WindowStyle::NotStealFocus, move |ctx| {
            let font =
                FontCache::handle(ctx).update(ctx, |cache, _| crate::fonts::ui_family(cache));
            let opening = Opening {
                pane_uuid: Uuid::new_v4(),
                folder: "/work/app".into(),
                project_root: None,
                address: Address {
                    chat,
                    agent: "claude".into(),
                    reading,
                    seen: 0,
                },
            };
            ChatTabView::new(opening, given, Theme::dark(), font, font, ctx)
        });
        let presenter = app.presenter(window).unwrap();
        Self {
            app,
            window,
            tab,
            presenter,
            host,
            width: 800.0,
        }
    }

    pub(super) fn draw(&mut self) {
        let presenter = self.presenter.clone();
        let mut updated = self.tab.read(&self.app, |view, app| view.drawn_views(app));
        updated.push(self.tab.id());
        self.app.update(|ctx| {
            let mut presenter = presenter.borrow_mut();
            presenter.invalidate(
                warpui::WindowInvalidation {
                    updated: updated.into_iter().collect(),
                    ..Default::default()
                },
                ctx,
            );
            presenter.build_scene(vec2f(self.width, 700.0), 1.0, None, ctx);
        });
    }

    pub(super) fn with<R>(
        &mut self,
        act: impl FnOnce(&mut ChatTabView, &mut ViewContext<ChatTabView>) -> R,
    ) -> R {
        let tab = self.tab.clone();
        let out = tab.update(&mut self.app, act);
        self.draw();
        out
    }

    fn send_event(&mut self, event: warpui_core::Event) {
        self.draw();
        let (presenter, window) = (self.presenter.clone(), self.window);
        self.app.update(|ctx| {
            let result = presenter.borrow_mut().dispatch_event(event, ctx);
            for action in result.actions.into_iter().rev() {
                let chain = presenter.borrow().ancestors(action.view_id);
                if let DispatchedActionKind::Typed(typed) = action.kind {
                    ctx.dispatch_typed_action(window, &chain, typed.as_ref(), log::Level::Debug);
                }
            }
        });
        self.draw();
    }

    pub(super) fn press(&mut self, key: &str) {
        self.send_event(warpui_core::Event::KeyDown {
            keystroke: warpui_core::keymap::Keystroke::parse(key).unwrap(),
            chars: String::new(),
            details: Default::default(),
            is_composing: false,
        });
    }

    pub(super) fn let_go(&mut self, at: Vector2F) {
        self.send_event(warpui_core::Event::LeftMouseUp { position: at, modifiers: Default::default() });
    }

    pub(super) fn point(&mut self, at: Vector2F) {
        self.send_event(warpui_core::Event::MouseMoved {
            position: at,
            cmd: false,
            shift: false,
            is_synthetic: false,
        });
    }

    pub(super) fn hold(&mut self, at: Vector2F) {
        self.send_event(warpui_core::Event::LeftMouseDown {
            position: at,
            modifiers: Default::default(),
            click_count: 1,
            is_first_mouse: false,
        });
    }

    pub(super) fn drag_to(&mut self, at: Vector2F) {
        self.send_event(warpui_core::Event::LeftMouseDragged { position: at, modifiers: Default::default() });
    }

    /// Press at `from`, drag to `to` and let go.
    pub(super) fn mouse(&mut self, from: Vector2F, to: Vector2F) {
        self.hold(from);
        self.drag_to(to);
        self.let_go(to);
    }

    pub(super) fn scroll(&mut self, by: f32) {
        self.send_event(warpui_core::Event::ScrollWheel {
            position: vec2f(400.0, 200.0),
            delta: vec2f(0.0, by),
            precise: true,
            modifiers: Default::default(),
        });
    }

    pub(super) async fn until(&mut self, what: &str, done: impl Fn(&ChatTabView, &FakeHost) -> bool) {
        for _ in 0..500 {
            self.draw();
            let host = self.host.clone();
            if self.tab.read(&self.app, |view, _| done(view, &host)) {
                return;
            }
            Timer::after(Duration::from_millis(10)).await;
        }
        panic!("never: {what}");
    }

    fn reading(&self) -> Option<Reading> {
        self.tab.read(&self.app, |view, _| view.address().reading)
    }
}

#[test]
fn a_number_key_answers_and_a_message_is_sent_and_shown() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut log = turns(3);
        log.push(entry(13, 4, ChatEvent::TurnStarted));
        log.push(entry(14, 4, reply("asking", "May I run the tests?")));
        log.push(entry(15, 4, question("q")));
        let mut screen = Screen::open(app, log, None);
        screen.until("loaded", |view, _| view.loaded()).await;
        screen.with(|view, ctx| view.focus_for_test(ctx));

        // With words in the box a number is only typed.
        screen.with(|view, ctx| view.type_for_test("no", ctx));
        screen.press("1");
        assert!(!answered(&screen.host));
        screen.with(|view, ctx| view.clear_for_test(ctx));
        screen.press("1");
        screen.until("answered", |_, host| answered(host)).await;

        screen.with(|view, ctx| {
            let send = ComposerEvent::Send {
                id: Uuid::from_u128(900),
                text: "Then ship it".into(),
                files: vec![],
                steer: false,
            };
            view.from_box(send, ctx)
        });
        screen
            .until("sent", |_, host| {
                host.requests()
                    .iter()
                    .any(|r| matches!(r, ChatRequest::Send { text, .. } if text == "Then ship it"))
            })
            .await;
    });
}

fn answered(host: &FakeHost) -> bool {
    host.requests()
        .iter()
        .any(|r| matches!(r, ChatRequest::Answer { question, .. } if question == "q"))
}

#[test]
fn scrolling_up_reads_the_past_and_nothing_moves_when_it_arrives() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = Screen::open(app, turns(400), None);
        screen.until("loaded", |view, _| view.loaded()).await;
        assert_eq!(screen.reading(), None, "it opens at the end");
        let first = |view: &ChatTabView| view.first_seq().unwrap();
        let had = screen.tab.read(&screen.app, |view, _| first(view));
        for _ in 0..200 {
            screen.scroll(900.0);
            if screen.tab.read(&screen.app, |view, _| first(view)) < had {
                break;
            }
            Timer::after(Duration::from_millis(5)).await;
        }
        assert!(screen.tab.read(&screen.app, |view, _| first(view)) < had);
        let before = screen.reading().expect("reading the past");
        screen.draw();
        screen.draw();
        assert_eq!(screen.reading(), Some(before));

        for _ in 0..400 {
            screen.scroll(-2000.0);
        }
        assert_eq!(screen.reading(), None, "back at the end it follows again");
    });
}

#[test]
fn a_restored_tab_reads_back_to_where_it_was() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        // Older than the first page.
        let to = Reading {
            row: format!("you:{}", Uuid::from_u128(150)),
            top: 40.0,
        };
        let mut screen = Screen::open(app, turns(300), Some(to.clone()));
        let row = to.row.clone();
        screen
            .until("the row came", move |view, _| view.has_row(&row))
            .await;
        screen.draw();
        let now = screen.reading().unwrap();
        assert_eq!(now.row, to.row);
        assert!((now.top - to.top).abs() < 1.0, "{now:?}");
    });
}

#[test]
fn what_was_typed_is_there_the_next_time() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        // Its own chat: the drafts of the others are in the same folder.
        let key = Uuid::from_u128(77);
        let open = |app| Screen::open_chat(app, FakeHost::with(turns(2)), None, Some(key));
        let mut screen = open(app);
        screen.until("loaded", |view, _| view.loaded()).await;
        screen.with(|view, ctx| view.type_for_test("half a thought", ctx));
        let kept = |text: &str| {
            super::drafts::load(&[key]).map(|(_, draft)| draft.text).as_deref() == Some(text)
        };
        screen.until("kept", |_, _| kept("half a thought")).await;

        // The same chat in another tab, as after a restart.
        let Screen { app, .. } = screen;
        let mut again = open(app);
        again
            .until("back in the box", |view, _| view.keeper.kept.is_some())
            .await;
        let text = again.with(|view, ctx| {
            use warpui::ViewAsRef;
            view.message_box.as_ref(ctx).draft(ctx).text
        });
        assert_eq!(text, "half a thought");
        again.with(|view, ctx| view.clear_for_test(ctx));
        again.until("let go", |_, _| super::drafts::load(&[key]).is_none()).await;
    });
}

#[test]
fn a_message_about_the_page_waits_for_its_picture() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let mut screen = Screen::open(app, turns(2), None);
        screen.until("loaded", |view, _| view.loaded()).await;
        screen.with(|view, ctx| view.focus_for_test(ctx));
        let sent = |host: &FakeHost, words: &str| {
            host.requests().into_iter().find_map(|request| match request {
                ChatRequest::Send { text, files, .. } if text == words => Some(files),
                _ => None,
            })
        };

        screen.with(|view, ctx| view.type_for_test("Move the title on this page", ctx));
        screen.press("enter");
        assert!(sent(&screen.host, "Move the title on this page").is_none(), "the picture isn't there yet");
        let picture = std::env::temp_dir().join(format!("page-{}.png", Uuid::new_v4()));
        std::fs::write(&picture, b"\x89PNG\r\n\x1a\nrest").unwrap();
        let came = picture.clone();
        screen.with(|view, ctx| view.page_came(Some(came), ctx));
        let with = picture.clone();
        screen
            .until("sent with it", move |_, host| {
                sent(host, "Move the title on this page").is_some_and(|files| files.contains(&with))
            })
            .await;
        let _ = std::fs::remove_file(picture);

        // Nothing is open in the browser: it goes as it is.
        screen.with(|view, ctx| view.type_for_test("And this page?", ctx));
        screen.press("enter");
        screen.with(|view, ctx| view.page_came(None, ctx));
        screen
            .until("sent without", move |_, host| sent(host, "And this page?").is_some_and(|files| files.is_empty()))
            .await;
    });
}
