//! The page block in a conversation: a title, the page as wide as the reply
//! and as tall as its content (up to [`MAX_PAGE_HEIGHT`]), a picture until it
//! is pointed at, then the live page.
//!
//! A live page is a native layer above our scene, so it is only ever shown
//! over the part of the block that is really on screen. While the conversation
//! scrolls, or something of ours covers it, the picture is there instead.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use warpui::elements::{
    Align, ConstrainedBox, CrossAxisAlignment, Element, Expanded, Flex, Hoverable, MainAxisSize,
    MouseStateHandle, ParentElement, Point, Text,
};
use warpui::event::DispatchedEvent;
use warpui::fonts::FamilyId;
use warpui::geometry::rect::RectF;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::image_cache::StaticImage;
use warpui::platform::Cursor;
use warpui::scene::{Border, ClipBounds, CornerRadius, NativePlacement, Radius};
use warpui::text_layout::ClipConfig;
use warpui::{
    AfterLayoutContext, AppContext, EventContext, LayoutContext, PaintContext, SizeConstraint,
};
use warpui_core::zoom::Scale;

use super::message::{HeightLimit, PageMessage};
use super::screen::{Screen, Sight};
use super::web::{PageWeb, Shot, PICTURES};
use crate::chat::media::tile::media_button;
use crate::icons::{render_icon, AppIcon};
use crate::theme::{type_scale, Theme};

/// The tallest a page block draws; the page scrolls inside it after that.
pub const MAX_PAGE_HEIGHT: f32 = 640.0;
/// The height a page has before it reports its own.
pub const PLACEHOLDER_HEIGHT: f32 = 180.0;
const HEADER_HEIGHT: f32 = 28.0;
const RADIUS: f32 = 8.0;

/// What a page wants done, by the person or by itself.
#[derive(Clone, Debug, PartialEq)]
pub enum PageAct {
    /// It came into view and has nothing to show yet.
    Load,
    /// It has no picture for the width and colours it is drawn with.
    Draw,
    /// The pointer came onto it, or left.
    Point(bool),
    /// Beside the conversation, and back into it.
    Open,
    Close,
    /// It takes the whole pane, or shares it again.
    Whole(bool),
    /// The one so many pages further on takes its place.
    Step(isize),
    /// The pane has room for both now, or no longer.
    Fits,
    /// Tried on another screen, drawn another size.
    Screen(Screen),
    Zoom(i8),
    Copy,
    Reload,
    /// Its bridge posted this.
    Said(String),
    /// Its live view was photographed.
    Pictured(Option<Shot>),
}

pub type Ask = Arc<dyn Fn(PageAct) + Send + Sync>;

/// What a picture was taken for: width in points, and the colours.
pub type Look = (u32, [u8; 4], [u8; 4], [u8; 4]);

pub fn look(width: f32, theme: &Theme) -> Look {
    let four = |color: warpui::color::ColorU| [color.r, color.g, color.b, color.a];
    (
        width.round() as u32,
        four(theme.content_background()),
        four(theme.main_text()),
        four(theme.accent),
    )
}

/// Everything a page keeps between frames.
pub struct PageShared {
    pub title: String,
    /// The agent's own HTML, once it was read.
    pub source: Option<Arc<str>>,
    /// Why there is nothing to show.
    pub problem: Option<String>,
    /// Its content's height, as last told.
    pub height: f32,
    pub width: f32,
    pub picture: Option<Arc<StaticImage>>,
    /// The look a picture was last asked for.
    pub asked: Option<Look>,
    pub web: Option<Rc<RefCell<PageWeb>>>,
    /// The live view has drawn: it can replace the picture.
    pub ready: bool,
    pub pointed_at: bool,
    /// It is open beside the conversation: its picture stands in for it there.
    pub open: bool,
    /// How it is looked at while it is.
    pub sight: Sight,
    /// When the person last clicked or typed in it.
    pub used_ms: Option<u64>,
    limit: HeightLimit,
}

/// How long after a click a page's growth is the person's doing.
const CLICKED_MS: u64 = 1_500;

