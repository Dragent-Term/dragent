//! The conversation in its scroller: [`Transcript`] decides which rows are
//! drawn and where, this draws them.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use warpui::elements::{
    Container, CrossAxisAlignment, Element, Empty, Flex, MainAxisAlignment, MainAxisSize,
    ParentElement, Point, SelectableArea, SizeConstraint, Text,
};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::{
    AfterLayoutContext, AppContext, EventContext, LayoutContext, PaintContext, ViewAsRef,
    ViewHandle, WeakViewHandle,
};
use warpui_core::elements::{DispatchEventResult, EventHandler, SelectionHandle};
use warpui_core::event::DispatchedEvent;

use super::reading::Place as ReadPlace;
use super::acts::{Act, Tell};
use super::address::Reading;
use super::pictures::PictureBook;
use super::state::ChatTab;
use super::view::ChatTabView;
use crate::chat::ask_card;
use crate::chat::composer::answers::{Answer, Answering};
use crate::chat::form_card::Fill;
use crate::chat::from_events::ChatCard;
use crate::chat::layout::Line;
use crate::chat::transcript::{Part, Place, Row, RowDrawer, ScrollbarColors, Transcript};
use crate::chat::view::{self as chat_view, ChatView, Extras};
use crate::terminal::render::BlockRenderContext;
use dragent_viewer::terminal::render::markdown_find::finding;
use crate::chat::look;
use crate::theme::Theme;
use crate::workspace::InputEditor;

/// Drawing a row this close to the first one reads more of the past.
const NEAR_START: usize = 6;
/// Pages of the past read to find the place a saved tab was reading.
const PAGES_BACK: usize = 10;
/// Pictures under a step line up with its words.
const STEP_INDENT: f32 = 24.0;

/// The room the button back to the newest message takes at the foot.
const JUMP: f32 = 60.0;

thread_local! {
    static LAST_WIDTH: Cell<f32> = const { Cell::new(760.0) };
}

/// The width chats have now: a new tab starts with it, so its first frame
/// is laid out right.
pub fn note_width(width: f32) {
    LAST_WIDTH.set(width);
}

/// A place read in an earlier run, until its row is loaded.
struct Return {
    to: Reading,
    pages: usize,
}

pub struct Rows {
    transcript: Transcript<ChatCard>,
    /// The [`ChatTab::revision`] the transcript has.
    has: Cell<Option<(u64, crate::chat::work_shown::WorkShown)>>,
    back_to: RefCell<Option<Return>>,
    /// The subagent whose rows the transcript has, and where the person was
    /// reading before.
    inside: RefCell<Option<(String, Option<Place>)>>,
    room: Rc<Cell<f32>>,
    tall: Rc<Cell<f32>>,
    mouse: RefCell<HashMap<String, warpui_core::elements::MouseStateHandle>>,
    shimmers:
        RefCell<HashMap<String, warpui_core::elements::shimmering_text::ShimmeringTextStateHandle>>,
    diagrams: RefCell<HashMap<String, crate::terminal::render::DiagramCanvasState>>,
    pub selection: SelectionHandle,
    pub(super) kept: super::kept::Kept,
}

/// What a row is drawn from, besides itself.
pub struct Props<'a> {
    pub chat: &'a ChatTab,
    pub pictures: &'a PictureBook,
    /// Richer links: what the renderer may link, and the cards.
    pub links: &'a crate::chat::link_cards::LinkCards,
    pub pages: &'a super::pages::Pages,
    pub theme: Theme,
    pub ui: FamilyId,
    pub mono: FamilyId,
    pub now_ms: i64,
    pub copied: Option<&'a str>,
    /// Picked in its replies, not sent yet.
    pub answers: &'a [Answer],
    pub tell: &'a Tell,
    /// Words being looked for, and the row and match the person is at.
    pub search: Option<&'a str>,
    pub at: Option<&'a (String, usize)>,
    /// The word being read aloud.
    pub reading: Option<&'a ReadPlace>,
    /// Where the person's own answer to a form is typed.
    pub field: &'a ViewHandle<InputEditor>,
    /// Comments on the lines of its diffs.
    pub commenting: Option<crate::chat::diff_comment::Commenting<'a>>,
    /// Names a message may begin a command with, for its chip.
    pub commands: Rc<Vec<String>>,
}

struct Drawer(WeakViewHandle<ChatTabView>);

