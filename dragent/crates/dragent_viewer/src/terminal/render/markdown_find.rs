//! Words being looked for in a conversation, marked where they are drawn.
//!
//! Like the links of a reply, what is looked for belongs to the caller and is
//! held for the time of a render.

use std::cell::RefCell;
use std::ops::Range;

use warpui::color::ColorU;
use warpui::elements::Text;

struct Search {
    query: Vec<char>,
    /// Matches drawn so far.
    drawn: usize,
    /// The one the person is at, counted over everything drawn.
    at: Option<usize>,
    mark: ColorU,
    strong: ColorU,
}

thread_local! {
    static SEARCH: RefCell<Option<Search>> = const { RefCell::new(None) };
}

/// Nothing is marked any more when dropped.
pub struct Finding;

impl Drop for Finding {
    fn drop(&mut self) {
        SEARCH.with(|held| held.borrow_mut().take());
    }
}

/// Until the guard goes, `query` is marked in every text drawn, and its match
/// number `at` more strongly.
#[must_use]
pub fn finding(query: &str, at: Option<usize>, mark: ColorU, strong: ColorU) -> Finding {
    let search = Search {
        query: folded(query),
        drawn: 0,
        at,
        mark,
        strong,
    };
    SEARCH.with(|held| *held.borrow_mut() = Some(search));
    Finding
}

/// One character for each of `text`'s, the same for upper and lower case.
pub fn folded(text: &str) -> Vec<char> {
    let lower = |c: char| c.to_lowercase().next().unwrap_or(c);
    text.chars().map(lower).collect()
}

/// Where `query` is in `text`, both [`folded`], as character ranges.
pub fn matches(text: &[char], query: &[char]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let Some(first) = query.first() else {
        return found;
    };
    let mut from = 0;
    while let Some(next) = text[from..].iter().position(|c| c == first) {
        let start = from + next;
        if text[start..].starts_with(query) {
            from = start + query.len();
            found.push(start..from);
        } else {
            from = start + 1;
        }
    }
    found
}

/// `text` with what is being looked for marked.
pub fn mark_found(text: Text) -> Text {
    SEARCH.with(|held| {
        let mut held = held.borrow_mut();
        let Some(search) = held.as_mut() else {
            return text;
        };
        let marks: Vec<(Range<usize>, ColorU)> = matches(&folded(text.text()), &search.query)
            .into_iter()
            .enumerate()
            .map(|(n, range)| {
                let strong = search.at == Some(search.drawn + n);
                (range, if strong { search.strong } else { search.mark })
            })
            .collect();
        search.drawn += marks.len();
        if marks.is_empty() {
            return text;
        }
        text.with_marks(&marks)
    })
}

/// A Markdown text as it reads once drawn, for looking through it.
pub fn plain_text(markdown: &str) -> String {
    let mut out = String::with_capacity(markdown.len());
    walk(markdown, |piece| match piece {
        Piece::Words { text, .. } => out.push_str(text),
        Piece::Space => out.push(' '),
        Piece::Line | Piece::Cell => out.push('\n'),
    });
    out
}

pub(super) enum Piece<'a> {
    Words {
        text: &'a str,
        /// Said when the text is read aloud: not a code block, nor what a
        /// picture is called.
        said: bool,
    },
    Space,
    Line,
    /// The end of a table's cell.
    Cell,
}

/// The pieces of `markdown` in the order they are drawn.
pub(super) fn walk(markdown: &str, mut put: impl FnMut(Piece<'_>)) {
    use pulldown_cmark::{Event, Parser, Tag, TagEnd};
    let options = crate::terminal::render::markdown_reply::markdown_options();
    let (mut ended, mut unsaid) = (false, 0usize);
    for event in Parser::new_ext(markdown, options) {
        match &event {
            Event::Start(Tag::CodeBlock(_) | Tag::Image { .. }) => unsaid += 1,
            Event::End(TagEnd::CodeBlock | TagEnd::Image) => unsaid = unsaid.saturating_sub(1),
            _ => {}
        }
        match event {
            Event::Text(words) | Event::Code(words) => {
                if !words.is_empty() {
                    ended = words.ends_with('\n');
                }
                put(Piece::Words {
                    text: &words,
                    said: unsaid == 0,
                });
            }
            Event::SoftBreak => {
                ended = false;
                put(Piece::Space);
            }
            Event::HardBreak | Event::End(_) if !ended => {
                // The end of bold words or a link doesn't end the line.
                if !matches!(&event, Event::End(tag) if is_inline(tag)) {
                    ended = true;
                    put(match event {
                        Event::End(TagEnd::TableCell) => Piece::Cell,
                        _ => Piece::Line,
                    });
                }
            }
            _ => {}
        }
    }
}

fn is_inline(tag: &pulldown_cmark::TagEnd) -> bool {
    use pulldown_cmark::TagEnd;
    matches!(
        tag,
        TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link | TagEnd::Image
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_ignore_case_and_never_overlap() {
        let find = |text: &str, query: &str| matches(&folded(text), &folded(query));
        assert_eq!(find("Tour, TOUR and détour", "tour"), [0..4, 6..10, 17..21]);
        assert_eq!(find("aaaa", "aa"), [0..2, 2..4]);
        assert!(find("anything", "").is_empty());
        assert_eq!(find("İstanbul", "stan"), [1..5]);
    }

    #[test]
    fn a_reply_is_searched_as_it_reads() {
        let plain = plain_text("Set the **ti**mer in `tour.ts`\nnow:\n\n```ts\nstart();\n```\n");
        assert_eq!(plain, "Set the timer in tour.ts now:\nstart();\n");
    }
}
