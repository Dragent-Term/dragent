use pulldown_cmark::{Event as Mark, Parser, Tag};

use super::*;
use crate::terminal::render::markdown_inline::{collect_inline, is_end_paragraph};
use crate::terminal::render::markdown_reply::markdown_options;

fn paragraph(source: &str) -> Inline {
    let events: Vec<Mark<'_>> = Parser::new_ext(source, markdown_options()).collect();
    let start = events
        .iter()
        .position(|event| matches!(event, Mark::Start(Tag::Paragraph)))
        .expect("a paragraph");
    collect_inline(&events, start + 1, is_end_paragraph).0
}

fn linked(words: &Inline) -> Vec<(String, String)> {
    let name = |link: &Link| {
        words.text.chars().skip(link.range.start).take(link.range.len()).collect()
    };
    words.links.iter().map(|link| (name(link), link.to.clone())).collect()
}

fn own(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

#[test]
fn links_addresses_and_files_can_be_opened() {
    let _open = links_open(None, |_, _, _, _| {});
    let words = paragraph(
        "Sée the [**bold** guide](https://example.com/a), https://example.com/b and `src/main.rs:12`.\n",
    );
    assert_eq!(
        linked(&words),
        own(&[
            ("bold guide", "https://example.com/a"),
            ("https://example.com/b", "https://example.com/b"),
            ("src/main.rs:12", "src/main.rs:12"),
        ])
    );
    assert_eq!(words.styles.len(), words.text.chars().count());
    assert!(words.styles[words.links[0].range.start].bold);
    assert!(words.styles[words.links[1].range.clone()].iter().all(|style| style.link));
}

#[test]
fn a_link_named_after_a_file_opens_the_link() {
    let _open = links_open(None, |_, _, _, _| {});
    let words = paragraph("Read [`src/main.rs`](https://example.com/x).\n");
    assert_eq!(linked(&words), own(&[("src/main.rs", "https://example.com/x")]));
}

#[test]
fn where_nothing_opens_them_links_are_only_words() {
    let words = paragraph("Go to [it](https://example.com) and src/main.rs\n");
    assert!(words.links.is_empty());
    assert!(words.styles.iter().any(|style| style.link));
}

#[test]
fn a_slice_keeps_its_own_links() {
    let _open = links_open(None, |_, _, _, _| {});
    let words = paragraph("one [two](https://example.com/2) [three](https://example.com/3)\n");
    let part = words.slice(8..13);
    assert_eq!(part.text, "three");
    assert_eq!(linked(&part), own(&[("three", "https://example.com/3")]));
    assert_eq!(part.styles.len(), 5);
}

#[test]
fn only_the_newest_words_are_held_back() {
    let source = "Old **new** words\n";
    let _new = fading(source, &[(4..12, 0.0), (12..18, 0.5)]);
    let words = paragraph(source);
    let held: Vec<u8> = words.styles.iter().map(|style| style.held_back).collect();
    assert_eq!(words.text, "Old new words");
    assert!(held[..4].iter().all(|held| *held == 0), "{held:?}");
    assert!(held[4..7].iter().all(|held| *held > 250), "{held:?}");
    assert!(held[8..].iter().all(|held| (100..160).contains(held)), "{held:?}");
}

#[test]
fn words_of_another_text_do_not_fade() {
    let source = String::from("one two\n");
    let other = String::from("one two\n");
    let _new = fading(&source, &[(0..7, 0.2)]);
    assert!(paragraph(&other).styles.is_empty());
    assert!(!paragraph(&source).styles.is_empty());
}

#[test]
fn plain_words_carry_no_styles() {
    assert!(paragraph("Nothing special here.\nAnd more.\n").styles.is_empty());
}

fn gated(known: &[&str]) -> LinkScope {
    link_scope(LinkScopeData {
        gate_files: true,
        known_files: Rc::new(known.iter().map(|s| s.to_string()).collect()),
        ..Default::default()
    })
}

#[test]
fn a_file_is_a_link_only_when_the_scope_says_it_is_there() {
    let _open = links_open(None, |_, _, _, _| {});
    let _scope = gated(&[]);
    let words = paragraph("See `src/main.rs:12`, src/other.rs and https://example.com/x today.\n");
    assert_eq!(
        linked(&words),
        own(&[("https://example.com/x", "https://example.com/x")])
    );
    // Still drawn as plain code, in its file colours nowhere.
    assert!(words.styles.iter().all(|style| !style.file));

    let _scope = gated(&["src/main.rs", "src/other.rs"]);
    let words = paragraph("See `src/main.rs:12` and src/other.rs.\n");
    assert_eq!(
        linked(&words),
        own(&[
            ("src/main.rs:12", "src/main.rs:12"),
            ("src/other.rs", "src/other.rs"),
        ])
    );
    assert!(words.styles[words.links[0].range.start].file);
}

#[test]
fn number_shorthands_link_to_the_projects_repository() {
    let _open = links_open(None, |_, _, _, _| {});
    let _scope = link_scope(LinkScopeData {
        repo: Some(Rc::new(RepoRef {
            host: "github.com".into(),
            owner: "o".into(),
            name: "r".into(),
        })),
        ..Default::default()
    });
    let words = paragraph("Fixed #123 and o/r#45, but C#12, page#9 and #77x stay.\n");
    assert_eq!(
        linked(&words),
        own(&[
            ("#123", "https://github.com/o/r/issues/123"),
            ("o/r#45", "https://github.com/o/r/issues/45"),
        ])
    );
}

#[test]
fn a_fetched_pull_tone_colours_its_link() {
    let _open = links_open(None, |_, _, _, _| {});
    let _scope = link_scope(LinkScopeData {
        pull_tones: Rc::new(
            [("https://github.com/o/r/pull/7".to_string(), PULL_OPEN)]
                .into_iter()
                .collect(),
        ),
        ..Default::default()
    });
    let words = paragraph("See [#7](https://github.com/o/r/pull/7) and [#8](https://github.com/o/r/pull/8).\n");
    assert_eq!(words.styles[words.links[0].range.start].pull, PULL_OPEN);
    assert_eq!(words.styles[words.links[1].range.start].pull, 0);
}
