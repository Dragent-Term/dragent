//! Richer links in agent replies: files that are there become chips, pull
//! requests and issues carry their state, web pages preview on hover, and
//! the pull requests a turn opened stand as a card under the reply.
//!
//! [`LinkCards`] is the one entry point the chat tab drives: it sets the
//! renderer's link scope ([`LinkCards::scope`]), learns what is there in
//! the background, and draws the open hover card over the conversation
//! ([`LinkCards::overlay`]).

pub mod card;
pub mod page;
pub mod pull;
mod store;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use warpui::elements::{Container, Element, Hoverable, ParentElement, SizeConstraint};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::{AfterLayoutContext, AppContext, EventContext, LayoutContext, PaintContext};
use warpui_core::elements::MouseStateHandle;
use warpui_core::event::{DispatchedEvent, Event};
use warpui_core::scene::ClipBounds;

use dragent_viewer::terminal::render::markdown_links::{link_scope, LinkScope};
use dragent_viewer::terminal::view::actions::TerminalAction;

use crate::theme::Theme;
use store::{HoverKind, Store};

pub struct LinkCards {
    store: RefCell<Store>,
    card_mouse: MouseStateHandle,
}

impl LinkCards {
    /// A chat in `folder`. Whether the folder is local, and the project's
    /// repository, are found in the background.
    /// What was found is to be taken in with [`Self::poll`] at each wake-up.
    pub fn new(folder: PathBuf) -> (Self, async_channel::Receiver<()>) {
        let (store, found) = Store::new(folder);
        let cards = LinkCards { store: RefCell::new(store), card_mouse: Default::default() };
        (cards, found)
    }

    /// Take in what the background found. `true` when what is drawn should
    /// change (a file now known there, a pull tone fetched).
    pub fn poll(&self) -> bool {
        self.store.borrow_mut().poll()
    }

    /// Note the links in one settled reply: files to look up, pull requests
    /// to read. Background work, batched.
    pub fn scan(&self, key: &str, text: &str) {
        self.store.borrow_mut().scan(key, text);
    }

    /// The renderer reads what this chat knows until the guard goes. Hover
    /// reaches the tab as a `TerminalAction`.
    pub fn scope(&self) -> LinkScope {
        let hover: Rc<dyn Fn(&str, bool, Vector2F, &mut EventContext)> =
            Rc::new(|to, entered, at, ctx| {
                ctx.dispatch_typed_action(TerminalAction::LinkHover {
                    url: to.to_string(),
                    at,
                    entered,
                });
            });
        link_scope(self.store.borrow().scope_data(Some(hover)))
    }

    /// The card of a pull request a turn opened.
    pub fn opened(
        &self,
        pull: &pull::PullRef,
        mouse: MouseStateHandle,
        theme: &Theme,
        ui: FamilyId,
        mono: FamilyId,
    ) -> Box<dyn Element> {
        let mut store = self.store.borrow_mut();
        store.queue_pull(pull.clone());
        card::pull_card(pull, store.pull_info(pull), theme, ui, mono, mouse)
    }

    pub fn set_window(&self, window: (f32, f32)) {
        self.store.borrow_mut().set_window(window);
    }

    /// The pointer came onto a link.
    pub fn hover_enter(&self, target: &str, at: (f32, f32)) -> bool {
        self.store.borrow_mut().hover_enter(target, at)
    }

    /// The pointer left a link.
    pub fn hover_leave(&self, target: &str) {
        self.store.borrow_mut().hover_leave(target);
    }

    /// The pointer rested half a second: open its card. `true` when open.
    pub fn rest(&self, target: &str) -> bool {
        self.store.borrow_mut().rest(target)
    }

    /// The pointer is on the open card, or left it.
    pub fn card_hover(&self, on: bool) {
        self.store.borrow_mut().card_hover(on);
    }

    /// Close after the grace, unless the pointer is on the card. `true`
    /// when it closed.
    pub fn leave_check(&self, target: &str) -> bool {
        self.store.borrow_mut().leave_check(target)
    }

    pub fn clear_hover(&self) {
        self.store.borrow_mut().clear_hover();
    }

    pub fn hover_target(&self) -> Option<String> {
        self.store.borrow().hover_target()
    }

    /// A turn ended: look files and pull states up again.
    pub fn turn_ended(&self) {
        self.store.borrow_mut().turn_ended();
    }