impl PageShared {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            source: None,
            problem: None,
            height: PLACEHOLDER_HEIGHT,
            width: 0.0,
            picture: None,
            asked: None,
            web: None,
            ready: false,
            pointed_at: false,
            open: false,
            sight: Sight::default(),
            used_ms: None,
            limit: HeightLimit::new(),
        }
    }

    /// Its height in the conversation.
    pub fn shown_height(&self) -> f32 {
        self.height.clamp(24.0, MAX_PAGE_HEIGHT)
    }

    pub fn set_shot(&mut self, shot: Shot) {
        let picture = StaticImage::from_rgba(shot.width, shot.height, shot.pixels);
        self.picture = picture.map(Arc::new).or(self.picture.take());
    }

    /// Start over with the height as it is, as after a reload.
    pub fn starting_over(&mut self) {
        self.ready = false;
        self.used_ms = None;
        self.limit = HeightLimit::new();
    }

    /// The live page told its height. True when it is another one.
    pub fn grew(&mut self, height: f32, now_ms: u64) -> bool {
        let clicked = self.used_ms.is_some_and(|at| now_ms.saturating_sub(at) < CLICKED_MS);
        let height = self.limit.observe(height, now_ms, clicked);
        let changed = (self.height - height).abs() > 0.5;
        self.height = height;
        changed
    }

    /// A message from the live view, for the tab to act on.
    pub fn hear(&mut self, text: &str) -> Option<PageMessage> {
        super::message::parse(text)
    }
}

/// How the conversation around a page is.
#[derive(Clone, Default)]
pub struct Around {
    /// The lowest point a live page may reach: something of ours floats below.
    pub floor: Rc<Cell<f32>>,
    /// It is being scrolled: pictures only.
    pub scrolling: Rc<Cell<bool>>,
    /// Among other things than a conversation: only its picture is there,
    /// and a click on that opens it.
    pub picture_only: bool,
}

fn icon_button(
    icon: AppIcon,
    label: String,
    mouse: MouseStateHandle,
    theme: Theme,
    ui: FamilyId,
    ask: &Ask,
    act: PageAct,
) -> Box<dyn Element> {
    let ask = ask.clone();
    Hoverable::new(mouse, move |state| {
        let color = if state.is_hovered() { theme.main_text() } else { theme.sub_text() };
        let icon = warpui::elements::Container::new(render_icon(icon, color, 13.0))
            .with_uniform_padding(4.0)
            .finish();
        crate::workspace::ide_chrome::tooltip_above(icon, state.is_hovered(), label, &theme, ui)
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |_, _, _| ask(act.clone()))
    .finish()
}

/// The pointer over a page's parts, kept by the caller between redraws.
#[derive(Clone, Default)]
pub struct Mouse {
    pub block: MouseStateHandle,
    pub buttons: [MouseStateHandle; 12],
}

fn buttons(row: Flex, mouse: &Mouse, theme: Theme, ui: FamilyId, ask: &Ask) -> Flex {
    let all = [
        (AppIcon::Copy, crate::i18n::translate("chat.page.copy", "Copy source"), PageAct::Copy),
        (AppIcon::RefreshCw, crate::i18n::translate("chat.page.reload", "Reload"), PageAct::Reload),
    ];
    all.into_iter().zip(&mouse.buttons).fold(row, |row, ((icon, label, act), mouse)| {
        row.with_child(icon_button(icon, label, mouse.clone(), theme, ui, ask, act))
    })
}

fn title(words: String, ui: FamilyId, size: f32, color: warpui::color::ColorU) -> Box<dyn Element> {
    let words = Text::new(words, ui, size)
        .with_color(color)
        .soft_wrap(false)
        .with_clip(ClipConfig::ellipsis())
        .finish();
    Expanded::new(1.0, words).finish()
}

/// "Open": the page in a pane of its own, always there to be found.
fn open_button(mouse: &Mouse, theme: Theme, ui: FamilyId, ask: &Ask) -> Box<dyn Element> {
    let ask = ask.clone();
    Hoverable::new(mouse.buttons[2].clone(), move |state| {
        let color = if state.is_hovered() { theme.main_text() } else { theme.sub_text() };
        let words = Text::new(crate::i18n::translate("chat.page.open", "Open"), ui, type_scale::small())
            .with_color(color)
            .soft_wrap(false)
            .finish();
        let row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(5.0)
            .with_child(render_icon(AppIcon::Maximize2, color, 11.0))
            .with_child(words)
            .finish();
        let mut button = warpui::elements::Container::new(row)
            .with_horizontal_padding(7.0)
            .with_vertical_padding(3.0)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)));
        if state.is_hovered() {
            button = button.with_background_color(theme.surface_2());
        }
        button.finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |_, _, _| ask(PageAct::Open))
    .finish()
}

