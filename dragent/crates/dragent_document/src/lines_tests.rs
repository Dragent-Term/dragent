use super::*;

struct Dice(u64);
impl Dice {
    fn roll(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % below.max(1) as u64) as usize
    }
}

fn lines(text: &TextStore) -> Vec<String> {
    text.to_string().split('\n').map(str::to_string).collect()
}

fn check(old: &TextStore, new: &TextStore) -> LineChange {
    let (before, after) = (lines(old), lines(new));
    let change = new.lines_changed_since(old).unwrap_or(LineChange {
        first: 0,
        old_lines: 0,
        new_lines: 0,
    });
    let mut patched = before.clone();
    patched.splice(
        change.first..change.first + change.old_lines,
        after[change.first..change.first + change.new_lines].to_vec(),
    );
    assert_eq!(patched, after, "{change:?}");
    change
}

#[test]
fn changed_lines_and_widths_follow_random_edits() {
    let pieces = [
        "x",
        "\n",
        "é",
        "日本",
        "🙂",
        "\t\t",
        "a\nb\nc",
        "",
        "\n\n",
        "words go here\n",
        "one long line of text that may well become the widest",
    ];
    for seed in 1..=12u64 {
        let mut dice = Dice(seed * 0x9E37_79B9 + 1);
        let mut text = TextStore::from("fn main() {\n    let é = 日本;\n}\n\n".repeat(150));
        let mut widths = LineWidths::new(&text);
        let mut kept = vec![text.snapshot()];
        for _ in 0..200 {
            let old = text.snapshot();
            if dice.roll(6) == 0 {
                text = kept[dice.roll(kept.len())].snapshot();
            } else {
                for _ in 0..=dice.roll(3) {
                    let start = dice.roll(text.len_chars() + 1);
                    let end = start + [0, 0, 1, 9, 400][dice.roll(5)];
                    text.replace_chars(start..end, pieces[dice.roll(pieces.len())]);
                }
                kept.push(text.snapshot());
            }
            check(&old, &text);
            if let Some(change) = text.lines_changed_since(&old) {
                widths.follow(&text, change);
            }
            let fresh = LineWidths::new(&text);
            assert_eq!(widths.lines, fresh.lines);
            assert_eq!(widths.widest, fresh.widest);
            let longest = lines(&text).iter().map(|l| l.chars().count()).max();
            assert_eq!(Some(widths.longest_chars()), longest);
        }
    }
}

#[test]
fn one_typed_letter_changes_one_line() {
    let old = TextStore::from("a line\n".repeat(20_000));
    let mut new = old.snapshot();
    new.insert(70_000, "x");
    let change = check(&old, &new);
    assert_eq!(
        (change.first, change.old_lines, change.new_lines),
        (10_000, 1, 1)
    );
    assert_eq!(old.lines_changed_since(&old.snapshot()), None);
    // The same words typed again are no change either.
    assert_eq!(
        TextStore::from("a line\n".repeat(20_000)).lines_changed_since(&old),
        None
    );
}

#[test]
fn text_from_nothing_and_back_to_nothing() {
    let (empty, full) = (TextStore::new(), TextStore::from("a\nb"));
    check(&empty, &full);
    check(&full, &empty);
}

#[test]
fn wide_characters_and_tabs_count_for_their_width() {
    let text = TextStore::from("sixteen letters!\n日本日本日本日本日本\n\t\t\t\t.\nx");
    assert_eq!(LineWidths::new(&text).widest()[..2], [1, 2]);
    assert_eq!(LineWidths::new(&text).longest_chars(), 16);
    // Blanks inside a line count once, at its end twice.
    let text = TextStore::from("ab  cd  ef\nabcdefg   \nabcdefghijk");
    assert_eq!(LineWidths::new(&text).widest(), [1, 2, 0]);
}
