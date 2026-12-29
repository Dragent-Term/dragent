//! An MCP tool's call and answer, and browser or computer steps.

use std::ops::Range;

use serde_json::Value;
use warpui::color::ColorU;
use warpui::elements::{CrossAxisAlignment, Element, Flex, ParentElement, Shrinkable};

use crate::chat::detail_view;
use crate::chat::step_detail::{Output, Shape};
use crate::chat::view::{ink, line_text, text, ChatView, Extras};
use crate::icons::{render_icon, AppIcon};

/// A tool name in ordinary words: "get_issue" → "Get issue".
fn words(name: &str) -> String {
    let words = name.replace(['_', '-'], " ");
    let mut chars = words.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

fn server_label(server: &str) -> String {
    crate::integrations::Provider::from_key(server)
        .map_or_else(|| words(server), |provider| provider.label().to_string())
}

fn server_icon(server: &str, view: &ChatView<'_>) -> Box<dyn Element> {
    match crate::integrations::Provider::from_key(server) {
        Some(provider) => crate::integrations::marks::mark(&view.theme, view.ui, provider, 14.0),
        None => render_icon(AppIcon::Plug, view.theme.sub_text(), 14.0),
    }
}

/// An input value as short text.
fn value_words(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// The input as label and value rows.
fn fields(input: &Value, view: &ChatView<'_>) -> Option<Box<dyn Element>> {
    let theme = view.theme;
    let Value::Object(map) = input else {
        return Some(text(value_words(input), view.mono, 12.0, theme.sub_text()));
    };
    if map.is_empty() {
        return None;
    }
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(2.0);
    for (key, value) in map {
        column.add_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Start)
                .with_spacing(6.0)
                .with_child(line_text(words(key), view.ui, 11.5, ink(&theme, 0.45)))
                .with_child(
                    Shrinkable::new(
                        1.0,
                        text(value_words(value), view.mono, 12.0, theme.main_text()),
                    )
                    .finish(),
                )
                .finish(),
        );
    }
    Some(column.finish())
}

fn json_paint(text: &str, theme: &crate::theme::Theme) -> Vec<(Range<usize>, ColorU, bool)> {
    let mut out = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '"' => {
                let mut end = text.len();
                while let Some((i, c)) = chars.next() {
                    match c {
                        '\\' => {
                            chars.next();
                        }
                        '"' => {
                            end = i + 1;
                            break;
                        }
                        _ => {}
                    }
                }
                let key = text[end..].trim_start().starts_with(':');
                let color = if key {
                    ink(theme, 0.72)
                } else {
                    theme.ui_green()
                };
                out.push((at..end, color, key));
            }
            '0'..='9' | '-' => {
                let mut end = at + 1;
                while let Some(&(i, c)) = chars.peek() {
                    if c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '+' | '-') {
                        end = i + c.len_utf8();
                        chars.next();
                    } else {
                        break;
                    }
                }
                out.push((at..end, theme.ui_yellow(), false));
            }
            't' | 'f' | 'n' => {
                let word: String = text[at..]
                    .chars()
                    .take_while(char::is_ascii_alphabetic)
                    .collect();
                if matches!(word.as_str(), "true" | "false" | "null") {
                    out.push((at..at + word.len(), theme.ui_yellow(), false));
                    for _ in 1..word.chars().count() {
                        chars.next();
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// An MCP call: the server and tool, its input, and its answer.
pub(crate) fn mcp(
    key: &str,
    extras: &Extras<'_>,
    server: &str,
    tool: &str,
    input: Option<&Value>,
    output: &Output,
    failed: bool,
    view: &ChatView<'_>,
) -> Box<dyn Element> {
    let theme = view.theme;
    let mut parts = Vec::new();
    if let Some(input) = input {
        if let Some(fields) = fields(input, view) {
            parts.push(fields);
        }
    }
    match output.shape() {
        // An error says what went wrong, not how it was wrapped.
        _ if failed && dragent_acp::is_wrapped(output.text()) => {
            let words = dragent_acp::plain_words(output.text());
            parts.push(text(words, view.ui, 13.0, theme.main_text()));
        }
        Shape::Json(pretty) => {
            let all = view.open.contains(key);
            let most = if all { detail_view::ALL_LINES } else { detail_view::DONE_TAIL };
            let lines = pretty.lines().count();
            let end = pretty.match_indices('\n').nth(most - 1).map_or(pretty.len(), |(at, _)| at);
            let pretty = &pretty[..end];
            let paint = json_paint(pretty, &theme);
            parts.push(
                crate::terminal::render::term_colors::painted_text(
                    pretty.to_string(),
                    &paint,
                    view.mono,
                    crate::theme::type_scale::small(),
                    theme.sub_text(),
                )
                .finish(),
            );
            let hidden = lines.saturating_sub(most);
            parts.extend(detail_view::more(key, all, hidden, "line", view, extras));
        }
        _ if !output.is_empty() => {
            parts.extend(detail_view::output_lines(
                output,
                detail_view::DONE_TAIL,
                key,
                view,
                extras,
            ));
        }
        _ => {}
    }
    // The line it opens from names it already.
    if parts.is_empty() {
        parts.push(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(server_icon(server, view))
                .with_child(line_text(
                    format!("{} · {}", server_label(server), words(tool)),
                    view.ui,
                    13.0,
                    theme.main_text(),
                ))
                .finish(),
        );
    }
    detail_view::well(detail_view::column(parts), view)
}

/// A browser or computer step: what it did and what it said.
pub(crate) fn browser(
    key: &str,
    extras: &Extras<'_>,
    words: &str,
    output: &Output,
    on_page: bool,
    view: &ChatView<'_>,
) -> Box<dyn Element> {
    let theme = view.theme;
    let icon = if on_page {
        AppIcon::Globe
    } else {
        AppIcon::Monitor
    };
    let mut parts = vec![Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(render_icon(icon, ink(&theme, 0.5), 14.0))
        .with_child(line_text(
            words.to_string(),
            view.ui,
            13.0,
            theme.main_text(),
        ))
        .finish()];
    if !output.is_empty() {
        parts.extend(detail_view::output_lines(output, detail_view::DONE_TAIL, key, view, extras));
    }
    detail_view::well(detail_view::column(parts), view)
}