impl RowDrawer<ChatCard> for Drawer {
    fn draw(&self, row: &Row<'_, ChatCard>, app: &AppContext) -> Box<dyn Element> {
        match self.0.upgrade(app) {
            Some(view) => view.as_ref(app).draw_row(row),
            None => Empty::new().finish(),
        }
    }

    fn stamp(&self, row: &Row<'_, ChatCard>, app: &AppContext) -> Option<u64> {
        self.0.upgrade(app)?.as_ref(app).stamp_row(row)
    }
}

impl Rows {
    pub fn new(back_to: Option<Reading>, view: WeakViewHandle<ChatTabView>) -> Self {
        Rows {
            transcript: Transcript::new(Rc::new(Drawer(view))),
            has: Cell::new(None),
            back_to: RefCell::new(back_to.map(|to| Return { to, pages: 0 })),
            inside: Default::default(),
            room: Rc::new(Cell::new(LAST_WIDTH.get())),
            tall: Default::default(),
            mouse: Default::default(),
            shimmers: Default::default(),
            diagrams: Default::default(),
            selection: Default::default(),
            kept: Default::default(),
        }
    }

    /// Where the person is reading; `None` at the end.
    pub fn reading(&self) -> Option<Reading> {
        if let Some(back) = &*self.back_to.borrow() {
            return Some(back.to.clone());
        }
        let place = match &*self.inside.borrow() {
            Some((_, place)) => place.clone()?,
            None => self.transcript.save_place()?,
        };
        let (row, top) = place.anchor()?;
        Some(Reading {
            row: row.to_string(),
            top,
        })
    }

    /// Lay out what `chat` holds now.
    /// True when it had changed.
    pub fn sync(&self, chat: &ChatTab, tell: &Tell) -> bool {
        if !chat.loaded() || self.has.get() == Some(chat.revision()) {
            return false;
        }
        self.transcript
            .set_reduce_motion(!crate::workspace::ambient_background::motion_enabled());
        let first = self.has.replace(Some(chat.revision())).is_none();
        let now = chat.viewing().map(|agent| agent.call.as_str());
        let was = self.inside.borrow().as_ref().map(|(call, _)| call.clone());
        if now != was.as_deref() {
            let place = match self.inside.take() {
                Some((_, place)) => place,
                None => self.transcript.save_place(),
            };
            self.transcript.load(chat.lines());
            match now {
                Some(call) => {
                    *self.inside.borrow_mut() = Some((call.to_string(), place));
                    self.transcript.restore_place(None);
                }
                None => self.transcript.restore_place(place),
            }
            return true;
        }
        if first {
            self.transcript.load(chat.lines());
        } else {
            self.transcript.update(chat.lines());
        }
        if now.is_some() {
            return true;
        }
        self.go_back(chat, tell);
        // Everything on this page was taken out by going back.
        if chat.has_earlier()
            && chat.conversation().is_empty()
            && !chat.loading_earlier()
            && chat.trouble().is_none()
        {
            tell.act(Act::Earlier);
        }
        true
    }

    /// Bring row `key` into view, its top `top` pixels down.
    pub fn show_row(&self, key: &str, top: f32) {
        *self.back_to.borrow_mut() = None;
        if self.transcript.has_row(key) {
            self.transcript.restore_place(Some(Place::at(key, top)));
        }
    }

    pub fn of_line(&self, key: &str) -> Vec<(Rc<str>, String)> {
        self.transcript.rows_of(key)
    }

    /// The row at `y` down the view, and where its top is.
    pub fn row_at(&self, y: f32) -> Option<(Rc<str>, f32)> {
        self.transcript.row_at(y)
    }

    /// Where the top of row `key` was drawn; `None` when it is out of view.
    pub fn top_of(&self, key: &str) -> Option<f32> {
        self.transcript.top_of(key)
    }

    /// How tall the conversation was drawn.
    pub fn height(&self) -> f32 {
        self.tall.get()
    }

    /// About how many letters are on a line.
    pub fn columns(&self) -> usize {
        let (_, lane) = look::lane(self.width());
        (lane / (crate::theme::chat_font_size() * 0.5)) as usize
    }

    /// About where the letter with `over` lines of text above it is in its row.
    pub fn down(over: usize) -> f32 {
        over as f32 * crate::theme::chat_font_size() * 1.5
    }

