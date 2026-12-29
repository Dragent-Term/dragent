//! The box in a real window: keys go through the element tree as a person's
//! would, and what the tab hears is collected.

use std::cell::RefCell;
use std::future::Future;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use dragent_host::chat::{Access, Chat, ChatState, Waiting};
use uuid::Uuid;
use warpui::elements::{ChildView, Element};
use warpui::geometry::vector::vec2f;
use warpui::platform::WindowStyle;
use warpui::presenter::DispatchedActionKind;
use warpui::r#async::Timer;
use warpui::{
    App, AppContext, Entity, Presenter, ReadView, TypedActionView, UpdateView, View, ViewContext,
    ViewHandle, WindowId, WindowInvalidation,
};
use warpui_core::clipboard::ClipboardContent;
use warpui_core::fonts::Cache as FontCache;
use warpui_core::SingletonEntity;

use super::menu::Pick;
use super::view::Stop;
use super::{ChatComposer, ComposerAction, ComposerEvent, ComposerFonts, ComposerState, Menu};
use crate::theme::Theme;

pub(crate) fn chat() -> Chat {
    Chat {
        id: Uuid::from_u128(77),
        workspace: None,
        folder: PathBuf::new(),
        agent: "claude".into(),
        account: "system".into(),
        session: None,
        title: "Chat".into(),
        model: None,
        effort: None,
        access: Access::Ask,
        created_at_ms: 0,
        updated_at_ms: 0,
        state: ChatState::Idle,
        waiting: Vec::new(),
        paused: None,
            sign_ins: Vec::new(),
            more: Default::default(),
    }
}

fn waiting(n: u128, text: &str) -> Waiting {
    Waiting {
        id: Uuid::from_u128(n),
        text: text.into(),
        files: Vec::new(),
        from: None,
    }
}

fn choice(id: &str) -> super::MenuChoice {
    super::MenuChoice {
        id: id.into(),
        name: id.into(),
        about: None,
    }
}

fn state(working: bool, can_steer: bool) -> ComposerState {
    ComposerState {
        chat: Some(chat()),
        agent: "claude".into(),
        models: vec![choice(""), choice("opus")],
        efforts: vec![choice("low"), choice("high")],
        working,
        can_steer,
        ..Default::default()
    }
}

fn with_waiting(mut state: ComposerState, list: Vec<Waiting>) -> ComposerState {
    if let Some(chat) = &mut state.chat {
        chat.waiting = list;
    }
    state
}

mod compact;

struct Tab {
    composer: ViewHandle<ChatComposer>,
    heard: Rc<RefCell<Vec<ComposerEvent>>>,
}

impl Entity for Tab {
    type Event = ();
}

impl TypedActionView for Tab {
    type Action = ();
}

impl View for Tab {
    fn ui_name() -> &'static str {
        "ComposerTestTab"
    }

    fn render(&self, _: &AppContext) -> Box<dyn Element> {
        ChildView::new(&self.composer).finish()
    }
}

struct Screen {
    app: App,
    window: WindowId,
    tab: ViewHandle<Tab>,
    composer: ViewHandle<ChatComposer>,
    presenter: Rc<RefCell<Presenter>>,
    heard: Rc<RefCell<Vec<ComposerEvent>>>,
}

impl Screen {
    fn open(mut app: App) -> Self {
        let heard: Rc<RefCell<Vec<ComposerEvent>>> = Rc::default();
        let sink = heard.clone();
        let (window, tab) = app.add_window(WindowStyle::NotStealFocus, move |ctx| {
            let font =
                FontCache::handle(ctx).update(ctx, |cache, _| crate::fonts::ui_family(cache));
            let composer = ctx.add_typed_action_view(|ctx| {
                ChatComposer::new(
                    Theme::dark(),
                    ComposerFonts {
                        ui: font,
                        mono: font,
                    },
                    ctx,
                )
            });
            let events = sink.clone();
            ctx.subscribe_to_view(&composer, move |_, _, event, _| {
                events.borrow_mut().push(event.clone());
            });
            Tab {
                composer,
                heard: sink,
            }
        });
        let composer = tab.read(&app, |tab, _| tab.composer.clone());
        let presenter = app.presenter(window).unwrap();
        let mut screen = Self {
            app,
            window,
            tab,
            composer,
            presenter,
            heard,
        };
        screen.with(|view, ctx| view.focus(ctx));
        screen
    }