/// What is left in the conversation of a page that is open next to it: never
/// the same page twice. A click brings it back.
fn elsewhere(name: String, ask: &Ask, theme: Theme, ui: FamilyId, mouse: &Mouse) -> Box<dyn Element> {
    let ask = ask.clone();
    let quiet = |words: String, color| {
        Text::new(words, ui, type_scale::small()).with_color(color).soft_wrap(false).finish()
    };
    Hoverable::new(mouse.block.clone(), move |state| {
        let lit = state.is_hovered();
        let back = if lit { theme.main_text() } else { theme.sub_text() };
        let row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(10.0)
            .with_child(render_icon(AppIcon::SplitHorizontal, theme.accent, 14.0))
            .with_child(title(name, ui, type_scale::body(), theme.main_text()))
            .with_child(quiet(crate::i18n::translate("chat.page.is-open", "Open on the right"), theme.sub_text()))
            .with_child(quiet(crate::i18n::translate("chat.page.show-here", "Show here"), back))
            .finish();
        warpui::elements::Container::new(ConstrainedBox::new(row).with_height(40.0).finish())
            .with_horizontal_padding(12.0)
            .with_background_color(if lit { theme.surface_2() } else { theme.surface_1() })
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
            .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |_, _, _| ask(PageAct::Close))
    .finish()
}

/// One page in the conversation.
pub fn render_page_block(
    shared: &Rc<RefCell<PageShared>>,
    around: &Around,
    ask: &Ask,
    theme: &Theme,
    ui: FamilyId,
    mouse: &Mouse,
) -> Box<dyn Element> {
    let theme = *theme;
    let (name, problem) = {
        let shared = shared.borrow();
        (shared.title.clone(), shared.problem.clone())
    };
    let usable = problem.is_none();
    if shared.borrow().open {
        return elsewhere(name, ask, theme, ui, mouse);
    }
    let page = Page {
        shared: shared.clone(),
        around: around.clone(),
        ask: ask.clone(),
        theme,
        full: false,
        instead: instead(shared, problem, ask, &theme, ui),
        origin: None,
        size: None,
    };
    let picture_only = around.picture_only;
    let page: Box<dyn Element> = match picture_only && usable {
        false => Box::new(page),
        true => {
            let open = ask.clone();
            Hoverable::new(mouse.buttons[6].clone(), move |_| Box::new(page))
                .with_cursor(Cursor::PointingHand)
                .on_click(move |_, _, _| open(PageAct::Open))
                .finish()
        }
    };
    let (parts, pointing) = (mouse.clone(), ask.clone());
    let ask = ask.clone();
    Hoverable::new(mouse.block.clone(), move |state| {
        let mut header = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(2.0)
            .with_child(title(name, ui, type_scale::small(), theme.sub_text()));
        if usable {
            if state.is_hovered() {
                header = buttons(header, &parts, theme, ui, &ask);
            }
            header = header.with_child(open_button(&parts, theme, ui, &ask));
        }
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(ConstrainedBox::new(header.finish()).with_height(HEADER_HEIGHT).finish())
            .with_child(page)
            .finish()
    })
    .on_hover(move |hovered, _, _, _| pointing(PageAct::Point(hovered)))
    .finish()
}

/// A bar narrower than this has no room for the zoom.
const ZOOM_FROM: f32 = 520.0;

/// The screens to try an open page on, and its zoom.
fn sizes(sight: Sight, with_zoom: bool, mouse: &Mouse, theme: Theme, ui: FamilyId, ask: &Ask) -> Box<dyn Element> {
    let screen = |icon: AppIcon, label: String, mouse: MouseStateHandle, screen: Screen| {
        let (ask, on) = (ask.clone(), sight.screen == screen);
        Hoverable::new(mouse, move |state| {
            let color = if on || state.is_hovered() { theme.main_text() } else { theme.sub_text() };
            let mut icon = warpui::elements::Container::new(render_icon(icon, color, 13.0))
                .with_uniform_padding(5.0)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)));
            if on {
                icon = icon.with_background_color(theme.surface_2());
            }
            crate::workspace::ide_chrome::tooltip_above(icon.finish(), state.is_hovered(), label, &theme, ui)
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |_, _, _| ask(PageAct::Screen(screen)))
        .finish()
    };
    let screens = {
        let computer = crate::i18n::translate("chat.page.computer", "On a computer’s screen");
        let phone = crate::i18n::translate("chat.page.phone", "On a phone");
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(2.0)
            .with_child(screen(AppIcon::Monitor, computer, mouse.buttons[7].clone(), Screen::Computer))
            .with_child(screen(AppIcon::Smartphone, phone, mouse.buttons[8].clone(), Screen::Phone))
    };
    let zoom = |icon, label, at: usize, by| {
        icon_button(icon, label, mouse.buttons[at].clone(), theme, ui, ask, PageAct::Zoom(by))
    };
    let asked = ask.clone();
    let percent = Hoverable::new(mouse.buttons[11].clone(), move |state| {
        let color = if state.is_hovered() { theme.main_text() } else { theme.sub_text() };
        let words = Text::new(format!("{}%", sight.zoom), ui, type_scale::small())
            .with_color(color)
            .soft_wrap(false)
            .finish();
        ConstrainedBox::new(Align::new(words).finish()).with_width(38.0).with_height(20.0).finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |_, _, _| asked(PageAct::Zoom(0)))
    .finish();
    if !with_zoom {
        return screens.finish();
    }
    let all = screens
        .with_child(zoom(AppIcon::Minus, crate::i18n::translate("chat.page.smaller", "Smaller"), 9, -1))
        .with_child(percent)
        .with_child(zoom(AppIcon::Plus, crate::i18n::translate("chat.page.larger", "Larger"), 10, 1));
    all.finish()
}

