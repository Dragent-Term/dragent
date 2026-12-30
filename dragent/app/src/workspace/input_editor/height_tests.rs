//! An input is as tall when it is typed in as when it isn't.

use std::collections::HashSet;
use std::path::Path;

use warpui::elements::{ChildView, ConstrainedBox, Container, CrossAxisAlignment, Element, Fill, Flex, MainAxisSize, ParentElement};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::Vector2F;
use warpui::{AppContext, Entity, View, ViewHandle};
use warpui_core::platform::WindowStyle;
use warpui_core::{App, Presenter, TypedActionView, WindowInvalidation};

use super::*;
use crate::theme::Theme;

const CARET: ColorU = ColorU { r: 1, g: 2, b: 3, a: 255 };
const BOX: ColorU = ColorU { r: 4, g: 5, b: 6, a: 255 };

/// A box around the input, as tall as the input makes it.
struct Harness {
    editor: ViewHandle<InputEditor>,
}

impl Entity for Harness {
    type Event = ();
}

impl View for Harness {
    fn ui_name() -> &'static str {
        "InputHeightHarness"
    }

    fn render(&self, _: &AppContext) -> Box<dyn Element> {
        let field = Container::new(ChildView::new(&self.editor).finish()).with_background_color(BOX).finish();
        Flex::column()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_child(ConstrainedBox::new(field).with_width(300.0).finish())
            .finish()
    }
}

impl TypedActionView for Harness {
    type Action = ();
}

/// The box's height, the caret's top and height when it shows, and the
/// height of a line.
fn measured(mode: InputMode, text: &'static str, focused: bool, file: bool) -> (f32, Option<(f32, f32)>, f32) {
    let out = std::rc::Rc::new(std::cell::Cell::new((0.0, None, 0.0)));
    let into = out.clone();
    App::test((), |mut app| async move {
        let app = &mut app;
        let (window_id, harness) = app.add_window(WindowStyle::NotStealFocus, |ctx| {
            let editor = ctx.add_typed_action_view(|ec| {
                InputEditor::new("Search", FamilyId(0), 13.0, ColorU::white(), ColorU::white(), CARET, Theme::dark(), mode, ec.focus_handle())
            });
            Harness { editor }
        });
        let editor = harness.read(app, |h, _| h.editor.clone());
        editor.update(app, |e, ctx| {
            if file {
                e.set_document_path(Some(Path::new("a.rs")), ctx);
            }
            e.set_text(text, ctx);
            e.cursor_visible.set(true);
        });
        if focused {
            harness.update(app, |_, ctx| ctx.focus(&editor));
        }
        let line = editor.read(app, |e, _| e.line_height());
        let mut presenter = Presenter::new(window_id);
        let invalidation = WindowInvalidation {
            updated: HashSet::from([app.root_view_id(window_id).unwrap(), editor.id()]),
            ..Default::default()
        };
        let scene = app.update(move |ctx| {
            presenter.invalidate(invalidation, ctx);
            presenter.build_scene(Vector2F::new(400.0, 300.0), 1.0, None, ctx)
        });
        // The terminal's block caret lets its letter show through.
        let bounds = |wanted: ColorU| {
            let mut rects = scene.layers().flat_map(|layer| layer.rects.iter());
            rects.find(|rect| matches!(rect.background, Fill::Solid(c) if (c.r, c.g, c.b) == (wanted.r, wanted.g, wanted.b))).map(|rect| rect.bounds)
        };
        let field = bounds(BOX).unwrap();
        let caret = bounds(CARET).map(|caret| (caret.min_y() - field.min_y(), caret.height()));
        into.set((field.height(), caret, line));
    });
    out.get()
}

/// Typing in an input, or only clicking into it, never makes it taller, and
/// its caret is centred on the letters beside it, a touch taller than them.
#[test]
fn an_input_keeps_its_height_and_its_caret_fits_the_text() {
    // The mock font, in units of 2048 to the em.
    let em = |units: f32| 13.0 * units / 2048.0;
    let (ascent, descent, cap) = (em(1901.0), em(483.0), em(1490.0));
    let modes = [InputMode::Search, InputMode::TerminalCommand, InputMode::MultiLine { key: "h".into(), max_height: 88 }];
    for (n, mode) in modes.into_iter().enumerate() {
        let seen = [("", false), ("", true), ("typed", false), ("typed", true)]
            .map(|(text, focused)| measured(mode.clone(), text, focused, false));
        let (height, _, line) = seen[0];
        assert!(seen.iter().all(|(other, ..)| (other - height).abs() < 0.01), "input {n}: {seen:?}");
        for (_, caret, _) in [seen[1], seen[3]] {
            let (top, tall) = caret.unwrap_or_else(|| panic!("input {n}: no caret: {seen:?}"));
            assert!(tall > cap && tall < line, "input {n}: caret {tall}, letters {cap}, line {line}");
            let letters_middle = (line - ascent - descent) / 2.0 + ascent - cap / 2.0;
            assert!((top + tall / 2.0 - letters_middle).abs() < 0.6, "input {n}: {seen:?}, letters' middle {letters_middle}");
        }
    }
}

/// The code editor's caret alone reaches from edge to edge of its line.
#[test]
fn a_files_caret_fills_its_line() {
    let mode = InputMode::MultiLine { key: "h".into(), max_height: 88 };
    let (_, caret, line) = measured(mode, "typed", true, true);
    assert_eq!(caret.map(|(_, tall)| tall), Some(line));
    assert!(line > 15.0);
}
