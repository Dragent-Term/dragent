//! Coming back to a large chat that has been idle for long: the agent reads
//! all of it again for the next message, so having it summed up first is
//! offered above the message box.

use std::sync::Arc;

use dragent_host::chat::{ChatEvent, ChatRequest, Entry};
use warpui::elements::{CrossAxisAlignment, Element, Flex, ParentElement, Text, Wrap};
use warpui::{UpdateView as _, ViewAsRef as _, ViewContext};

use super::acts::Act;
use super::view::{now_ms, ChatTabView};
use super::welcome::{boxed, button, Look};
use crate::theme::type_scale;

/// Claude keeps a conversation ready for about this long.
const IDLE_MS: i64 = 60 * 60 * 1000;
/// Tokens from which reading it all again is worth a thought.
const LARGE: u64 = 200_000;

#[derive(Default)]
pub(super) struct CompactFirst {
    /// The message being sent waits until the conversation is summed up.
    wanted: bool,
    /// The newest entry when the person said to keep it whole.
    kept_at: Option<u64>,
}

/// The tokens the agent would read again, when that is many and long ago.
fn large_and_idle(entries: &[Arc<Entry>], now: i64) -> Option<u64> {
    let last = entries.last()?;
    if now.saturating_sub(last.at_ms) < IDLE_MS {
        return None;
    }
    let used = entries.iter().rev().find_map(|entry| match &entry.event {
        ChatEvent::ContextUsed { used, .. } => Some(*used),
        // What was counted before is no longer what it holds.
        ChatEvent::Compacted
        | ChatEvent::NewSession
        | ChatEvent::HandedOver { .. }
        | ChatEvent::WentBack { .. } => Some(0),
        _ => None,
    })?;
    (used >= LARGE).then_some(used)
}

impl ChatTabView {
    pub(super) fn to_compact(&self) -> Option<u64> {
        let chat = self.chat.chat()?;
        let rests = !self.chat.working() && chat.waiting.is_empty() && self.hand_over.is_none();
        let kept = self.compacting.kept_at == self.chat.entries().last().map(|entry| entry.seq);
        if chat.agent != "claude" || !rests || kept || self.is_share_guest() {
            return None;
        }
        large_and_idle(self.chat.entries(), now_ms())
    }

    /// Send what is in the box once the conversation is summed up.
    pub(super) fn compact_and_send(&mut self, ctx: &mut ViewContext<Self>) {
        let draft = self.message_box.as_ref(ctx).draft(ctx);
        if draft.is_empty() {
            self.notice = Some(crate::i18n::translate(
                "chat.compact-first.write",
                "Write your message first, then compact and send.",
            ));
            self.focus_box(ctx);
            return ctx.notify();
        }
        self.compacting.wanted = true;
        self.message_box.update(ctx, |message_box, ctx| message_box.send(false, ctx));
    }

    /// Whether the message about to be sent comes after a summing up, which
    /// is asked for here.
    pub(super) fn compact_before_send(&mut self) -> bool {
        let wanted = std::mem::take(&mut self.compacting.wanted);
        if wanted {
            self.ask(self.chat.id(), |chat| ChatRequest::Compact { chat });
        }
        wanted
    }

    pub(super) fn forget_compact_first(&mut self) {
        self.compacting.wanted = false;
    }

    pub(super) fn keep_whole(&mut self, ctx: &mut ViewContext<Self>) {
        self.compacting.kept_at = self.chat.entries().last().map(|entry| entry.seq);
        ctx.notify();
    }

    pub(super) fn compact_offer(&self, look: &Look<'_>) -> Option<Box<dyn Element>> {
        let tokens = self.to_compact()?;
        let words = crate::i18n::translate_fmt(
            "chat.compact-first.words",
            "This chat is large ({tokens} tokens) and has been idle for a while. Summing it up first uses less of your plan.",
            &[("tokens", crate::chat::composer::token_count(tokens).as_str())],
        );
        let words = Text::new(words, look.ui, type_scale::body())
            .with_color(look.theme.main_text())
            .soft_wrap(true)
            .finish();
        let buttons = Wrap::row()
            .with_spacing(8.0)
            .with_run_spacing(8.0)
            .with_child(button(
                look,
                "keep-whole",
                crate::i18n::translate("chat.compact-first.keep", "Keep it whole"),
                false,
                Act::KeepWhole,
            ))
            .with_child(button(
                look,
                "compact-and-send",
                crate::i18n::translate("chat.compact-first.send", "Compact and send"),
                true,
                Act::CompactAndSend,
            ))
            .finish();
        let column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(9.0)
            .with_child(words)
            .with_child(buttons)
            .finish();
        Some(boxed(look, column))
    }

    /// For the interface previews: as if left alone since yesterday.
    pub(crate) fn preview_idle(&mut self) {
        self.chat.preview_idle(LARGE + 50_000, IDLE_MS * 20);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::entry;
    use super::*;

    #[test]
    fn only_a_large_chat_left_alone_is_offered_it() {
        let used = |seq, used| entry(seq, 1, ChatEvent::ContextUsed { used, size: 1_000_000, parts: Vec::new() });
        let all = |entries: Vec<Entry>| entries.into_iter().map(Arc::new).collect::<Vec<_>>();
        let long_after = IDLE_MS + 60_000;
        assert_eq!(large_and_idle(&all(vec![used(1, 250_000)]), long_after), Some(250_000));
        assert_eq!(large_and_idle(&all(vec![used(1, 250_000)]), 60_000), None);
        assert_eq!(large_and_idle(&all(vec![used(1, 90_000)]), long_after), None);
        let summed_up = vec![used(1, 250_000), entry(2, 1, ChatEvent::Compacted)];
        assert_eq!(large_and_idle(&all(summed_up), long_after), None);
        assert_eq!(large_and_idle(&[], long_after), None);
    }
}
