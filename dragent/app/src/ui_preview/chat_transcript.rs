//! A long conversation caught mid-reply, on a stopped clock.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use warpui::elements::{ConstrainedBox, Container, CrossAxisAlignment, Flex, ParentElement, Text};
use warpui::fonts::FamilyId;
use warpui::{AppContext, Element};

use crate::chat::layout::{layout, Entry, Line, Step, StepKind};
use crate::chat::transcript::{Row, RowDrawer, ScrollbarColors, Transcript};
use crate::chat::view::{self, ChatView};
use crate::theme::{text_size, Theme};

const WIDTH: f32 = 820.0;
const HEIGHT: f32 = 720.0;
const EDGE: f32 = 28.0;
const NOW_MS: i64 = 1_790_000_000_000;

struct Drawer {
    theme: Theme,
    ui: FamilyId,
    mono: FamilyId,
    hovers: RefCell<HashMap<String, warpui::elements::MouseStateHandle>>,
    shimmers:
        RefCell<HashMap<String, warpui_core::elements::shimmering_text::ShimmeringTextStateHandle>>,
    diagrams: RefCell<HashMap<String, crate::terminal::render::DiagramCanvasState>>,
    open: HashSet<String>,
}

impl Drawer {
    fn lines(&self, lines: &[Line<()>]) -> Box<dyn Element> {
        let context = crate::terminal::render::BlockRenderContext {
            entry_hint: None,
            link_hint: None,
            hovered_link: None,
            dir_hover: Default::default(),
            mouse_states: &self.hovers,
            shimmer_states: &self.shimmers,
            diagram_states: &self.diagrams,
            content_width_px: WIDTH - 2.0 * EDGE,
            theme: self.theme,
            mono: self.mono,
            dir_sort: Default::default(),
            dir_view: Default::default(),
            feedback_editor: None,
            question_editor: None,
            block_filter_editor: None,
            block_filter_match_index: 0,
            block_divider_enabled: true,
            copied_key: None,
            fixing: None,
        };
        let chat = ChatView {
            ctx: &context,
            theme: self.theme,
            ui: self.ui,
            mono: self.mono,
            now_ms: NOW_MS,
            open: &self.open,
            you_extras: None,
        };
        view::render(lines, &chat, &|_| warpui::elements::Empty::new().finish())
    }
}

impl RowDrawer<()> for Drawer {
    fn draw(&self, row: &Row<'_, ()>, _: &AppContext) -> Box<dyn Element> {
        let body = match (&row.part, row.line) {
            (
                Some(part),
                Line::Reply {
                    id,
                    last_reply,
                    at,
                    after_work,
                    ..
                },
            ) => {
                let source = part.piece.source();
                let shown = match part.arriving {
                    Some(arriving) => &part.piece.text[..arriving.at],
                    None => &source,
                };
                let block = self.lines(&[Line::Reply {
                    key: row.key.to_string(),
                    id: id.clone(),
                    text: shown.to_string(),
                    streaming: !part.settled,
                    last_reply: *last_reply && part.last,
                    at: *at,
                    after_work: *after_work && part.first,
                }]);
                if part.arriving.is_none() {
                    block
                } else {
                    Flex::column()
                        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                        .with_child(block)
                        .with_child(
                            Text::new("Drawing a table…", self.ui, text_size(12.0))
                                .with_color(self.theme.sub_text())
                                .finish(),
                        )
                        .finish()
                }
            }
            _ => self.lines(std::slice::from_ref(row.line)),
        };
        Container::new(body)
            .with_padding_left(EDGE)
            .with_padding_right(EDGE)
            .finish()
    }
}

const ANSWER: &str = "The redirect ran before the payment was saved, so a slow write could send \
someone to the receipt with nothing behind it.\n\n## What changed\n\n\
- `payment.ts` now waits for the write before it navigates.\n\
- A declined card keeps you on checkout, with the message under the field.\n\
- The old helper in `redirect.ts` had no other callers, so it is gone.\n\n\
```ts\nconst order = await savePayment(form);\nif (order.status === \"declined\") {\n  \
return showDecline(order.reason);\n}\nredirectAfterPayment(order);\n```\n\n\
I ran the checkout tests twice, once with the write slowed to two seconds. Both passed, and the \
receipt page never loaded before the order existed.\n\n";

const CHECKS: &str =
    "I also walked the flow by hand. Submitting twice in a row no longer creates a \
second order, because the button stays disabled until the write settles.\n\n\
Going back from the receipt lands on an empty cart rather than a filled form, which is what the \
rest of the shop does.\n\n";

const TABLE: &str = "## How each case behaves now\n\n\
| Case | Before | After |\n|---|---|---|\n\
| Slow write | Empty receipt | Waits, then receipt |\n\
| Declined card | Receipt, then error | Stays on checkout |\n\
| Network drop | Blank page | Retry button |\n";

