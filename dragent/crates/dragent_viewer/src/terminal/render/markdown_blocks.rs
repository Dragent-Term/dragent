//! Markdown renderer using pulldown-cmark (MIT licensed).
//!
//! Converts LLM markdown output into a warpui element tree with proper
//! styling for headings, bold/italic inline spans, code blocks, lists,
//! and blockquotes.

use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd};
use warpui::color::ColorU;
use warpui::elements::{
    Container, CrossAxisAlignment, Element, Empty, Flex, MainAxisAlignment, MainAxisSize, ParentElement,
    Shrinkable,
};
use warpui::fonts::{FamilyId, Weight};
use warpui_core::scene::Border;

use crate::terminal::render::markdown_agent::heading_style_for;
use crate::terminal::render::markdown_folds::{collect_html_block, Blocks};
use crate::terminal::render::markdown_inline::collect_code_block;
use crate::terminal::render::markdown_inline::collect_inline;
use crate::terminal::render::markdown_inline::is_end_blockquote;
use crate::terminal::render::markdown_inline::is_end_paragraph;
use crate::terminal::render::markdown_inline::render_list;
use crate::terminal::render::markdown_code::{render_code_block_chrome, CopiedSource};
use crate::terminal::render::markdown_state::{
    pop_footnote_numbers, push_footnote_numbers, state_key,
};
use crate::terminal::render::markdown_reply::{
    blockquote_end, insight_body_range, render_alert_callout, render_footnotes_section,
    render_insight_callout, separate_footnotes,
};
use crate::terminal::render::markdown_tables::render_table;
use crate::theme::Theme;

// ── Public API ────────────────────────────────────────────────────────────────

/// Render markdown text into a warpui column of styled elements.

#[derive(Clone, Copy)]
pub(crate) struct MarkdownStyle {
    pub(crate) body_font: FamilyId,
    pub(crate) code_font: FamilyId,
    pub(crate) body_size: f32,
    pub(crate) block_spacing: f32,
    pub(crate) line_height_ratio: f32,
    pub(crate) document: bool,
    /// A hairline under each paragraph: a file's look, not a message's.
    pub(crate) rules: bool,
}

impl MarkdownStyle {
    pub(crate) fn compact(mono: FamilyId) -> Self {
        Self {
            body_font: mono,
            code_font: mono,
            body_size: crate::theme::scaled_mono(14.0),
            block_spacing: 6.0,
            line_height_ratio: 1.25,
            document: false,
            rules: false,
        }
    }

    pub(crate) fn document(
        body_font: FamilyId,
        code_font: FamilyId,
        body_size: f32,
        line_height_ratio: f32,
    ) -> Self {
        Self {
            body_font,
            code_font,
            body_size,
            block_spacing: 0.0,
            // Markdown is prose, so it needs more breathing room than the
            // terminal/editor even when it inherits their configured font.
            line_height_ratio: line_height_ratio.max(1.45),
            document: true,
            rules: true,
        }
    }

    /// The document's type and spacing without its rules, for text an
    /// agent wrote shown inside a card or a list.
    pub(crate) fn prose(body_font: FamilyId, code_font: FamilyId, body_size: f32, line_height_ratio: f32) -> Self {
        Self { rules: false, ..Self::document(body_font, code_font, body_size, line_height_ratio) }
    }
}

pub(crate) fn render_markdown_with_style(
    text: &str,
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    let rewritten = crate::terminal::render::markdown_math::rewrite_paren_math(text);
    let text: &str = &rewritten;
    let opts = crate::terminal::render::markdown_reply::markdown_options();
    let parsed: Vec<Event<'_>> = Parser::new_ext(text, opts).collect();
    let (events, definitions, numbers) = separate_footnotes(&parsed);
    push_footnote_numbers(numbers);

    let mut blocks = Blocks::default();
    let mut i = 0;
    while i < events.len() {
        if matches!(events[i], Event::Start(Tag::HtmlBlock)) {
            let (chunk, consumed) = collect_html_block(&events, i);
            blocks.html(&chunk, i, theme, style, &mut |text| {
                render_markdown_with_style(text, theme, style)
            });
            i += consumed;
            continue;
        }
        let (el, consumed) = render_block_with_style(&events, i, theme, style);
        if let Some(el) = el {
            blocks.push(apply_document_block_rhythm(el, events.get(i), style));
        }
        i += consumed.max(1);
    }
    let mut blocks = blocks.finish(theme, style);
    if let Some(section) = render_footnotes_section(&parsed, &definitions, theme, style) {
        blocks.push(section);
    }
    pop_footnote_numbers();

    if blocks.is_empty() {
        return Box::new(Empty::new());
    }

    let mut col = Flex::column()
        .with_cross_axis_alignment(if style.document {
            CrossAxisAlignment::Stretch
        } else {
            CrossAxisAlignment::Start
        })
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(style.block_spacing);
    for block in blocks {
        col = col.with_child(block);
    }
    col.finish()
}