    fn draw(&mut self) {
        let presenter = self.presenter.clone();
        let mut updated = vec![self.tab.id(), self.composer.id()];
        self.composer.read(&self.app, |view, _| {
            updated.extend([
                view.editor.id(),
                view.edit_editor.id(),
                view.filter_editor.id(),
            ]);
        });
        self.app.update(|ctx| {
            let mut presenter = presenter.borrow_mut();
            presenter.invalidate(
                WindowInvalidation {
                    updated: updated.into_iter().collect(),
                    ..Default::default()
                },
                ctx,
            );
            presenter.build_scene(vec2f(760.0, 700.0), 1.0, None, ctx);
        });
    }

    fn with<R>(
        &mut self,
        act: impl FnOnce(&mut ChatComposer, &mut ViewContext<ChatComposer>) -> R,
    ) -> R {
        let composer = self.composer.clone();
        let out = composer.update(&mut self.app, act);
        self.draw();
        out
    }

    fn set(&mut self, state: ComposerState) {
        self.with(|view, ctx| view.set_state(state, ctx));
    }

    fn act(&mut self, action: ComposerAction) {
        self.with(|view, ctx| view.handle_action(&action, ctx));
    }

    /// A key press, delivered to the window as the system would.
    fn press(&mut self, chord: &str) {
        self.draw();
        let presenter = self.presenter.clone();
        let window = self.window;
        self.app.update(|ctx| {
            let event = warpui_core::Event::KeyDown {
                keystroke: warpui_core::keymap::Keystroke::parse(chord).unwrap(),
                chars: String::new(),
                details: Default::default(),
                is_composing: false,
            };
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

    fn type_text(&mut self, text: &str) {
        self.with(|view, ctx| view.insert_text(text, ctx));
    }

    fn text(&mut self) -> String {
        self.composer.read(&self.app, |view, app| view.text(app))
    }

    fn read<R>(&mut self, read: impl FnOnce(&ChatComposer, &AppContext) -> R) -> R {
        self.composer.read(&self.app, read)
    }

    fn heard(&mut self) -> Vec<ComposerEvent> {
        self.heard
            .borrow_mut()
            .drain(..)
            .filter(|event| !matches!(event, ComposerEvent::Resized | ComposerEvent::Drafted))
            .collect()
    }

    /// The (text, steer, files) of each message sent since last asked.
    fn sent(&mut self) -> Vec<(String, bool, Vec<PathBuf>)> {
        self.heard()
            .into_iter()
            .filter_map(|event| match event {
                ComposerEvent::Send {
                    text, steer, files, ..
                } => Some((text, steer, files)),
                _ => None,
            })
            .collect()
    }

    async fn until(&mut self, mut done: impl FnMut(&ChatComposer) -> bool) {
        for _ in 0..500 {
            if self.composer.read(&self.app, |view, _| done(view)) {
                self.draw();
                return;
            }
            Timer::after(Duration::from_millis(10)).await;
        }
        panic!("the box never got there");
    }
}

fn run<F: Future<Output = ()> + 'static>(test: impl FnOnce(Screen) -> F + 'static) {
    App::test(dragent_assets::DragentAssets, |app| async move {
        test(Screen::open(app)).await
    });
}

const PRIMARY: &str = if cfg!(target_os = "macos") {
    "cmd-enter"
} else {
    "ctrl-enter"
};

#[test]
fn enter_sends_and_shift_enter_adds_a_line() {
    run(|mut screen| async move {
        screen.press("enter");
        assert_eq!(screen.sent(), vec![], "an empty message is never sent");
        screen.type_text("   ");
        screen.press("enter");
        assert_eq!(screen.sent(), vec![]);
        screen.with(|view, ctx| view.put_text("", ctx));

        screen.type_text("first");
        screen.press("shift-enter");
        screen.type_text("second");
        assert_eq!(screen.text(), "first\nsecond");
        screen.press("enter");
        assert_eq!(
            screen.sent(),
            vec![("first\nsecond".to_string(), false, Vec::new())]
        );
        assert_eq!(screen.text(), "", "cleared once sent");
    });
}

#[test]
fn the_two_chords_wait_or_steer_as_set() {
    run(|mut screen| async move {
        // (working, can steer, swapped, chord, steers)
        let cases = [
            (false, true, false, "enter", false),
            (false, true, false, PRIMARY, false),
            (false, true, true, "enter", false),
            (true, false, false, "enter", false),
            (true, false, false, PRIMARY, false),
            (true, false, true, "enter", false),
            (true, true, false, "enter", false),
            (true, true, false, PRIMARY, true),
            (true, true, true, "enter", true),
            (true, true, true, PRIMARY, false),
        ];
        for (working, can_steer, swapped, chord, steers) in cases {
            let mut now = state(working, can_steer);
            now.steer_on_enter = swapped;
            screen.set(now);
            screen.type_text("go");
            screen.press(chord);
            assert_eq!(
                screen.sent(),
                vec![("go".to_string(), steers, Vec::new())],
                "working {working}, can steer {can_steer}, swapped {swapped}, {chord}"
            );
        }
    });
}

#[test]
fn the_send_chord_on_an_empty_box_sends_the_first_waiting_message_now() {
    run(|mut screen| async move {
        let list = vec![waiting(1, "one"), waiting(2, "two")];
        screen.set(with_waiting(state(true, true), list));
        screen.press("enter");
        assert_eq!(screen.heard(), vec![]);
        screen.press(PRIMARY);
        assert_eq!(
            screen.heard(),
            vec![ComposerEvent::SteerWaiting {
                id: Uuid::from_u128(1)
            }]
        );
    });
}

#[test]
fn up_and_down_step_through_sent_messages() {
    run(|mut screen| async move {
        let mut now = state(false, false);
        now.sent = vec!["older".into(), "newer".into()];
        screen.set(now);
        screen.press("up");
        assert_eq!(screen.text(), "newer");
        screen.press("up");
        assert_eq!(screen.text(), "older");
        screen.press("down");
        screen.press("down");
        assert_eq!(screen.text(), "");
        screen.type_text("mine");
        screen.press("up");
        assert_eq!(screen.text(), "mine", "typed text is not replaced");
    });
}

#[test]
fn a_very_large_paste_goes_as_a_file() {
    run(|mut screen| async move {
        let large = "x".repeat(40 * 1024);
        let content = ClipboardContent::plain_text(large.clone());
        screen.with(|_, ctx| ctx.clipboard().write(content));
        screen.press(if cfg!(target_os = "macos") {
            "cmd-v"
        } else {
            "ctrl-v"
        });
        assert_eq!(screen.text(), "", "the text field never held it");
        screen.type_text("see this");
        // Pressed at once: it goes as soon as the file is written.
        screen.press("enter");
        screen
            .until(|view| view.attachments.is_empty() && !view.attachments.writing())
            .await;
        let sent = screen.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].0, "see this");
        let file = &sent[0].2[0];
        assert_eq!(file.file_name().unwrap(), "pasted-text.txt");
        assert!(file.starts_with(super::draft::paste_dir()));
        assert_eq!(std::fs::read_to_string(file).unwrap(), large);
    });
}

