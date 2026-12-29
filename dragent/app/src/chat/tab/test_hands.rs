//! What tests do to a chat tab and read from it.

use warpui::{AppContext, UpdateView, ViewContext};

use super::link::Heard;
use super::state::News;
use super::view::ChatTabView;
use crate::theme::Theme;

impl ChatTabView {
    pub fn hear_news(&mut self, news: News, ctx: &mut ViewContext<Self>) {
        self.hear(Heard::News(news), ctx);
        self.settle(ctx);
    }

    pub(super) fn drawn_views(&self, app: &AppContext) -> Vec<warpui::EntityId> {
        let mut views = vec![self.message_box.id(), self.agent_box.id()];
        views.extend(self.message_box.as_ref(app).field_ids());
        views.push(self.commenting.field().id());
        if self.chat.form().is_some() {
            views.push(self.answer_field().id());
        }
        if let Some(side) = &self.side.view {
            views.push(side.id());
        }
        views
    }

    pub fn is_shown_for_test(&self) -> bool {
        self.active
    }

    pub(super) fn loaded(&self) -> bool {
        self.chat.loaded()
    }

    pub(super) fn first_seq(&self) -> Option<u64> {
        self.chat.first_seq()
    }

    pub(super) fn has_row(&self, key: &str) -> bool {
        self.rows.transcript().has_row(key)
    }

    pub(super) fn focus_for_test(&self, ctx: &mut ViewContext<Self>) {
        self.focus_box(ctx);
    }

    pub(super) fn type_for_test(&mut self, text: &str, ctx: &mut ViewContext<Self>) {
        self.message_box
            .update(ctx, |view, ctx| view.insert_text(text, ctx));
    }

    pub(super) fn clear_for_test(&mut self, ctx: &mut ViewContext<Self>) {
        self.message_box.update(ctx, |view, ctx| {
            view.take_draft(ctx);
        });
    }

    pub fn quotes_for_test(&self, app: &AppContext) -> Vec<String> {
        self.message_box.as_ref(app).draft(app).quotes
    }

    pub fn theme(&self) -> Theme {
        self.theme
    }
}
