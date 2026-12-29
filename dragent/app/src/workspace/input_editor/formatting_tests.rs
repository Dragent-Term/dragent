use super::*;

/// Each part that isn't plain, with a letter for each way it looks.
fn looks(line: &str) -> Vec<(String, String)> {
    let chars: Vec<char> = line.chars().collect();
    pieces(line, LineKind::Words)
        .into_iter()
        .filter(|piece| piece.look != Look::default())
        .map(|piece| {
            let look = piece.look;
            let ways = [
                (look.marker, 'm'),
                (look.bold, 'b'),
                (look.italic, 'i'),
                (look.code, 'c'),
                (look.list, 'l'),
                (look.quoted, 'q'),
            ];
            let ways = ways.iter().filter(|(on, _)| *on).map(|(_, way)| *way);
            (chars[piece.chars].iter().collect(), ways.collect())
        })
        .collect()
}

fn expect(line: &str, wanted: &[(&str, &str)]) {
    let wanted: Vec<(String, String)> = wanted
        .iter()
        .map(|(text, ways)| (text.to_string(), ways.to_string()))
        .collect();
    assert_eq!(looks(line), wanted, "{line}");
}

#[test]
fn what_is_marked_looks_like_it() {
    expect(
        "Fix **the é bug** now",
        &[("**", "mb"), ("the é bug", "b"), ("**", "mb")],
    );
    expect(
        "an *odd* `x * y * z`",
        &[
            ("*", "mi"),
            ("odd", "i"),
            ("*", "mi"),
            ("`", "mc"),
            ("x * y * z", "c"),
            ("`", "mc"),
        ],
    );
    expect(
        "**a `b` c**",
        &[
            ("**", "mb"),
            ("a ", "b"),
            ("`", "mbc"),
            ("b", "bc"),
            ("`", "mbc"),
            (" c", "b"),
            ("**", "mb"),
        ],
    );
    expect("## Plan", &[("## ", "mb"), ("Plan", "b")]);
    expect("> said", &[("> ", "mq"), ("said", "q")]);
    expect("  - one", &[("- ", "l")]);
    expect("12. twelve", &[("12. ", "l")]);
}

#[test]
fn names_sums_and_patterns_stay_plain() {
    for line in [
        "a snake_case_name and __init__",
        "2 * 3 * 4 and 2*3*4",
        "all *.rs, *.ts and src/**/*.md",
        "**not closed, nor `this",
        "\\*as it is\\*",
        "#tag and -flag",
        "a > b",
    ] {
        expect(line, &[]);
    }
}

#[test]
fn a_code_block_holds_until_its_own_mark() {
    let text = "a\n```rust\n**x**\n~~~\n```\n- b\n```";
    use LineKind::{Code, Fence, Words};
    let kinds = line_kinds(&TextStore::from(text));
    assert_eq!(kinds, [Words, Fence, Code, Code, Fence, Words, Fence]);
    let code = pieces("**x**", Code);
    assert_eq!(code.len(), 1, "nothing in it is bold: {code:?}");
}

/// Rows of seven characters; code gets five.
fn breaks(line: &str, kind: LineKind) -> Box<[usize]> {
    let width = if kind == LineKind::Code { 5 } else { 7 };
    (width..line.chars().count()).step_by(width).collect()
}

fn afresh(text: &TextStore) -> (Rc<WrappedText>, Vec<LineKind>) {
    let mut kinds = Vec::new();
    let wrapped = wrap(&mut kinds, text, breaks);
    (Rc::new(wrapped), kinds)
}

#[test]
fn lines_below_wrap_again_when_a_code_block_opens_or_closes_above() {
    let mut text = TextStore::from("one long line here\n\nand another long one\nlast of them all");
    let (mut wrapped, mut kinds) = afresh(&text);
    let edits: [(Range<usize>, &str); 6] = [
        (19..19, "```"),
        (4..4, "x"),
        (24..24, "\n"),
        (20..23, ""),
        (0..0, "```\nin\n```\n"),
        (7..10, ""),
    ];
    for (place, words) in edits {
        text.replace_chars(place, words);
        follow(&mut wrapped, &mut kinds, &text, breaks);
        let (fresh, fresh_kinds) = afresh(&text);
        assert_eq!(kinds, fresh_kinds);
        let rows = |wrapped: &WrappedText| {
            (0..wrapped.len())
                .map(|row| wrapped.row(row))
                .collect::<Vec<_>>()
        };
        assert_eq!(rows(&wrapped), rows(&fresh), "{}", text.to_string());
    }
}

#[test]
fn a_list_goes_on_and_an_empty_item_ends_it() {
    let next = |line: &str| carried_on(line);
    assert_eq!(next("- one").as_deref(), Some("- "));
    assert_eq!(next("  9. nine").as_deref(), Some("  10. "));
    assert_eq!(next("* [x] done").as_deref(), Some("* [ ] "));
    assert_eq!(next("> said").as_deref(), Some("> "));
    assert_eq!(next("- ").as_deref(), Some(""));
    assert_eq!(next("- [ ] ").as_deref(), Some(""));
    assert_eq!(next("# Plan"), None);
    assert_eq!(next("words"), None);
}

#[test]
fn a_line_full_of_marks_is_read_at_once() {
    let began = std::time::Instant::now();
    for line in [
        "*a ".repeat(1_333),
        "`a ``b ".repeat(570),
        "**a _b ".repeat(570),
        "*a* ".repeat(1_000),
    ] {
        assert!(!pieces(&line, LineKind::Words).is_empty());
    }
    let took = began.elapsed();
    assert!(took < std::time::Duration::from_millis(500), "{took:?}");
}
