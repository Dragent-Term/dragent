//! Words quoted in a message: chips in the box, and in what is sent, Markdown
//! quotes before the person's own words.

use warpui::elements::ChildAnchor;
use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Flex, Hoverable, OffsetPositioning, ParentAnchor, ParentElement,
    ParentOffsetBounds, Stack, Text,
};
use warpui::geometry::vector::vec2f;
use warpui::platform::Cursor;
use warpui::{ReadView as _, UpdateView as _, ViewContext};
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::render::{click, ringed, shorten};
use super::view::Stop;
use super::{ChatComposer, ComposerAction};
use crate::chat::line_comment::{self, LineComment};
use crate::icons::{render_icon, AppIcon};
use crate::theme::type_scale;

/// The longest passage one quote takes, in characters.
pub const LONGEST: usize = 8_000;
/// How much of it the pointer over a chip shows.
const PREVIEW: usize = 420;

/// `words` as they are kept: without the blank lines around them.
fn tidy(words: &str) -> String {
    let lines: Vec<&str> = words.lines().map(str::trim_end).collect();
    lines.join("\n").trim_matches('\n').to_string()
}

fn as_markdown(words: &str) -> String {
    let lines: Vec<String> = words
        .lines()
        .map(|line| format!("> {line}").trim_end().to_string())
        .collect();
    lines.join("\n")
}

/// The message to send: `quotes`, then what the person wrote.
pub fn joined(quotes: &[String], text: &str) -> String {
    let mut parts: Vec<String> = quotes.iter().map(|words| as_markdown(words)).collect();
    if !text.is_empty() {
        parts.push(text.to_string());
    }
    parts.join("\n\n")
}

/// The quotes a message begins with, and the rest of it.
pub fn split(message: &str) -> (Vec<String>, &str) {
    let mut quotes = Vec::new();
    let mut rest = message.trim_start_matches('\n');
    while rest.starts_with('>') {
        let mut words = Vec::new();
        let mut after = rest;
        while let Some(line) = after.strip_prefix('>') {
            let (line, next) = line.split_once('\n').unwrap_or((line, ""));
            words.push(line.strip_prefix(' ').unwrap_or(line).trim_end());
            after = next;
        }
        // Words right under a quote are part of it in Markdown.
        if !after.is_empty() && !after.starts_with(['\n', '\r']) {
            break;
        }
        quotes.push(words.join("\n"));
        rest = after.trim_start_matches(['\n', '\r']);
    }
    (quotes, rest)
}

/// Before a comment on a quote, as a line of the quote's own. Not translated:
/// it is for the agent, and [`commented`] has to know it again.
const COMMENT: &str = "**Comment:** ";

/// A quote's words, and what the person wrote about them.
pub fn commented(words: &str) -> (&str, Option<&str>) {
    let mark = format!("\n\n{COMMENT}");
    match words.rfind(&mark) {
        Some(at) => (&words[..at], Some(&words[at + mark.len()..])),
        None => (words, None),
    }
}

/// The quote `words` with `comment` instead of the one it has.
fn with_comment(words: &str, comment: &str) -> String {
    let comment = tidy(comment.trim());
    if let Some(mut on_lines) = LineComment::read(words) {
        // A comment on lines of a file is nothing without its words.
        if !comment.is_empty() {
            on_lines.text = comment;
        }
        return tidy(&on_lines.to_words());
    }
    let quoted = commented(words).0;
    if comment.is_empty() {
        return quoted.to_string();
    }
    format!("{quoted}\n\n{COMMENT}{comment}")
}

/// What a message is called in a list: the person's own words, or what they
/// quoted when there are none.
pub fn named_by(message: &str) -> String {
    let (quotes, rest) = split(message);
    if rest.trim().is_empty() {
        let answers = super::answers::all(&quotes);
        if !answers.is_empty() {
            return answers.iter().map(|answer| answer.line()).collect::<Vec<_>>().join(", ");
        }
        let first = quotes.into_iter().next().unwrap_or_default();
        match LineComment::read(&first) {
            Some(comment) => comment.text,
            None => {
                let (quoted, comment) = commented(&first);
                comment.unwrap_or(quoted).to_string()
            }
        }
    } else {
        rest.to_string()
    }
}

