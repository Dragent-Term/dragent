//! Markdown renderer using pulldown-cmark (MIT licensed).
//!
//! Converts LLM markdown output into a warpui element tree with proper
//! styling for headings, bold/italic inline spans, code blocks, lists,
//! and blockquotes.

use pulldown_cmark::{Event, Tag, TagEnd};
use warpui::elements::{
    ConstrainedBox, CrossAxisAlignment, Element, Expanded, Flex, MainAxisSize, ParentElement, Text,
};

use crate::terminal::render::markdown_blocks::apply_document_block_rhythm;
use crate::terminal::render::markdown_blocks::{render_block_with_style, render_markdown_with_style};
use crate::terminal::render::markdown_folds::{collect_html_block, Blocks};
use crate::terminal::render::markdown_blocks::MarkdownStyle;
use crate::terminal::render::block_output::{find_terminal_links, split_path_suffix, TerminalLinkKind};
use crate::terminal::render::markdown_links::{
    file_allowed, held_back, links_live, pull_tone, scope_repo, Inline, Link, MathSpan, RepoRef,
};
use crate::terminal::render::term_colors::file_reference;
use crate::theme::Theme;

// ── Public API ────────────────────────────────────────────────────────────────

/// Render markdown text into a warpui column of styled elements.

/// Style flags for a single character. Using saturating depth counters means
/// nested tags (e.g. bold inside bold) don't corrupt state on the End tag.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CharStyle {
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) code: bool,
    pub(crate) strike: bool,
    pub(crate) link: bool,
    /// The link under the pointer.
    pub(crate) hovered: bool,
    /// Names a file: its path, then, in a code span, its `:line`.
    pub(crate) file: bool,
    pub(crate) position: bool,
    /// A footnote reference marker like `[1]`.
    pub(crate) footnote: bool,
    /// The link whose menu is open.
    pub(crate) selected: bool,
    /// A pull-request tone the caller fetched for this link (`PULL_*`); 0 none.
    pub(crate) pull: u8,
    /// How much a word still fading in is held back: 0 is drawn in full.
    pub(crate) held_back: u8,
}

impl CharStyle {
    pub(crate) fn is_default(self) -> bool {
        self == Self::default()
    }
}

/// Per-character styles for a code span. One that names a file is painted in
/// the terminal's file colours, its `:line` suffix apart from the path.
pub(crate) fn code_span_styles(code: &str) -> impl Iterator<Item = CharStyle> + '_ {
    let split = file_reference(code);
    code.char_indices().map(move |(byte, _)| CharStyle {
        code: true,
        file: split.is_some_and(|split| byte < split),
        position: split.is_some_and(|split| byte >= split),
        ..Default::default()
    })
}

// ── Inline collector ──────────────────────────────────────────────────────────

pub(crate) fn is_end_paragraph(e: &Event<'_>) -> bool {
    matches!(e, Event::End(TagEnd::Paragraph))
}

pub(crate) fn is_end_blockquote(e: &Event<'_>) -> bool {
    matches!(e, Event::End(TagEnd::BlockQuote(..)))
}

pub(crate) fn is_end_item(e: &Event<'_>) -> bool {
    matches!(e, Event::End(TagEnd::Item))
}

