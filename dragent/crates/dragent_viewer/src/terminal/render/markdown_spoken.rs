//! A Markdown text as it is read aloud, and where each word of that is in the
//! text as it is drawn.

use std::ops::Range;

use super::markdown_find::{folded, matches, walk, Piece};

/// What to say of a text: its words, without code blocks and addresses.
#[derive(Debug, Default)]
pub struct Spoken {
    said: String,
    /// The text as drawn, one [`folded`] character each.
    drawn: Vec<char>,
    /// Where in `drawn` each UTF-16 unit of `said` is: voices count in those.
    places: Vec<u32>,
}

impl Spoken {
    pub fn new(markdown: &str) -> Self {
        let mut spoken = Spoken::default();
        let mut drawn = String::new();
        let mut at = 0u32;
        walk(markdown, |piece| match piece {
            Piece::Words { text, said } => {
                if said {
                    spoken.say(text, at);
                }
                drawn.push_str(text);
                at += text.chars().count() as u32;
            }
            other => {
                let (shown, heard) = match other {
                    Piece::Space => (' ', " "),
                    Piece::Cell => ('\n', ", "),
                    _ => ('\n', "\n"),
                };
                let last = spoken.said.chars().next_back();
                if last.is_some_and(|last| !last.is_whitespace()) {
                    spoken.put(heard, at);
                }
                drawn.push(shown);
                at += 1;
            }
        });
        spoken.drawn = folded(&drawn);
        spoken
    }

    /// `words` as they are, for text that isn't a reply.
    pub fn plain(words: &str) -> Self {
        let mut spoken = Spoken::default();
        spoken.say(words, 0);
        spoken.drawn = folded(words);
        spoken
    }

    /// Nothing in it can be said.
    pub fn is_empty(&self) -> bool {
        !self.said.chars().any(char::is_alphanumeric)
    }

    /// What is left to say from UTF-16 unit `from` on.
    pub fn from(&self, from: usize) -> String {
        let units: Vec<u16> = self.said.encode_utf16().skip(from).collect();
        String::from_utf16_lossy(&units)
    }

    /// The first unit to say to start at character `drawn` of the text.
    pub fn unit_at(&self, drawn: usize) -> usize {
        self.places
            .partition_point(|place| (*place as usize) < drawn)
    }

    /// The word at `units`, and which one of its kind it is in the text.
    pub fn word(&self, units: Range<usize>) -> Option<(String, usize)> {
        if units.is_empty() {
            return None;
        }
        let start = *self.places.get(units.start)? as usize;
        let last = *self.places.get(units.end - 1)? as usize;
        let word = self.drawn.get(start..=last)?;
        if !word.iter().any(|c| c.is_alphanumeric()) {
            return None;
        }
        let before = matches(&self.drawn, word)
            .iter()
            .take_while(|found| found.end <= start)
            .count();
        Some((word.iter().collect(), before))
    }

    /// Where match `nth` of `words` is in the text.
    pub fn find(&self, words: &str, nth: usize) -> Option<usize> {
        let found = matches(&self.drawn, &folded(words));
        found.get(nth).map(|found| found.start)
    }

    fn put(&mut self, words: &str, at: u32) {
        self.said.push_str(words);
        self.places.extend(words.encode_utf16().map(|_| at));
    }

    fn say(&mut self, text: &str, at: u32) {
        let (mut address, mut starts) = (false, true);
        for (n, (byte, c)) in text.char_indices().enumerate() {
            let rest = &text[byte..];
            if starts && (rest.starts_with("https://") || rest.starts_with("http://")) {
                address = true;
            }
            if c.is_whitespace() {
                address = false;
            }
            starts = c.is_whitespace() || matches!(c, '(' | '<' | '"' | '[');
            if !address {
                self.said.push(c);
                let place = at + n as u32;
                self.places.extend((0..c.len_utf16()).map(|_| place));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::render::markdown_find::plain_text;

    const REPLY: &str = "## Done\n\nI fixed **the login** in [auth.rs](/a/auth.rs:4), see \
        https://example.com/x now.\n\n```rust\nfn main() {}\n```\n\n- It uses `token` 👋 then the end\n\n\
        ![shot](a.png)\n\n| Name | Time |\n|---|---|\n| Build | 4 s |\n";

    #[test]
    fn only_words_are_said() {
        assert_eq!(
            Spoken::new(REPLY).said,
            "Done\nI fixed the login in auth.rs, see  now.\nIt uses token 👋 then the end\n\
             Name, Time, Build, 4 s, "
        );
        assert!(Spoken::new("```\nonly code\n```").is_empty());
        assert!(Spoken::new("https://example.com").is_empty());
    }

    #[test]
    fn a_word_said_is_found_where_it_is_drawn() {
        let spoken = Spoken::new(REPLY);
        assert_eq!(spoken.drawn, folded(&plain_text(REPLY)));
        let units: Vec<u16> = spoken.said.encode_utf16().collect();
        let find = |word: &str, nth: usize| {
            let word: Vec<u16> = word.encode_utf16().collect();
            let mut at = (0..units.len()).filter(|n| units[*n..].starts_with(&word));
            let start = at.nth(nth).unwrap();
            start..start + word.len()
        };
        // "the" is in "then" too: each is told apart from the others.
        assert_eq!(spoken.word(find("the", 0)), Some(("the".into(), 0)));
        assert_eq!(spoken.word(find("then", 0)), Some(("then".into(), 0)));
        assert_eq!(spoken.word(find("the", 2)), Some(("the".into(), 2)));
        assert_eq!(spoken.word(find("Build", 0)), Some(("build".into(), 0)));
        assert_eq!(spoken.word(0..0), None);
        assert_eq!(spoken.word(9_000..9_004), None);
    }

    #[test]
    fn it_starts_from_a_word_further_down() {
        let spoken = Spoken::new(REPLY);
        let from = |words: &str| {
            let at = spoken.find(words, 0).unwrap();
            spoken.from(spoken.unit_at(at))
        };
        assert!(from("then").starts_with("then the end"));
        // From inside the code: what comes after it.
        assert!(from("fn main").trim_start().starts_with("It uses"));
        assert_eq!(spoken.from(usize::MAX), "");
    }
}