#[test]
fn a_large_insert_by_any_road_is_taken_out_of_the_text() {
    run(|mut screen| async move {
        screen.type_text("before ");
        screen.type_text(&"y".repeat(40 * 1024));
        assert_eq!(screen.text(), "before ");
        screen
            .until(|view| !view.attachments.writing() && !view.attachments.is_empty())
            .await;
    });
}

#[test]
fn removing_a_pasted_file_deletes_it() {
    run(|mut screen| async move {
        screen.type_text(&"z".repeat(40 * 1024));
        screen.until(|view| !view.attachments.writing()).await;
        let path = screen.read(|view, _| view.attachments.paths()[0].clone());
        screen.act(ComposerAction::RemoveFile(path.clone()));
        for _ in 0..300 {
            if !path.exists() {
                return;
            }
            Timer::after(Duration::from_millis(10)).await;
        }
        panic!("the pasted file stayed");
    });
}

#[test]
fn a_paste_that_leaves_with_a_draft_is_still_written() {
    run(|mut screen| async move {
        let draft = screen.with(|view, ctx| {
            let long = "x".repeat(super::draft::LARGE_PASTE + 1);
            view.paste_content(ClipboardContent::plain_text(long), ctx);
            view.take_draft(ctx)
        });
        let file = draft.files[0].clone();
        for _ in 0..200 {
            if file.exists() {
                break;
            }
            Timer::after(Duration::from_millis(10)).await;
        }
        Timer::after(Duration::from_millis(100)).await;
        assert!(file.exists(), "the draft lost its file");
        super::draft::delete_paste(&file);
    });
}