/// The words from `start` until `is_end`, with the events they took, the
/// closing one included.
///
/// Each character has exactly one style whatever the nesting. Links are noted
/// only where they can be opened.
pub(crate) fn collect_inline(
    events: &[Event<'_>],
    start: usize,
    is_end: fn(&Event<'_>) -> bool,
) -> (Inline, usize) {
    collect_inline_core(events, start, events.len(), is_end, false)
}

/// Like [`collect_inline`], but stops before the next block-level tag and at
/// `end`: for the leading inline run of a list item that also holds blocks.
pub(crate) fn collect_inline_bounded(
    events: &[Event<'_>],
    start: usize,
    end: usize,
) -> (Inline, usize) {
    collect_inline_core(events, start, end, is_end_item, true)
}

pub(crate) fn is_block_start(event: &Event<'_>) -> bool {
    matches!(
        event,
        Event::Start(
            Tag::Paragraph
                | Tag::CodeBlock(_)
                | Tag::List(_)
                | Tag::BlockQuote(_)
                | Tag::Table(_)
                | Tag::Heading { .. }
                | Tag::HtmlBlock
        ) | Event::Rule
    )
}

/// Words being collected. Styles are only kept once a character has one.
#[derive(Default)]
struct Collector {
    inline: Inline,
    chars: usize,
}

impl Collector {
    fn style(&mut self, count: usize, styles: impl Iterator<Item = CharStyle>) {
        let before = self.inline.styles.len();
        self.inline.styles.resize(self.chars, CharStyle::default());
        self.inline.styles.extend(styles);
        if before == 0 && self.inline.styles[self.chars..].iter().all(|style| style.is_default()) {
            self.inline.styles.clear();
        }
        self.chars += count;
    }

    /// `words` as the parser gave them, so the ones fading in are known.
    fn push(&mut self, words: &str, styles: impl Iterator<Item = CharStyle>) {
        let count = words.chars().count();
        match held_back(words) {
            None => self.style(count, styles),
            Some(back) => self.style(
                count,
                styles.zip(back).map(|(style, held_back)| CharStyle { held_back, ..style }),
            ),
        }
        self.inline.text.push_str(words);
    }

    fn all(&mut self, words: &str, style: CharStyle) {
        self.push(words, std::iter::repeat_n(style, words.chars().count()));
    }

    fn link(&mut self, range: std::ops::Range<usize>, to: String) {
        self.inline.links.push(Link { range, to });
    }

    /// Give `range` the pull-request tone fetched for its link.
    fn mark_pull(&mut self, range: std::ops::Range<usize>, tone: u8) {
        self.inline.styles.resize(self.chars, CharStyle::default());
        for style in self.inline.styles.get_mut(range).into_iter().flatten() {
            style.pull = tone;
        }
    }

    /// `range` names a file.
    fn mark_file(&mut self, range: std::ops::Range<usize>) {
        self.inline.styles.resize(self.chars, CharStyle::default());
        for style in self.inline.styles.get_mut(range).into_iter().flatten() {
            style.file = true;
        }
    }

    /// Addresses and files named in plain words, `src/main.rs` or a web page.
    /// A file is a link only when the caller's scope says it is there; until
    /// then its words stay plain. Pull requests carry the tone the caller
    /// fetched, and `#123` shorthands link to the caller's repository.
    fn plain(&mut self, words: &str, style: CharStyle, live: bool) {
        let found = if live { find_terminal_links(words) } else { Vec::new() };
        let repo = if live { scope_repo() } else { None };
        let shorthands = match &repo {
            Some(repo) => shorthand_links(
                words,
                &found.iter().map(|f| (f.start, f.end)).collect::<Vec<_>>(),
                repo,
            ),
            None => Vec::new(),
        };
        if found.is_empty() && shorthands.is_empty() {
            return self.all(words, style);
        }
        let base = self.chars;
        let mut styles = vec![style; words.chars().count()];
        let mut tones: Vec<(std::ops::Range<usize>, u8)> = Vec::new();
        for found in found {
            let start = words[..found.start].chars().count();
            let end = start + words[found.start..found.end].chars().count();
            let file = matches!(found.kind, TerminalLinkKind::FilePath { .. });
            let to = match found.kind {
                TerminalLinkKind::Url(url) => url,
                TerminalLinkKind::FilePath { raw, .. } => {
                    let path = split_path_suffix(&raw).0;
                    if !file_allowed(path) {
                        continue;
                    }
                    raw
                }
            };
            styles[start..end].iter_mut().for_each(|style| (style.link, style.file) = (true, file));
            let tone = pull_tone(&to);
            if tone != 0 {
                tones.push((start..end, tone));
            }
            self.link(base + start..base + end, to);
        }
        for (start, end, to) in shorthands {
            let start = words[..start].chars().count();
            let end = words[..end].chars().count();
            styles[start..end].iter_mut().for_each(|style| style.link = true);
            let tone = pull_tone(&to);
            if tone != 0 {
                tones.push((start..end, tone));
            }
            self.link(base + start..base + end, to);
        }
        for (range, tone) in tones {
            styles[range].iter_mut().for_each(|style| style.pull = tone);
        }
        self.push(words, styles.into_iter());
    }
}

/// Whether a link goes to a file rather than to a page or a place in one.
fn names_file(to: &str) -> bool {
    to.starts_with("file://") || !(to.is_empty() || to.starts_with(['#', '?']) || to.contains("://") || to.starts_with("mailto:"))
}

/// `owner/repo#123` and bare `#123` in plain words: byte ranges with the
/// addresses they name in `repo`. Nothing inside a span already claimed, and
/// nothing a longer word owns (`C#12`, `page#123`, `#123abc`).
fn shorthand_links(
    words: &str,
    claimed: &[(usize, usize)],
    repo: &RepoRef,
) -> Vec<(usize, usize, String)> {
    let bytes = words.as_bytes();
    let wordy = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'/' | b'#' | b'~');
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'#' {
            i += 1;
            continue;
        }
        let digits = i + 1;
        let mut end = digits;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
        let named = end > digits
            && end.checked_sub(1).is_some_and(|last| bytes[last].is_ascii_digit())
            && (end == bytes.len() || !bytes[end].is_ascii_alphanumeric());
        let number: Option<u64> = named.then(|| words[digits..end].parse().ok()).flatten();
        let Some(number) = number else {
            i += 1;
            continue;
        };
        // `owner/repo` before the `#`, else the bare number in `repo`.
        let mut start = i;
        let mut to = None;
        let mut r = i;
        while r > 0 && (bytes[r - 1].is_ascii_alphanumeric() || matches!(bytes[r - 1], b'_' | b'.' | b'-')) {
            r -= 1;
        }
        if r > 0 && r < i && bytes[r - 1] == b'/' {
            let mut o = r - 1;
            while o > 0 && (bytes[o - 1].is_ascii_alphanumeric() || bytes[o - 1] == b'-') {
                o -= 1;
            }
            if o < r - 1 && (o == 0 || !wordy(bytes[o - 1])) {
                start = o;
                to = Some(repo.issue_url(&words[o..r - 1], &words[r..i], number));
            }
        }
        if to.is_none() && (i == 0 || !wordy(bytes[i - 1])) {
            to = Some(repo.issue_url(&repo.owner, &repo.name, number));
        }
        match to {
            Some(to) if !claimed.iter().any(|&(s, e)| start < e && s < end) => {
                found.push((start, end, to));
                i = end;
            }
            _ => i += 1,
        }
    }
    found
}

fn item_words(words: Inline, theme: Theme, style: MarkdownStyle) -> Box<dyn Element> {
    let rtl = crate::terminal::render::markdown_bidi::first_strong_is_rtl(&words.text);
    crate::terminal::render::markdown_blocks::from_the_right(rtl, words.body(theme, style))
}

fn collect_inline_core(
    events: &[Event<'_>],
    start: usize,
    end_bound: usize,
    is_end: fn(&Event<'_>) -> bool,
    stop_before_block: bool,
) -> (Inline, usize) {
    let live = links_live();
    let mut words = Collector::default();
    let mut bold_depth: u32 = 0;
    let mut italic_depth: u32 = 0;
    let mut strike_depth: u32 = 0;
    // Where each open link started, and what it names.
    let mut links: Vec<(usize, String)> = Vec::new();
    let mut consumed = 0;

    let mut j = start;
    while j < end_bound.min(events.len()) {
        let ev = &events[j];
        if is_end(ev) {
            consumed += 1;
            break;
        }
        if stop_before_block && j > start && is_block_start(ev) {
            break;
        }
        j += 1;
        consumed += 1;

        let style = CharStyle {
            bold: bold_depth > 0,
            italic: italic_depth > 0,
            strike: strike_depth > 0,
            link: !links.is_empty(),
            ..Default::default()
        };
        match ev {
            Event::Text(s) => words.plain(s, style, live && links.is_empty()),
            Event::InlineMath(s) | Event::DisplayMath(s) => {
                // The source rides along as text (drawn when maths cannot be
                // typeset, e.g. inside a link); the span marks it for layout.
                let display = matches!(ev, Event::DisplayMath(_));
                let source = if display {
                    format!("$${s}$$")
                } else {
                    format!("${s}$")
                };
                let start = words.chars;
                words.all(&source, style);
                words.inline.maths.push(MathSpan {
                    range: start..words.chars,
                    latex: s.to_string(),
                    display,
                });
            }
            Event::Code(s) => {
                let split = file_reference(s);
                let named = split.is_some() && links.is_empty() && live;
                // Until the scope says the file is there this is plain code.
                let known = split.is_none_or(|at| file_allowed(&s[..at]));
                if named && known {
                    words.link(words.chars..words.chars + s.chars().count(), s.to_string());
                }
                words.push(
                    s,
                    code_span_styles(s).map(|style| CharStyle {
                        file: known && style.file,
                        position: known && style.position,
                        ..style
                    }),
                );
            }
            Event::SoftBreak => words.all(" ", CharStyle::default()),
            Event::HardBreak => words.all("\n", CharStyle::default()),
            Event::Start(Tag::Strong) => bold_depth += 1,
            Event::End(TagEnd::Strong) => bold_depth = bold_depth.saturating_sub(1),
            Event::Start(Tag::Emphasis) => italic_depth += 1,
            Event::End(TagEnd::Emphasis) => italic_depth = italic_depth.saturating_sub(1),
            Event::Start(Tag::Strikethrough) => strike_depth += 1,
            Event::End(TagEnd::Strikethrough) => strike_depth = strike_depth.saturating_sub(1),
            Event::Start(Tag::Link { dest_url, .. }) => {
                links.push((words.chars, dest_url.to_string()));
            }
            Event::End(TagEnd::Link) => {
                if let Some((from, to)) = links.pop() {
                    let tone = pull_tone(&to);
                    if tone != 0 && words.chars > from {
                        words.mark_pull(from..words.chars, tone);
                    }
                    if live && words.chars > from && names_file(&to) {
                        words.mark_file(from..words.chars);
                    }
                    if live && words.chars > from && !to.is_empty() {
                        words.link(from..words.chars, to);
                    }
                }
            }
            Event::FootnoteReference(label) => {
                let number = crate::terminal::render::markdown_state::footnote_number(label);
                let marker = CharStyle { footnote: true, ..Default::default() };
                words.all(&format!("[{number}]"), marker);
            }
            // <br> breaks the line; any other tag stays visible as text.
            Event::InlineHtml(s) | Event::Html(s) => {
                let br = crate::terminal::render::markdown_reply::is_br_tag(s);
                words.all(if br { "\n" } else { s }, style);
            }
            // Paragraph tags may appear inside list items (tight vs loose lists)
            _ => {}
        }
    }

    (words.inline, consumed)
}

// ── Code block collector ──────────────────────────────────────────────────────

pub(crate) fn collect_code_block(events: &[Event<'_>], start: usize) -> (String, usize) {
    let mut code = String::new();
    let mut consumed = 0;
    let mut j = start;
    while j < events.len() {
        let ev = &events[j];
        j += 1;
        consumed += 1;
        match ev {
            Event::Text(s) => code.push_str(s),
            Event::End(TagEnd::CodeBlock) => break,
            _ => {}
        }
    }
    (code, consumed)
}

// ── List renderer ─────────────────────────────────────────────────────────────

pub(crate) fn render_list(
    events: &[Event<'_>],
    start: usize,
    ordered: bool,
    theme: Theme,
    style: MarkdownStyle,
) -> (Box<dyn Element>, usize) {
    let mut list = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(if style.document { 7.0 } else { 3.0 });
    let mut cursor = start;
    let mut item_index = 1u32;

    while cursor < events.len() {
        match &events[cursor] {
            Event::End(TagEnd::List(_)) => {
                cursor += 1;
                break;
            }
            Event::Start(Tag::Item) => {
                let content_start = cursor + 1;
                let end = item_end(events, content_start);
                let task = crate::terminal::render::markdown_reply::item_task_marker(
                    events,
                    content_start,
                    end,
                );
                let content = render_document_item(events, content_start, end, theme, style);
                let marker: Box<dyn Element> = if let Some(checked) = task {
                    ConstrainedBox::new(crate::terminal::render::markdown_reply::task_checkbox(
                        checked,
                        theme,
                        style.body_font,
                    ))
                    .with_width(22.0)
                    .finish()
                } else {
                    let marker_text = if ordered {
                        format!("{item_index}.")
                    } else {
                        "•".to_string()
                    };
                    ConstrainedBox::new(
                        Text::new(marker_text, style.body_font, style.body_size)
                            .with_color(theme.sub_text())
                            .with_line_height_ratio(style.line_height_ratio)
                            .finish(),
                    )
                    .with_width(if ordered { 28.0 } else { 20.0 })
                    .finish()
                };
                // A right-to-left item carries its marker on the right.
                let rtl =
                    crate::terminal::render::markdown_bidi::item_is_rtl(events, content_start, end);
                let row = Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Start)
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_spacing(6.0);
                let row = if rtl {
                    row.with_child(Expanded::new(1.0, content).finish())
                        .with_child(marker)
                } else {
                    row.with_child(marker)
                        .with_child(Expanded::new(1.0, content).finish())
                };
                list = list.with_child(row.finish());
                item_index += 1;
                cursor = end.saturating_add(1);
            }
            _ => cursor += 1,
        }
    }
    (list.finish(), cursor.saturating_sub(start))
}

pub(crate) fn item_end(events: &[Event<'_>], start: usize) -> usize {
    let mut depth = 1usize;
    for (offset, event) in events[start..].iter().enumerate() {
        match event {
            Event::Start(Tag::Item) => depth += 1,
            Event::End(TagEnd::Item) => {
                depth -= 1;
                if depth == 0 {
                    return start + offset;
                }
            }
            _ => {}
        }
    }
    events.len()
}

fn render_document_item(
    events: &[Event<'_>],
    start: usize,
    end: usize,
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    let has_blocks = events[start..end].iter().any(|event| {
        matches!(
            event,
            Event::Start(
                Tag::Paragraph
                    | Tag::CodeBlock(_)
                    | Tag::List(_)
                    | Tag::BlockQuote(_)
                    | Tag::Table(_)
                    | Tag::HtmlBlock
            )
        )
    });
    if !has_blocks {
        return item_words(collect_inline(events, start, is_end_item).0, theme, style);
    }

    // No paragraph rules inside an item: they drew a hairline under every
    // block of a loose or nested item.
    let item_style = MarkdownStyle { rules: false, ..style };
    let mut content = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(0.0);
    let mut blocks = Blocks::default();
    let mut cursor = start;
    while cursor < end {
        let event = events.get(cursor);
        // A tight item's leading text has no Paragraph tag: collect the
        // inline run up to its first block instead of skipping it.
        if matches!(event, Some(ev) if !is_block_start(ev)) {
            let (words, used) = collect_inline_bounded(events, cursor, end);
            cursor += used.max(1);
            if !words.text.trim().is_empty() {
                blocks.push(item_words(words, theme, style));
            }
            continue;
        }
        if matches!(event, Some(Event::Start(Tag::HtmlBlock))) {
            let (chunk, consumed) = collect_html_block(events, cursor);
            blocks.html(&chunk, cursor, theme, item_style, &mut |text| {
                render_markdown_with_style(text, theme, item_style)
            });
            cursor += consumed;
            continue;
        }
        let (element, consumed) = render_block_with_style(events, cursor, theme, item_style);
        cursor += consumed.max(1);
        if let Some(element) = element {
            blocks.push(apply_document_block_rhythm(element, event, item_style));
        }
    }
    for block in blocks.finish(theme, item_style) {
        content = content.with_child(block);
    }
    content.finish()
}

#[cfg(test)]
mod collector_tests {
    use super::*;
    use pulldown_cmark::Parser;

    fn paragraph_text(markdown: &str) -> String {
        let events: Vec<Event<'_>> = Parser::new_ext(
            markdown,
            crate::terminal::render::markdown_reply::markdown_options(),
        )
        .collect();
        let start = events
            .iter()
            .position(|e| matches!(e, Event::Start(Tag::Paragraph)))
            .expect("paragraph");
        collect_inline(&events, start + 1, is_end_paragraph).0.text
    }

    #[test]
    fn emoji_are_kept_as_written() {
        assert_eq!(
            paragraph_text("Hello 👋🏽 ★ café 🎉\n"),
            "Hello 👋🏽 ★ café 🎉"
        );
    }

    #[test]
    fn br_breaks_the_line_and_unknown_tags_stay_visible() {
        assert_eq!(paragraph_text("one<br>two <span>x</span>\n"), "one\ntwo <span>x</span>");
    }

    #[test]
    fn unclosed_fence_still_collects_its_code() {
        let events: Vec<Event<'_>> = Parser::new_ext(
            "```rust\nfn main() {\n",
            crate::terminal::render::markdown_reply::markdown_options(),
        )
        .collect();
        let start = events
            .iter()
            .position(|e| matches!(e, Event::Start(Tag::CodeBlock(_))))
            .expect("code block");
        let (code, consumed) = collect_code_block(&events, start + 1);
        assert!(code.contains("fn main() {"), "{code:?}");
        assert!(start + 1 + consumed <= events.len());
    }

    #[test]
    fn nested_list_item_keeps_its_code_block() {
        let events: Vec<Event<'_>> = Parser::new_ext(
            "- outer\n  - inner\n\n    ```\n    let x = 1;\n    ```\n",
            crate::terminal::render::markdown_reply::markdown_options(),
        )
        .collect();
        let item = events
            .iter()
            .position(|e| matches!(e, Event::Start(Tag::Item)))
            .expect("item");
        let end = item_end(&events, item + 1);
        assert!(
            events[item + 1..end]
                .iter()
                .any(|e| matches!(e, Event::Start(Tag::CodeBlock(_)))),
            "code block stays inside the outer item"
        );
    }
}

// ── Table renderer ────────────────────────────────────────────────────────────
