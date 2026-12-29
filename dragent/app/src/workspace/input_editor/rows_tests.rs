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

#[test]
fn comment_and_string_states_match_a_full_read_after_any_edits() {
    let pieces = [
        "x",
        "/*",
        "*/",
        "`",
        "\"",
        "\n",
        "// c\n",
        "",
        "/* a\nb */\n",
        "`one\ntwo`\n",
        "const a = 1;\n",
    ];
    for language in [Language::TypeScript, Language::Rust, Language::Html] {
        for seed in 1..=8u64 {
            let mut dice = Dice(seed * 0x9E37_79B9 + 3);
            let mut text =
                TextStore::from("const a = `t`;\n/* c\n   d */\nlet b = 2;\n".repeat(40));
            let mut facts = LineFacts::new(&text, language);
            for _ in 0..250 {
                for _ in 0..=dice.roll(2) {
                    let start = dice.roll(text.len_chars() + 1);
                    let end = start + [0, 0, 1, 2, 90][dice.roll(5)];
                    text.replace_chars(start..end, pieces[dice.roll(pieces.len())]);
                }
                facts.follow(&text, language);
                // Read a few places in any order, as scrolling does, so what
                // is worked out stops partway most of the time.
                let full = LexicalHighlighter::line_start_states(language, &text.to_string());
                for _ in 0..dice.roll(4) {
                    let line = dice.roll(full.len());
                    assert_eq!(
                        facts.state_at(line),
                        full[line],
                        "{language:?} {seed} line {line}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_typed_letter_reads_a_few_lines_and_not_the_file() {
    let mut text = TextStore::from("let a = 1;\n".repeat(5_000));
    let mut facts = LineFacts::new(&text, Language::Rust);
    facts.state_at(4_000);
    assert_eq!(facts.states.known(), 4_000);
    text.insert(11_000, "x");
    facts.follow(&text, Language::Rust);
    assert_eq!(facts.states.known(), 1_000);
    facts.state_at(1_001);
    // The next line begins as it did before, which settles all below it.
    assert_eq!(facts.states.known(), 4_000);
}

#[test]
fn hidden_rows_agree_with_a_plain_list() {
    for seed in 1..=200u64 {
        let mut dice = Dice(seed * 0x9E37_79B9 + 5);
        let rows = 1 + dice.roll(40);
        let folds: Vec<_> = (0..dice.roll(6))
            .map(|_| {
                // The row a fold hangs from always stays.
                let start = 1 + dice.roll(rows + 4);
                start..start + dice.roll(9)
            })
            .collect();
        let hidden = HiddenRows::new(folds.clone(), rows);
        let list: Vec<usize> = (0..rows)
            .filter(|row| !folds.iter().any(|fold| fold.contains(row)))
            .collect();
        assert_eq!(rows - hidden.total, list.len(), "{folds:?}");
        for (shown, row) in list.iter().enumerate() {
            assert_eq!(hidden.row_of(shown), *row, "{folds:?}");
        }
        for row in 0..rows {
            let at = list.iter().position(|listed| *listed == row);
            assert_eq!(hidden.shown(row), at, "{folds:?} {row}");
            let before = list.iter().rposition(|listed| *listed <= row).unwrap();
            assert_eq!(hidden.shown_at_or_before(row), before, "{folds:?} {row}");
        }
    }
}

#[test]
fn a_closed_fold_reads_as_one_line_and_an_outdated_one_as_none() {
    let source = "fn é() {\n    a();\n}\nlast";
    let index = dragent_editor::FoldIndex::from_text(Language::Rust, source);
    let region = index.region_starting_at(1).unwrap();
    let folded = folded_line(region, &TextStore::from(source)).unwrap();
    assert_eq!(Some(&folded), region.folded_line(source).as_ref());
    assert!(folded.starts_with("fn é() {") && !folded.contains("a();"));
    assert_eq!(folded_line(region, &TextStore::from("fn")), None);
}