#[test]
fn the_draft_survives_the_tab_changing_around_it() {
    run(|mut screen| async move {
        screen.type_text("half written");
        screen.with(|view, ctx| view.attach(vec!["/tmp/notes.txt".into()], ctx));
        screen.set(state(true, true));
        screen.with(|view, ctx| view.set_theme(Theme::light(), ctx));
        screen.set(state(false, false));
        assert_eq!(screen.text(), "half written");
        let draft = screen.with(|view, ctx| view.take_draft(ctx));
        assert_eq!(draft.text, "half written");
        assert_eq!(draft.files, vec![PathBuf::from("/tmp/notes.txt")]);
        assert_eq!(screen.text(), "");
        assert!(screen.read(|view, _| view.attachments.is_empty()));
        screen.with(|view, ctx| view.restore_draft(draft, ctx));
        screen.press("enter");
        assert_eq!(
            screen.sent(),
            vec![(
                "half written".to_string(),
                false,
                vec![PathBuf::from("/tmp/notes.txt")]
            )]
        );
    });
}

#[test]
fn an_edit_of_a_waiting_message_follows_the_list() {
    run(|mut screen| async move {
        let one = Uuid::from_u128(1);
        let both = vec![waiting(1, "one"), waiting(2, "two")];
        screen.set(with_waiting(state(true, false), both));
        screen.act(ComposerAction::Edit(one));
        let edited = |screen: &mut Screen| {
            screen.read(|view, app| view.edit_editor.as_ref(app).get_text().to_string())
        };
        assert_eq!(edited(&mut screen), "one");

        // Changed elsewhere before the person typed: shows the new words.
        let changed = vec![waiting(2, "two"), waiting(1, "one!")];
        screen.set(with_waiting(state(true, false), changed.clone()));
        assert_eq!(edited(&mut screen), "one!");

        screen.with(|view, ctx| {
            let editor = view.edit_editor.clone();
            ctx.update_view(&editor, |editor, ectx| {
                editor.insert_text_at_cursor(" mine", ectx)
            });
        });
        screen.set(with_waiting(state(true, false), changed));
        assert_eq!(edited(&mut screen), "one! mine", "their typing stays");

        // The agent took it: the words move to the message box.
        screen.set(with_waiting(state(true, false), vec![waiting(2, "two")]));
        assert!(screen.read(|view, _| view.editing.is_none()));
        assert_eq!(screen.text(), "one! mine");
        assert_eq!(screen.heard(), vec![]);
    });
}

#[test]
fn enter_saves_an_edit_and_escape_drops_it() {
    run(|mut screen| async move {
        let one = Uuid::from_u128(1);
        screen.set(with_waiting(state(true, false), vec![waiting(1, "one")]));
        screen.act(ComposerAction::Edit(one));
        screen.with(|view, ctx| {
            let editor = view.edit_editor.clone();
            ctx.update_view(&editor, |editor, ectx| {
                editor.insert_text_at_cursor(" more", ectx)
            });
        });
        screen.press("escape");
        assert_eq!(screen.heard(), vec![]);
        screen.act(ComposerAction::Edit(one));
        screen.with(|view, ctx| {
            let editor = view.edit_editor.clone();
            ctx.update_view(&editor, |editor, ectx| {
                editor.insert_text_at_cursor(" more", ectx)
            });
        });
        screen.press("enter");
        assert_eq!(
            screen.heard(),
            vec![ComposerEvent::EditWaiting {
                id: one,
                text: "one more".into()
            }]
        );
    });
}

