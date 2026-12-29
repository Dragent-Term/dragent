//! Highlighted words of the conversation, and the bar over them: copy them,
//! put them in the message as a quote, or ask about them somewhere else.

use std::cell::Cell;
use std::rc::Rc;

use warpui::elements::{
    Border, ChildAnchor, Container, CornerRadius, CrossAxisAlignment, DropShadow, Element, Flex,
    Hoverable, MainAxisSize, OffsetPositioning, ParentAnchor, ParentElement, ParentOffsetBounds,
    Point, Radius, SizeConstraint, Stack, Text,
};
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::platform::Cursor;
use warpui::{
    AfterLayoutContext, AppContext, EventContext, LayoutContext, PaintContext, UpdateView,
    ViewContext,
};
use warpui_core::clipboard::ClipboardContent;
use warpui_core::event::{DispatchedEvent, Event};

use super::acts::{Act, Tell};
use super::view::{ChatTabEvent, ChatTabView};
use super::welcome::{mouse, Look};
use crate::chat::actions::ChatAction;
use crate::icons::{render_icon, AppIcon};
use crate::theme::type_scale;

/// How far the bar keeps from the line it is about.
const GAP: f32 = 16.0;
/// The room the bar needs over the words.
const ROOM: f32 = 48.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HighlightAct {
    Copy,
    /// Into this message box, as a quote.
    Quote,
    /// Into the main chat's box, from its side chat.
    QuoteInMain,
    /// Into the side chat's box.
    AskAside,
    /// Into the box of a new chat.
    NewChat,
    /// Read the conversation aloud from there.
    ReadFrom,
}

/// The words highlighted now.
#[derive(Default)]
pub struct Highlight {
    words: Option<String>,
    /// The bar is up, over (or under) the words from the first to the second
    /// of these places. It goes when they scroll away from it.
    bar: Option<(Vector2F, Vector2F)>,
    /// Where the pointer was last pressed and let go, in the conversation.
    pub pointer: Rc<Cell<(Vector2F, Vector2F)>>,
}

impl Highlight {
    pub fn words(&self) -> Option<&str> {
        self.words.as_deref()
    }

    #[cfg(test)]
    pub fn has_bar(&self) -> bool {
        self.bar.is_some()
    }

    pub fn forget(&mut self) {
        self.words = None;
        self.bar = None;
    }

    /// The conversation moved under the bar.
    pub fn hide_bar(&mut self) {
        self.bar = None;
    }
}

impl ChatTabView {
    pub(super) fn highlighted_words(&self) -> Option<&str> {
        self.highlight.words()
    }

    pub(super) fn selected(&mut self, words: Option<String>, ctx: &mut ViewContext<Self>) {
        let Some(words) = words else {
            self.highlight.forget();
            return ctx.notify();
        };
        // Only once the button is up, and not for the same words again: a
        // click elsewhere tells of those too.
        if self.rows.selection.is_selecting()
            || words.trim().is_empty()
            || self.highlighted_words() == Some(words.as_str())
        {
            return;
        }
        let pointer = self.highlight.pointer.get();
        self.highlight.words = Some(words);
        if self.is_share_guest() {
            // A guest has no bar.
            return self.copy_highlighted(ctx);
        }
        self.highlight.bar = Some(pointer);
        // The copy keys go where the highlight is.
        if !ctx.focus_handle().is_focused_within(ctx) {
            self.focus_box(ctx);
        }
        ctx.notify();
    }

    pub(super) fn copy_highlighted(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(words) = self.highlighted_words().map(str::to_string) else {
            return;
        };
        ctx.clipboard().write(ClipboardContent::plain_text(words));
        self.highlight.hide_bar();
        self.show_toast(ctx);
        ctx.notify();
    }

    pub(super) fn highlight_act(&mut self, act: HighlightAct, ctx: &mut ViewContext<Self>) {
        if act == HighlightAct::Copy {
            return self.copy_highlighted(ctx);
        }
        let Some(words) = self.highlighted_words().map(str::to_string) else {
            return;
        };
        self.highlight.forget();
        self.rows.selection.clear();
        match act {
            HighlightAct::Copy => {}
            HighlightAct::ReadFrom => self.read_from(&words, ctx),
            HighlightAct::Quote => self.quote(&words, ctx),
            HighlightAct::QuoteInMain => ctx.emit(ChatTabEvent::QuoteInMain(words)),
            HighlightAct::AskAside => {
                self.act(Act::Row(ChatAction::AskAside { quote: Some(words) }), ctx)
            }
            HighlightAct::NewChat => ctx.emit(ChatTabEvent::NewChatAbout {
                agent: self.chat.agent().to_string(),
                words,
            }),
        }
        ctx.notify();
    }

    /// Add `text` to the message being written.
    pub fn write(&mut self, text: &str, ctx: &mut ViewContext<Self>) {
        self.message_box.update(ctx, |message_box, ctx| message_box.insert_text(text, ctx));
        ctx.notify();
    }

    /// Put `words` in the message box as a quote.
    pub fn quote(&mut self, words: &str, ctx: &mut ViewContext<Self>) {
        self.message_box
            .update(ctx, |message_box, ctx| message_box.quote(words, ctx));
        ctx.notify();
    }

