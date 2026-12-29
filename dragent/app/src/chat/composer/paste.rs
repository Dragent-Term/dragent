//! The text field pastes text only. This sits around it and takes the paste
//! key first, so pictures, files and very long text become attachments.

use warpui::elements::{Element, Point};
use warpui::event::DispatchedEvent;
use warpui::geometry::vector::Vector2F;
use warpui::{
    AfterLayoutContext, AppContext, Event, EventContext, LayoutContext, PaintContext,
    SizeConstraint,
};

use super::keys::{self, Chord};
use super::ComposerAction;

pub(in crate::chat) struct PasteCatcher {
    child: Box<dyn Element>,
    /// Whether the field inside has the keyboard.
    field: Box<dyn Fn(&AppContext) -> bool>,
    /// What a paste does; true for the words alone.
    paste: Box<dyn Fn(&mut EventContext, bool)>,
    /// A suggestion shows in the empty box: Right takes it, as Tab does.
    suggests: bool,
}

impl PasteCatcher {
    pub(in crate::chat) fn new(
        child: Box<dyn Element>,
        field: impl Fn(&AppContext) -> bool + 'static,
    ) -> Self {
        Self {
            child,
            field: Box::new(field),
            paste: Box::new(|ctx, only_words| {
                ctx.dispatch_typed_action(if only_words {
                    ComposerAction::PasteWords
                } else {
                    ComposerAction::Paste
                })
            }),
            suggests: false,
        }
    }

    /// For a field that isn't the message box.
    pub(in crate::chat) fn on_paste(
        mut self,
        paste: impl Fn(&mut EventContext, bool) + 'static,
    ) -> Self {
        self.paste = Box::new(paste);
        self
    }

    pub(super) fn suggesting(mut self, on: bool) -> Self {
        self.suggests = on;
        self
    }
}

impl Element for PasteCatcher {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        self.child.layout(constraint, ctx, app)
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.child.after_layout(ctx, app)
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.child.paint(origin, ctx, app)
    }

    fn size(&self) -> Option<Vector2F> {
        self.child.size()
    }

    fn origin(&self) -> Option<Point> {
        self.child.origin()
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        if let Event::KeyDown { keystroke, .. } = event.raw_event() {
            let chord = Chord {
                shift: keystroke.shift,
                alt: keystroke.alt,
                cmd: keystroke.cmd,
                ctrl: keystroke.ctrl,
            };
            if keystroke.key.eq_ignore_ascii_case("v")
                && !chord.alt
                && keys::primary(chord, cfg!(target_os = "macos"))
                && (self.field)(app)
            {
                (self.paste)(ctx, chord.shift);
                return true;
            }
            let bare = !(chord.shift || chord.alt || chord.cmd || chord.ctrl);
            if self.suggests && bare && keystroke.key == "right" && (self.field)(app) {
                ctx.dispatch_typed_action(ComposerAction::TakeSuggestion);
                return true;
            }
        }
        self.child.dispatch_event(event, ctx, app)
    }
}
