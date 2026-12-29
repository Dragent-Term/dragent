//! A comment on lines of a file, sent with a message.
//!
//! It travels as one of the message's quotes: where the lines are, the lines
//! themselves, then what the person wrote. So a draft keeps it, a waiting
//! message shows it, and every agent can read it as plain Markdown.

use std::path::Path;

use warpui::color::ColorU;
use warpui::elements::{
    Container, CrossAxisAlignment, Element, Expanded, Flex, MainAxisSize, ParentElement,
    Shrinkable, Text,
};
use warpui::fonts::{FamilyId, Weight};
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use crate::icons::{render_icon, AppIcon};
use crate::theme::{type_scale, Theme};

/// The most code one comment carries, in lines and characters. The agent has
/// the file; the code is there to say which lines are meant.
const CODE_LINES: usize = 80;
const CODE_CHARS: usize = 3_600;
/// The longest comment, in characters: with its code it stays a quote.
pub const LONGEST_TEXT: usize = 4_000;

const BEGIN: &str = "Comment on `";
const REMOVED: &str = ", removed lines";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineComment {
    /// From the folder the agent works in, when the file is inside it.
    pub path: String,
    /// First and last line, counted from 1; `None` when nobody knows them.
    pub lines: Option<(usize, usize)>,
    /// The lines are gone: their numbers are the old file's.
    pub removed: bool,
    pub code: String,
    pub text: String,
}

/// `code` without what is over the limits, and how many lines were left out.
fn cut(code: &str) -> (String, usize) {
    let total = code.lines().count();
    let mut kept = Vec::new();
    let mut room = CODE_CHARS;
    for line in code.lines().take(CODE_LINES) {
        let length = line.chars().count() + 1;
        if length > room {
            // One giant line still says where it is.
            if kept.is_empty() {
                kept.push(line.chars().take(room).collect::<String>());
            }
            break;
        }
        room -= length;
        kept.push(line.trim_end().to_string());
    }
    let left_out = total - kept.len();
    (kept.join("\n"), left_out)
}

/// A fence no line of `code` can close.
fn fence(code: &str) -> String {
    let longest = code
        .lines()
        .map(|line| line.trim_start().chars().take_while(|c| *c == '`').count())
        .max()
        .unwrap_or(0);
    "`".repeat(longest.max(2) + 1)
}

impl LineComment {
    /// "3" or "3–7".
    pub fn range(&self) -> Option<String> {
        let (first, last) = self.lines?;
        Some(if first == last { first.to_string() } else { format!("{first}–{last}") })
    }

    /// "a.rs:3–7".
    pub fn place(&self) -> String {
        let name = Path::new(&self.path)
            .file_name()
            .map_or_else(|| self.path.clone(), |name| name.to_string_lossy().into_owned());
        match self.range() {
            Some(range) => format!("{name}:{range}"),
            None => name,
        }
    }

    /// As the words of a quote. Not translated: it is for the agent, and
    /// [`LineComment::read`] has to know it again.
    pub fn to_words(&self) -> String {
        let place = match self.lines {
            Some((first, last)) if first == last => format!(", line {first}"),
            Some((first, last)) => format!(", lines {first}-{last}"),
            None => String::new(),
        };
        let removed = if self.removed { REMOVED } else { "" };
        let mut words = format!("{BEGIN}{}`{place}{removed}:", self.path);
        let (code, left_out) = cut(&self.code);
        if !code.trim().is_empty() {
            let fence = fence(&code);
            words.push_str(&format!("\n{fence}\n{code}\n{fence}"));
            if left_out > 0 {
                words.push_str(&format!("\n({left_out} more lines not shown)"));
            }
        }
        words.push_str("\n\n");
        words.push_str(self.text.trim());
        words
    }

    /// The comment in a quote's words, when they are one.
    pub fn read(words: &str) -> Option<LineComment> {
        let (head, rest) = words.split_once('\n')?;
        let head = head.strip_prefix(BEGIN)?.strip_suffix(':')?;
        let (path, place) = head.rsplit_once('`')?;
        let (place, removed) = match place.strip_suffix(REMOVED) {
            Some(place) => (place, true),
            None => (place, false),
        };
        let lines = if place.is_empty() {
            None
        } else if let Some(line) = place.strip_prefix(", line ") {
            let line = line.parse().ok()?;
            Some((line, line))
        } else {
            let (first, last) = place.strip_prefix(", lines ")?.split_once('-')?;
            Some((first.parse().ok()?, last.parse().ok()?))
        };
        let (mut code, mut text) = (String::new(), rest);
        if rest.starts_with("```") {
            let (fence, body) = rest.split_once('\n')?;
            let end = body.find(&format!("\n{fence}\n"))?;
            code = body[..end].to_string();
            text = &body[end + fence.len() + 2..];
            if let Some((note, after)) = text.split_once('\n') {
                if note.starts_with('(') && note.ends_with(" more lines not shown)") {
                    code.push_str("\n…");
                    text = after;
                }
            }
        }
        Some(LineComment {
            path: path.to_string(),
            lines,
            removed,
            code,
            text: text.trim().to_string(),
        })
    }
}

fn with_alpha(color: ColorU, alpha: f32) -> ColorU {
    ColorU { a: (alpha * 255.0) as u8, ..color }
}

/// How a comment's card is drawn.
pub struct Look {
    pub theme: Theme,
    pub ui: FamilyId,
    pub mono: FamilyId,
    /// Lines of code shown, and lines of what was written; `None`: all.
    pub code_lines: Option<usize>,
    pub text_lines: Option<usize>,
}