    /// The conversation, noting where the pointer goes in it, with the bar.
    pub(super) fn with_highlight_bar(
        &self,
        conversation: Box<dyn Element>,
        look: &Look<'_>,
    ) -> Box<dyn Element> {
        let conversation = Pointer {
            child: conversation,
            at: self.highlight.pointer.clone(),
            commenting: self.commenting.dragging.clone(),
            tell: self.tell.clone(),
        };
        let stack = Stack::new().with_child(Box::new(conversation) as Box<dyn Element>);
        let Some((from, to)) = self.highlight.bar else {
            return stack.finish();
        };
        let middle = (from.x() + to.x()) / 2.0;
        let top = from.y().min(to.y());
        let (at, anchor) = if top >= ROOM {
            (vec2f(middle, top - GAP), ChildAnchor::BottomMiddle)
        } else {
            let bottom = from.y().max(to.y());
            (vec2f(middle, bottom + GAP), ChildAnchor::TopMiddle)
        };
        stack
            .with_positioned_child(
                self.bar(look),
                OffsetPositioning::offset_from_parent(
                    at,
                    ParentOffsetBounds::ParentByPosition,
                    ParentAnchor::TopLeft,
                    anchor,
                ),
            )
            .finish()
    }

    fn bar(&self, look: &Look<'_>) -> Box<dyn Element> {
        let theme = look.theme;
        let side = self.is_side();
        // A subagent's own box takes no quotes.
        let inside = self.chat.viewing().is_some();
        let mut row = Flex::row()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(2.0)
            .with_child(button(
                look,
                AppIcon::Copy,
                crate::i18n::translate("chat.highlight.copy", "Copy"),
                HighlightAct::Copy,
            ));
        if !inside {
            let words = if side {
                crate::i18n::translate("chat.highlight.quote", "Quote")
            } else {
                crate::i18n::translate("chat.highlight.add", "Add to chat")
            };
            row = row.with_child(button(look, AppIcon::Quote, words, HighlightAct::Quote));
        }
        if side {
            row = row.with_child(button(
                look,
                AppIcon::MessageSquare,
                crate::i18n::translate("chat.highlight.add-main", "Add to main chat"),
                HighlightAct::QuoteInMain,
            ));
        } else if !inside {
            row = row.with_child(button(
                look,
                AppIcon::LayoutRight,
                crate::i18n::translate("chat.highlight.aside", "Ask in side chat"),
                HighlightAct::AskAside,
            ));
        }
        row = row.with_child(button(
            look,
            AppIcon::Plus,
            crate::i18n::translate("chat.highlight.new-chat", "New chat"),
            HighlightAct::NewChat,
        ));
        #[cfg(not(target_family = "wasm"))]
        {
            row = row.with_child(button(
                look,
                AppIcon::Asset("icons/speaker.svg"),
                crate::i18n::translate("chat.highlight.read-from", "Read from here"),
                HighlightAct::ReadFrom,
            ));
        }
        Container::new(row.finish())
            .with_uniform_padding(3.0)
            .with_background_color(theme.surface_2())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
            .with_drop_shadow(DropShadow {
                color: theme.shadow(90),
                offset: vec2f(0.0, 3.0),
                blur_radius: 14.0,
                spread_radius: 0.0,
            })
            .finish()
    }

    /// For the interface previews: words highlighted, with the bar over them.
    pub(super) fn preview_highlight(&mut self, words: &str, from: Vector2F, to: Vector2F) {
        self.highlight.words = Some(words.to_string());
        self.highlight.bar = Some((from, to));
    }
}

fn button(look: &Look<'_>, icon: AppIcon, label: String, act: HighlightAct) -> Box<dyn Element> {
    let (theme, ui, tell) = (look.theme, look.ui, look.tell.clone());
    Hoverable::new(mouse(look, &format!("highlight:{act:?}")), move |state| {
        let row = Flex::row()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(render_icon(icon, theme.sub_text(), 12.0))
            .with_child(
                Text::new(label, ui, type_scale::small())
                    .with_color(theme.main_text())
                    .soft_wrap(false)
                    .finish(),
            )
            .finish();
        Container::new(row)
            .with_horizontal_padding(8.0)
            .with_vertical_padding(5.0)
            .with_background_color(if state.is_hovered() {
                theme.surface_3()
            } else {
                theme.surface_2()
            })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
            .finish()
    })
    .with_cursor(Cursor::PointingHand)
    // On the press: letting go would first take the highlight away.
    .on_mouse_down(move |_, _, _| tell.act(Act::Highlight(act)))
    .finish()
}

/// Notes where the pointer is pressed and let go.
struct Pointer {
    child: Box<dyn Element>,
    at: Rc<Cell<(Vector2F, Vector2F)>>,
    /// Lines of a diff are being picked to comment on.
    commenting: Rc<Cell<bool>>,
    tell: Tell,
}

impl Element for Pointer {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        self.child.layout(constraint, ctx, app)
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.child.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.child.paint(origin, ctx, app);
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        if let Some(origin) = self.child.origin() {
            let (pressed, let_go) = self.at.get();
            match event.raw_event() {
                Event::LeftMouseDown { position, .. } => {
                    self.at.set((*position - origin.xy(), let_go))
                }
                Event::LeftMouseUp { position, .. } => {
                    self.at.set((pressed, *position - origin.xy()))
                }
                _ => {}
            }
        }
        // Wherever it is let go, the lines picked so far are the ones meant.
        if matches!(event.raw_event(), Event::LeftMouseUp { .. }) && self.commenting.take() {
            self.tell.act(Act::Row(ChatAction::CommentWrite));
        }
        self.child.dispatch_event(event, ctx, app)
    }

    fn size(&self) -> Option<Vector2F> {
        self.child.size()
    }

    fn origin(&self) -> Option<Point> {
        self.child.origin()
    }

    fn as_selectable_element(&self) -> Option<&dyn warpui_core::elements::SelectableElement> {
        self.child.as_selectable_element()
    }
}
