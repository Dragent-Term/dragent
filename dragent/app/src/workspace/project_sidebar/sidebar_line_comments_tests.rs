//! Commenting on a file open in the editor, with the mouse, as drawn.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use warpui::elements::{ConstrainedBox, Element};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::platform::WindowStyle;
use warpui::presenter::DispatchedActionKind;
use warpui::{
    App, AppContext, Entity, Presenter, TypedActionView, UpdateModel, View, ViewHandle, WindowId,
};
use warpui_core::Event;

use crate::theme::Theme;
use crate::workspace::project_documents::ReadOnlyDocument;
use crate::workspace::project_sidebar::{ProjectSidebarModel, ProjectSidebarView};
use crate::workspace::InputEditor;

struct Host(ViewHandle<ProjectSidebarView>);

impl Entity for Host {
    type Event = ();
}

impl View for Host {
    fn ui_name() -> &'static str {
        "LineCommentHost"
    }
    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let font = FamilyId(0);
        let view = self.0.as_ref(app);
        ConstrainedBox::new(view.render_document_workspace(app, &Theme::dark(), font, font))
            .with_width(800.0)
            .with_height(600.0)
            .finish()
    }
}

impl TypedActionView for Host {
    type Action = ();
}

struct Screen {
    app: App,
    window: WindowId,
    host: ViewHandle<Host>,
    view: ViewHandle<ProjectSidebarView>,
    presenter: Rc<RefCell<Presenter>>,
}

impl Screen {
    fn open(mut app: App, path: &str, text: &str) -> Self {
        let (window, host) = app.add_window(WindowStyle::NotStealFocus, |ctx| {
            let model = ctx.add_model(|_| ProjectSidebarModel::new());
            let id = ctx.view_id();
            let font = FamilyId(0);
            Host(ctx.add_typed_action_view(|ctx| {
                ProjectSidebarView::new(model, id, Theme::dark(), font, font, Default::default(), ctx)
            }))
        });
        let view = host.read(&app, |host, _| host.0.clone());
        let presenter = app.presenter(window).unwrap();
        let mut screen = Screen { app, window, host, view, presenter };
        screen.show(path, text);
        screen
    }

    fn show(&mut self, path: &str, text: &str) {
        let (path, text) = (PathBuf::from(path), text.to_string());
        self.view.update(&mut self.app, |view, ctx| {
            ctx.update_model(&view.model.clone(), |model, ctx| {
                model.begin_document_load("/repo".into(), ctx);
                let document = ReadOnlyDocument {
                    relative_path: path,
                    text: text.clone(),
                    visual_path: None,
                    error: None,
                    fingerprint: None,
                };
                model.set_preview(document, ctx);
            });
            view.set_document_editor_text(&text, ctx);
        });
        self.draw();
        self.draw();
    }

    fn draw(&mut self) {
        let presenter = self.presenter.clone();
        let updated = self.view.read(&self.app, |view, _| {
            [self.host.id(), view.document_editor.id(), view.diff_comment_editor.id()]
        });
        self.app.update(|ctx| {
            let mut presenter = presenter.borrow_mut();
            let invalidation = warpui::WindowInvalidation {
                updated: updated.into_iter().collect(),
                ..Default::default()
            };
            presenter.invalidate(invalidation, ctx);
            presenter.build_scene(vec2f(800.0, 600.0), 1.0, None, ctx);
        });
    }