// ── Block-level dispatch ──────────────────────────────────────────────────────

/// Returns (element, events consumed including opening Start and closing End tags).
pub(crate) fn render_block(
    events: &[Event<'_>],
    i: usize,
    theme: Theme,
    mono: FamilyId,
) -> (Option<Box<dyn Element>>, usize) {
    render_block_with_style(events, i, theme, MarkdownStyle::compact(mono))
}

/// Right-to-left words start at the right of the room there is, not of their
/// own width.
pub(crate) fn from_the_right(rtl: bool, words: Box<dyn Element>) -> Box<dyn Element> {
    if !rtl {
        return words;
    }
    Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_main_axis_alignment(MainAxisAlignment::End)
        .with_child(Shrinkable::new(1.0, words).finish())
        .finish()
}

pub(crate) fn render_block_with_style(
    events: &[Event<'_>],
    i: usize,
    theme: Theme,
    style: MarkdownStyle,
) -> (Option<Box<dyn Element>>, usize) {
    let ev = match events.get(i) {
        Some(e) => e,
        None => return (None, 1),
    };

    match ev {
        Event::Start(Tag::Paragraph) => {
            let (words, consumed) = collect_inline(events, i + 1, is_end_paragraph);
            if let Some((start, end)) = insight_body_range(&words.text) {
                let body = words.slice(start..end).body(theme, style);
                return (Some(render_insight_callout(body, theme, style)), 1 + consumed);
            }
            // A paragraph that is only a display formula is a block, centred
            // (and scrolling sideways when too wide) like a wide table.
            if let Some(latex) = words.only_display_math() {
                let latex = latex.to_string();
                let key = state_key("math", i, &latex);
                let el = crate::terminal::render::markdown_math_layout::render_math_block(
                    &latex, theme, style, &key,
                );
                return (Some(el), 1 + consumed);
            }
            let rtl = crate::terminal::render::markdown_bidi::first_strong_is_rtl(&words.text);
            let text = from_the_right(rtl, words.body(theme, style));
            let el = if style.rules {
                Container::new(text)
                    .with_border(Border::bottom(1.0).with_border_color(theme.outline()))
                    .finish()
            } else {
                text
            };
            (Some(el), 1 + consumed)
        }

        Event::Start(Tag::Heading { level, .. }) => {
            let level = *level;
            let end_check: fn(&Event<'_>) -> bool = match level {
                HeadingLevel::H1 => |e| matches!(e, Event::End(TagEnd::Heading(HeadingLevel::H1))),
                HeadingLevel::H2 => |e| matches!(e, Event::End(TagEnd::Heading(HeadingLevel::H2))),
                HeadingLevel::H3 => |e| matches!(e, Event::End(TagEnd::Heading(HeadingLevel::H3))),
                HeadingLevel::H4 => |e| matches!(e, Event::End(TagEnd::Heading(HeadingLevel::H4))),
                HeadingLevel::H5 => |e| matches!(e, Event::End(TagEnd::Heading(HeadingLevel::H5))),
                HeadingLevel::H6 => |e| matches!(e, Event::End(TagEnd::Heading(HeadingLevel::H6))),
            };
            let (words, consumed) = collect_inline(events, i + 1, end_check);
            let (size, weight) = heading_style_for(level, style.document, style.body_size);
            let rtl = crate::terminal::render::markdown_bidi::first_strong_is_rtl(&words.text);
            let el = words.draw(size, weight, theme.main_text(), theme, style);
            (Some(from_the_right(rtl, el)), 1 + consumed)
        }

        Event::Start(Tag::CodeBlock(kind)) => {
            let (code, consumed) = collect_code_block(events, i + 1);
            let key = state_key("code", i, &code);
            match crate::terminal::render::cards::try_render_dragent(
                kind, &code, &key, theme, style,
            ) {
                Some(el) => (Some(el), 1 + consumed),
                None => {
                    let copied = CopiedSource::local(&key);
                    let el = render_code_block_chrome(&code, kind, theme, style, &key, copied);
                    (Some(el), 1 + consumed)
                }
            }
        }

        Event::Start(Tag::List(ordered)) => {
            let ordered = ordered.is_some();
            let (el, consumed) = render_list(events, i + 1, ordered, theme, style);
            (Some(el), 1 + consumed)
        }

        Event::Start(Tag::BlockQuote(kind)) => {
            if let Some(kind) = *kind {
                // A GitHub alert: its blocks become the callout body.
                let end = blockquote_end(events, i + 1);
                let body_style = MarkdownStyle { rules: false, ..style };
                let mut body_col = Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_main_axis_size(MainAxisSize::Min)
                    .with_spacing(6.0);
                let mut cursor = i + 1;
                while cursor < end {
                    let (el, used) = render_block_with_style(events, cursor, theme, body_style);
                    cursor += used.max(1);
                    if let Some(el) = el {
                        body_col = body_col.with_child(el);
                    }
                }
                let body = if cursor == i + 1 {
                    Empty::new().finish()
                } else {
                    body_col.finish()
                };
                return (Some(render_alert_callout(kind, body, theme, style)), end + 1 - i);
            }
            let (words, consumed) = collect_inline(events, i + 1, is_end_blockquote);
            let color = if style.document { theme.sub_text() } else { theme.disabled_text() };
            // A right-to-left quote carries its bar on the right.
            let rtl = crate::terminal::render::markdown_bidi::first_strong_is_rtl(&words.text);
            let inner = from_the_right(
                rtl,
                words.draw(style.body_size, Weight::Normal, color, theme, style),
            );
            let width = if style.document { 3.0 } else { 2.0 };
            let mut el = Container::new(inner)
                .with_padding_top(if style.document { 8.0 } else { 4.0 })
                .with_padding_bottom(if style.document { 8.0 } else { 4.0 })
                .with_background_color(ColorU::new(0, 0, 0, 0));
            el = if rtl {
                el.with_padding_right(if style.document { 16.0 } else { 12.0 })
                    .with_padding_left(if style.document { 12.0 } else { 0.0 })
                    .with_border(Border::right(width).with_border_color(theme.accent))
            } else {
                el.with_padding_left(if style.document { 16.0 } else { 12.0 })
                    .with_padding_right(if style.document { 12.0 } else { 0.0 })
                    .with_border(Border::left(width).with_border_color(theme.accent))
            };
            (Some(el.finish()), 1 + consumed)
        }

        Event::Start(Tag::Table(alignments)) => {
            let alignments = alignments.clone();
            let (el, consumed) = render_table(events, i + 1, &alignments, theme, style);
            (Some(el), 1 + consumed)
        }

        Event::Rule => {
            let el = Container::new(Empty::new().finish())
                .with_padding_top(1.0)
                .with_border(Border::top(1.0).with_border_color(theme.outline()))
                .finish();
            (Some(el), 1)
        }

        // Nested in a callout or a note; every other loop keeps its own
        // `Blocks`, so a fold-out can span the blocks after it.
        Event::Start(Tag::HtmlBlock) => {
            let (chunk, consumed) = collect_html_block(events, i);
            let mut blocks = Blocks::default();
            blocks.html(&chunk, i, theme, style, &mut |text| {
                render_markdown_with_style(text, theme, style)
            });
            let blocks = blocks.finish(theme, style);
            if blocks.is_empty() {
                return (None, consumed);
            }
            let mut column = Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_main_axis_size(MainAxisSize::Min)
                .with_spacing(6.0);
            for block in blocks {
                column = column.with_child(block);
            }
            (Some(column.finish()), consumed)
        }

        _ => (None, 1),
    }
}

/// Standard document rhythm: prose elements own their semantic margins
/// instead of receiving the same generic gap. Agent Markdown remains compact.
pub(crate) fn apply_document_block_rhythm(
    element: Box<dyn Element>,
    event: Option<&Event<'_>>,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    if !style.document {
        return element;
    }
    let (top, bottom) = match event {
        Some(Event::Start(Tag::Heading { .. })) => (14.0, 8.0),
        Some(Event::Start(Tag::Paragraph)) => (0.0, 10.0),
        Some(Event::Start(Tag::CodeBlock(_))) => (6.0, 14.0),
        Some(Event::Start(Tag::List(_))) => (2.0, 10.0),
        Some(Event::Start(Tag::BlockQuote(_))) => (4.0, 12.0),
        Some(Event::Start(Tag::Table(_))) => (6.0, 14.0),
        Some(Event::Rule) => (14.0, 14.0),
        _ => (0.0, 0.0),
    };
    Container::new(element)
        .with_padding_top(top)
        .with_padding_bottom(bottom)
        .finish()
}