fn first_lines(text: &str, most: Option<usize>) -> String {
    let Some(most) = most.filter(|most| text.lines().count() > *most) else {
        return text.to_string();
    };
    let mut kept: Vec<&str> = text.lines().take(most).collect();
    kept.push("…");
    kept.join("\n")
}

/// The file and lines, the code, and under it what the person wrote.
pub fn card(comment: &LineComment, look: &Look) -> Box<dyn Element> {
    let theme = look.theme;
    let place = Text::new(comment.path.clone(), look.mono, type_scale::small())
        .with_color(theme.sub_text())
        .soft_wrap(false)
        // The file's name is at the end.
        .with_clip(ClipConfig::start())
        .finish();
    let mut head = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(7.0)
        .with_child(render_icon(AppIcon::MessageSquare, theme.accent, 12.0))
        .with_child(Shrinkable::new(1.0, place).finish());
    if let Some(range) = comment.range() {
        let color = if comment.removed { theme.ui_red() } else { theme.accent };
        head = head.with_child(
            Container::new(
                Text::new(range, look.mono, type_scale::caption())
                    .with_color(color)
                    .soft_wrap(false)
                    .finish(),
            )
            .with_horizontal_padding(6.0)
            .with_vertical_padding(1.0)
            .with_background_color(with_alpha(color, 0.13))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
            .finish(),
        );
    }
    let mut card = Flex::column()
        .with_main_axis_size(MainAxisSize::Min)
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(
            Container::new(head.finish())
                .with_horizontal_padding(11.0)
                .with_vertical_padding(7.0)
                .finish(),
        );
    if !comment.code.trim().is_empty() {
        let language = dragent_editor::Language::from_path(Path::new(&comment.path));
        let mut code = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for line in first_lines(&comment.code, look.code_lines).lines() {
            code.add_child(
                crate::workspace::highlighted_source(
                    // An empty line keeps its height.
                    if line.is_empty() { " " } else { line },
                    language,
                    &theme,
                    look.mono,
                    type_scale::small(),
                    Weight::Normal,
                    false,
                )
                .soft_wrap(false)
                .with_clip(ClipConfig::ellipsis())
                .finish(),
            );
        }
        let edge = if comment.removed { theme.ui_red() } else { theme.accent };
        card.add_child(
            Container::new(
                Container::new(code.finish())
                    .with_horizontal_padding(11.0)
                    .with_vertical_padding(7.0)
                    .with_border(Border::left(2.0).with_border_color(edge))
                    .finish(),
            )
            .with_background_color(with_alpha(theme.foreground, 0.04))
            .finish(),
        );
    }
    if !comment.text.is_empty() {
        let words = Text::new(first_lines(&comment.text, look.text_lines), look.ui, type_scale::body())
            .with_line_height_ratio(1.4)
            .with_color(theme.main_text())
            .finish();
        card.add_child(
            Container::new(
                Flex::row().with_child(Expanded::new(1.0, words).finish()).finish(),
            )
            .with_horizontal_padding(11.0)
            .with_vertical_padding(8.0)
            .finish(),
        );
    }
    Container::new(card.finish())
        .with_background_color(theme.surface_1())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::composer::quotes;

    fn comment(code: &str, text: &str) -> LineComment {
        LineComment {
            path: "src/a b.rs".into(),
            lines: Some((3, 7)),
            removed: false,
            code: code.into(),
            text: text.into(),
        }
    }

    /// Through a sent message and back.
    fn sent(comment: &LineComment) -> LineComment {
        let message = quotes::joined(&[comment.to_words()], "Please");
        let (found, rest) = quotes::split(&message);
        assert_eq!((found.len(), rest), (1, "Please"));
        LineComment::read(&found[0]).expect("a comment")
    }

    #[test]
    fn a_comment_comes_back_out_of_a_message() {
        for given in [
            comment("fn a() {\n\n    b()\n}", "Rename this\n\nand add a test"),
            comment("", "No code came with it"),
            comment("```rust\nlet a = 1;\n```", "A fence in the code"),
            LineComment { lines: Some((4, 4)), removed: true, ..comment("gone", "Why?") },
            LineComment { lines: None, ..comment("new", "No numbers") },
        ] {
            assert_eq!(sent(&given), given);
        }
    }

    #[test]
    fn long_code_is_cut_and_says_so() {
        let long: Vec<String> = (0..500).map(|n| format!("line {n}")).collect();
        let words = comment(&long.join("\n"), "Too long").to_words();
        assert!(words.contains("(420 more lines not shown)"), "{words}");
        let read = LineComment::read(&words).unwrap();
        assert!(read.code.ends_with("line 79\n…"));
        assert_eq!(read.text, "Too long");
        // A minified file: one line longer than a whole quote.
        let words = comment(&"x".repeat(100_000), &"y".repeat(LONGEST_TEXT)).to_words();
        assert!(words.chars().count() < quotes::LONGEST);
    }

    #[test]
    fn ordinary_quotes_are_not_comments() {
        for words in ["one\ntwo", "Comment on this", "Comment on `a`, lines x-y:\nz", ""] {
            assert_eq!(LineComment::read(words), None, "{words}");
        }
    }

    #[test]
    fn a_comment_is_named_by_what_was_written() {
        let message = quotes::joined(&[comment("let a = 1;", "Rename this").to_words()], "");
        assert_eq!(quotes::named_by(&message), "Rename this");
        assert_eq!(comment("", "").place(), "a b.rs:3–7");
    }
}
