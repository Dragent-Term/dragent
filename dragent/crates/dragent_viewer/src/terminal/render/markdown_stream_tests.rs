use pulldown_cmark::{html, Options, Parser};

use super::*;

/// Markdown that exercises everything a split could get wrong.
const FRAGMENTS: &[&str] = &[
    "A plain paragraph with **bold**, `code` and a [link](https://a.dev).",
    "Two lines\nof one paragraph.",
    "# Heading",
    "A title\n---",
    "- one\n- two\n\n- three, loose",
    "1. first\n\n   more of first\n\n2. second",
    "- [ ] open\n- [x] done",
    "- with code:\n\n  ```sh\n  ls\n\n  pwd\n  ```\n- after",
    "1. Step:\n\n   ```\n   code\n\nnot indented, so the list is over",
    "```rust\nfn main() {\n\n    let x = [0];\n}\n```",
    "````md\n```\ninner\n\n```\n````",
    "~~~\ntilde\n\n~~~",
    "```mermaid\ngraph TD\n\n  A-->B\n```",
    "```not a fence``` but inline code",
    "| a | b |\n|---|---|\n| 1 | 2 |\n| 3 | 4 |",
    "a | b\n--|--\n1 | 2",
    "> quoted\n> still quoted\n\n> a second quote",
    "> ```\n> quoted code\n\n> [!NOTE]\n> callout",
    "> lazy\ncontinuation",
    "<details>\n<summary>More</summary>\n\nHidden text.\n\n```\ncode\n```\n\n</details>",
    "<!-- a comment\n\nstill the comment -->",
    "<div>\nhtml\n</div>",
    "<pre>\n\nkept\n\n</pre>",
    "Wrap it in a `<div>` element.",
    "    indented code\n\n    more of it",
    "See [the docs][ref] and [ref].",
    "[ref]: https://example.com/docs",
    "A note[^n] here.",
    "[^n]: The footnote.\n\n    Its second paragraph.",
    "An array is arr\\[0] or `arr[0]`.",
    "Unfinished [thought",
    "A [maybe] shortcut.",
    "[maybe]:\n  https://example.com/maybe\n  \"Title\"",
    "[Note]: this is not a definition",
    "$$\nx = 1\n\ny = 2\n$$",
    "***",
    "`★ Insight ─────`\nPoints.\n\nMore points.\n`─────────`",
    "```\nnever closed",
    "Ends with emoji ✅ and ünïcode — “quotes”.",
];

/// A small repeatable generator, so failures reproduce.
struct Random(u64);

impl Random {
    fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % bound.max(1) as u64) as usize
    }
}

fn document(random: &mut Random) -> String {
    let mut text = String::new();
    for _ in 0..1 + random.below(8) {
        text.push_str(FRAGMENTS[random.below(FRAGMENTS.len())]);
        text.push_str(["\n\n", "\n\n", "\n\n\n", "\n"][random.below(4)]);
    }
    if random.below(3) == 0 {
        text.truncate(text.trim_end().len());
    }
    if random.below(6) == 0 {
        text = text.replace('\n', "\r\n");
    }
    text
}

fn pieces(stream: &MarkdownStream) -> Vec<(String, String)> {
    (0..stream.blocks())
        .map(|i| {
            (
                stream.block(i).text.to_string(),
                stream.block(i).definitions.to_string(),
            )
        })
        .collect()
}

/// Feed `text` in random cuts, checking the invariants after every one.
fn feed(text: &str, random: &mut Random) -> MarkdownStream {
    let mut stream = MarkdownStream::new();
    let mut sealed: Vec<(String, String)> = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let mut next = at + 1 + random.below(24);
        while next < text.len() && !text.is_char_boundary(next) {
            next += 1;
        }
        let next = next.min(text.len());
        stream.push(&text[at..next]);
        at = next;

        let closed: String = pieces(&stream).into_iter().map(|p| p.0).collect();
        assert_eq!(closed + stream.open(), text[..at], "pieces must rejoin");
        let finished: String = pieces(&stream)[..stream.finished()]
            .iter()
            .map(|p| p.0.as_str())
            .collect();
        assert_eq!(finished + stream.tail(), text[..at]);
        assert!(stream.finished() >= sealed.len());
        assert_eq!(
            pieces(&stream)[..sealed.len()],
            sealed[..],
            "a finished block changed in {text:?}"
        );
        sealed = pieces(&stream)[..stream.finished()].to_vec();
    }
    stream.finish();
    assert_eq!(pieces(&stream)[..sealed.len()], sealed[..]);
    assert_eq!(stream.finished(), stream.blocks());
    assert_eq!(
        pieces(&stream).into_iter().map(|p| p.0).collect::<String>(),
        text
    );
    stream
}

