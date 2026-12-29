//! Words around a position, read outwards from it.

use dragent_document::TextStore;

use crate::console::input_editing::is_word_char;

fn run(chars: impl Iterator<Item = char>, same: impl Fn(char) -> bool) -> usize {
    chars.take_while(|character| same(*character)).count()
}

/// Start of the word left of `cursor`.
pub(crate) fn word_start(text: &TextStore, cursor: usize) -> usize {
    if cursor == 0 {
        return 0;
    }
    let blanks = run(text.chars_before(cursor), char::is_whitespace);
    let last = (cursor - 1).saturating_sub(blanks);
    last - run(text.chars_before(last), is_word_char)
}

/// End of the word `cursor` is on; on a blank, of the one before it.
pub(crate) fn word_end(text: &TextStore, cursor: usize) -> usize {
    let cursor = cursor.min(text.len_chars());
    let from = if text.char_at(cursor).is_some_and(char::is_whitespace) {
        if cursor == 0 {
            return 0;
        }
        let blanks = run(text.chars_before(cursor), char::is_whitespace);
        (cursor - 1).saturating_sub(blanks)
    } else {
        cursor
    };
    from + run(text.chars_from(from), is_word_char)
}

/// The run of like characters a double click at `index` selects. Those in
/// `separators` never belong to a word.
pub(crate) fn word_range(text: &TextStore, index: usize, separators: &str) -> (usize, usize) {
    let index = index.min(text.len_chars().saturating_sub(1));
    let Some(clicked) = text.char_at(index) else {
        return (0, 0);
    };
    let separates = |c: char| separators.contains(c);
    let in_word = |c: char| (c.is_alphanumeric() || c == '_') && !separates(c);
    let same = |c: char| {
        if separates(clicked) {
            separates(c)
        } else if in_word(clicked) {
            in_word(c)
        } else if clicked.is_whitespace() {
            c.is_whitespace()
        } else {
            !in_word(c) && !c.is_whitespace() && !separates(c)
        }
    };
    (
        index - run(text.chars_before(index), same),
        index + run(text.chars_from(index), same),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console::input_editing;

    #[test]
    fn words_are_the_ones_the_terminal_input_finds() {
        for sample in [
            "",
            " ",
            "   ",
            "a",
            "let foo-bar = añadir(1);\n\n  next_one 日本 ",
            "\n\n x",
            "a  b\t\n",
        ] {
            let text = TextStore::from(sample);
            let chars: Vec<char> = sample.chars().collect();
            for at in 0..=chars.len() {
                assert_eq!(
                    word_start(&text, at),
                    input_editing::word_start(&chars, at),
                    "start from {at} in {sample:?}"
                );
                assert_eq!(
                    word_end(&text, at),
                    input_editing::word_end(&chars, at),
                    "end from {at} in {sample:?}"
                );
            }
        }
    }

    #[test]
    fn a_double_click_takes_the_run_it_lands_on() {
        let text = TextStore::from("one.two  (( x");
        assert_eq!(word_range(&text, 1, ""), (0, 3));
        assert_eq!(word_range(&text, 3, ""), (3, 4));
        assert_eq!(word_range(&text, 7, ""), (7, 9));
        assert_eq!(word_range(&text, 10, ""), (9, 11));
        assert_eq!(word_range(&text, 99, ""), (12, 13));
        assert_eq!(word_range(&text, 1, "n"), (1, 2));
        assert_eq!(word_range(&text, 0, "n"), (0, 1));
        assert_eq!(word_range(&TextStore::new(), 0, ""), (0, 0));
    }
}