    fn send(&mut self, event: Event) {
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

    /// The middle of line `line`, `x` into the editor.
    fn at(&self, line: usize, x: f32) -> Vector2F {
        let editor = self.editor();
        self.app.read(|ctx| {
            let id = editor.as_ref(ctx).viewport_position_id();
            let bounds = ctx.element_position_by_id_at_last_frame(self.window, &id).expect("the editor is drawn");
            let height = editor.as_ref(ctx).line_height();
            let scrolled = editor.as_ref(ctx).scroll_state.scroll_start().as_f32().max(0.0);
            bounds.origin() + vec2f(x, (line as f32 - 0.5) * height - scrolled)
        })
    }

    fn editor(&self) -> ViewHandle<InputEditor> {
        self.view.read(&self.app, |view, _| view.document_editor.clone())
    }

    /// The + of a line, across the gutter.
    fn plus(&self) -> f32 {
        let editor = self.editor();
        let lane = editor.read(&self.app, |editor, _| editor.comment_mark_lane());
        (lane.start + lane.end) / 2.0
    }

    /// Press the + of `from`, drag to `to` and let go.
    fn comment(&mut self, from: usize, to: usize) {
        let x = self.plus();
        let (from, to) = (self.at(from, x), self.at(to, x + 90.0));
        let modifiers = Default::default();
        self.send(Event::MouseMoved { position: from, cmd: false, shift: false, is_synthetic: false });
        self.send(Event::LeftMouseDown { position: from, modifiers, click_count: 1, is_first_mouse: false });
        self.send(Event::LeftMouseDragged { position: to, modifiers: Default::default() });
        self.send(Event::LeftMouseUp { position: to, modifiers: Default::default() });
    }

    /// The lines and the code of the open comment.
    fn open_comment(&self) -> Option<(usize, usize, String)> {
        self.view.read(&self.app, |view, _| {
            let comment = view.diff_comment.as_ref()?;
            assert!(comment.anchor.target.is_none());
            Some((comment.anchor.start, comment.anchor.end, comment.code.clone()))
        })
    }

    fn marked(&self) -> Option<(usize, usize)> {
        self.editor().read(&self.app, |editor, _| editor.commented_lines())
    }

    fn write(&mut self, words: &str) {
        self.view.update(&mut self.app, |view, ctx| {
            let field = view.diff_comment_editor.clone();
            field.update(ctx, |field, ctx| field.insert_text_at_cursor(words, ctx));
        });
        self.draw();
    }

    fn written(&self) -> String {
        self.view.read(&self.app, |view, _| view.diff_comment.as_ref().unwrap().text.clone())
    }

    fn press(&mut self, key: &str) {
        self.send(Event::KeyDown {
            keystroke: warpui_core::keymap::Keystroke::parse(key).unwrap(),
            chars: String::new(),
            details: Default::default(),
            is_composing: false,
        });
    }
}

fn numbered(count: usize) -> String {
    (1..=count).map(|n| format!("line {n}\n")).collect()
}

#[test]
fn the_plus_comments_on_the_lines_dragged_over() {
    App::test((), |app| async move {
        let mut screen = Screen::open(app, "src/a.rs", &numbered(12));
        assert_eq!(screen.open_comment(), None);
        screen.comment(3, 5);
        let lines = "line 3\nline 4\nline 5".to_string();
        assert_eq!(screen.open_comment(), Some((3, 5, lines)));
        assert_eq!(screen.marked(), Some((3, 5)));

        // Other lines after all, dragged upwards: the words stay.
        screen.write("Rename these");
        screen.comment(2, 1);
        assert_eq!(screen.open_comment(), Some((1, 2, "line 1\nline 2".into())));
        assert_eq!(screen.written(), "Rename these");

        screen.press("escape");
        assert_eq!((screen.open_comment(), screen.marked()), (None, None));
    });
}

#[test]
fn a_press_beside_the_plus_is_no_comment() {
    App::test((), |app| async move {
        let mut screen = Screen::open(app, "src/a.rs", &numbered(12));
        let gutter = screen.editor().read(&screen.app, |editor, _| editor.source_gutter_width());
        // A breakpoint, folding, and the text itself.
        for x in [2.0, gutter - 3.0, gutter + 30.0] {
            let position = screen.at(4, x);
            let modifiers = Default::default();
            screen.send(Event::LeftMouseDown { position, modifiers, click_count: 1, is_first_mouse: false });
            screen.send(Event::LeftMouseUp { position, modifiers: Default::default() });
            assert_eq!((screen.open_comment(), screen.marked()), (None, None), "at {x}");
        }
    });
}

#[test]
fn the_card_stays_with_its_file() {
    App::test((), |app| async move {
        let mut screen = Screen::open(app, "src/a.rs", &numbered(12));
        screen.comment(3, 3);
        screen.write("Later");
        screen.show("src/b.rs", &numbered(12));
        assert_eq!(screen.marked(), None, "another file has no such lines");
        screen.show("src/a.rs", &numbered(12));
        assert_eq!(screen.marked(), Some((3, 3)));
        assert_eq!(screen.written(), "Later");
    });
}

#[test]
fn the_card_never_covers_the_lines_it_is_about() {
    App::test((), |app| async move {
        // The last lines of a long file, scrolled to its end.
        let mut screen = Screen::open(app, "src/a.rs", &numbered(200));
        let editor = screen.editor();
        editor.update(&mut screen.app, |editor, _| {
            use warpui_core::units::IntoPixels;
            let end = 201.0 * editor.line_height() - editor.available_height.get();
            assert!(end > 1_000.0);
            editor.scroll_state.scroll_to(end.into_pixels());
        });
        screen.draw();
        screen.draw();
        screen.comment(199, 200);
        assert!(screen.open_comment().is_some());
        screen.draw();
        let (first, last) = (screen.at(199, 0.0).y(), screen.at(200, 0.0).y());
        let (anchor, card) = screen.view.read(&screen.app, |view, app| {
            let id = view.document_editor.as_ref(app).comment_anchor_id();
            let anchor = app.element_position_by_id_at_last_frame(screen.window, &id).expect("the card has a place");
            (anchor.origin().y(), view.diff_comment.as_ref().unwrap().height())
        });
        assert!(anchor >= last || anchor + card <= first + 1.0, "{anchor}+{card} covers {first}..{last}");
    });
}

#[test]
fn the_editor_makes_room_as_the_card_grows() {
    App::test((), |app| async move {
        let mut screen = Screen::open(app, "src/a.rs", &numbered(12));
        screen.comment(3, 3);
        let room = |screen: &Screen| {
            screen.view.read(&screen.app, |view, app| {
                let card = view.diff_comment.as_ref().unwrap().height();
                (view.document_editor.as_ref(app).comment_card, card)
            })
        };
        let (before, card) = room(&screen);
        assert_eq!(before, card);
        screen.write("One\nTwo\nThree");
        let (after, card) = room(&screen);
        assert_eq!(after, card);
        assert!(after > before);
    });
}
