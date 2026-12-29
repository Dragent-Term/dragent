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

/// Seven characters to a row.
fn sevens(line: &str) -> Box<[usize]> {
    (7..line.chars().count()).step_by(7).collect()
}

#[test]
fn an_edited_text_has_the_rows_of_one_wrapped_afresh() {
    let pieces = [
        "x",
        "\n",
        "",
        "日本",
        "a longer piece of text",
        "\n\n",
        "one\ntwo\n",
    ];
    for seed in 1..=20u64 {
        let mut dice = Dice(seed * 0x9E37_79B9 + 3);
        let mut text = TextStore::from("echo añadir | grep x\nls\n\nand a much longer line here\n");
        let mut wrapped = WrappedText::new(&text, sevens);
        for _ in 0..200 {
            let start = dice.roll(text.len_chars() + 1);
            let end = start + [0, 0, 1, 9][dice.roll(4)];
            text.replace_chars(start..end, pieces[dice.roll(pieces.len())]);
            wrapped.follow(&text, sevens);

            // Every row listed the plain way.
            let mut rows = Vec::new();
            let mut start = 0;
            for (number, line) in text.to_string().split('\n').enumerate() {
                let count = line.chars().count();
                let mut starts = vec![0];
                starts.extend(sevens(line));
                for (nth, from) in starts.iter().enumerate() {
                    let to = starts.get(nth + 1).copied().unwrap_or(count);
                    rows.push((number, nth > 0, start + from..start + to));
                }
                start += count + 1;
            }
            assert_eq!(wrapped.len(), rows.len());
            for (number, row) in rows.iter().enumerate() {
                assert_eq!(wrapped.row(number).as_ref(), Some(row));
            }
            assert_eq!(wrapped.row(rows.len()), None);
            for position in 0..=text.len_chars() {
                let holding = rows.iter().position(|(_, _, chars)| position <= chars.end);
                assert_eq!(Some(wrapped.row_at(position)), holding, "at {position}");
            }
        }
    }
}

#[test]
fn an_edit_wraps_the_lines_it_touched_and_not_the_rest() {
    let mut text = TextStore::from("echo one\n".repeat(5_000));
    let mut wrapped = WrappedText::new(&text, sevens);
    text.insert(9_000, "x\ny");
    let read = std::cell::Cell::new(0);
    wrapped.follow(&text, |line| {
        read.set(read.get() + 1);
        sevens(line)
    });
    assert_eq!(read.get(), 2);
    assert_eq!(wrapped.len(), WrappedText::new(&text, sevens).len());
}
