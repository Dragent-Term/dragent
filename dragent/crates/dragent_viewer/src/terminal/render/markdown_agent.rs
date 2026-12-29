//! Markdown renderer using pulldown-cmark (MIT licensed).
//!
//! Converts LLM markdown output into a warpui element tree with proper
//! styling for headings, bold/italic inline spans, code blocks, lists,
//! and blockquotes.

use std::collections::HashMap;
use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Parser, Tag};
use warpui::elements::{CrossAxisAlignment, Element, Empty, Flex, MainAxisSize, ParentElement};
use warpui::fonts::{FamilyId, Weight};

use crate::terminal::render::block_output::BlockRenderContext;
use crate::terminal::render::markdown_blocks::{render_block_with_style, MarkdownStyle};
use crate::terminal::render::markdown_code::{render_code_block_chrome, CopiedSource};
use crate::terminal::render::markdown_folds::{collect_html_block, Blocks};
use crate::terminal::render::markdown_inline::collect_code_block;
use crate::terminal::render::markdown_links::{fading, links_menu, links_open};
use crate::terminal::render::markdown_state::{reply_notes, scope, state_key};
use crate::terminal::render::markdown_stream::Piece;
use crate::terminal::render::markdown_tables::{render_table_chrome, TableChrome};
use crate::terminal::view::actions::TerminalAction;
use crate::theme::Theme;

// ── Public API ────────────────────────────────────────────────────────────────

/// Render markdown text into a warpui column of styled elements.

/// Like `render_markdown` but makes markdown links interactive: single-click
/// selects them and shows a "Cmd+Click to open" tooltip; Cmd+Click opens.
pub fn render_markdown_agent<E: warpui::Entity>(
    text: &str,
    block_id: usize,
    ctx: &BlockRenderContext<'_, E>,
    theme: Theme,
    mono: FamilyId,
    diagrams_live: bool,
) -> Box<dyn Element> {
    render_agent_with_style(
        text,
        block_id,
        ctx,
        theme,
        MarkdownStyle::compact(mono),
        diagrams_live,
    )
}

/// Conversation prose uses the interface font; fenced code retains its code font.
pub fn render_markdown_agent_document<E: warpui::Entity>(
    text: &str,
    block_id: usize,
    ctx: &BlockRenderContext<'_, E>,
    theme: Theme,
    body: FamilyId,
    code: FamilyId,
    diagrams_live: bool,
) -> Box<dyn Element> {
    render_agent_with_style(
        text,
        block_id,
        ctx,
        theme,
        MarkdownStyle::prose(body, code, crate::theme::chat_font_size(), 1.5),
        diagrams_live,
    )
}

/// One block of a reply drawn a block at a time. `notes` numbers the
/// footnotes of the whole reply; each is listed where it is written. `fades`
/// are the words still appearing, as bytes of the piece's own text.
#[allow(clippy::too_many_arguments)]
pub fn render_reply_block<E: warpui::Entity>(
    piece: &Piece<'_>,
    notes: &HashMap<String, usize>,
    fades: &[(Range<usize>, f32)],
    block_id: usize,
    ctx: &BlockRenderContext<'_, E>,
    theme: Theme,
    body: FamilyId,
    code: FamilyId,
    diagrams_live: bool,
) -> Box<dyn Element> {
    let _notes = reply_notes(notes, piece.definitions);
    let source = piece.source();
    // The definitions a piece needs may stand before it.
    let own = if source.starts_with(piece.text) { 0 } else { source.len() - piece.text.len() };
    let _new = fading(&source[own..], fades);
    render_markdown_agent_document(
        &source,
        block_id,
        ctx,
        theme,
        body,
        code,
        diagrams_live,
    )
}