impl ChatComposer {
    /// Put `words` with the message as a quote, to write about.
    pub fn quote(&mut self, words: &str, ctx: &mut ViewContext<Self>) {
        let words = tidy(words);
        if words.trim().is_empty() || self.guest {
            return;
        }
        if words.chars().count() > LONGEST {
            self.notice = Some(crate::i18n::translate(
                "chat.quote.too-long",
                "That's too much to quote. Highlight a shorter part.",
            ));
        } else if !self.quotes.contains(&words) {
            self.notice = None;
            self.quotes.push(words);
        }
        self.changed(ctx);
        self.focus(ctx);
    }

    /// Put a comment on a file's lines with the message. Unlike a quote it can
    /// come from another pane, so the keyboard stays where it is.
    pub fn add_comment(
        &mut self,
        comment: &LineComment,
        ctx: &mut ViewContext<Self>,
    ) -> Result<(), String> {
        if self.guest {
            return Err(crate::i18n::translate(
                "chat.comment.guest",
                "Comments can't be added to a chat someone shared with you.",
            ));
        }
        if comment.text.chars().count() > line_comment::LONGEST_TEXT {
            return Err(crate::i18n::translate(
                "chat.comment.too-long",
                "That comment is too long. Shorten it and try again.",
            ));
        }
        let words = tidy(&comment.to_words());
        if !self.quotes.contains(&words) {
            self.notice = None;
            self.quotes.push(words);
        }
        self.changed(ctx);
        Ok(())
    }

    /// Write or change the comment on quote `at`, in a field over the box.
    pub(super) fn comment_on(&mut self, at: usize, ctx: &mut ViewContext<Self>) {
        let Some(words) = self.quotes.get(at) else {
            return;
        };
        let comment = match LineComment::read(words) {
            Some(comment) => comment.text,
            None => commented(words).1.unwrap_or_default().to_string(),
        };
        if self.editing.is_some() {
            self.save_edit(ctx);
        }
        self.commenting = Some(at);
        self.stop = None;
        let hint = crate::i18n::translate("chat.composer.comment-hint", "What about these words?");
        ctx.update_view(&self.edit_editor, |editor, ectx| {
            editor.set_placeholder(&hint, ectx);
            editor.set_text(&comment, ectx);
        });
        ctx.focus(&self.edit_editor);
        self.redraw_fields(ctx);
    }

    /// Keep what the comment's field says. False when it isn't open.
    pub(super) fn save_comment(&mut self, ctx: &mut ViewContext<Self>) -> bool {
        let Some(at) = self.commenting.take() else {
            return false;
        };
        let comment = self.edit_editor.read(ctx, |editor, _| editor.get_text().to_string());
        if comment.chars().count() > line_comment::LONGEST_TEXT {
            self.commenting = Some(at);
            self.notice = Some(crate::i18n::translate(
                "chat.comment.too-long",
                "That comment is too long. Shorten it and try again.",
            ));
            return true;
        }
        if let Some(words) = self.quotes.get_mut(at) {
            *words = with_comment(words, &comment);
        }
        self.focus_field(ctx);
        true
    }

    pub(super) fn cancel_comment(&mut self, ctx: &mut ViewContext<Self>) -> bool {
        let open = self.commenting.take().is_some();
        if open {
            self.focus_field(ctx);
        }
        open
    }

    fn render_pencil(&self, at: usize) -> Box<dyn Element> {
        let theme = self.theme;
        let stop = Stop::CommentQuote(at);
        let focused = self.at(&stop);
        let pencil = Hoverable::new(self.hover(format!("comment-{at}")), move |state| {
            let lit = state.is_hovered() || focused;
            let color = if lit { theme.main_text() } else { theme.sub_text() };
            let icon = Container::new(render_icon(AppIcon::Edit, color, 11.0))
                .with_uniform_padding(2.0)
                .finish();
            ringed(icon, focused, 10.0, &theme)
        })
        .with_cursor(Cursor::PointingHand)
        .finish();
        click(pencil, ComposerAction::CommentQuote(at))
    }