#[test]
fn the_waiting_list_works_from_the_keyboard() {
    run(|mut screen| async move {
        let (one, two) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let mut now = with_waiting(
            state(false, false),
            vec![waiting(1, "one"), waiting(2, "two")],
        );
        if let Some(chat) = &mut now.chat {
            chat.paused = Some("Stopped".into());
        }
        screen.set(now);
        screen.press("tab");
        assert_eq!(screen.read(|view, _| view.stop.clone()), Some(Stop::Resume));
        screen.press("enter");
        assert_eq!(screen.heard(), vec![ComposerEvent::ResumeWaiting]);
        // Resume is gone, so the keyboard is on the next control.
        assert_eq!(
            screen.read(|view, _| view.stop.clone()),
            Some(Stop::Edit(one))
        );
        screen.press("alt-down");
        assert_eq!(
            screen.heard(),
            vec![ComposerEvent::MoveWaiting { id: one, to: 1 }]
        );
        screen.press("tab");
        assert_eq!(
            screen.read(|view, _| view.stop.clone()),
            Some(Stop::Remove(one))
        );
        screen.press(" ");
        assert_eq!(
            screen.heard(),
            vec![ComposerEvent::RemoveWaiting { id: one }]
        );
        assert_eq!(
            screen.read(|view, _| view.waiting().iter().map(|w| w.id).collect::<Vec<_>>()),
            vec![two]
        );
        // Typing goes back to the message.
        screen.press("h");
        assert_eq!(screen.text(), "h");
        assert_eq!(screen.read(|view, _| view.stop.clone()), None);
    });
}

#[test]
fn menus_follow_the_state_and_escape_closes_one_first() {
    run(|mut screen| async move {
        let new_chat = ComposerState {
            chat: None,
            agents: vec![choice("claude"), choice("codex")],
            ..state(false, false)
        };
        screen.set(new_chat);
        screen.act(ComposerAction::ToggleMenu(Menu::Agent));
        assert!(screen.read(|view, _| view.menu.is_some()));
        screen.act(ComposerAction::Pick(Pick::Agent("codex".into())));
        assert_eq!(
            screen.heard(),
            vec![ComposerEvent::Agent("codex".into())]
        );
        assert!(
            screen.read(|view, _| view.menu.is_some()),
            "it stays, for the other agent's models"
        );
        // Nothing left to pick from: it closes.
        screen.set(ComposerState::default());
        assert!(screen.read(|view, _| view.menu.is_none()));
        screen.act(ComposerAction::ToggleMenu(Menu::Agent));
        assert!(screen.read(|view, _| view.menu.is_none()));

        screen.set(state(true, false));
        screen.act(ComposerAction::ToggleMenu(Menu::Access));
        screen.press("down");
        screen.press("down");
        screen.press("enter");
        assert_eq!(screen.heard(), vec![ComposerEvent::Access(Access::Full)]);
        assert_eq!(screen.read(|view, _| view.state.access), Access::Full);

        screen.act(ComposerAction::ToggleMenu(Menu::Agent));
        screen.press("escape");
        assert!(screen.read(|view, _| view.menu.is_none()));
        assert!(screen.read(|view, app| view.editor.as_ref(app).is_focused(app)));
        screen.press("escape");
        assert!(!screen.read(|view, app| view.editor.as_ref(app).is_focused(app)));
    });
}

#[test]
fn a_long_model_list_filters_as_you_type() {
    run(|mut screen| async move {
        let mut now = state(false, false);
        now.models = (0..12).map(|n| choice(&format!("model-{n}"))).collect();
        screen.set(now);
        screen.act(ComposerAction::ToggleMenu(Menu::Agent));
        screen.with(|view, ctx| {
            let filter = view.filter_editor.clone();
            ctx.update_view(&filter, |editor, ectx| {
                editor.insert_text_at_cursor("11", ectx)
            });
        });
        screen.press("enter");
        assert_eq!(
            screen.heard(),
            vec![ComposerEvent::Model("model-11".into())]
        );
    });
}

#[test]
fn stop_shows_while_working_and_send_joins_it_when_there_is_text() {
    run(|mut screen| async move {
        let stops = |screen: &mut Screen| screen.read(|view, app| view.stops(app));
        screen.set(state(true, false));
        let now = stops(&mut screen);
        assert!(now.contains(&Stop::StopTurn) && !now.contains(&Stop::Send));
        screen.type_text("more");
        let now = stops(&mut screen);
        assert!(now.contains(&Stop::StopTurn) && now.contains(&Stop::Send));
        screen.act(ComposerAction::StopTurn);
        assert_eq!(screen.heard(), vec![ComposerEvent::Stop]);
        screen.set(state(false, false));
        assert!(!stops(&mut screen).contains(&Stop::StopTurn));
    });
}

#[test]
fn another_views_keys_are_left_alone() {
    run(|mut screen| async move {
        screen.type_text("draft");
        let tab = screen.tab.clone();
        tab.update(&mut screen.app, |_, ctx| ctx.focus_self());
        screen.press("enter");
        assert_eq!(screen.sent(), vec![]);
        assert_eq!(screen.text(), "draft");
    });
}