fn render_agent_with_style<E: warpui::Entity>(
    text: &str,
    block_id: usize,
    ctx: &BlockRenderContext<'_, E>,
    theme: Theme,
    style: MarkdownStyle,
    diagrams_live: bool,
) -> Box<dyn Element> {
    // Block ids repeat between terminals and chats: the view tells them apart.
    let view = std::ptr::from_ref(ctx.mouse_states) as usize;
    let _text = scope(&format!("{view:x}:{block_id}"));
    let selected = ctx.link_hint.filter(|hint| hint.block_id == block_id);
    let _links = links_open(selected.map(|hint| hint.url.clone()), move |url, _, _, ctx| {
        ctx.dispatch_typed_action(TerminalAction::OpenLink { block_id, url: url.to_string() });
    });
    links_menu(move |url, at, ctx| {
        ctx.dispatch_typed_action(TerminalAction::SelectLink {
            block_id,
            url: url.to_string(),
            occurrence: None,
            absolute_position: at,
        });
    });
    let rewritten = crate::terminal::render::markdown_math::rewrite_paren_math(text);
    let text: &str = &rewritten;
    let opts = crate::terminal::render::markdown_reply::markdown_options();
    let parsed: Vec<Event<'_>> = Parser::new_ext(text, opts).collect();
    let (events, definitions, numbers) =
        crate::terminal::render::markdown_reply::separate_footnotes(&parsed);
    crate::terminal::render::markdown_state::push_footnote_numbers(numbers);

    let mut blocks = Blocks::default();
    let mut i = 0;
    while i < events.len() {
        if matches!(events[i], Event::Start(Tag::HtmlBlock)) {
            let (chunk, consumed) = collect_html_block(&events, i);
            blocks.html(&chunk, i, theme, style, &mut |text| {
                render_agent_with_style(text, block_id, ctx, theme, style, diagrams_live)
            });
            i += consumed;
            continue;
        }
        let (el, consumed) =
            render_block_agent(&events, i, block_id, ctx, theme, style, diagrams_live);
        if let Some(el) = el {
            blocks.push(el);
        }
        i += consumed.max(1);
    }
    let mut blocks = blocks.finish(theme, style);
    if let Some(section) =
        crate::terminal::render::markdown_reply::render_footnotes_section(
            &parsed,
            &definitions,
            theme,
            style,
        )
    {
        blocks.push(section);
    }
    crate::terminal::render::markdown_state::pop_footnote_numbers();

    if blocks.is_empty() {
        return Box::new(Empty::new());
    }

    let mut col = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(if style.document { 12.0 } else { 6.0 });
    for block in blocks {
        col = col.with_child(block);
    }
    col.finish()
}

fn render_block_agent<E: warpui::Entity>(
    events: &[Event<'_>],
    i: usize,
    block_id: usize,
    ctx: &BlockRenderContext<'_, E>,
    theme: Theme,
    style: MarkdownStyle,
    diagrams_live: bool,
) -> (Option<Box<dyn Element>>, usize) {
    let ev = match events.get(i) {
        Some(e) => e,
        None => return (None, 1),
    };

    match ev {
        // A ```mermaid fenced block becomes a pan/zoom diagram canvas (tab-accent
        // bordered) instead of a plain code block.
        Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(lang)))
            if lang.trim().eq_ignore_ascii_case("mermaid") =>
        {
            let (code, consumed) = collect_code_block(events, i + 1);
            let code = code.trim_end();
            let key = state_key("code", i, code);
            let copied = CopiedSource::Host(ctx.is_copied(&format!("{key}:copy")));
            let picture = diagrams_live.then(|| {
                crate::terminal::render::markdown_picture::PictureCopy::diagram(
                    &format!("{key}:copy-pic"),
                    code,
                    theme.is_dark,
                )
            });
            let canvas = ctx.render_mermaid_canvas(code, block_id, i, diagrams_live);
            let el = crate::terminal::render::markdown_source::render_mermaid_block(
                code, canvas, theme, style, &key, copied, picture,
            );
            (Some(el), 1 + consumed)
        }
        Event::Start(Tag::CodeBlock(kind)) => {
            let (code, consumed) = collect_code_block(events, i + 1);
            let key = state_key("code", i, &code);
            match crate::terminal::render::cards::try_render_dragent(
                kind, &code, &key, theme, style,
            ) {
                Some(el) => (Some(el), 1 + consumed),
                None => {
                    let copied = CopiedSource::Host(ctx.is_copied(&format!("{key}:copy")));
                    let el = render_code_block_chrome(&code, kind, theme, style, &key, copied);
                    (Some(el), 1 + consumed)
                }
            }
        }
        Event::Start(Tag::Table(_alignments)) => {
            let key = state_key("table", i, "");
            let chrome = TableChrome {
                available_width: if ctx.content_width_px > 80.0 {
                    ctx.content_width_px
                } else {
                    720.0
                },
                copied_markdown: Some(CopiedSource::Host(
                    ctx.is_copied(&format!("{key}:copy-md")),
                )),
                copied_csv: Some(CopiedSource::Host(ctx.is_copied(&format!("{key}:copy-csv")))),
                key: key.clone(),
            };
            let (el, consumed) = render_table_chrome(events, i + 1, theme, style, chrome);
            (Some(el), 1 + consumed)
        }
        // Everything else needs nothing of the host's.
        _ => render_block_with_style(events, i, theme, style),
    }
}