    pub(super) fn render_quote(&self, at: usize, words: &str) -> Box<dyn Element> {
        let theme = self.theme;
        let font = self.ui_font();
        if let Some(answer) = super::answers::read(words) {
            let remove =
                self.render_remove(Stop::RemoveQuote(at), ComposerAction::RemoveQuote(at), false);
            let label = answer.tag();
            let icon = render_icon(AppIcon::Check, theme.accent, 12.0);
            return click(self.render_chip(icon, &label, false, remove), ComposerAction::GoToQuote(at));
        }
        let flat = |words: &str| words.split_whitespace().collect::<Vec<_>>().join(" ");
        let comment = LineComment::read(words);
        let (icon, label) = match &comment {
            Some(comment) => (
                render_icon(AppIcon::MessageSquare, theme.accent, 12.0),
                format!("{}  {}", comment.place(), flat(&comment.text)),
            ),
            None => {
                let (quoted, comment) = commented(words);
                let label = match comment {
                    Some(comment) => format!("{}  {}", shorten(&flat(quoted), 18), flat(comment)),
                    None => flat(quoted),
                };
                (render_icon(AppIcon::Quote, theme.sub_text(), 12.0), label)
            }
        };
        let remove = self.render_remove(
            Stop::RemoveQuote(at),
            ComposerAction::RemoveQuote(at),
            false,
        );
        let ends = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(self.render_pencil(at))
            .with_child(remove)
            .finish();
        let chip = click(self.render_chip(icon, &label, false, ends), ComposerAction::GoToQuote(at));
        let (quoted, said) = commented(words);
        let mut words = shorten(quoted, PREVIEW);
        if let Some(said) = said {
            words = format!("{words}\n\n{}", shorten(said, PREVIEW));
        }
        let mono = self.fonts.mono;
        Hoverable::new(self.hover(format!("quote-{at}")), move |state| {
            if !state.is_hovered() {
                return chip;
            }
            let card = match comment {
                Some(comment) => line_comment::card(
                    &comment,
                    &line_comment::Look {
                        theme,
                        ui: font,
                        mono,
                        code_lines: Some(8),
                        text_lines: Some(6),
                    },
                ),
                None => Container::new(
                    Text::new(words, font, type_scale::small())
                        .with_color(theme.main_text())
                        .finish(),
                )
                .with_horizontal_padding(10.0)
                .with_vertical_padding(8.0)
                .with_background_color(theme.surface_2())
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                .finish(),
            };
            Stack::new()
                .with_child(chip)
                .with_positioned_overlay_child(
                    ConstrainedBox::new(card).with_max_width(420.0).finish(),
                    OffsetPositioning::offset_from_parent(
                        vec2f(0.0, -6.0),
                        ParentOffsetBounds::WindowByPosition,
                        ParentAnchor::TopLeft,
                        ChildAnchor::BottomLeft,
                    ),
                )
                .finish()
        })
        .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_go_before_the_words_and_come_back_out() {
        let quotes = vec![tidy("\none\n\ntwo \n"), tidy("three")];
        let sent = joined(&quotes, "Why?\n\nReally");
        assert_eq!(sent, "> one\n>\n> two\n\n> three\n\nWhy?\n\nReally");
        assert_eq!(split(&sent), (quotes.clone(), "Why?\n\nReally"));
        assert_eq!(split(&joined(&quotes, "")), (quotes, ""));
        assert_eq!(joined(&[], "Why?"), "Why?");
    }

    #[test]
    fn a_comment_travels_with_its_quote_and_can_change() {
        let one = with_comment("the sidebar\n\nopens", " Why?\n\nReally ");
        assert_eq!(commented(&one), ("the sidebar\n\nopens", Some("Why?\n\nReally")));
        let sent = joined(&[one.clone()], "");
        assert_eq!(split(&sent).0, [one.clone()]);
        assert_eq!(named_by(&sent), "Why?\n\nReally");
        assert_eq!(commented(&with_comment(&one, "No")).1, Some("No"));
        assert_eq!(with_comment(&one, " "), "the sidebar\n\nopens");

        let lines = LineComment { path: "a.rs".into(), text: "Old".into(), ..Default::default() };
        let words = tidy(&lines.to_words());
        assert_eq!(LineComment::read(&with_comment(&words, "New")).unwrap().text, "New");
        assert_eq!(with_comment(&words, ""), words);
    }

    #[test]
    fn a_message_is_named_by_the_persons_own_words() {
        assert_eq!(named_by("> one\n\nWhy?"), "Why?");
        assert_eq!(named_by("> one"), "one");
        assert_eq!(named_by("Look at a > b"), "Look at a > b");
    }

    #[test]
    fn words_right_under_a_quote_stay_with_the_message() {
        assert_eq!(split("> one\ntwo"), (vec![], "> one\ntwo"));
        assert_eq!(split("Look:\n\n> one"), (vec![], "Look:\n\n> one"));
    }
}
