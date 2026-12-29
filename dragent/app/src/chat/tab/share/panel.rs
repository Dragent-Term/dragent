//! What sharing draws: the panel, the quiet line, and a guest's whole tab.

use warpui::elements::{
    ChildView, Container, CrossAxisAlignment, Element, Expanded, Flex, MainAxisSize, ParentElement,
    Text,
};
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::super::acts::Act;
use super::super::view::ChatTabView;
use super::super::welcome::{button, notice, Look};
use super::{Share, ShareAct};
use crate::realtime::chat_share::guest::GuestStatus;
use crate::realtime::chat_share::keys::GuestAccess;
use crate::theme::type_scale;

impl Share {
    /// The quiet line and the panel, above the message box.
    pub(in crate::chat::tab) fn above_box(&self, look: &Look<'_>) -> Vec<Box<dyn Element>> {
        let mut out = Vec::new();
        if self.is_guest() {
            if let Some(line) = self.guest_line(look) {
                out.push(line);
            }
            if let Some(trouble) = &self.guest_trouble {
                out.push(notice(look, trouble, false));
            }
            return out;
        }
        if self.owner.is_some() {
            let line = crate::i18n::translate_fmt(
                "chat.share.shared-line",
                "This chat is shared. {count} watching.",
                &[("count", &self.watching.to_string())],
            );
            out.push(quiet(look, &line));
        }
        if let Some(trouble) = &self.trouble {
            if !self.panel {
                out.push(notice(look, trouble, true));
            }
        }
        if self.panel {
            out.push(self.panel_view(look));
        }
        out
    }

    fn guest_line(&self, look: &Look<'_>) -> Option<Box<dyn Element>> {
        let status = self.guest.as_ref()?.status().clone();
        let words = match status {
            GuestStatus::Here => match self.access {
                GuestAccess::Read => crate::i18n::translate(
                    "chat.share.guest-read",
                    "Watching a shared chat. You can read.",
                ),
                GuestAccess::Write => crate::i18n::translate(
                    "chat.share.guest-write",
                    "In a shared chat. You may write to the agent.",
                ),
            },
            GuestStatus::Idle | GuestStatus::Waiting | GuestStatus::Joining => {
                crate::i18n::translate("chat.share.connecting", "Opening the shared chat…")
            }
            // Said in the notice.
            GuestStatus::Removed(_) | GuestStatus::Ended(_) | GuestStatus::Refused(_) => {
                return None
            }
        };
        Some(quiet(look, &words))
    }