    pub fn reading_about(&self) -> Option<String> {
        self.transcript.reading_about()
    }

    fn go_back(&self, chat: &ChatTab, tell: &Tell) {
        let mut held = self.back_to.borrow_mut();
        let Some(back) = held.as_mut() else { return };
        if self.transcript.has_row(&back.to.row) {
            let place = Place::at(&back.to.row, back.to.top);
            self.transcript.restore_place(Some(place));
        } else if chat.has_earlier() && back.pages < PAGES_BACK && chat.trouble().is_none() {
            if !chat.loading_earlier() {
                back.pages += 1;
                tell.act(Act::Earlier);
            }
            return;
        }
        *held = None;
    }

    /// Message `id` was sent and goes into the conversation now.
    pub fn sent(&self, id: uuid::Uuid) {
        *self.back_to.borrow_mut() = None;
        self.transcript.sent(format!("you:{id}"));
    }

    pub fn go_to_end(&self) {
        *self.back_to.borrow_mut() = None;
        self.transcript.jump_to_end();
    }

    /// `key` opens or closes: the line under the pointer stays put.
    pub fn stay(&self, key: &str) {
        self.transcript.keep_in_place(key);
    }

    /// It is on screen again: what came meanwhile is simply there.
    pub fn shown_again(&self) {
        self.transcript.shown_again();
    }

    /// Scrolling that arrived elsewhere, positive towards the newest.
    pub fn scroll_by(&self, delta: f32) {
        self.transcript.scroll_by(delta);
    }

    /// The theme changed.
    pub fn redraw(&self) {
        self.transcript.redraw_all();
    }

    #[cfg(test)]
    pub fn transcript(&self) -> &Transcript<ChatCard> {
        &self.transcript
    }

    pub fn render(&self, props: &Props<'_>) -> Box<dyn Element> {
        self.kept.rendered();
        let theme = props.theme;
        let colors = ScrollbarColors {
            thumb: theme.disabled_text(),
            active_thumb: theme.sub_text(),
            track: theme.pane_surface(),
        };
        let tell = props.tell.clone();
        SelectableArea::new(
            self.selection.clone(),
            move |args, _, _| tell.act(Act::Selected(args.selection)),
            self.transcript.element(colors, Some(latest_button(props))),
        )
        .finish()
    }

    /// What the drawing of `row` depends on, once it was drawn.
    pub fn stamp(&self, row: &Row<'_, ChatCard>, props: &Props<'_>) -> Option<u64> {
        // Drawing one of the first rows asks for the page before it.
        if row.index < NEAR_START && props.chat.has_earlier() {
            return None;
        }
        self.kept.stamp(row, props, self.room.get())
    }

    /// One row. Called while the list is laid out.
    pub fn draw(&self, row: &Row<'_, ChatCard>, props: &Props<'_>) -> Box<dyn Element> {
        self.kept.note(&row.key, || self.draw_anew(row, props))
    }

