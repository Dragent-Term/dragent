//! "Copied to clipboard" toast shown when highlighting text copies it.
//!
//! Highlight-to-copy has no other feedback, so, like terminal agents do, a
//! small toast in the pane's top-right corner confirms each copy: a panel
//! with accent bars on its left and right edges. A new copy restarts its
//! time; it never stacks.

use std::time::Duration;

use warpui::elements::{
    ChildAnchor, Container, Element, OffsetPositioning, ParentAnchor, ParentElement,
    ParentOffsetBounds, Stack, Text,
};
use warpui::ViewContext;
use warpui_core::scene::Border;

use super::terminal_view::TerminalView;

/// How long the toast stays up after the last copy.
pub(crate) const COPIED_TOAST_FOR: Duration = Duration::from_millis(2500);

#[derive(Default)]
pub(crate) struct CopiedToast {
    visible: bool,
    generation: u64,
}

impl CopiedToast {
    /// Shows the toast; pass the returned generation to `expire`.
    pub(crate) fn show(&mut self) -> u64 {
        self.visible = true;
        self.generation += 1;
        self.generation
    }

    /// Hides the toast shown as `generation`, unless a later copy restarted
    /// it. Returns whether anything changed.
    pub(crate) fn expire(&mut self, generation: u64) -> bool {
        if self.generation != generation || !self.visible {
            return false;
        }
        self.visible = false;
        true
    }

    pub(crate) fn visible(&self) -> bool {
        self.visible
    }
}

impl TerminalView {
    /// Copies highlighted `text`; confirms with the toast when anything
    /// reached the clipboard.
    /// The selection areas report while the mouse is still down (when the
    /// selection starts, and while dragging past the window edge); only the
    /// report after the button is released copies and shows the toast.
    pub(crate) fn copy_highlighted(&mut self, text: String, ctx: &mut ViewContext<Self>) {
        if self.block_selectable_handle.is_selecting() || self.side_selectable.is_selecting() {
            return;
        }
        // Of an agent's block, or of the terminal's own text: one bar.
        match self.words_were_chosen(&text) {
            true => self.quote_bar = None,
            false => self.show_quote_bar(&text, ctx),
        }
        if self.write_output_clipboard(text, ctx) {
            self.show_copied_toast(ctx);
        }
    }

    pub(crate) fn show_copied_toast(&mut self, ctx: &mut ViewContext<Self>) {
        let generation = self.copied_toast.show();
        ctx.spawn(
            warpui::r#async::Timer::after(COPIED_TOAST_FOR),
            move |view, _, ctx| {
                if view.copied_toast.expire(generation) {
                    ctx.notify();
                }
            },
        );
        ctx.notify();
    }

    /// `root` with the toast floated over its top-right corner, when shown.
    pub(crate) fn with_copied_toast(&self, root: Box<dyn Element>) -> Box<dyn Element> {
        if !self.copied_toast.visible() {
            return root;
        }
        let theme = self.theme;
        let bar = Border::new(4.0)
            .with_sides(false, true, false, true)
            .with_border_color(theme.accent);
        let toast = Container::new(
            Text::new(
                crate::i18n::translate_static("chat.tab.copied", "Copied to clipboard"),
                crate::fonts::ui_role(self.mono_family),
                crate::theme::type_scale::title(),
            )
            .with_color(theme.main_text())
            .finish(),
        )
        .with_padding_left(22.0)
        .with_padding_right(22.0)
        .with_padding_top(14.0)
        .with_padding_bottom(14.0)
        .with_background_color(theme.surface_1())
        .with_border(bar)
        .finish();
        let offset = OffsetPositioning::offset_from_parent(
            warpui::geometry::vector::vec2f(-16.0, 16.0),
            ParentOffsetBounds::ParentBySize,
            ParentAnchor::TopRight,
            ChildAnchor::TopRight,
        );
        Box::new(
            Stack::new()
                .with_child(root)
                .with_positioned_child(toast, offset),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_copy_keeps_the_toast_up() {
        let mut toast = CopiedToast::default();
        let first = toast.show();
        let second = toast.show();
        assert!(
            !toast.expire(first),
            "the first timer must not hide the second copy"
        );
        assert!(toast.visible());
        assert!(toast.expire(second));
        assert!(!toast.visible());
    }
}