    fn panel_view(&self, look: &Look<'_>) -> Box<dyn Element> {
        let theme = look.theme;
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(8.0);
        let title = Text::new(
            crate::i18n::translate("chat.share.title", "Share this chat"),
            look.ui,
            type_scale::heading(),
        )
        .with_color(theme.main_text())
        .finish();
        let close = button(
            look,
            "share-close",
            crate::i18n::translate("chat.share.close", "Close"),
            false,
            Act::Share(ShareAct::Close),
        );
        column = column.with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(Expanded::new(1.0, title).finish())
                .with_child(close)
                .finish(),
        );
        if let Some(trouble) = &self.trouble {
            column = column.with_child(
                Text::new(trouble.clone(), look.ui, type_scale::small())
                    .with_color(theme.ui_red())
                    .soft_wrap(true)
                    .finish(),
            );
        }
        // Said before the link exists, not after.
        column = column.with_child(
            Text::new(
                crate::i18n::translate(
                    "chat.share.what-they-see",
                    "Anyone with the link sees the whole conversation, with what commands printed and the changes to files. It is encrypted between you, but nothing in it is hidden from guests.",
                ),
                look.ui,
                type_scale::small(),
            )
            .with_color(theme.sub_text())
            .soft_wrap(true)
            .finish(),
        );
        if self.owner.is_none() {
            column = column.with_child(button(
                look,
                "share-start",
                crate::i18n::translate("chat.share.start", "Start sharing"),
                true,
                Act::Share(ShareAct::Start),
            ));
        } else {
            let mut row = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0);
            row = row.with_child(if self.link.is_some() {
                let words = if self.copied {
                    crate::i18n::translate("chat.share.copied", "Copied")
                } else {
                    crate::i18n::translate("chat.share.copy", "Copy link")
                };
                button(look, "share-copy", words, true, Act::Share(ShareAct::Copy))
            } else {
                quiet(
                    look,
                    &crate::i18n::translate("chat.share.making-link", "Making a link…"),
                )
            });
            row = row.with_child(button(
                look,
                "share-stop",
                crate::i18n::translate("chat.share.stop", "Stop sharing"),
                false,
                Act::Share(ShareAct::Stop),
            ));
            column = column.with_child(row.finish());
            let access = crate::i18n::translate("chat.share.guests-can", "Guests can:");
            let mut row = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0);
            row = row.with_child(
                Text::new(access, look.ui, type_scale::body())
                    .with_color(theme.main_text())
                    .finish(),
            );
            row = row.with_child(button(
                look,
                "share-read",
                crate::i18n::translate("chat.share.read", "read"),
                self.access == GuestAccess::Read,
                Act::Share(ShareAct::AccessRead),
            ));
            row = row.with_child(button(
                look,
                "share-write",
                crate::i18n::translate("chat.share.write", "write"),
                self.access == GuestAccess::Write,
                Act::Share(ShareAct::AccessWrite),
            ));
            column = column.with_child(row.finish());
            if self.access == GuestAccess::Write {
                column = column.with_child(
                    Text::new(
                        crate::i18n::translate(
                            "chat.share.write-warning",
                            "Guests can now tell the agent what to do on your computer, with the access this chat has.",
                        ),
                        look.ui,
                        type_scale::small(),
                    )
                    .with_color(theme.ui_red())
                    .soft_wrap(true)
                    .finish(),
                );
            }
            if self.guests.is_empty() {
                column = column.with_child(
                    Text::new(
                        crate::i18n::translate("chat.share.no-guests", "No one is here yet."),
                        look.ui,
                        type_scale::small(),
                    )
                    .with_color(theme.sub_text())
                    .finish(),
                );
            }
            for guest in &self.guests {
                let mut row = Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(8.0);
                row = row.with_child(
                    Expanded::new(
                        1.0,
                        Text::new(guest.name.clone(), look.ui, type_scale::body())
                            .with_color(theme.main_text())
                            .finish(),
                    )
                    .finish(),
                );
                row = row.with_child(
                    Text::new(
                        match guest.access {
                            GuestAccess::Read => crate::i18n::translate("chat.share.read", "read"),
                            GuestAccess::Write => {
                                crate::i18n::translate("chat.share.write", "write")
                            }
                        },
                        look.ui,
                        type_scale::small(),
                    )
                    .with_color(theme.sub_text())
                    .finish(),
                );
                row = row.with_child(button(
                    look,
                    &format!("share-remove:{:?}", guest.id),
                    crate::i18n::translate("chat.share.remove", "Remove"),
                    false,
                    Act::Share(ShareAct::Remove(guest.id)),
                ));
                column = column.with_child(row.finish());
            }
        }
        Container::new(column.finish())
            .with_padding_left(12.0)
            .with_padding_right(12.0)
            .with_padding_top(10.0)
            .with_padding_bottom(10.0)
            .with_background_color(theme.float_surface())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
            .finish()
    }

    /// The whole tab, for a guest: the conversation and the quiet line, and a
    /// message box only when the owner allowed writing.
    pub(in crate::chat::tab) fn render_guest(&self, view: &ChatTabView) -> Box<dyn Element> {
        let theme = view.theme;
        let name = view.chat.agent_name();
        let look = Look {
            agent: view.chat.agent(),
            name: &name,
            theme,
            ui: view.ui,
            mouse: &view.mouse,
            tell: &view.tell,
        };
        let mut below = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(8.0);
        for element in self.above_box(&look) {
            below = below.with_child(element);
        }
        if self.access.can_write() && self.guest.is_some() {
            below = below.with_child(ChildView::new(&view.message_box).finish());
        }
        let (side, _) = crate::chat::look::lane(view.rows.width());
        let below = Container::new(below.finish())
            .with_padding_left(side)
            .with_padding_right(side)
            .with_padding_bottom(12.0)
            .finish();
        let column = Flex::column()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(8.0)
            .with_child(
                Expanded::new(
                    1.0,
                    view.rows.measured(
                        view.rows.render(&view.props()),
                        view.pages.floor(),
                        &view.tell,
                    ),
                )
                .finish(),
            )
            .with_child(below);
        Container::new(column.finish())
            .with_background_color(theme.pane_surface())
            .finish()
    }
}

fn quiet(look: &Look<'_>, words: &str) -> Box<dyn Element> {
    Text::new(words.to_string(), look.ui, type_scale::small())
        .with_color(look.theme.sub_text())
        .soft_wrap(true)
        .finish()
}