    /// `root` with the open hover card over it, when one is open.
    pub fn overlay(
        &self,
        root: Box<dyn Element>,
        theme: Theme,
        ui: FamilyId,
        mono: FamilyId,
    ) -> Box<dyn Element> {
        let (card, anchor, window) = {
            let store = self.store.borrow();
            let Some(hover) = store.hover() else {
                return root;
            };
            if !hover.open {
                return root;
            }
            let card = match &hover.kind {
                HoverKind::Pull(reference) => match store.pull_info(reference) {
                    Some(info) => card::pull_hover_card(reference, info, &theme, ui, mono),
                    None => card::loading_card(&theme, ui),
                },
                HoverKind::Page(url) => match store.page_info(url) {
                    Some(info) => card::page_card(info, &theme, ui),
                    None => card::loading_card(&theme, ui),
                },
            };
            (card, hover.at, store.window())
        };
        let bridged = Container::new(card)
            .with_padding_top(card::BRIDGE)
            .with_padding_bottom(card::BRIDGE)
            .with_padding_left(card::BRIDGE)
            .with_padding_right(card::BRIDGE)
            .finish();
        let card = Hoverable::new(self.card_mouse.clone(), move |_| bridged)
            .on_hover(|on, ctx, _, _| {
                ctx.dispatch_typed_action(TerminalAction::LinkCardHover(on));
            })
            .finish();
        Box::new(Anchored {
            base: root,
            card: Some(card),
            anchor: vec2f(anchor.0, anchor.1),
            window: vec2f(window.0, window.1),
            card_size: None,
            placed: None,
            close: None,
        })
    }

    /// The size of the window the cards and menus are kept in.
    pub fn window(&self) -> Vector2F {
        let (width, height) = self.store.borrow().window();
        vec2f(width, height)
    }
}

/// `base` with `menu` over it where the pointer was, `at` in the window. A
/// press or a scroll beside it only calls `close`.
pub fn menu_over(
    base: Box<dyn Element>,
    menu: Box<dyn Element>,
    at: Vector2F,
    window: Vector2F,
    close: Box<dyn Fn(&mut EventContext)>,
) -> Box<dyn Element> {
    Box::new(Anchored {
        base,
        card: Some(menu),
        anchor: at,
        window,
        card_size: None,
        placed: None,
        close: Some(close),
    })
}

/// `base` with `card` painted over it beside `anchor`, clamped into the
/// window; events over the card go to the card first.
struct Anchored {
    base: Box<dyn Element>,
    card: Option<Box<dyn Element>>,
    /// Where the pointer is on the link, in window coordinates.
    anchor: Vector2F,
    window: Vector2F,
    card_size: Option<Vector2F>,
    /// (paint origin, card offset, card size) as last painted.
    placed: Option<(Vector2F, Vector2F, Vector2F)>,
    /// It is a menu: what a press beside it does.
    close: Option<Box<dyn Fn(&mut EventContext)>>,
}

impl Element for Anchored {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let size = self.base.layout(constraint, ctx, app);
        if let Some(card) = &mut self.card {
            self.card_size = Some(card.layout(
                SizeConstraint {
                    min: Vector2F::default(),
                    max: self.window,
                },
                ctx,
                app,
            ));
        }
        size
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.base.after_layout(ctx, app);
        if let Some(card) = &mut self.card {
            card.after_layout(ctx, app);
        }
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.base.paint(origin, ctx, app);
        if let (Some(card), Some(size)) = (&mut self.card, self.card_size) {
            let (x, y) = card::place(
                (self.anchor.x(), self.anchor.y()),
                (origin.x(), origin.y()),
                (self.window.x(), self.window.y()),
                (size.x(), size.y()),
            );
            let delta = vec2f(x, y);
            self.placed = Some((origin, delta, size));
            // Over all of the conversation, whose rows are layers of their own.
            ctx.scene.start_layer(ClipBounds::ActiveLayer);
            card.paint(origin + delta, ctx, app);
            ctx.scene.stop_layer();
        }
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        let mut handled = false;
        // Moves always reach the card, so its hover knows when the pointer
        // leaves it; clicks reach it only inside its bounds.
        let is_move = matches!(event.raw_event(), Event::MouseMoved { .. });
        let position = match event.raw_event() {
            Event::MouseMoved { position, .. }
            | Event::LeftMouseDown { position, .. }
            | Event::LeftMouseUp { position, .. } => Some(*position),
            Event::RightMouseDown { position, .. } | Event::ScrollWheel { position, .. }
                if self.close.is_some() =>
            {
                Some(*position)
            }
            _ => None,
        };
        if let (Some(card), Some((origin, delta, size))) = (&mut self.card, self.placed) {
            let corner = origin + delta;
            let inside = position.is_some_and(|position| {
                position.x() >= corner.x()
                    && position.x() < corner.x() + size.x()
                    && position.y() >= corner.y()
                    && position.y() < corner.y() + size.y()
            });
            if is_move || inside {
                handled = card.dispatch_event(event, ctx, app);
            }
            if let (Some(close), Some(_), false) = (&self.close, position, is_move) {
                let let_go = matches!(event.raw_event(), Event::LeftMouseUp { .. });
                if !inside && !let_go {
                    close(ctx);
                }
                // The letting go of the click that opened it included.
                return true;
            }
        }
        handled || self.base.dispatch_event(event, ctx, app)
    }

    fn size(&self) -> Option<Vector2F> {
        self.base.size()
    }

    fn origin(&self) -> Option<warpui::elements::Point> {
        self.base.origin()
    }
}