// ── Helpers ───────────────────────────────────────────────────────────────────

pub(crate) fn heading_style_for(
    level: HeadingLevel,
    document: bool,
    body_size: f32,
) -> (f32, Weight) {
    if document {
        return match level {
            HeadingLevel::H1 => (body_size * 1.58, Weight::Bold),
            HeadingLevel::H2 => (body_size * 1.41, Weight::Bold),
            HeadingLevel::H3 => (body_size * 1.20, Weight::Semibold),
            HeadingLevel::H4 => (body_size * 1.10, Weight::Semibold),
            HeadingLevel::H5 => (body_size * 1.03, Weight::Semibold),
            HeadingLevel::H6 => (body_size * 0.93, Weight::Semibold),
        };
    }
    match level {
        HeadingLevel::H1 => (crate::theme::scaled_mono(18.0), Weight::Bold),
        HeadingLevel::H2 => (crate::theme::scaled_mono(16.0), Weight::Bold),
        HeadingLevel::H3 => (crate::theme::scaled_mono(15.0), Weight::Semibold),
        HeadingLevel::H4 | HeadingLevel::H5 | HeadingLevel::H6 => {
            (crate::theme::scaled_mono(14.0), Weight::Semibold)
        }
    }
}

/// Strip emoji characters. Kept for step/tool headers outside replies;
/// reply text itself is no longer passed through this: the platform font
/// fallback draws emoji, so replies show them as written.
pub fn strip_emoji_str(s: &str) -> String {
    s.chars()
        .filter(|&c| {
            let n = c as u32;
            !matches!(n,
                0x1F300..=0x1F9FF  // misc symbols, emoticons, transport
                | 0x1FA00..=0x1FAFF // chess, symbols extended-a
                | 0x2600..=0x27BF   // misc symbols, dingbats
                | 0xFE00..=0xFE0F   // variation selectors
                | 0x200D            // zero-width joiner
                | 0x20E3            // combining enclosing keycap
                | 0x1F1E0..=0x1F1FF // regional indicator symbols (flags)
                | 0x23F0..=0x23FF   // clock symbols
                | 0x25AA..=0x25FE   // geometric shapes subset
                | 0x2B00..=0x2BFF   // misc symbols and arrows
            )
        })
        .collect()
}

#[cfg(test)]
mod document_typography_tests {
    use super::super::markdown_inline::item_end;
    use super::super::markdown_tables::{markdown_code_language, table_column_weight};
    use super::*;
    use pulldown_cmark::Options;
    use dragent_editor::Language;

    #[test]
    fn preview_headings_scale_from_the_configured_body_size() {
        let body = 17.0;
        let (h1, _) = heading_style_for(HeadingLevel::H1, true, body);
        let (h2, _) = heading_style_for(HeadingLevel::H2, true, body);
        let (h3, _) = heading_style_for(HeadingLevel::H3, true, body);
        assert!(h1 > h2 && h2 > h3 && h3 > body);
    }

    #[test]
    fn preview_line_height_never_inherits_terminal_density() {
        let style = MarkdownStyle::document(FamilyId(1), FamilyId(1), 13.0, 1.0);
        assert_eq!(style.body_size, 13.0);
        assert_eq!(style.line_height_ratio, 1.45);
    }

    #[test]
    fn preview_table_columns_have_readable_bounded_weights() {
        assert_eq!(table_column_weight(0, true), 112.0);
        assert_eq!(table_column_weight(10_000, true), 900.0);
        // A prose column outweighs a label column several times over.
        assert!(table_column_weight(300, true) > 3.0 * table_column_weight(12, true));
        let label = table_column_weight("Viewport".chars().count(), true);
        assert!(label >= 112.0);
    }

    #[test]
    fn structured_list_items_preserve_fenced_code_blocks() {
        let events = Parser::new_ext(
            "1. Create flow:\n\n   ```json\n   {\"active\": true}\n   ```\n\n   Save it.\n",
            Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES,
        )
        .collect::<Vec<_>>();
        let item_start = events
            .iter()
            .position(|event| matches!(event, Event::Start(Tag::Item)))
            .expect("list item");
        let end = item_end(&events, item_start + 1);
        let code_kind = events[item_start + 1..end]
            .iter()
            .find_map(|event| match event {
                Event::Start(Tag::CodeBlock(kind)) => Some(kind),
                _ => None,
            })
            .expect("fenced code remains a child block");

        assert_eq!(markdown_code_language(code_kind), Language::Json);
    }
}