    fn draw_anew(&self, row: &Row<'_, ChatCard>, props: &Props<'_>) -> Box<dyn Element> {
        let width = self.room.get();
        let (side, lane) = look::lane(width);
        let lane = lane.max(80.0);
        let context = BlockRenderContext {
            entry_hint: None,
            link_hint: None,
            hovered_link: None,
            dir_hover: Default::default(),
            mouse_states: &self.mouse,
            shimmer_states: &self.shimmers,
            diagram_states: &self.diagrams,
            content_width_px: lane,
            theme: props.theme,
            mono: props.mono,
            dir_sort: Default::default(),
            dir_view: Default::default(),
            feedback_editor: None,
            question_editor: None,
            block_filter_editor: None,
            block_filter_match_index: 0,
            block_divider_enabled: true,
            copied_key: props.copied,
            fixing: None,
        };
        let yours = |id: &str| -> Option<Box<dyn Element>> {
            let pictures = props.chat.pictures().of_message(id);
            if pictures.is_empty() {
                return None;
            }
            Some(
                Flex::row()
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_main_axis_alignment(MainAxisAlignment::End)
                    .with_child(self.tiles(pictures, lane * 0.8, props))
                    .finish(),
            )
        };
        let view = ChatView {
            ctx: &context,
            theme: props.theme,
            ui: crate::fonts::chat_role(props.ui),
            mono: props.mono,
            now_ms: props.now_ms,
            open: props.chat.open(),
            you_extras: Some(&yours),
        };
        let turn_of = |id: &str| props.chat.turn_of(id);
        let extras = Extras {
            emit: props.tell.emit(),
            chat: Some(props.chat.shown()),
            agent: props.chat.agent(),
            commands: &props.commands,
            agents: Some(props.chat.conversation().subagents()),
            fill: props.chat.form().map(|(question, _, filling)| Fill {
                question: &question.id,
                filling,
                field: props.field,
            }),
            undo: Some(props.chat.undo()),
            left: false,
            turn_of: Some(&turn_of),
            reading: props.reading.map(|place| place.line.as_str()),
            commenting: props.commenting,
            answering: Some(Answering { picked: props.answers, on_the_way: props.chat.on_the_way() }),
        };

        let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        if props.chat.has_earlier() && props.chat.viewing().is_none() && self.back_to.borrow().is_none() {
            // After a failure the person asks again themselves.
            if row.index < NEAR_START
                && !props.chat.loading_earlier()
                && props.chat.trouble().is_none()
            {
                props.tell.act(Act::Earlier);
            }
            if row.index == 0 {
                column = column.with_child(earlier_link(props));
            }
        }
        let _finding = props
            .search
            .filter(|_| matches!(row.line, Line::You { .. } | Line::Reply { .. }))
            .map(|words| {
                let here = props.at.filter(|(key, _)| **key == *row.key);
                let mark = |a: u8| warpui::color::ColorU { a, ..props.theme.ui_yellow() };
                finding(words, here.map(|(_, nth)| *nth), mark(70), mark(170))
            });
        let read = props.reading.and_then(|place| place.word.as_ref());
        let read = read.filter(|read| read.row == *row.key);
        // One set of marks at a time: here the word being read has it.
        let _finding = match read {
            Some(read) => {
                drop(_finding);
                let mark = |a: u8| warpui::color::ColorU { a, ..props.theme.accent };
                Some(finding(&read.text, Some(read.nth), mark(0), mark(110)))
            }
            None => _finding,
        };
        // Look the files and pull links of a finished reply up, or of the
        // finished blocks of one still being written (background).
        match (&row.line, &row.part) {
            (Line::Reply { key, text, streaming: false, .. }, _) => props.links.scan(key, text),
            (_, Some(part)) if part.settled => props.links.scan(&row.key, part.piece.text),
            _ => {}
        }
        // Until the guard goes, the renderer links only files known to be
        // there and colours pull requests by their fetched state.
        let _link_scope = props.links.scope();
        #[cfg(not(target_family = "wasm"))]
        let _diagrams = dragent_viewer::terminal::render::markdown_picture::diagrams_open();
        let (body, pictures, indent) = match &row.part {
            Some(part) => (
                chat_view::render_reply_part(row.line, &row.key, part, &view, &extras),
                pictures_in(part),
                0.0,
            ),
            None => (
                chat_view::render_line(row.line, &view, &extras, &|card| match card {
                    ChatCard::Pull(pull) => {
                        let mouse = view.ctx.mouse_state(&pull.key());
                        props.links.opened(pull, mouse, &props.theme, props.ui, props.mono)
                    }
                    ChatCard::Page(page) => props.pages.block(page, props.tell, &props.theme, props.ui),
                    card => ask_card::card(card, &view, &extras),
                }),
                props.chat.pictures().of_line(row.line),
                STEP_INDENT,
            ),
        };
        column = column.with_child(body);
        if !pictures.is_empty() {
            column = column.with_child(
                Container::new(self.tiles(&pictures, lane - indent, props))
                    .with_padding_left(indent)
                    .with_padding_top(4.0)
                    .with_padding_bottom(8.0)
                    .finish(),
            );
        }
        let edge = if width >= 640.0 { 16.0 } else { 8.0 };
        Container::new(column.finish())
            .with_padding_left(side)
            .with_padding_right(side)
            .with_padding_top(if row.index == 0 { edge } else { 0.0 })
            .with_padding_bottom(if row.index + 1 == row.count {
                look::FADE
            } else {
                0.0
            })
            .finish()
    }

    /// Width of the pane at the last layout.
    pub fn width(&self) -> f32 {
        self.room.get()
    }