/// Which of the chat's pages is open, and how.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    pub at: usize,
    pub of: usize,
    /// The conversation is out of sight.
    pub covers: bool,
    /// There is room to have both.
    pub fits: bool,
}

/// A page out of the conversation, with its bar.
pub fn render_full_page(
    shared: &Rc<RefCell<PageShared>>,
    around: &Around,
    ask: &Ask,
    theme: &Theme,
    ui: FamilyId,
    mouse: &Mouse,
    place: Place,
) -> Box<dyn Element> {
    let theme = *theme;
    let name = shared.borrow().title.clone();
    let buttons_mouse = &mouse.buttons;
    let button = |icon, label, mouse: usize, act| {
        icon_button(icon, label, buttons_mouse[mouse].clone(), theme, ui, ask, act)
    };
    let sight = shared.borrow().sight;
    let bar_with = |with_zoom: bool| {
        let mut bar = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(title(name.clone(), ui, type_scale::body(), theme.main_text()));
        if place.of > 1 {
            let count = crate::i18n::translate_fmt(
                "chat.page.count",
                "{at} of {of}",
                &[("at", &(place.at + 1).to_string()), ("of", &place.of.to_string())],
            );
            let before = crate::i18n::translate("chat.page.before", "Previous page");
            let after = crate::i18n::translate("chat.page.after", "Next page");
            bar = bar
                .with_child(button(AppIcon::ChevronLeft, before, 3, PageAct::Step(-1)))
                .with_child(
                    Text::new(count, ui, type_scale::small())
                        .with_color(theme.sub_text())
                        .soft_wrap(false)
                        .finish(),
                )
                .with_child(button(AppIcon::ChevronRight, after, 4, PageAct::Step(1)));
        }
        bar = bar.with_child(sizes(sight, with_zoom, mouse, theme, ui, ask));
        bar = buttons(bar, mouse, theme, ui, ask);
        if place.fits {
            let (icon, label) = match place.covers {
                false => (
                    AppIcon::Maximize2,
                    crate::i18n::translate("chat.page.open-full", "Open full size"),
                ),
                true => (
                    AppIcon::SplitHorizontal,
                    crate::i18n::translate("chat.page.open-beside", "Open beside the conversation"),
                ),
            };
            bar = bar.with_child(button(icon, label, 5, PageAct::Whole(!place.covers)));
        }
        let close = match place.covers {
            true => crate::i18n::translate("chat.agents.back", "Back to the conversation"),
            false => crate::i18n::translate("chat.page.close", "Close the page"),
        };
        bar = bar.with_child(button(AppIcon::XClose, close, 6, PageAct::Close));
        warpui::elements::Container::new(bar.finish())
            // Level with the page's own margin.
            .with_padding_left(24.0)
            .with_padding_right(12.0)
            .with_border(Border::bottom(1.0).with_border_color(theme.outline()))
            .finish()
    };
    let bar = warpui::elements::SizeConstraintSwitch::new(
        bar_with(true),
        [(warpui::elements::SizeConstraintCondition::WidthLessThan(ZOOM_FROM), bar_with(false))],
    )
    .finish();
    let page = Page {
        shared: shared.clone(),
        around: around.clone(),
        ask: ask.clone(),
        theme,
        full: true,
        instead: None,
        origin: None,
        size: None,
    };
    Flex::column()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(ConstrainedBox::new(bar).with_height(48.0).finish())
        .with_child(Expanded::new(1.0, Box::new(page)).finish())
        .finish()
}

