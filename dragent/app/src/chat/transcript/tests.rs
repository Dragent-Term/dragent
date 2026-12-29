//! The transcript through the real element and list, with plain boxes for rows.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use warpui::color::ColorU;
use warpui::elements::{ConstrainedBox, Element, Rect};
use warpui::geometry::vector::vec2f;
use warpui::platform::WindowStyle;
use warpui::{
    App, AppContext, Entity, Presenter, TypedActionView, View, WindowId, WindowInvalidation,
};
use warpui_core::EntityId;

use super::*;
use crate::chat::layout::{layout, Entry, Step, StepKind};

const WIDTH: f32 = 600.0;
const HEIGHT: f32 = 400.0;

/// Draws a box as tall as its text has lines, and remembers what it drew.
#[derive(Default)]
struct Boxes {
    drawn: RefCell<Vec<String>>,
    /// The text of each reply row as last drawn.
    text: RefCell<HashMap<String, String>>,
}

impl RowDrawer<()> for Boxes {
    fn draw(&self, row: &Row<'_, ()>, _: &AppContext) -> Box<dyn Element> {
        self.drawn.borrow_mut().push(row.key.to_string());
        let height = match &row.part {
            Some(part) => {
                self.text
                    .borrow_mut()
                    .insert(row.key.to_string(), part.piece.text.to_string());
                20.0 * part.piece.text.lines().count().max(1) as f32
            }
            None => 30.0,
        };
        ConstrainedBox::new(Rect::new().finish())
            .with_height(height)
            .with_width(100.0)
            .finish()
    }

    fn stamp(&self, _: &Row<'_, ()>, _: &AppContext) -> Option<u64> {
        Some(0)
    }
}

struct Screen(Transcript<()>);

impl Entity for Screen {
    type Event = ();
}

impl View for Screen {
    fn ui_name() -> &'static str {
        "chat::transcript::tests::Screen"
    }

    fn render(&self, _: &AppContext) -> Box<dyn Element> {
        let clear = ColorU::new(0, 0, 0, 0);
        self.0.element(
            ScrollbarColors {
                thumb: clear,
                active_thumb: clear,
                track: clear,
            },
            None,
        )
    }
}

impl TypedActionView for Screen {
    type Action = ();
}

struct Harness {
    transcript: Transcript<()>,
    boxes: Rc<Boxes>,
    clock: Rc<Cell<Duration>>,
    window: WindowId,
    root: EntityId,
}

impl Harness {
    fn new(app: &mut App) -> Self {
        let boxes = Rc::new(Boxes::default());
        let clock = Rc::new(Cell::new(Duration::ZERO));
        let time = clock.clone();
        let transcript = Transcript::with_clock(boxes.clone(), Rc::new(move || time.get()));
        let screen = transcript.clone();
        let (window, _) = app.add_window(WindowStyle::NotStealFocus, |_| Screen(screen));
        let root = app.root_view_id(window).unwrap();
        Self {
            transcript,
            boxes,
            clock,
            window,
            root,
        }
    }

    /// One frame: 16 ms on, laid out and painted. Returns the rows drawn anew.
    fn frame(&self, app: &mut App) -> usize {
        self.clock.set(self.clock.get() + FRAME);
        self.boxes.drawn.borrow_mut().clear();
        let (window, root) = (self.window, self.root);
        app.update(move |ctx| {
            let mut presenter = Presenter::new(window);
            presenter.invalidate(
                WindowInvalidation {
                    updated: HashSet::from([root]),
                    ..Default::default()
                },
                ctx,
            );
            presenter.build_scene(vec2f(WIDTH, HEIGHT), 1.0, None, ctx);
        });
        self.boxes.drawn.borrow().len()
    }

    fn scroll(&self, towards_newest: f32) {
        self.transcript
            .inner
            .scroll
            .borrow_mut()
            .scrolled(towards_newest);
    }

    fn shown(&self) -> Vec<String> {
        self.transcript
            .inner
            .scroll
            .borrow()
            .shown_keys()
            .map(|k| k.to_string())
            .collect()
    }
}

fn you(id: usize) -> Entry<()> {
    Entry::You {
        id: id.to_string(),
        text: format!("question {id}"),
        at: None,
        note: None,
    }
}

fn reply(id: &str, text: &str, streaming: bool) -> Entry<()> {
    Entry::Reply {
        id: id.into(),
        text: text.into(),
        at: None,
        streaming,
    }
}

fn lines(entries: &[Entry<()>], working: bool) -> Vec<Line<()>> {
    layout(entries, working, false)
}

/// Turns of one question and one two-block answer.
fn history(turns: usize) -> Vec<Entry<()>> {
    (0..turns)
        .flat_map(|i| {
            [
                you(i),
                reply(
                    &format!("a{i}"),
                    "One paragraph.\n\nAnother\nof two lines.",
                    false,
                ),
            ]
        })
        .collect()
}