    /// `body` fills the room the conversation has: its width is noted.
    /// `floor`: how far down something may be laid over it.
    pub fn measured(
        &self,
        body: Box<dyn Element>,
        floor: Rc<Cell<f32>>,
        tell: &Tell,
    ) -> Box<dyn Element> {
        Box::new(Measured {
            child: body,
            room: self.room.clone(),
            tall: self.tall.clone(),
            floor,
            // The fade into the message box, and the button above it.
            floats: if self.transcript.following() { look::FADE } else { JUMP },
            drawn_width: self.width(),
            tell: tell.clone(),
        })
    }

    fn tiles(&self, pictures: &[PathBuf], width: f32, props: &Props<'_>) -> Box<dyn Element> {
        props
            .pictures
            .shown(pictures, width, &props.theme, props.ui, props.tell)
    }
}

/// What a finished block of a reply shows besides its words.
fn pictures_in(part: &Part<'_>) -> Vec<PathBuf> {
    match part.settled {
        true => super::pictures::media_in_text(&part.piece.source()),
        false => Vec::new(),
    }
}

fn earlier_link(props: &Props<'_>) -> Box<dyn Element> {
    let words = if props.chat.loading_earlier() {
        crate::i18n::translate("chat.earlier.loading", "Loading earlier messages…")
    } else {
        crate::i18n::translate("chat.earlier.show", "Show earlier messages")
    };
    let label = Text::new(words, props.ui, crate::theme::type_scale::body())
        .with_color(props.theme.sub_text())
        .finish();
    let tell = props.tell.clone();
    let link = EventHandler::new(
        Container::new(label)
            .with_padding_top(8.0)
            .with_padding_bottom(8.0)
            .finish(),
    )
    .on_left_mouse_down(move |_, _, _| {
        tell.act(Act::Earlier);
        DispatchEventResult::StopPropagation
    })
    .finish();
    Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_main_axis_alignment(MainAxisAlignment::Center)
        .with_child(link)
        .finish()
}

/// The floating way back to the newest message.
fn latest_button(props: &Props<'_>) -> Box<dyn Element> {
    use warpui_core::scene::{Border, CornerRadius, DropShadow, Radius};
    let theme = props.theme;
    let tint = |color: warpui::color::ColorU, a: u8| warpui::color::ColorU { a, ..color };
    let pill = Container::new(
        Flex::row()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(crate::icons::render_icon(
                crate::icons::AppIcon::ChevronDown,
                theme.main_text(),
                13.0,
            ))
            .with_child(
                Text::new(crate::i18n::translate(crate::terminal::ids::CLI_LATEST, "Latest"), props.ui, crate::theme::type_scale::body())
                    .with_color(theme.main_text())
                    .finish(),
            )
            .finish(),
    )
    .with_background_color(tint(theme.surface_3(), 225))
    .with_border(Border::all(1.0).with_border_color(tint(theme.main_text(), 46)))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(14.0)))
    .with_drop_shadow(DropShadow {
        color: theme.shadow(90),
        offset: vec2f(0.0, 2.0),
        blur_radius: 10.0,
        spread_radius: 0.0,
    })
    .with_padding_left(12.0)
    .with_padding_right(14.0)
    .with_padding_top(6.0)
    .with_padding_bottom(6.0)
    .finish();
    let tell = props.tell.clone();
    EventHandler::new(pill)
        .on_left_mouse_down(move |_, _, _| {
            tell.act(Act::Latest);
            DispatchEventResult::StopPropagation
        })
        .finish()
}

/// Notes the room there is before the rows are laid out in it, and has the
/// tab draw again when what is around them was drawn for another width.
struct Measured {
    child: Box<dyn Element>,
    room: Rc<Cell<f32>>,
    tall: Rc<Cell<f32>>,
    floor: Rc<Cell<f32>>,
    floats: f32,
    drawn_width: f32,
    tell: Tell,
}

impl Element for Measured {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let width = constraint.max.x();
        self.room.set(width);
        note_width(width);
        if (width - self.drawn_width).abs() > 0.5 {
            self.tell.act(Act::Redraw);
        }
        self.child.layout(constraint, ctx, app)
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.child.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        let height = self.child.size().unwrap_or_default().y();
        self.tall.set(height);
        self.floor.set(origin.y() + height - self.floats);
        self.child.paint(origin, ctx, app);
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        self.child.dispatch_event(event, ctx, app)
    }

    fn size(&self) -> Option<Vector2F> {
        self.child.size()
    }

    fn origin(&self) -> Option<Point> {
        self.child.origin()
    }
}