/// What stands in the frame when there is no picture.
fn instead(
    shared: &Rc<RefCell<PageShared>>,
    problem: Option<String>,
    ask: &Ask,
    theme: &Theme,
    ui: FamilyId,
) -> Option<Box<dyn Element>> {
    if let Some(why) = problem {
        let words = Text::new(why, ui, type_scale::small()).with_color(theme.sub_text()).finish();
        return Some(Align::new(words).finish());
    }
    if PICTURES || shared.borrow().source.is_none() {
        return None;
    }
    let ask = ask.clone();
    let open = crate::i18n::translate("chat.page.open-full", "Open full size");
    let button = media_button(&open, false, theme, ui, Arc::new(move || ask(PageAct::Open)));
    Some(Align::new(button).finish())
}

/// The page itself: its picture, and the live view over the part in sight.
struct Page {
    shared: Rc<RefCell<PageShared>>,
    around: Around,
    ask: Ask,
    theme: Theme,
    full: bool,
    instead: Option<Box<dyn Element>>,
    origin: Option<Point>,
    size: Option<Vector2F>,
}

impl Page {
    /// Ask for what is missing, once.
    fn wants(&self, width: f32) {
        let mut shared = self.shared.borrow_mut();
        shared.width = if self.full { shared.width } else { width };
        if self.full || !PICTURES || shared.source.is_none() {
            return;
        }
        let look = look(width, &self.theme);
        if shared.asked != Some(look) {
            shared.asked = Some(look);
            (self.ask)(PageAct::Draw);
        }
    }
}

impl Element for Page {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let width = constraint.max.x();
        let height = if self.full { constraint.max.y() } else { self.shared.borrow().shown_height() };
        let size = vec2f(width, height.min(constraint.max.y()).max(constraint.min.y()));
        if let Some(instead) = &mut self.instead {
            instead.layout(SizeConstraint::strict(size), ctx, app);
        }
        self.size = Some(size);
        size
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        if let Some(instead) = &mut self.instead {
            instead.after_layout(ctx, app);
        }
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        let size = self.size.unwrap_or_default();
        let area = RectF::new(origin, size);
        self.wants(size.x());