fn step(id: &str, kind: StepKind, verb: &str, file: Option<&str>, label: &str) -> Entry<()> {
    Entry::Step {
        step: Step {
            id: id.into(),
            kind,
            verb: Some(verb.into()),
            file: file.map(Into::into),
            label: label.into(),
            mono: kind == StepKind::Execute,
            detail: None,
            added: (kind == StepKind::Edit).then_some(12),
            removed: (kind == StepKind::Edit).then_some(4),
            running: false,
            failed: false,
            started_at: None,
        },
        at: Some(NOW_MS - 30_000),
    }
}

fn yours(id: &str, text: &str) -> Entry<()> {
    Entry::You {
        id: id.into(),
        text: text.into(),
        at: Some(NOW_MS - 40_000),
        note: None,
    }
}

fn history() -> Vec<Entry<()>> {
    let mut entries = Vec::new();
    for turn in 0..40 {
        entries.push(yours(
            &format!("q{turn}"),
            "Can you look at the next failing checkout test?",
        ));
        entries.push(step(
            &format!("s{turn}a"),
            StepKind::Read,
            "Read",
            Some("payment.ts"),
            "",
        ));
        entries.push(step(
            &format!("s{turn}b"),
            StepKind::Execute,
            "Ran",
            None,
            "pnpm test checkout",
        ));
        entries.push(Entry::Reply {
            id: format!("r{turn}"),
            text: "It was waiting on a mock that never resolved. Fixed, and the suite is green."
                .into(),
            at: Some(NOW_MS - 35_000),
            streaming: false,
        });
        entries.push(Entry::End {
            id: format!("e{turn}"),
            at: Some(NOW_MS - 34_000),
            duration_ms: Some(8_000),
        });
    }
    entries
}

/// The conversation as it stands `streamed` bytes into the newest reply.
fn build(drawer: Drawer, streamed: usize) -> Transcript<()> {
    let clock = Rc::new(Cell::new(Duration::from_secs(1)));
    let read = clock.clone();
    let transcript = Transcript::with_clock(Rc::new(drawer), Rc::new(move || read.get()));
    let mut entries = history();
    transcript.load(layout(&entries, false, false));

    entries.push(yours(
        "new",
        "Fix the checkout redirect, then tell me how each case behaves.",
    ));
    transcript.sent("you:new");
    entries.push(step(
        "n1",
        StepKind::Search,
        "Searched",
        None,
        "redirectAfterPayment",
    ));
    entries.push(step("n2", StepKind::Edit, "Edited", Some("payment.ts"), ""));

    let answer = format!("{ANSWER}{}{TABLE}", CHECKS.repeat(3));
    let streamed = streamed.min(answer.len());
    let mut sent = 0;
    while sent < streamed {
        sent = (sent + 90).min(streamed);
        while !answer.is_char_boundary(sent) {
            sent += 1;
        }
        clock.set(clock.get() + Duration::from_millis(50));
        let mut now = entries.clone();
        now.push(Entry::Reply {
            id: "answer".into(),
            text: answer[..sent].into(),
            at: Some(NOW_MS),
            streaming: true,
        });
        transcript.update(layout(&now, true, false));
        // A long stream has been quiet long enough to be all on screen.
        if sent == streamed && streamed == answer.len() {
            clock.set(clock.get() + Duration::from_millis(400));
            transcript.update(layout(&now, true, false));
        }
    }
    transcript
}

thread_local! {
    /// Kept between frames, as the chat tab keeps its own.
    static KEPT: RefCell<HashMap<(bool, usize), Transcript<()>>> = RefCell::default();
}

pub(super) fn render(
    ui: FamilyId,
    mono: FamilyId,
    dark: bool,
    streamed: usize,
) -> Box<dyn Element> {
    let theme = if dark {
        Theme::default()
    } else {
        Theme::light()
    };
    let transcript = KEPT.with(|kept| {
        kept.borrow_mut()
            .entry((dark, streamed))
            .or_insert_with(|| {
                let drawer = Drawer {
                    theme,
                    ui,
                    mono,
                    hovers: RefCell::default(),
                    shimmers: RefCell::default(),
                    diagrams: RefCell::default(),
                    open: HashSet::new(),
                };
                build(drawer, streamed)
            })
            .clone()
    });
    let element = transcript.element(
        ScrollbarColors {
            thumb: theme.sub_text(),
            active_thumb: theme.main_text(),
            track: warpui::color::ColorU::new(0, 0, 0, 0),
        },
        None,
    );
    let sized = ConstrainedBox::new(element)
        .with_width(WIDTH)
        .with_height(HEIGHT)
        .finish();
    Container::new(warpui::elements::Align::new(sized).top_center().finish())
        .with_background_color(theme.content_background())
        .finish()
}
