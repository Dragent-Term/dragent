//! The messages waiting above the box, in the order they will be sent.

use std::fmt::Debug;

use warpui::elements::{
    AcceptedByDropTarget, ChildView, ClippedScrollable, ConstrainedBox, Container,
    CrossAxisAlignment, DragAxis, Draggable, DropTarget, DropTargetData, Element, Expanded, Flex,
    Hoverable, ParentElement, ScrollbarWidth, Text,
};
use warpui::AppContext;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::keys;
use super::render::{click, medium, ringed, words};
use super::view::Stop;
use super::{ChatComposer, ComposerAction};
use crate::icons::{render_icon, AppIcon};
use crate::theme::type_scale;
use dragent_host::chat::Waiting;

/// The list scrolls past this height.
const LIST_HEIGHT: f32 = 190.0;

/// Where a dragged row can be let go: another row's place.
#[derive(Debug)]
struct Place(usize);

impl DropTargetData for Place {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Plain,
    Outlined,
}

impl ChatComposer {
    fn word_button(
        &self,
        key: String,
        label: String,
        look: Look,
        stop: Option<Stop>,
        action: ComposerAction,
    ) -> Box<dyn Element> {
        let theme = self.theme;
        let font = self.ui_font();
        let focused = stop.is_some_and(|stop| self.at(&stop));
        let button = Hoverable::new(self.hover(key), move |state| {
            let color = if state.is_hovered() || focused || look == Look::Outlined {
                theme.main_text()
            } else {
                theme.sub_text()
            };
            let mut cell =
                Container::new(words(label.clone(), font, type_scale::small(), color).finish())
                    .with_padding_left(7.0)
                    .with_padding_right(7.0)
                    .with_padding_top(2.0)
                    .with_padding_bottom(2.0)
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)));
            if state.is_hovered() {
                cell = cell.with_background_color(theme.panel_background());
            }
            if look == Look::Outlined && !focused {
                cell = cell.with_border(Border::all(1.5).with_border_color(theme.outline()));
                return cell.finish();
            }
            ringed(cell.finish(), focused, 7.0, &theme)
        })
        .finish();
        click(button, action)
    }

    pub(super) fn render_waiting(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        let waiting = self.waiting();
        if waiting.is_empty() {
            return None;
        }
        let theme = self.theme;
        let mut rows = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for (index, entry) in waiting.iter().enumerate() {
            let editing = self
                .editing
                .as_ref()
                .is_some_and(|edit| edit.id == entry.id);
            let row = if editing {
                self.render_edit_row()
            } else {
                self.render_waiting_row(app, index, entry)
            };
            rows = rows.with_child(
                Container::new(row)
                    .with_border(Border::top(1.0).with_border_color(theme.outline()))
                    .finish(),
            );
        }
        let list = ClippedScrollable::vertical(
            self.waiting_scroll.clone(),
            rows.finish(),
            ScrollbarWidth::Auto,
            theme.disabled_text().into(),
            theme.sub_text().into(),
            theme.surface_1().into(),
        )
        .with_overlayed_scrollbar()
        .finish();
        Some(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(self.render_waiting_header(waiting.len()))
                .with_child(
                    ConstrainedBox::new(list)
                        .with_max_height(LIST_HEIGHT)
                        .finish(),
                )
                .finish(),
        )
    }

    fn render_waiting_header(&self, count: usize) -> Box<dyn Element> {
        let theme = self.theme;
        let font = self.ui_font();
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(
                words(
                    crate::i18n::translate_fmt("chat.waiting.count", "{count} waiting", &[("count", &count.to_string())]),
                    font,
                    type_scale::body(),
                    theme.main_text(),
                )
                .with_style(medium())
                .finish(),
            );
        match self.paused() {
            Some(reason) => {
                row = row
                    .with_child(render_icon(AppIcon::TriangleAlert, theme.ui_orange(), 13.0))
                    .with_child(Box::new(Expanded::new(
                        1.0,
                        Text::new(crate::i18n::translate_fmt("chat.waiting.paused", "Paused: {reason}", &[("reason", reason)]), font, type_scale::small())
                            .with_color(theme.ui_orange())
                            .finish(),
                    )))
                    .with_child(self.word_button(
                        "resume".into(),
                        crate::i18n::translate("chat.waiting.resume", "Resume"),
                        Look::Outlined,
                        Some(Stop::Resume),
                        ComposerAction::Resume,
                    ));
            }
            None => {
                let when: &str = crate::i18n::translate_static(
                    if self.state.working {
                        "chat.waiting.sends-when-turn-ends"
                    } else {
                        "chat.waiting.sends-next"
                    },
                    if self.state.working {
                        "Sends when this turn ends"
                    } else {
                        "Sends next"
                    },
                );
                row = row.with_child(Box::new(Expanded::new(
                    1.0,
                    words(when, font, type_scale::small(), theme.sub_text()).finish(),
                )));
            }
        }
        Container::new(row.finish())
            .with_padding_left(12.0)
            .with_padding_right(8.0)
            .with_padding_top(6.0)
            .with_padding_bottom(6.0)
            .finish()
    }

    fn render_waiting_row(
        &self,
        app: &AppContext,
        index: usize,
        entry: &Waiting,
    ) -> Box<dyn Element> {
        let theme = self.theme;
        let font = self.ui_font();
        let id = entry.id;
        let mut text = super::quotes::named_by(&entry.text).split_whitespace().collect::<Vec<_>>().join(" ");
        if text.is_empty() {
            text = crate::i18n::translate("chat.waiting.attached-files", "Attached files");
        }
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(render_icon(
                AppIcon::DotsVertical,
                theme.disabled_text(),
                13.0,
            ))
            .with_child(Box::new(Expanded::new(
                1.0,
                words(text, font, type_scale::body(), theme.main_text()).finish(),
            )));
        if !entry.files.is_empty() {
            let count = match entry.files.len() {
                1 => "1 file".to_string(),
                n => crate::i18n::translate_fmt(
                crate::terminal::ids::BLOCK_COUNT_FILES_OTHER,
                "{n} files",
                &[("n", &n.to_string())],
            ),
            };
            row =
                row.with_child(words(count, font, type_scale::small(), theme.sub_text()).finish());
        }
        if self.can_send_now() {
            // The chord sends the first one, while there is nothing typed.
            let hinted = index == 0 && !self.has_draft(app);
            let label = if hinted {
                let mac = cfg!(target_os = "macos");
                let chord = if self.state.steer_on_enter {
                    "↵"
                } else {
                    keys::other_enter_label(mac)
                };
                crate::i18n::translate_fmt("chat.waiting.send-now-chord", "Send now {chord}", &[("chord", chord)])
            } else {
                crate::i18n::translate("chat.waiting.send-now", "Send now")
            };
            row = row.with_child(self.word_button(
                format!("now-{id}"),
                label,
                if hinted { Look::Outlined } else { Look::Plain },
                Some(Stop::SendNow(id)),
                ComposerAction::SendNow(id),
            ));
        }
        row = row.with_child(self.word_button(
            format!("edit-{id}"),
            crate::i18n::translate("chat.waiting.edit", "Edit"),
            Look::Plain,
            Some(Stop::Edit(id)),
            ComposerAction::Edit(id),
        ));
        let focused = self.at(&Stop::Remove(id));
        let remove = Hoverable::new(self.hover(format!("remove-{id}")), move |state| {
            let color = if state.is_hovered() || focused {
                theme.main_text()
            } else {
                theme.sub_text()
            };
            let cell = Container::new(render_icon(AppIcon::XClose, color, 10.0))
                .with_uniform_padding(4.0)
                .finish();
            ringed(cell, focused, 7.0, &theme)
        })
        .finish();
        row = row.with_child(click(remove, ComposerAction::RemoveWaiting(id)));
        let cell = Container::new(row.finish())
            .with_background_color(theme.surface_1())
            .with_padding_left(10.0)
            .with_padding_right(8.0)
            .with_padding_top(5.0)
            .with_padding_bottom(5.0)
            .finish();

        let state = self.drags.borrow_mut().entry(id).or_default().clone();
        let view_id = self.view_id();
        let draggable = Draggable::new(state, cell)
            .with_drag_axis(DragAxis::VerticalOnly)
            .with_keep_original_visible(true)
            .with_drop_target_at_pointer()
            .with_accepted_by_drop_target_fn(move |data, _| {
                match data.as_any().downcast_ref::<Place>() {
                    Some(place) if place.0 != index => AcceptedByDropTarget::Yes,
                    _ => AcceptedByDropTarget::No,
                }
            })
            .on_drop(move |ctx, _, _, data| {
                if let Some(place) = data.and_then(|data| data.as_any().downcast_ref::<Place>()) {
                    ctx.dispatch_typed_action_for(
                        view_id,
                        ComposerAction::Move { id, to: place.0 },
                    );
                }
            })
            .finish();
        DropTarget::new(draggable, Place(index)).finish()
    }

    pub(super) fn render_edit_row(&self) -> Box<dyn Element> {
        let theme = self.theme;
        let font = self.ui_font();
        let field = Container::new(ChildView::new(&self.edit_editor).finish())
            .with_background_color(theme.panel_background())
            .with_border(Border::all(1.0).with_border_color(theme.accent))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
            .with_padding_left(9.0)
            .with_padding_right(9.0)
            .with_padding_top(6.0)
            .with_padding_bottom(6.0)
            .finish();
        let foot = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(Box::new(Expanded::new(
                1.0,
                words(
                    crate::i18n::translate_static("chat.waiting.enter-saves", "Enter saves · Esc cancels"),
                    font,
                    type_scale::small(),
                    theme.sub_text(),
                )
                .finish(),
            )))
            .with_child(self.word_button(
                "edit-cancel".into(),
                crate::i18n::translate(crate::terminal::ids::BLOCK_CHECKPOINT_CANCEL, "Cancel").into(),
                Look::Plain,
                None,
                ComposerAction::CancelEdit,
            ))
            .with_child(self.word_button(
                "edit-save".into(),
                crate::i18n::translate("chat.waiting.save", "Save"),
                Look::Outlined,
                None,
                ComposerAction::SaveEdit,
            ))
            .finish();
        Container::new(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(5.0)
                .with_child(field)
                .with_child(foot)
                .finish(),
        )
        .with_padding_left(10.0)
        .with_padding_right(8.0)
        .with_padding_top(6.0)
        .with_padding_bottom(6.0)
        .finish()
    }
}