fn to_html(source: &str) -> String {
    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
    let mut out = String::new();
    html::push_html(&mut out, Parser::new_ext(source, options));
    out.replace('\n', "").replace('\r', "")
}

fn assert_draws_the_same(text: &str, stream: &MarkdownStream) {
    let split: String = (0..stream.blocks())
        .map(|i| to_html(&stream.block(i).source()))
        .collect();
    assert_eq!(
        split,
        to_html(text),
        "splitting changed how this draws: {text:?} -> {:?}",
        pieces(stream)
    );
}

#[test]
fn random_cuts_of_varied_markdown_rejoin_and_keep_finished_blocks() {
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let mut compared = 0;
    for _ in 0..4_000 {
        let text = document(&mut random);
        let stream = feed(&text, &mut random);
        // A footnote is drawn where it is defined, so repeating its definition
        // is not comparable this way.
        if !text.contains("[^") {
            assert_draws_the_same(&text, &stream);
            compared += 1;
        }
    }
    assert!(compared > 2_000);
}

#[test]
fn how_it_was_cut_does_not_change_the_blocks() {
    let mut random = Random(42);
    for _ in 0..300 {
        let text = document(&mut random);
        let mut whole = MarkdownStream::new();
        whole.push(&text);
        whole.finish();
        assert_eq!(pieces(&feed(&text, &mut random)), pieces(&whole));
    }
}

fn split(text: &str) -> Vec<String> {
    let mut stream = MarkdownStream::new();
    stream.push(text);
    stream.finish();
    pieces(&stream).into_iter().map(|p| p.0).collect()
}

#[test]
fn blocks_that_must_stay_whole_do() {
    for whole in [
        "```\na\n\nb\n```\n",
        "- a\n\n- b\n\n  more\n\n- c\n",
        "> a\n\n> b\n",
        "<details>\n\ninside\n\n</details>\n",
        "<!--\n\nx\n-->\n",
        "    a\n\n    b\n",
        "$$\na\n\nb\n$$\n",
        "| a |\n|---|\n| 1 |\n",
    ] {
        assert_eq!(split(whole), [whole], "{whole:?}");
    }
    assert_eq!(split("one\n\ntwo\n"), ["one\n\n", "two\n"]);
    assert_eq!(split("- a\n\nafter\n"), ["- a\n\n", "after\n"]);
}

#[test]
fn a_closed_code_fence_is_finished_at_once() {
    let mut stream = MarkdownStream::new();
    stream.push("```sh\nls\n\n```");
    assert_eq!(stream.finished(), 0, "its closing line isn't complete");
    stream.push("\n");
    assert_eq!(stream.finished(), 1);
    assert_eq!(stream.open(), "");
}

#[test]
fn a_label_is_held_until_it_is_defined_then_travels_with_its_block() {
    let mut stream = MarkdownStream::new();
    stream.push("Read [this][a] and this[^b].\n\nNext.\n\nLast");
    assert_eq!((stream.blocks(), stream.finished()), (1, 0));
    stream.push(".\n\n[a]: https://a.dev\n[^b]: Why.\n\nEnd.\n");
    assert_eq!(stream.finished(), 4, "{:?}", pieces(&stream));
    assert_eq!(
        stream.block(0).definitions,
        "[a]: https://a.dev\n[^b]: Why.\n"
    );
    assert_eq!(stream.block(1).definitions, "");
    // A later use gets the definition too.
    stream.push("\nAgain [a].\n\nx\n");
    assert_eq!(
        stream.block(stream.finished() - 1).definitions,
        "[a]: https://a.dev\n"
    );
}