#[test]
fn at_lists_the_folders_files_and_picking_one_attaches_it() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("zebra-notes.md"), "x").unwrap();
    let path = folder.path().to_path_buf();
    run(|mut screen| async move {
        let mut now = state(false, false);
        if let Some(chat) = &mut now.chat {
            chat.folder = path;
        }
        screen.set(now);
        screen.with(|view, ctx| {
            let editor = view.editor.clone();
            ctx.update_view(&editor, |editor, ectx| {
                editor.insert_char('@', ectx);
                for typed in "zeb".chars() {
                    editor.insert_char(typed, ectx);
                }
            });
            view.focus(ctx);
        });
        for _ in 0..500 {
            let listed = screen.read(|view, app| {
                view.editor.read(app, |editor, _| {
                    editor
                        .chat_mention_menu()
                        .is_some_and(|(_, _, rows, _, _)| {
                            rows.first().is_some_and(|row| row.label.contains("zebra"))
                        })
                })
            });
            if listed {
                break;
            }
            Timer::after(Duration::from_millis(10)).await;
        }
        screen.press("enter");
        assert_eq!(screen.sent(), vec![], "Enter picks while the list is open");
        let attached = screen.read(|view, _| view.attachments.paths());
        assert_eq!(attached.len(), 1, "{attached:?}");
        assert!(attached[0].ends_with("zebra-notes.md"), "{attached:?}");
        drop(folder);
    });
}

#[test]
fn text_put_in_by_code_wraps_without_waiting_for_a_key() {
    run(|mut screen| async move {
        screen.type_text(&"a long line of words ".repeat(20));
        let width = |screen: &mut Screen| {
            screen.read(|view, app| view.editor.read(app, |editor, _| editor.layout_width.get()))
        };
        for _ in 0..200 {
            screen.draw();
            if width(&mut screen) < 760.0 {
                break;
            }
            Timer::after(Duration::from_millis(10)).await;
        }
        let wrapped_at = width(&mut screen);
        assert!(wrapped_at < 760.0, "still unwrapped: {wrapped_at}");
    });
}

#[test]
fn the_effort_is_picked_from_the_keyboard_beside_the_models() {
    run(|mut screen| async move {
        screen.set(state(false, false));
        screen.act(ComposerAction::ToggleMenu(Menu::Agent));
        screen.press("tab");
        screen.press("right");
        assert_eq!(screen.heard(), vec![ComposerEvent::Effort("high".into())]);
        screen.press("tab");
        assert!(screen.read(|view, app| view.filter_editor.as_ref(app).is_focused(app)));
        screen.press(if cfg!(target_os = "macos") {
            "cmd-2"
        } else {
            "ctrl-2"
        });
        assert_eq!(screen.heard(), vec![ComposerEvent::Model("opus".into())]);
        assert!(screen.read(|view, _| view.menu.is_some()), "it stays, for the effort");
        screen.press("escape");
        assert!(screen.read(|view, _| view.menu.is_none()));
    });
}

#[test]
fn searching_for_another_agent_finds_it() {
    run(|mut screen| async move {
        screen.set(ComposerState {
            chat: None,
            agents: vec![choice("claude"), choice("codex")],
            ..state(false, false)
        });
        screen.act(ComposerAction::ToggleMenu(Menu::Agent));
        screen.with(|view, ctx| {
            let filter = view.filter_editor.clone();
            ctx.update_view(&filter, |editor, ectx| {
                editor.insert_text_at_cursor("cod", ectx)
            });
        });
        screen.press("enter");
        assert_eq!(
            screen.heard(),
            vec![ComposerEvent::Agent("codex".into())]
        );
    });
}

fn issue() -> crate::workspace::project_links::PromptLink {
    serde_json::from_value(serde_json::json!({
        "kind": "PullRequest",
        "identifier": "#12",
        "title": "Fix the login loop",
        "url": "https://example.com/pull/12",
        "body": "It reloads forever.",
    }))
    .unwrap()
}

