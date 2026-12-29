//! Markdown renderer using pulldown-cmark (MIT licensed).
//!
//! Converts LLM markdown output into a warpui element tree with proper
//! styling for headings, bold/italic inline spans, code blocks, lists,
//! and blockquotes.

use warpui::elements::Element;
use warpui::fonts::FamilyId;
use warpui::{Action, EntityId};

use crate::terminal::render::markdown_links::links_open;
use crate::theme::Theme;

// ── Public API ────────────────────────────────────────────────────────────────

/// Render markdown text into a warpui column of styled elements.

/// Render markdown text into a warpui column of styled elements.
pub fn render_markdown(text: &str, theme: Theme, mono: FamilyId) -> Box<dyn Element> {
    render_markdown_with_style(text, theme, MarkdownStyle::compact(mono))
}

/// Render a standalone Markdown document. Unlike compact agent Markdown, the
/// document surface uses proportional UI typography for prose, a dedicated
/// monospace face for code, and a more generous vertical rhythm.
pub fn render_markdown_document(
    text: &str,
    theme: Theme,
    body_font: FamilyId,
    code_font: FamilyId,
    body_size: f32,
    line_height_ratio: f32,
) -> Box<dyn Element> {
    render_markdown_with_style(
        text,
        theme,
        MarkdownStyle::document(body_font, code_font, body_size, line_height_ratio),
    )
}

/// Render Markdown an agent wrote inside a card or a detail: the
/// document's type and spacing, without the rule under each paragraph.
pub fn render_markdown_prose(
    text: &str,
    theme: Theme,
    body_font: FamilyId,
    code_font: FamilyId,
    body_size: f32,
    line_height_ratio: f32,
) -> Box<dyn Element> {
    render_markdown_with_style(
        text,
        theme,
        MarkdownStyle::prose(body_font, code_font, body_size, line_height_ratio),
    )
}

/// Render a standalone document whose Markdown links dispatch an application
/// action. This keeps the renderer reusable without depending on the desktop
/// workspace crate or its navigation types.
pub fn render_markdown_document_with_links<A, F>(
    text: &str,
    theme: Theme,
    body_font: FamilyId,
    code_font: FamilyId,
    body_size: f32,
    line_height_ratio: f32,
    view_id: EntityId,
    action_for_url: F,
) -> Box<dyn Element>
where
    A: Action + Clone + 'static,
    F: Fn(String) -> A + Clone + 'static,
{
    let _links = links_open(None, move |url, _, _, ctx| {
        ctx.dispatch_typed_action_for(view_id, action_for_url(url.to_string()));
    });
    render_markdown_prose(text, theme, body_font, code_font, body_size, line_height_ratio)
}

pub use super::markdown_agent::*;
pub use super::markdown_blocks::*;
pub use super::markdown_code::*;
pub use super::markdown_inline::*;
pub use super::markdown_tables::*;
