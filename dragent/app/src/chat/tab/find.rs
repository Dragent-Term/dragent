//! Finding words in the conversation: the bar over it, and which match the
//! person is at. Messages and replies are searched as they read; the older
//! parts of the chat are fetched while the bar is open.

use std::collections::HashMap;

use dragent_viewer::terminal::render::markdown_find::{folded, matches, plain_text};
use warpui::elements::{
    ChildView, ConstrainedBox, Container, CrossAxisAlignment, Element, Expanded, Flex,
    Hoverable, ParentElement, Text,
};
use warpui::platform::Cursor;
use warpui::{ViewContext, ViewHandle};
use warpui_core::scene::{Border, CornerRadius, DropShadow, Radius};

use super::acts::Act;
use super::view::ChatTabView;
use super::welcome::{mouse, Look};
use crate::chat::from_events::Conversation;
use crate::chat::layout::Entry;
use crate::chat::message::as_markdown;
use crate::icons::{render_icon, AppIcon};
use crate::theme::type_scale;
use crate::workspace::{InputEditor, InputEditorEvent, InputMode};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindAct {
    Open,
    /// 1 goes to the next match, -1 to the one before.
    Step(i32),
    Close,
}

/// A match: the line it is in, and which of that line's it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub line: String,
    pub nth: usize,
}

struct Message {
    /// Length of the message this was read from: a reply still grows.
    len: usize,
    words: Vec<char>,
    count: usize,
}

/// What is looked for, and where it was found.
#[derive(Default)]
pub struct Search {
    query: Vec<char>,
    messages: HashMap<String, Message>,
    /// Lines with matches, in order, and how many each has.
    found: Vec<(String, usize)>,
    total: usize,
    at: Option<Hit>,
}

impl Search {
    pub fn set_query(&mut self, query: &str) {
        let query = folded(query);
        if query == self.query {
            return;
        }
        self.query = query;
        self.at = None;
        for message in self.messages.values_mut() {
            message.count = matches(&message.words, &self.query).len();
        }
    }

    pub fn is_empty(&self) -> bool {
        self.query.is_empty()
    }

    /// Look through the conversation as it is now.
    pub fn read(&mut self, conversation: &Conversation) {
        self.found.clear();
        self.total = 0;
        if self.query.is_empty() {
            self.at = None;
            return;
        }
        for row in conversation.rows() {
            let (line, text, yours) = match row {
                Entry::You { id, text, .. } => (format!("you:{id}"), text, true),
                Entry::Reply { id, text, .. } => (format!("reply:{id}"), text, false),
                _ => continue,
            };
            let known = self.messages.get(&line).filter(|held| held.len == text.len());
            let count = match known {
                Some(held) => held.count,
                None => {
                    let markdown = if yours { as_markdown(text) } else { Some(text.clone()) };
                    let words = folded(&markdown.map_or_else(|| text.clone(), |m| plain_text(&m)));
                    let count = matches(&words, &self.query).len();
                    let len = text.len();
                    self.messages.insert(line.clone(), Message { len, words, count });
                    count
                }
            };
            if count > 0 {
                self.total += count;
                self.found.push((line, count));
            }
        }
        let there = |hit: &Hit| {
            self.found.iter().any(|(line, count)| *line == hit.line && hit.nth < *count)
        };
        if !self.at.as_ref().is_some_and(there) {
            self.at = None;
        }
    }

    pub fn at(&self) -> Option<&Hit> {
        self.at.as_ref()
    }

    /// The match `n` from the top.
    fn hit(&self, mut n: usize) -> Option<Hit> {
        for (line, count) in &self.found {
            if n < *count {
                return Some(Hit { line: line.clone(), nth: n });
            }
            n -= count;
        }
        None
    }

    fn number(&self) -> Option<usize> {
        let at = self.at.as_ref()?;
        let mut before = 0;
        for (line, count) in &self.found {
            if *line == at.line {
                return Some(before + at.nth);
            }
            before += count;
        }
        None
    }

    /// Go `by` matches on, round at either end. From nowhere: to the last one,
    /// the newest.
    pub fn step(&mut self, by: i32) -> Option<&Hit> {
        if self.total == 0 {
            return None;
        }
        let total = self.total as i64;
        let next = match self.number() {
            Some(at) => (at as i64 + i64::from(by)).rem_euclid(total),
            None => total - 1,
        };
        self.at = self.hit(next as usize);
        self.at.as_ref()
    }

    /// "3 of 12"; nothing while nothing is looked for.
    fn label(&self, reading: bool) -> Option<String> {
        if self.query.is_empty() {
            return None;
        }
        if self.total == 0 {
            return Some(if reading {
                crate::i18n::translate("chat.find.searching", "Searching…")
            } else {
                crate::i18n::translate("chat.find.none", "No matches")
            });
        }
        let at = self.number().map_or(0, |at| at + 1);
        Some(crate::i18n::translate_fmt(
            "chat.find.at",
            "{at} of {total}",
            &[("at", &at.to_string()), ("total", &self.total.to_string())],
        ))
    }