#[test]
fn plus_opens_what_can_go_with_the_message() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("notes.md"), "x").unwrap();
    let path = folder.path().to_path_buf();
    run(|mut screen| async move {
        let rows = |screen: &mut Screen| {
            screen.read(|view, app| {
                view.editor.read(app, |editor, _| {
                    editor.chat_mention_menu().map(|(_, _, rows, _, _)| {
                        rows.iter().map(|row| row.payload.clone()).collect::<Vec<_>>()
                    })
                })
            })
        };
        let mut now = state(false, false);
        if let Some(chat) = &mut now.chat {
            chat.folder = path;
        }
        screen.set(now);
        screen.act(ComposerAction::OpenAdd);
        for _ in 0..500 {
            if rows(&mut screen).is_some_and(|rows| !rows.is_empty()) {
                break;
            }
            Timer::after(Duration::from_millis(10)).await;
        }
        let listed = rows(&mut screen).unwrap();
        assert_eq!(listed[0], "attach");
        assert!(listed.contains(&"connect".to_string()), "{listed:?}");
        let text = |screen: &mut Screen| {
            screen.read(|view, app| view.editor.read(app, |editor, _| editor.get_text().to_string()))
        };
        assert_eq!(text(&mut screen), "", "the button types nothing");
        screen.act(ComposerAction::OpenAdd);
        assert_eq!(rows(&mut screen), None, "a second press closes it");

        // After a word: what is typed next searches, and leaves with the pick.
        screen.with(|view, ctx| {
            let editor = view.editor.clone();
            ctx.update_view(&editor, |editor, ectx| {
                editor.set_text("see", ectx);
                editor.toggle_mention_menu(ectx);
                assert_eq!(editor.get_text(), "see");
                for typed in "note".chars() {
                    editor.insert_char(typed, ectx);
                }
                assert_eq!(editor.chat_mention_menu().unwrap().1, "note");
            });
            view.focus(ctx);
        });
        for _ in 0..500 {
            let found = screen.read(|view, app| {
                view.editor.read(app, |editor, _| {
                    editor.chat_mention_menu().is_some_and(|(_, _, rows, _, _)| {
                        rows.first().is_some_and(|row| row.label.contains("notes"))
                    })
                })
            });
            if found {
                break;
            }
            Timer::after(Duration::from_millis(10)).await;
        }
        screen.press("enter");
        assert_eq!(text(&mut screen), "see");
        assert_eq!(screen.read(|view, _| view.attachments.paths()).len(), 1);

        // Deleting past where it opened, or a space, closes it.
        screen.with(|view, ctx| {
            let editor = view.editor.clone();
            ctx.update_view(&editor, |editor, ectx| {
                editor.toggle_mention_menu(ectx);
                editor.insert_char(' ', ectx);
                assert!(!editor.mention_active());
                editor.toggle_mention_menu(ectx);
                editor.insert_char('@', ectx);
                assert_eq!(editor.chat_mention_menu().unwrap().1, "", "typing @ still works");
                editor.close_mention(ectx);
                assert_eq!(editor.get_text(), "see @");
            });
        });
        drop(folder);
    });
}

#[test]
fn linked_work_goes_with_the_message_and_its_draft() {
    run(|mut screen| async move {
        let payload = serde_json::to_string(&issue()).unwrap();
        let kind = crate::console::mention_popup::MentionKind::Link;
        for _ in 0..2 {
            let payload = payload.clone();
            screen.with(|view, ctx| view.on_mention_pick(kind, &payload, ctx));
        }
        assert_eq!(screen.read(|view, _| view.links.clone()), vec![issue()]);
        let draft = screen.with(|view, ctx| view.take_draft(ctx));
        assert!(!draft.is_empty());
        assert!(screen.read(|view, _| view.links.is_empty()));
        screen.with(|view, ctx| view.restore_draft(draft, ctx));
        screen.press("enter");
        let sent = screen.sent();
        assert_eq!(sent.len(), 1);
        assert!(sent[0].0.contains("https://example.com/pull/12"));
        assert!(sent[0].0.contains("It reloads forever."));
        assert!(screen.read(|view, _| view.links.is_empty()), "gone once sent");

        screen.with(|view, ctx| view.on_mention_pick(kind, &payload, ctx));
        screen.act(ComposerAction::RemoveLink(0));
        screen.press("enter");
        assert_eq!(screen.sent(), vec![]);
    });
}

