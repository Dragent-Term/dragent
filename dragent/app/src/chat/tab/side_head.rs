//! The top of the side chat: which one it is and the others there are, and
//! what can be done with it.

use warpui::elements::{
    Border, Container, CornerRadius, CrossAxisAlignment, Element, Expanded, Flex, Hoverable,
    MainAxisSize, ParentElement, Radius, Shrinkable, Text,
};
use warpui::platform::Cursor;
use warpui::{AppContext, ViewAsRef};
use warpui_core::text_layout::ClipConfig;

use dragent_host::chat::Chat;

use super::acts::Act;
use super::agent_icon;
use super::side::SideAct;
use super::view::ChatTabView;
use super::welcome::{mouse, Look};
use crate::chat::layout::Entry;
use crate::icons::{render_icon, AppIcon};
use crate::machine_ui::with_tooltip;
use crate::theme::type_scale;

/// What the head shows of a side chat.
fn name_of(chat: &Chat) -> String {
    match chat.title.trim() {
        "" => crate::i18n::translate("chat.side.name", "Side chat"),
        title => title.to_string(),
    }
}

impl ChatTabView {
    /// What was asked and answered here, to quote in another chat. The oldest
    /// goes when it is too long. None before the first answer.
    pub(super) fn told_in_short(&self) -> Option<String> {
        let mut turns: Vec<(String, String)> = Vec::new();
        for row in self.chat.conversation().rows() {
            match row {
                Entry::You { text, .. } => {
                    let asked = crate::chat::composer::quotes::named_by(text);
                    turns.push((asked.trim().to_string(), String::new()));
                }
                Entry::Reply { text, .. } => {
                    if let Some((_, answer)) = turns.last_mut() {
                        *answer = text.trim().to_string();
                    }
                }
                _ => {}
            }
        }
        turns.retain(|(_, answer)| !answer.is_empty());
        let longest = crate::chat::composer::quotes::LONGEST;
        let mut told = String::new();
        for (asked, answer) in turns.iter().rev() {
            let turn = format!("{asked}\n\n{answer}");
            if told.is_empty() {
                told = turn.chars().take(longest).collect();
            } else if told.chars().count() + turn.chars().count() + 2 <= longest {
                told = format!("{turn}\n\n{told}");
            } else {
                break;
            }
        }
        (!told.is_empty()).then_some(told)
    }

    pub(super) fn side_head(&self, look: &Look<'_>, app: &AppContext) -> Box<dyn Element> {
        let theme = look.theme;
        let row = if self.side.deleting {
            self.side_delete_question(look)
        } else {
            self.side_buttons(look, app)
        };
        let mut head = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(
                Container::new(row)
                    .with_padding_left(12.0)
                    .with_padding_right(6.0)
                    .with_vertical_padding(5.0)
                    .finish(),
            );
        if self.side.listing && !self.side.deleting {
            head = head.with_child(self.side_list(look));
        }
        Container::new(head.finish())
            .with_background_color(theme.pane_surface())
            .with_border(
                Border::new(1.0)
                    .with_sides(false, false, true, false)
                    .with_border_color(theme.outline()),
            )
            .finish()
    }

    fn side_buttons(&self, look: &Look<'_>, app: &AppContext) -> Box<dyn Element> {
        let words = crate::i18n::translate;
        let now = self
            .side
            .view
            .as_ref()
            .and_then(|view| view.as_ref(app).chat.chat())
            .or(self.side.chat.as_ref());
        let answered = self
            .side
            .view
            .as_ref()
            .is_some_and(|view| view.as_ref(app).told_in_short().is_some());
        let agent = now.map_or(look.agent, |chat| chat.agent.as_str());
        let title = now.map_or_else(|| words("chat.side.name", "Side chat"), name_of);
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(2.0)
            .with_child(
                Container::new(agent_icon(agent, &look.theme, 13.0))
                    .with_padding_right(5.0)
                    .finish(),
            )
            .with_child(Expanded::new(1.0, self.side_title(look, title)).finish())
            .with_child(add_to_chat(look, answered))
            .with_child(icon_button(
                look,
                AppIcon::Plus,
                words("chat.side.new", "New side chat"),
                SideAct::New,
            ))
            .with_child(icon_button(
                look,
                AppIcon::ExternalLink,
                words("chat.side.keep-tab", "Open in its own tab"),
                SideAct::Keep,
            ))
            .with_child(icon_button(
                look,
                AppIcon::Trash,
                words("chat.side.delete", "Delete side chat"),
                SideAct::AskDelete,
            ))
            .with_child(icon_button(
                look,
                AppIcon::XClose,
                words("chat.side.close", "Close"),
                SideAct::Close,
            ))
            .finish()
    }