    /// Which row of a reply match `nth` is in and which of that row's, with
    /// about how many lines of text of `columns` letters are over it there.
    pub fn row_of(
        &self,
        rows: &[(std::rc::Rc<str>, String)],
        nth: usize,
        columns: usize,
    ) -> Option<(String, usize, usize)> {
        place_of(rows, &self.query, nth, columns)
    }

    /// The same for a message of yours, which is one row.
    pub fn lines_over(&self, line: &str, nth: usize, columns: usize) -> usize {
        let Some(message) = self.messages.get(line) else {
            return 0;
        };
        matches(&message.words, &self.query)
            .get(nth)
            .map_or(0, |hit| lines_before(&message.words[..hit.start], columns))
    }
}

/// Which of `rows` match `nth` of `words` is in, which of that row's it is, and
/// about how many lines are over it there.
pub(super) fn place_of(
    rows: &[(std::rc::Rc<str>, String)],
    words: &[char],
    nth: usize,
    columns: usize,
) -> Option<(String, usize, usize)> {
    let mut left = nth;
    for (key, text) in rows {
        let drawn = folded(&plain_text(text));
        let found = matches(&drawn, words);
        if let Some(hit) = found.get(left) {
            return Some((key.to_string(), left, lines_before(&drawn[..hit.start], columns)));
        }
        left -= found.len();
    }
    rows.first().map(|(key, _)| (key.to_string(), nth, 0))
}

pub(super) fn lines_before(words: &[char], columns: usize) -> usize {
    words
        .split(|c| *c == '\n')
        .map(|line| line.len() / columns.max(20) + 1)
        .sum::<usize>()
        - 1
}

pub(super) fn field(
    theme: crate::theme::Theme,
    ui: warpui::fonts::FamilyId,
    ctx: &mut ViewContext<ChatTabView>,
) -> ViewHandle<InputEditor> {
    let key = format!("chat-find-{:?}", ctx.view_id());
    let field = ctx.add_typed_action_view(|inner| {
        InputEditor::new(
            &crate::i18n::translate("chat.find.placeholder", "Find in this chat"),
            ui,
            type_scale::body(),
            theme.main_text(),
            theme.disabled_text(),
            theme.accent,
            theme,
            InputMode::Plain { key },
            inner.focus_handle(),
        )
    });
    ctx.subscribe_to_view(&field, |view, _, event, ctx| {
        if let InputEditorEvent::Changed { text, .. } = event {
            view.look_for(text, ctx);
        }
    });
    field
}

/// The bar. `reading`: older messages are still being fetched.
pub(super) fn bar(
    look: &Look<'_>,
    search: &Search,
    field: &ViewHandle<InputEditor>,
    reading: bool,
) -> Box<dyn Element> {
    let theme = look.theme;
    let none = search.total == 0 && !search.is_empty() && !reading;
    let button = |key: &str, icon: AppIcon, on: bool, act: FindAct| {
        let tell = look.tell.clone();
        let button = Hoverable::new(mouse(look, key), move |state| {
            let color = match (on, state.is_hovered()) {
                (false, _) => theme.disabled_text(),
                (true, true) => theme.main_text(),
                (true, false) => theme.sub_text(),
            };
            Container::new(render_icon(icon, color, 13.0)).with_uniform_padding(4.0).finish()
        });
        if !on {
            return button.finish();
        }
        button
            .with_cursor(Cursor::PointingHand)
            .on_click(move |_, _, _| tell.act(Act::Find(act)))
            .finish()
    };
    let any = search.total > 0;
    let row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(2.0)
        .with_child(render_icon(AppIcon::Search, theme.sub_text(), 12.0))
        .with_child(
            Expanded::new(
                1.0,
                Container::new(ChildView::new(field).finish())
                    .with_padding_left(6.0)
                    .with_padding_right(6.0)
                    .finish(),
            )
            .finish(),
        )
        .with_children(search.label(reading).map(|words| {
            Text::new(words, look.ui, type_scale::small())
                .with_color(if none { theme.ansi_red() } else { theme.sub_text() })
                .soft_wrap(false)
                .finish()
        }))
        .with_child(button("find-previous", AppIcon::ChevronUp, any, FindAct::Step(-1)))
        .with_child(button("find-next", AppIcon::ChevronDown, any, FindAct::Step(1)))
        .with_child(button("find-close", AppIcon::XClose, true, FindAct::Close))
        .finish();
    let bar = Container::new(row)
        .with_padding_left(12.0)
        .with_padding_right(6.0)
        .with_vertical_padding(5.0)
        .with_background_color(theme.float_surface())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
        .with_drop_shadow(DropShadow {
            color: theme.shadow(90),
            offset: warpui::geometry::vector::vec2f(0.0, 2.0),
            blur_radius: 10.0,
            spread_radius: 0.0,
        })
        .finish();
    ConstrainedBox::new(bar).with_width(330.0).finish()
}

#[cfg(test)]
#[path = "find_tests.rs"]
mod tests;