fn slash_state() -> ComposerState {
    let mut now = state(false, false);
    now.sent = vec!["hi".into()];
    now.commands = vec![
        dragent_host::chat::AgentCommand {
            name: "reviewer".into(),
            about: "Reviews code".into(),
            hint: None,
            skill: true,
        },
        dragent_host::chat::AgentCommand {
            name: "tidy".into(),
            about: "Tidy up".into(),
            hint: Some("<file>".into()),
            skill: false,
        },
    ];
    now
}

fn slash_rows(screen: &mut Screen) -> Option<Vec<String>> {
    screen.read(|view, app| {
        view.slash_open(app).map(|(_, rows, _)| rows.iter().map(|row| row.name.clone()).collect())
    })
}

#[test]
fn slash_opens_filters_and_picks_a_skill() {
    run(|mut screen| async move {
        screen.set(slash_state());
        screen.type_text("/");
        let rows = slash_rows(&mut screen).expect("the menu is open");
        assert_eq!(rows.first().unwrap(), "plan", "Dragent's commands first");
        assert!(rows.contains(&"reviewer".to_string()));
        screen.type_text("rev");
        assert_eq!(slash_rows(&mut screen), Some(vec!["reviewer".to_string()]));
        screen.press("down");
        screen.press("enter");
        assert_eq!(screen.sent(), vec![("/reviewer".to_string(), false, Vec::new())]);
        assert_eq!(screen.text(), "");
    });
}

#[test]
fn slash_escape_closes_and_keeps_the_text() {
    run(|mut screen| async move {
        screen.set(slash_state());
        screen.type_text("/cl");
        assert!(slash_rows(&mut screen).is_some());
        screen.press("escape");
        assert_eq!(slash_rows(&mut screen), None);
        assert_eq!(screen.text(), "/cl");
        screen.press("enter");
        assert_eq!(screen.sent(), vec![("/cl".to_string(), false, Vec::new())], "sent as a message");
    });
}

#[test]
fn a_typed_path_is_not_eaten_by_the_menu() {
    run(|mut screen| async move {
        screen.set(slash_state());
        screen.type_text("/usr/bin");
        assert_eq!(slash_rows(&mut screen), None);
        screen.press("enter");
        assert_eq!(screen.sent(), vec![("/usr/bin".to_string(), false, Vec::new())]);
    });
}

#[test]
fn a_dragent_command_runs_when_it_is_sent() {
    run(|mut screen| async move {
        screen.set(slash_state());
        screen.type_text("/copy");
        screen.press("enter");
        assert_eq!(screen.heard(), vec![ComposerEvent::Command(super::Command::Copy)]);
        assert_eq!(screen.text(), "", "the box is cleared");
    });
}

#[test]
fn a_command_needing_words_is_left_in_the_box() {
    run(|mut screen| async move {
        screen.set(slash_state());
        screen.type_text("/find");
        screen.press("enter");
        assert_eq!(screen.text(), "/find ");
        assert_eq!(screen.sent(), vec![]);
        screen.type_text("the loop");
        screen.press("enter");
        assert_eq!(
            screen.heard(),
            vec![ComposerEvent::Command(super::Command::Find("the loop".into()))]
        );
    });
}

#[test]
fn model_with_words_picks_and_without_opens_the_menu() {
    run(|mut screen| async move {
        screen.set(slash_state());
        screen.type_text("/model opus");
        screen.press("enter");
        assert_eq!(
            screen.heard(),
            vec![ComposerEvent::Command(super::Command::Model("opus".into()))]
        );
        screen.type_text("/model");
        screen.press("enter");
        assert!(screen.read(|view, _| view.menu.is_some()), "the agent menu opened");
        assert_eq!(screen.text(), "");
    });
}

#[test]
fn a_signed_out_agent_opens_its_sign_in_and_is_not_picked() {
    run(|mut screen| async move {
        screen.set(ComposerState {
            chat: None,
            agents: vec![choice("claude"), choice("codex")],
            installed_agents: Some(vec!["claude".into(), "codex".into()]),
            signed_out_agents: vec!["codex".into()],
            ..state(false, false)
        });
        screen.act(ComposerAction::ToggleMenu(Menu::Agent));
        screen.act(ComposerAction::Pick(Pick::Agent("codex".into())));
        assert_eq!(screen.heard(), vec![ComposerEvent::SignInAgent("codex".into())]);
        assert!(screen.read(|view, _| view.state.agent == "claude" && view.menu.is_none()));
    });
}

mod aside;
mod extras;
