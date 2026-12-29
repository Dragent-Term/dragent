//! Right-to-left paragraphs in replies.
//!
//! The platform text layout (Core Text on the Mac, the cross-platform shaper
//! elsewhere) already orders mixed-direction runs inside one text element, so
//! nothing here reorders characters. All that is decided here is paragraph
//! direction: the first strong character wins, and a paragraph whose first
//! strong letter is Hebrew or Arabic is right-aligned with its bullet or
//! quote bar on the right. Code blocks are never passed through here.

use pulldown_cmark::Event;

use crate::terminal::render::markdown_formula_line::Reads;

/// Whether `c` is a strong right-to-left letter (Hebrew or Arabic).
fn is_rtl_strong(c: char) -> bool {
    if !c.is_alphabetic() {
        return false;
    }
    matches!(c as u32,
        0x0590..=0x05FF        // Hebrew
        | 0x0600..=0x06FF      // Arabic
        | 0x0750..=0x077F      // Arabic Supplement
        | 0x08A0..=0x08FF      // Arabic Extended-A
        | 0xFB1D..=0xFDFF      // Hebrew/Arabic presentation forms-A
        | 0xFE70..=0xFEFF      // Arabic presentation forms-B
    )
}

/// Whether `c` is a strong left-to-right letter.
fn is_ltr_strong(c: char) -> bool {
    c.is_alphabetic() && !c.is_numeric() && !is_rtl_strong(c)
}

/// Whether the first strong character of `text` is right-to-left. Text with no
/// strong character (numbers and punctuation only) counts as left-to-right.
pub(crate) fn first_strong_is_rtl(text: &str) -> bool {
    text.chars()
        .find(|&c| is_rtl_strong(c) || is_ltr_strong(c))
        .is_some_and(is_rtl_strong)
}

/// Which way one word reads. Numbers and punctuation go with their line.
pub(crate) fn reads(word: &str) -> Reads {
    match word.chars().find(|&c| is_rtl_strong(c) || is_ltr_strong(c)) {
        Some(c) if is_rtl_strong(c) => Reads::RightToLeft,
        Some(_) => Reads::LeftToRight,
        None => Reads::Either,
    }
}

/// Whether a list item starting at `start` reads right-to-left, judged by its
/// first text or code event.
pub(crate) fn item_is_rtl(events: &[Event<'_>], start: usize, end: usize) -> bool {
    first_strong_is_rtl(&item_leading_text(events, start, end))
}

fn item_leading_text(events: &[Event<'_>], start: usize, end: usize) -> String {
    let mut text = String::new();
    for event in &events[start..end.min(events.len())] {
        match event {
            Event::Text(s) | Event::Code(s) => text.push_str(s),
            Event::SoftBreak | Event::HardBreak => text.push(' '),
            _ => {}
        }
        if text.chars().any(|c| is_rtl_strong(c) || is_ltr_strong(c)) {
            break;
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use pulldown_cmark::{Parser, Tag};

    #[test]
    fn hebrew_and_arabic_first_is_rtl() {
        assert!(first_strong_is_rtl("שלום עולם"));
        assert!(first_strong_is_rtl("مرحبا بالعالم"));
        assert!(first_strong_is_rtl("123 שלום"));
        assert!(first_strong_is_rtl("\"שלום\" אמר"));
    }

    #[test]
    fn latin_first_stays_ltr_even_with_rtl_later() {
        assert!(!first_strong_is_rtl("Hello שלום"));
        assert!(!first_strong_is_rtl("The result is 42"));
        assert!(!first_strong_is_rtl("123"));
        assert!(!first_strong_is_rtl(""));
        assert!(!first_strong_is_rtl("..."));
    }

    #[test]
    fn numbers_and_punctuation_before_rtl_do_not_decide() {
        assert!(first_strong_is_rtl("42. שלום"));
        assert!(first_strong_is_rtl("(مرحبا)"));
    }

    #[test]
    fn a_list_item_is_rtl_by_its_first_words() {
        let events: Vec<Event<'_>> = Parser::new_ext(
            "- שלום\n- hello\n",
            pulldown_cmark::Options::ENABLE_TASKLISTS,
        )
        .collect();
        let items: Vec<usize> = events
            .iter()
            .enumerate()
            .filter_map(|(index, e)| matches!(e, Event::Start(Tag::Item)).then_some(index))
            .collect();
        assert!(item_is_rtl(&events, items[0] + 1, items[1]));
        assert!(!item_is_rtl(&events, items[1] + 1, events.len()));
    }
}