#[test]
fn a_reply_is_a_row_for_each_block_and_only_rows_near_the_view_are_drawn() {
    App::test((), |mut app| async move {
        let screen = Harness::new(&mut app);
        screen.transcript.load(lines(&history(1_250), false));
        assert_eq!(screen.transcript.inner.rows.borrow().len(), 5_000);
        let first = screen.frame(&mut app);
        assert!((1..120).contains(&first), "drew {first} of 5000 rows");
        assert!(
            screen.shown().contains(&"reply:a1249#1".to_string()),
            "{:?}",
            screen.shown()
        );
        screen.frame(&mut app);
        // Finished rows are kept, not drawn again.
        assert!(screen.frame(&mut app) < first);

        let mut most = 0;
        for _ in 0..300 {
            screen.scroll(-700.0);
            most = most.max(screen.frame(&mut app));
        }
        assert!(
            screen.shown().contains(&"you:0".to_string()),
            "{:?}",
            screen.shown()
        );
        assert!(most < 120, "{most} rows drawn in one scroll step");
    });
}

#[test]
fn a_very_long_reply_streaming_costs_the_same_at_its_end_as_at_its_start() {
    App::test((), |mut app| async move {
        let screen = Harness::new(&mut app);
        let section = "A paragraph of a dozen words that says nothing much at all here.\n\n\
            ```rust\nlet value = compute(input);\n```\n\n";
        let words = section.split_whitespace().count();
        let sections = 20_000 / words + 1;
        let entries = |text: &str| [you(0), reply("a", text, true)];
        screen.transcript.load(lines(&entries(""), true));
        let mut text = String::new();
        let mut most_drawn = 0;
        for chunk in 0..sections / 4 {
            text.push_str(&section.repeat(4));
            screen.transcript.update(lines(&entries(&text), true));
            // Let the pace catch up, as it must within the lag.
            screen
                .clock
                .set(screen.clock.get() + Duration::from_millis(340));
            let drawn = screen.frame(&mut app);
            if chunk > 2 {
                most_drawn = most_drawn.max(drawn);
            }
        }
        assert!(text.split_whitespace().count() >= 19_000);
        assert!(most_drawn < 120, "{most_drawn} rows drawn for one update");
        let rows = screen.transcript.inner.rows.borrow();
        assert!(
            rows.len() > 2 * sections - 10,
            "one row per block: {}",
            rows.len()
        );
        assert!(
            rows.scanned() <= 2 * text.len() as u64,
            "{} for {}",
            rows.scanned(),
            text.len()
        );
    });
}

#[test]
fn a_streaming_reply_is_revealed_by_the_frames_alone_and_then_rests() {
    App::test((), |mut app| async move {
        let screen = Harness::new(&mut app);
        screen.transcript.load(lines(&[you(0)], true));
        let text = "word ".repeat(60);
        screen
            .transcript
            .update(lines(&[you(0), reply("a", &text, true)], true));
        let shown = |screen: &Harness| screen.boxes.text.borrow()["reply:a"].len();
        screen.frame(&mut app);
        let first = shown(&screen);
        assert!(first > 0 && first < text.len());
        // Past the lag and then the fade.
        for _ in 0..45 {
            screen.frame(&mut app);
        }
        assert_eq!(shown(&screen), text.len());
        assert!(!screen
            .transcript
            .inner
            .rows
            .borrow()
            .moving(screen.clock.get()));
    });
}

#[test]
fn what_you_read_stays_put_while_the_reply_streams_and_a_jump_is_offered() {
    App::test((), |mut app| async move {
        let screen = Harness::new(&mut app);
        let mut entries = history(20);
        entries.push(you(100));
        screen.transcript.load(lines(&entries, true));
        screen.frame(&mut app);
        screen.scroll(-600.0);
        screen.frame(&mut app);
        let place = screen.transcript.save_place();
        let shown = screen.shown();
        assert!(!screen.transcript.following() && !screen.transcript.new_below());

        entries.push(reply("new", "", true));
        let mut text = String::new();
        for i in 0..40 {
            text.push_str(&format!("Paragraph {i} of the new reply.\n\n"));
            *entries.last_mut().unwrap() = reply("new", &text, true);
            screen.transcript.update(lines(&entries, true));
            screen.frame(&mut app);
            assert_eq!(screen.transcript.save_place(), place, "update {i}");
        }
        assert_eq!(screen.shown(), shown);
        assert!(screen.transcript.new_below());

        screen.transcript.jump_to_end();
        screen.frame(&mut app);
        assert!(screen.transcript.following() && !screen.transcript.new_below());
        assert!(screen
            .shown()
            .iter()
            .any(|key| key.starts_with("reply:new#")));
    });
}

#[test]
fn a_toggled_group_or_step_is_found_by_the_key_its_click_sends() {
    App::test((), |mut app| async move {
        let screen = Harness::new(&mut app);
        let step = |id: &str| Entry::Step {
            step: Step {
                id: id.into(),
                kind: StepKind::Read,
                verb: None,
                file: None,
                label: id.into(),
                mono: false,
                detail: None,
                added: None,
                removed: None,
                running: false,
                failed: false,
                started_at: None,
            },
            at: None,
        };
        let entries = [
            you(0),
            step("s1"),
            step("s2"),
            reply("a", "done", false),
            step("s3"),
        ];
        screen.transcript.load(lines(&entries, false));
        let rows = screen.transcript.inner.rows.borrow();
        let row = |key: &str| rows.row_for_toggle(key).map(|k| k.to_string());
        assert_eq!(row("chat-run:run:s1").as_deref(), Some("run:s1"));
        assert_eq!(row("chat-step:s2").as_deref(), Some("run:s1"));
        assert_eq!(row("chat-step:s3").as_deref(), Some("step:s3"));
        assert_eq!(row("chat-step:none"), None);
    });
}
