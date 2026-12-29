//! The keys of the tab: the picture viewer's, finding words, and number keys
//! that answer a question.

use warpui::elements::{Element, Point, SizeConstraint};
use warpui::geometry::vector::Vector2F;
use warpui::{
    AfterLayoutContext, AppContext, EventContext, LayoutContext, PaintContext, ViewAsRef,
    ViewHandle,
};
use warpui_core::event::{DispatchedEvent, Event};
use warpui_core::keymap::Keystroke;

use super::acts::{Act, Tell};
use super::find::FindAct;
use super::side::SideAct;
use crate::chat::actions::ChatAction;
use crate::chat::composer::ChatComposer;
use crate::chat::media;
use crate::workspace::InputEditor;

/// Sees the keys before the message box: the viewer's, and number keys that
/// answer a question while the box is empty.
pub(super) struct Keys {
    pub child: Box<dyn Element>,
    pub focus: warpui::FocusHandle,
    pub message_box: ViewHandle<ChatComposer>,
    /// The box on a subagent's page.
    pub agent_box: ViewHandle<ChatComposer>,
    /// The open side chat's box.
    pub side_box: Option<ViewHandle<ChatComposer>>,
    /// The words to find, while the find bar is open.
    pub find: Option<ViewHandle<InputEditor>>,
    pub viewing: bool,
    /// The menu of a right click is open.
    pub menu: bool,
    /// Choices of the open question, 0 when there is none.
    pub choices: usize,
    /// Enter moves the open form on.
    pub filling: bool,
    /// The field for the person's own answer.
    pub own_words: ViewHandle<InputEditor>,
    /// What Escape does while a subagent's conversation or a page is shown.
    pub way_back: Option<Act>,
    /// Words of the conversation are highlighted.
    pub highlighted: bool,
    pub tell: Tell,
}

impl Keys {
    /// The copy keys, for the highlighted words. Asked after the message box,
    /// which copies what is selected in it.
    fn copies(&self, event: &Event, app: &AppContext) -> bool {
        let Event::KeyDown { keystroke: key, is_composing: false, .. } = event else {
            return false;
        };
        let asked = if cfg!(target_os = "macos") {
            key.cmd && !key.ctrl
        } else {
            key.ctrl && !key.cmd
        };
        let here = || {
            self.focus.is_focused(app)
                || self.message_box.as_ref(app).has_focus(app)
                || self.agent_box.as_ref(app).has_focus(app)
        };
        self.highlighted && asked && !key.alt && key.key.eq_ignore_ascii_case("c") && here()
    }

    /// The side chat's keys, from the main chat. In the side chat the main one
    /// sees them first.
    fn toggles_side(&self, key: &Keystroke, app: &AppContext) -> bool {
        let command = if cfg!(target_os = "macos") {
            key.cmd && !key.ctrl
        } else {
            key.ctrl && !key.cmd
        };
        let asked = command && key.alt && !key.shift && key.key.eq_ignore_ascii_case("s");
        asked
            && !self.viewing
            && (self.focus.is_focused(app)
                || self.message_box.as_ref(app).has_focus(app)
                || self.side_box.as_ref().is_some_and(|side| side.as_ref(app).has_focus(app)))
    }

    fn meant_here(&self, event: &Event, app: &AppContext) -> Option<Act> {
        let Event::KeyDown {
            keystroke,
            is_composing: false,
            ..
        } = event
        else {
            return None;
        };
        if let Some(act) = self.finding(keystroke, app) {
            return Some(Act::Find(act));
        }
        if self.menu && keystroke.key == "escape" {
            return Some(Act::MenuClose);
        }
        if self.toggles_side(keystroke, app) {
            return Some(Act::Side(SideAct::Toggle));
        }
        if keystroke.cmd || keystroke.ctrl || keystroke.alt || keystroke.meta {
            return None;
        }
        if self.viewing {
            // The viewer took the keyboard to the tab itself.
            if !self.focus.is_focused(app) {
                return None;
            }
            return media::key_action(&keystroke.key).map(Act::Viewer);
        }
        let leaves = || self.focus.is_focused(app) || self.agent_box.as_ref(app).escape_leaves(app);
        if self.way_back.is_some() && keystroke.key == "escape" && leaves() {
            return self.way_back.clone();
        }
        if self.filling && matches!(keystroke.key.as_str(), "enter" | "numpadenter") && !keystroke.shift {
            let writing = self.own_words.as_ref(app).is_focused(app);
            if writing || self.message_box.as_ref(app).is_idle(app) {
                return Some(Act::Row(ChatAction::FormNext));
            }
        }
        let number: usize = keystroke.key.parse().ok()?;
        ((1..=self.choices).contains(&number) && self.message_box.as_ref(app).is_idle(app)).then_some(Act::Choose(number))
    }
}

impl Keys {
    /// A letter with the keyboard on nothing that takes it: it belongs in the
    /// message.
    fn typed(&self, event: &Event, app: &AppContext) -> Option<String> {
        let Event::KeyDown { keystroke: key, is_composing: false, .. } = event else {
            return None;
        };
        let bare = !(key.cmd || key.ctrl || key.alt || key.meta);
        let letter = key.key.chars().count() == 1 && !key.key.trim().is_empty();
        let nowhere = self.focus.is_focused(app) || self.message_box.as_ref(app).was_left(app);
        let open = self.viewing || self.menu || self.way_back.is_some();
        (bare && letter && nowhere && !open).then(|| key.key.clone())
    }

    fn finding(&self, key: &Keystroke, app: &AppContext) -> Option<FindAct> {
        let typing = self
            .find
            .as_ref()
            .is_some_and(|find| find.as_ref(app).is_focused(app));
        let here = typing
            || self.focus.is_focused(app)
            || self.message_box.as_ref(app).has_focus(app);
        if !here || self.viewing || key.alt {
            return None;
        }
        let command = if cfg!(target_os = "macos") {
            key.cmd && !key.ctrl
        } else {
            key.ctrl
        };
        let back = if key.shift { -1 } else { 1 };
        match key.key.to_lowercase().as_str() {
            "f" if command && !key.shift => Some(FindAct::Open),
            "g" if command && self.find.is_some() => Some(FindAct::Step(back)),
            "enter" | "numpadenter" if typing => Some(FindAct::Step(back)),
            "escape" if typing => Some(FindAct::Close),
            _ => None,
        }
    }
}

impl Element for Keys {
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
        if let Some(act) = self.meant_here(event.raw_event(), app) {
            self.tell.act(act);
            return true;
        }
        let handled = self.child.dispatch_event(event, ctx, app);
        if handled && matches!(event.raw_event(), Event::ScrollWheel { .. }) {
            self.tell.act(Act::Scrolled);
        }
        if !handled && self.copies(event.raw_event(), app) {
            self.tell.act(Act::CopySelected);
            return true;
        }
        if !handled {
            if let Some(text) = self.typed(event.raw_event(), app) {
                self.tell.act(Act::Typed(text));
                return true;
            }
        }
        handled
    }

    fn size(&self) -> Option<Vector2F> {
        self.child.size()
    }

    fn origin(&self) -> Option<Point> {
        self.child.origin()
    }
}