#[test]
fn brackets_that_cannot_be_links_hold_nothing() {
    for line in [
        "`arr[0]`",
        "- [x] done",
        "- [ ] open",
        "[a](https://a.dev)",
        "> [!NOTE]\n> x",
        "![i](u.png)",
        "\\[x]",
    ] {
        let mut stream = MarkdownStream::new();
        stream.push(&format!("{line}\n\nNext\n"));
        assert_eq!(stream.finished(), 1, "{line:?}");
    }
}

#[test]
fn a_table_or_diagram_still_arriving_says_where_it_starts() {
    let mut stream = MarkdownStream::new();
    stream.push("Intro\n\n| a");
    assert_eq!(
        stream.arriving(),
        Some(Arriving {
            at: 7,
            kind: Visual::Table
        })
    );
    stream.push(" | b |\n|--");
    assert_eq!(
        stream.arriving(),
        Some(Arriving {
            at: 7,
            kind: Visual::Table
        })
    );
    stream.push("|--|\n| 1 | 2 |\n");
    assert_eq!(
        stream.arriving(),
        Some(Arriving {
            at: 7,
            kind: Visual::Table
        })
    );
    stream.push("\n");
    assert_eq!(stream.arriving(), None);
    stream.push("```mermaid\ngraph TD\n");
    let at = stream.text().find("```").unwrap();
    assert_eq!(
        stream.arriving(),
        Some(Arriving {
            at,
            kind: Visual::Diagram
        })
    );
    stream.push("```\n");
    assert_eq!(stream.arriving(), None);
    stream.push("| not a table\nat all\n");
    assert_eq!(stream.arriving(), None);
}

#[test]
fn an_edit_or_more_text_after_the_end_starts_over() {
    let mut stream = MarkdownStream::new();
    stream.sync("one\n\ntwo");
    stream.sync("one\n\ntwo more");
    assert_eq!(stream.text(), "one\n\ntwo more");
    stream.finish();
    stream.sync("one\n\ntwo more, and more\n");
    stream.finish();
    assert_eq!(
        split("one\n\ntwo more, and more\n"),
        pieces(&stream).into_iter().map(|p| p.0).collect::<Vec<_>>()
    );
    stream.sync("changed");
    assert_eq!((stream.text(), stream.blocks()), ("changed", 0));
}

/// Twenty thousand words of paragraphs, lists and code, arriving in small pieces.
#[test]
fn work_follows_what_was_added_not_the_length_of_the_reply() {
    let section = "Here is a paragraph of a dozen words that says nothing much at all.\n\n\
        - a list item with a few words\n- and another one with words\n\n\
        ```rust\nlet value = compute(input);\n```\n\n";
    let words = section.split_whitespace().count();
    let text = section.repeat(20_000 / words + 1);
    let mut stream = MarkdownStream::new();
    let mut longest_open = 0;
    let mut most_per_push = 0;
    for chunk in text.as_bytes().chunks(20) {
        let before = stream.scanned();
        stream.push(std::str::from_utf8(chunk).unwrap());
        longest_open = longest_open.max(stream.open().len());
        most_per_push = most_per_push.max(stream.scanned() - before);
    }
    assert!(text.split_whitespace().count() >= 20_000);
    assert!(
        longest_open < section.len(),
        "the tail stays one block long: {longest_open}"
    );
    assert!(most_per_push < 2 * section.len() as u64, "{most_per_push}");
    assert!(
        stream.scanned() <= 2 * text.len() as u64,
        "{} for {}",
        stream.scanned(),
        text.len()
    );
}

#[test]
fn notes_are_numbered_across_the_whole_reply() {
    let mut stream = MarkdownStream::new();
    stream.push("Uses[^B] one.\n\nThen[^a] and[^b].\n\n[^a]: First written.\n\n[^b]: Second.\n");
    stream.finish();
    let numbers = stream.note_numbers();
    assert_eq!((numbers["b"], numbers["a"]), (1, 2));
    assert_eq!(stream.finished(), stream.blocks());
}
