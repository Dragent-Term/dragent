//! The tab keeping its box's unsent message on disk, a moment after it changes.

use std::time::Duration;

use uuid::Uuid;
use warpui::r#async::Timer;
use warpui::{UpdateView, ViewAsRef, ViewContext};

use super::drafts;
use super::view::{in_background, ChatTabView};

/// Typing is written this long after it starts, not at every key.
const SOON: Duration = Duration::from_millis(400);

impl ChatTabView {
    fn draft_key(&self) -> Uuid {
        self.chat_id().unwrap_or_else(|| self.pane_uuid())
    }

    pub(super) fn load_draft(&mut self, ctx: &mut ViewContext<Self>) {
        // It may have been typed before the chat was started.
        let keys = [self.draft_key(), self.pane_uuid()];
        in_background(
            ctx,
            move || drafts::load(&keys),
            |view, found, ctx| {
                view.keeper.ready = true;
                if let Some((key, draft)) = found {
                    let typed = !view.message_box.as_ref(ctx).draft(ctx).is_empty();
                    view.keeper.kept = Some((key, draft.clone()));
                    if !typed {
                        ctx.update_view(&view.message_box.clone(), |message_box, ctx| {
                            message_box.restore_draft(draft, ctx)
                        });
                    }
                }
                view.draft_changed(ctx);
            },
        );
    }

    pub(super) fn draft_changed(&mut self, ctx: &mut ViewContext<Self>) {
        self.note_answers(ctx);
        if !self.keeper.ready || std::mem::replace(&mut self.keeper.busy, true) {
            return;
        }
        ctx.spawn(Timer::after(SOON), |view, _, ctx| view.keep_draft(ctx));
    }

    fn keep_draft(&mut self, ctx: &mut ViewContext<Self>) {
        let now = (self.draft_key(), self.message_box.as_ref(ctx).draft(ctx));
        let same = match &self.keeper.kept {
            Some(kept) => *kept == now,
            None => now.1.is_empty(),
        };
        if same {
            self.keeper.busy = false;
            return;
        }
        let before = self.keeper.kept.as_ref().map(|(key, _)| *key);
        in_background(
            ctx,
            move || {
                drafts::keep(now.0, before, &now.1);
                now
            },
            |view, now, ctx| {
                view.keeper.kept = Some(now);
                view.keeper.busy = false;
                // It may have changed while this was written.
                view.draft_changed(ctx);
            },
        );
    }
}