        // Everything in one layer: what is drawn later is what covers a page.
        ctx.scene.start_layer(ClipBounds::BoundedByActiveLayerAnd(area));
        let round = CornerRadius::with_all(Radius::Pixels(if self.full { 0.0 } else { RADIUS }));
        ctx.scene
            .draw_rect_without_hit_recording(area)
            .with_background(self.theme.content_background())
            .with_corner_radius(round);
        let shared = self.shared.borrow();
        if self.full && shared.sight.screen == Screen::Phone {
            // The phone's edge, around the live page.
            let (phone, _) = shared.sight.place(area);
            let edge = RectF::new(phone.origin() - vec2f(1.0, 1.0), phone.size() + vec2f(2.0, 2.0));
            ctx.scene.draw_rect_without_hit_recording(area).with_background(self.theme.surface_1());
            ctx.scene
                .draw_rect_without_hit_recording(edge)
                .with_background(self.theme.content_background())
                .with_border(Border::all(1.0).with_border_color(self.theme.outline()));
        }
        if let Some(picture) = shared.picture.clone().filter(|_| !self.full) {
            // At its own proportions, also while the page has another size.
            let tall = size.x() * picture.height() as f32 / picture.width().max(1) as f32;
            let whole = RectF::new(origin, vec2f(size.x(), tall));
            ctx.scene.draw_image(whole, picture, 1.0, round);
        }
        if let Some(instead) = &mut self.instead {
            instead.paint(origin, ctx, app);
        }
        let live = shared.ready && (self.full || (shared.pointed_at && !shared.open && !self.around.scrolling.get()));
        if let Some(web) = shared.web.clone().filter(|_| live) {
            let zoom = app.zoom_factor();
            let (at, drawn) = match self.full {
                true => shared.sight.place(area),
                false => (area, 1.0),
            };
            let (origin, size) = (at.origin(), at.size());
            let page = RectF::new(origin.scale_up(zoom), size.scale_up(zoom));
            let mut seen = size;
            if !self.full {
                seen.set_y(size.y().min(self.around.floor.get() - origin.y()));
            }
            if seen.y() >= 1.0 {
                let id = Rc::as_ptr(&web) as *const () as usize;
                ctx.scene.add_native_surface(
                    id,
                    origin,
                    seen,
                    Rc::new(move |placement| {
                        let mut web = web.borrow_mut();
                        match placement {
                            NativePlacement::Shown(visible) => {
                                web.zoom(drawn);
                                web.place(visible, page);
                            }
                            NativePlacement::Covered(_) | NativePlacement::Hidden => web.hide(),
                        }
                    }),
                );
            }
        }
        // A page sits in the conversation without a frame; one that isn't there
        // yet, or can't be, shows where it goes.
        if !self.full && !live && (shared.picture.is_none() || self.instead.is_some()) {
            ctx.scene
                .draw_rect_without_hit_recording(area)
                .with_border(Border::all(1.0).with_border_color(self.theme.outline()))
                .with_corner_radius(round);
        }
        ctx.scene.stop_layer();
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        self.instead.as_mut().is_some_and(|instead| instead.dispatch_event(event, ctx, app))
    }

    fn size(&self) -> Option<Vector2F> {
        self.size
    }

    fn origin(&self) -> Option<Point> {
        self.origin
    }
}

/// A sample page for `ui_preview` scenes, with a drawn picture.
fn sample(theme: &Theme) -> Rc<RefCell<PageShared>> {
    let mut page = PageShared::new("Sales by quarter");
    page.height = 240.0;
    let (width, height) = (840u32, 240u32);
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let tall = 40 + ((x / 84) % 6) * 28;
            let bar = y + tall >= height && x % 84 > 12 && x % 84 < 72;
            let color = if bar { theme.accent } else { theme.content_background() };
            pixels.extend_from_slice(&[color.r, color.g, color.b, 255]);
        }
    }
    page.set_shot(Shot { width, height, pixels });
    Rc::new(RefCell::new(page))
}

/// The block, and the page open beside it.
pub fn preview_block(theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
    let ask = Arc::new(|_| {}) as Ask;
    let (shared, around, mouse) = (sample(theme), Around::default(), Mouse::default());
    let block = render_page_block(&shared, &around, &ask, theme, ui, &mouse);
    let place = Place { at: 1, of: 3, covers: false, fits: true };
    let open = render_full_page(&shared, &around, &ask, theme, ui, &Mouse::default(), place);
    let block = warpui::elements::Container::new(block).with_uniform_padding(24.0).finish();
    super::beside::Beside::new(block, open, Default::default(), ask, *theme).finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_as_tall_as_it_says_up_to_the_limit() {
        let mut page = PageShared::new("x");
        assert_eq!(page.shown_height(), PLACEHOLDER_HEIGHT);
        assert!(page.grew(300.0, 0));
        assert!(!page.grew(300.2, 1));
        assert_eq!(page.shown_height(), 300.2);
        page.grew(5_000.0, 5_000);
        assert_eq!(page.shown_height(), MAX_PAGE_HEIGHT);
    }

    #[test]
    fn a_page_that_ran_away_grows_again_after_a_click() {
        let mut page = PageShared::new("x");
        for step in 0..40 {
            page.grew(step as f32 * 400.0, step * 20);
        }
        let stopped = page.height;
        assert!(!page.grew(stopped + 900.0, 2_000));
        page.used_ms = Some(3_000);
        assert!(page.grew(stopped + 900.0, 3_100));
    }

    #[test]
    fn a_picture_is_for_one_width_and_theme() {
        assert_eq!(look(700.2, &Theme::dark()), look(700.0, &Theme::dark()));
        assert_ne!(look(700.0, &Theme::dark()), look(700.0, &Theme::light()));
        assert_ne!(look(700.0, &Theme::dark()), look(640.0, &Theme::dark()));
    }
}
