//! The box's own chords. They are bound to the box, so they win over what the
//! window does with the same keys while the keyboard is here.

use warpui::keymap::macros::*;
use warpui::keymap::FixedBinding;
use warpui::{AppContext, UpdateView as _, ViewContext};

use super::draft;
use super::{ChatComposer, ComposerAction};

pub fn register(ctx: &mut AppContext) {
    ctx.register_fixed_bindings([
        FixedBinding::new("cmdorctrl-s", ComposerAction::PutAside, id!("ChatComposer")),
        FixedBinding::new(
            "cmdorctrl-shift-enter",
            ComposerAction::SendOldest,
            id!("ChatComposer"),
        ),
    ]);
}

impl ChatComposer {
    /// Option/Alt+Up at the start of the message: change the one queued last.
    pub(super) fn edit_newest_waiting(&mut self, ctx: &mut ViewContext<Self>) {
        let start = self.editor.as_ref(ctx).cursor_char_index() == 0;
        let newest = self.waiting().last().map(|entry| entry.id);
        if let Some(id) = newest.filter(|_| start && !self.guest) {
            self.start_edit(id, ctx);
            self.changed(ctx);
        }
    }

    /// The message that has waited longest goes into the running turn, or
    /// what was held goes on.
    pub(super) fn send_oldest(&mut self, ctx: &mut ViewContext<Self>) {
        use warpui::TypedActionView as _;
        let Some(id) = self.waiting().first().map(|entry| entry.id) else {
            return;
        };
        if self.paused().is_some() && !self.state.working {
            return self.handle_action(&ComposerAction::Resume, ctx);
        }
        if self.can_send_now() {
            return self.send_now(id, ctx);
        }
        if self.state.working {
            self.notice = Some(crate::i18n::translate(
                "chat.waiting.cannot-join",
                "This agent can't take a message while it works. It gets it when this turn ends.",
            ));
        }
    }

    /// Paste the words into the message, also when there are very many.
    pub(super) fn paste_words(&mut self, ctx: &mut ViewContext<Self>) {
        let words = ctx.clipboard().read().plain_text;
        if words.is_empty() {
            return;
        }
        let room = draft::LONGEST_MESSAGE.saturating_sub(self.text(ctx).len());
        if words.len() > room {
            self.notice = Some(crate::i18n::translate(
                "chat.composer.too-long-to-paste",
                "That is too long for one message. Paste it normally and it goes as a file.",
            ));
            return;
        }
        ctx.update_view(&self.editor, |editor, ectx| editor.paste_clipboard(ectx));
        // Asked for, so it isn't made a file when the change is heard of.
        self.seen_text = self.text(ctx);
    }
}
