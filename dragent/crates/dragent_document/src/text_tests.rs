use super::*;
use crate::capabilities_for_text;

/// The same edit on a plain string, by characters.
fn replace(plain: &mut String, chars: Range<usize>, text: &str) {
    let byte = |index: usize| {
        plain
            .char_indices()
            .nth(index)
            .map_or(plain.len(), |(at, _)| at)
    };
    let bytes = byte(chars.start)..byte(chars.end);
    plain.replace_range(bytes, text);
}

fn same_everywhere(text: &TextStore, plain: &str) {
    let chars: Vec<char> = plain.chars().collect();
    assert_eq!(*text, *plain);
    assert_eq!(text.len(), plain.len());
    assert_eq!(text.len_chars(), chars.len());
    assert_eq!(text.line_count(), plain.split('\n').count());
    let (mut byte, mut line) = (0, 0);
    for (index, c) in chars.iter().enumerate() {
        assert_eq!(text.char_at(index), Some(*c));
        assert_eq!(text.byte_of_char(index), byte);
        assert_eq!(text.char_of_byte(byte), index);
        assert_eq!(text.line_of_char(index), line);
        byte += c.len_utf8();
        line += usize::from(*c == '\n');
    }
    assert_eq!(text.char_at(chars.len()), None);
    assert_eq!(text.byte_of_char(chars.len() + 9), plain.len());
    assert_eq!(text.line_of_char(chars.len() + 9), line);
    let mut start = 0;
    for (number, expected) in plain.split('\n').enumerate() {
        assert_eq!(text.line(number), expected);
        assert_eq!(text.line_start(number), start);
        start += expected.chars().count() + 1;
    }
    assert!(!text.is_joined());
}

fn same_policy(text: &TextStore, plain: &str) {
    let (mut mine, exact) = (text.capabilities(), capabilities_for_text(plain));
    assert!(mine.longest_line_chars >= exact.longest_line_chars);
    mine.longest_line_chars = exact.longest_line_chars;
    assert_eq!(mine, exact);
}

/// Small steady numbers, so a failure comes back the same way.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % below.max(1) as u64) as usize
    }
}

#[test]
fn any_run_of_edits_matches_a_plain_string() {
    const PIECES: [&str; 12] = [
        "a",
        "\n",
        "\r\n",
        "\r",
        "é",
        "👩‍👩‍👧",
        "    ",
        "fn main() {\n",
        "\n\n",
        "",
        "\u{2028}",
        "日本語",
    ];
    for seed in 1..=40 {
        let mut dice = Dice(seed * 0x9E37_79B9);
        let mut plain = "let x = 1;\r\nsecond ü line\n".repeat(dice.roll(6));
        let mut text = TextStore::from(plain.as_str());
        let mut history = Vec::new();
        for step in 0..121 {
            let len = plain.chars().count();
            let start = dice.roll(len + 1);
            let end = (start + dice.roll(9) * dice.roll(2)).min(len);
            let piece = PIECES[dice.roll(PIECES.len())];
            history.push((text.snapshot(), plain.clone()));
            text.replace_chars(start..end, piece);
            replace(&mut plain, start..end, piece);
            assert_eq!(text, plain);
            if step % 6 == 0 {
                same_everywhere(&text, &plain);
                same_policy(&text, &plain);
            }
        }
        // Every version kept for undo is still what it was.
        for (kept, expected) in history {
            assert_eq!(kept, expected);
        }
    }
}

#[test]
fn long_lines_keep_the_reduced_mode_right_through_edits() {
    let long = |chars: usize| "x".repeat(chars);
    let mut plain = format!("{}\nshort\n{}\n", long(20_500), long(100_000));
    let mut text = TextStore::from(plain.as_str());
    same_policy(&text, &plain);
    for (range, piece) in [
        (0..100, ""),
        (0..500, ""),
        (20_000..20_000, "yy"),
        (19_990..19_995, ""),
        (20_100..20_110, ""),
        (20_100..100_100, "\n"),
        (0..20_100, ""),
        (3..3, "\n\n\n"),
    ] {
        text.replace_chars(range.clone(), piece);
        replace(&mut plain, range, piece);
        same_policy(&text, &plain);
    }
    assert!(!text.capabilities().large_file);
    text.insert(2, &long(25_000));
    assert!(text.capabilities().large_file);
}

#[test]
fn only_a_newline_ends_a_line() {
    let text = TextStore::from("one\r\ntwo\u{2028}still\u{b}two\rtwo\n");
    assert_eq!(text.line_count(), 3);
    assert_eq!(text.line(0), "one\r");
    assert_eq!(text.line(2), "");
    assert_eq!(text.line_range_at(5), 5..22);
}

#[test]
fn positions_past_the_end_are_the_end() {
    let mut text = TextStore::from("ab\ncd");
    assert_eq!(text.line_start(9), 5);
    assert_eq!(text.line_range(9), 5..5);
    assert_eq!(text.slice(4..99), "d");
    #[allow(clippy::reversed_empty_ranges)]
    let backwards = 4..1;
    assert_eq!(text.slice(backwards), "");
    text.replace_chars(80..99, "!");
    assert_eq!(text, "ab\ncd!");
    text.clear();
    assert_eq!(
        (text.len(), text.line_count(), text.line_range(0)),
        (0, 1, 0..0)
    );
}

#[test]
fn walking_both_ways_from_a_position() {
    let text = TextStore::from("añb\nc");
    assert_eq!(text.chars_from(1).collect::<String>(), "ñb\nc");
    assert_eq!(text.chars_before(3).collect::<String>(), "bña");
    assert_eq!(text.chars_from(50).next(), None);
}

#[test]
fn one_joined_copy_serves_a_version_and_goes_with_the_next_edit() {
    let mut text = TextStore::from("hello");
    let shown = text.clone();
    assert!(!text.is_joined());
    assert_eq!(&shown[1..3], "el");
    assert!(text.is_joined(), "clones share it");
    assert!(!text.snapshot().is_joined(), "undo does not keep it");
    text.insert(5, "!");
    assert!(!text.is_joined());
    assert_eq!((&*text, &*shown), ("hello!", "hello"));

    let whole: Arc<str> = Arc::from("saved");
    assert!(Arc::ptr_eq(
        TextStore::from_shared(whole.clone()).joined(),
        &whole
    ));
}