    /// Its name; with others there, a way to them.
    fn side_title(&self, look: &Look<'_>, title: String) -> Box<dyn Element> {
        let (theme, ui, tell) = (look.theme, look.ui, look.tell.clone());
        let title = Text::new(title, ui, type_scale::body())
            .with_color(theme.main_text())
            .soft_wrap(false)
            .with_clip(ClipConfig::ellipsis())
            .finish();
        if self.side.all.len() < 2 {
            return title;
        }
        let icon = if self.side.listing {
            AppIcon::ChevronUp
        } else {
            AppIcon::ChevronDown
        };
        let count = self.side.all.len().to_string();
        Hoverable::new(mouse(look, "side:list"), move |state| {
            let color = if state.is_hovered() {
                theme.main_text()
            } else {
                theme.sub_text()
            };
            Flex::row()
                .with_main_axis_size(MainAxisSize::Min)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(5.0)
                .with_child(Shrinkable::new(1.0, title).finish())
                .with_child(
                    Text::new(count, ui, type_scale::small())
                        .with_color(color)
                        .soft_wrap(false)
                        .finish(),
                )
                .with_child(render_icon(icon, color, 11.0))
                .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_mouse_down(move |_, _, _| tell.act(Act::Side(SideAct::List)))
        .finish()
    }

    fn side_list(&self, look: &Look<'_>) -> Box<dyn Element> {
        let (theme, ui) = (look.theme, look.ui);
        let shown = self.side.chat.as_ref().map(|chat| chat.id);
        let mut rows = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(1.0);
        for chat in &self.side.all {
            let (id, here, title) = (chat.id, shown == Some(chat.id), name_of(chat));
            let (icon, tell) = (agent_icon(&chat.agent, &theme, 13.0), look.tell.clone());
            rows = rows.with_child(
                Hoverable::new(mouse(look, &format!("side:row:{id}")), move |state| {
                    let title = Text::new(title, ui, type_scale::body())
                        .with_color(if here {
                            theme.main_text()
                        } else {
                            theme.sub_text()
                        })
                        .soft_wrap(false)
                        .with_clip(ClipConfig::ellipsis())
                        .finish();
                    let mut row = Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(7.0)
                        .with_child(icon)
                        .with_child(Expanded::new(1.0, title).finish());
                    if here {
                        row = row.with_child(render_icon(AppIcon::Check, theme.sub_text(), 12.0));
                    }
                    Container::new(row.finish())
                        .with_horizontal_padding(6.0)
                        .with_vertical_padding(5.0)
                        .with_background_color(if state.is_hovered() {
                            theme.surface_2()
                        } else {
                            theme.pane_surface()
                        })
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
                        .finish()
                })
                .with_cursor(Cursor::PointingHand)
                .on_mouse_down(move |_, _, _| tell.act(Act::Side(SideAct::Show(id))))
                .finish(),
            );
        }
        Container::new(rows.finish())
            .with_horizontal_padding(6.0)
            .with_padding_bottom(6.0)
            .finish()
    }

    fn side_delete_question(&self, look: &Look<'_>) -> Box<dyn Element> {
        let words = crate::i18n::translate;
        let asked = Text::new(
            words("chat.side.delete-ask", "Delete this side chat?"),
            look.ui,
            type_scale::body(),
        )
        .with_color(look.theme.main_text())
        .soft_wrap(false)
        .with_clip(ClipConfig::ellipsis())
        .finish();
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(4.0)
            .with_child(Expanded::new(1.0, asked).finish())
            .with_child(word_button(
                look,
                words("chat.side.delete-keep", "Keep"),
                look.theme.main_text(),
                Some(SideAct::KeepIt),
            ))
            .with_child(word_button(
                look,
                words("chat.side.delete-yes", "Delete"),
                look.theme.ui_red(),
                Some(SideAct::Delete),
            ))
            .finish()
    }
}

fn add_to_chat(look: &Look<'_>, answered: bool) -> Box<dyn Element> {
    let label = crate::i18n::translate("chat.highlight.add", "Add to chat");
    let theme = look.theme;
    let (color, act, about) = if answered {
        (
            theme.main_text(),
            Some(SideAct::AddToChat),
            crate::i18n::translate(
                "chat.side.add-about",
                "Quotes this side chat in the main chat's next message",
            ),
        )
    } else {
        (
            theme.disabled_text(),
            None,
            crate::i18n::translate("chat.side.add-later", "Available after the first answer"),
        )
    };
    let button = word_button(look, label, color, act);
    let ui = look.ui;
    Hoverable::new(mouse(look, "side:add-tip"), move |state| {
        with_tooltip(&theme, ui, button, state.is_hovered(), &about)
    })
    .finish()
}

fn word_button(
    look: &Look<'_>,
    label: String,
    color: warpui::color::ColorU,
    act: Option<SideAct>,
) -> Box<dyn Element> {
    let (theme, ui, tell) = (look.theme, look.ui, look.tell.clone());
    let works = act.is_some();
    let button = Hoverable::new(mouse(look, &format!("side:word:{label}")), move |state| {
        Container::new(
            Text::new(label, ui, type_scale::small())
                .with_color(color)
                .soft_wrap(false)
                .finish(),
        )
        .with_horizontal_padding(7.0)
        .with_vertical_padding(4.0)
        .with_background_color(if works && state.is_hovered() {
            theme.surface_2()
        } else {
            theme.pane_surface()
        })
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
        .finish()
    });
    let Some(act) = act else {
        return button.finish();
    };
    button
        .with_cursor(Cursor::PointingHand)
        .on_mouse_down(move |_, _, _| tell.act(Act::Side(act.clone())))
        .finish()
}

fn icon_button(look: &Look<'_>, icon: AppIcon, about: String, act: SideAct) -> Box<dyn Element> {
    let (theme, ui, tell) = (look.theme, look.ui, look.tell.clone());
    Hoverable::new(mouse(look, &format!("side:{act:?}")), move |state| {
        let on = state.is_hovered();
        let color = if on {
            theme.main_text()
        } else {
            theme.sub_text()
        };
        let button = Container::new(render_icon(icon, color, 13.0))
            .with_uniform_padding(5.0)
            .with_background_color(if on {
                theme.surface_2()
            } else {
                theme.pane_surface()
            })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
            .finish();
        with_tooltip(&theme, ui, button, on, &about)
    })
    .with_cursor(Cursor::PointingHand)
    .on_mouse_down(move |_, _, _| tell.act(Act::Side(act.clone())))
    .finish()
}
