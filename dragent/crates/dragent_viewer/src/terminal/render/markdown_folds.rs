//! Raw HTML in Markdown: `<details>` sections as fold-outs, whatever blocks
//! they span and however they nest; anything else as the text it is.

use pulldown_cmark::Event;
use warpui::elements::{
    Container, CrossAxisAlignment, Element, Empty, Expanded, Flex, Hoverable, MainAxisSize,
    ParentElement, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};

use crate::icons::{render_icon, AppIcon};
use crate::terminal::render::markdown_blocks::MarkdownStyle;
use crate::terminal::render::markdown_state::{mouse_handle, scope, state_key, toggle_cell};
use crate::theme::Theme;

/// Collects one HTML block's raw text from its events. Returns the chunk
/// and how many events it took (including the opening and closing tags).
pub(crate) fn collect_html_block(events: &[Event<'_>], start: usize) -> (String, usize) {
    let mut chunk = String::new();
    let mut consumed = 0;
    for event in &events[start..] {
        consumed += 1;
        match event {
            Event::Html(html) => chunk.push_str(html),
            Event::End(pulldown_cmark::TagEnd::HtmlBlock) => break,
            _ => {}
        }
    }
    (chunk, consumed)
}

#[derive(Debug, PartialEq)]
enum Piece {
    Open { default_open: bool },
    Summary(String),
    Close,
    Text(String),
}

fn tag_at(lower: &str, tag: &str) -> Option<usize> {
    lower.match_indices(tag).map(|(at, _)| at).find(|at| {
        lower[at + tag.len()..]
            .chars()
            .next()
            .is_none_or(|next| next == '>' || next.is_whitespace())
    })
}

/// A chunk cut at its fold-out tags. A tag still being written counts.
fn pieces(chunk: &str) -> Vec<Piece> {
    let lower = chunk.to_ascii_lowercase();
    let mut found = Vec::new();
    let mut at = 0;
    while at < chunk.len() {
        let next = ["<details", "<summary", "</details"]
            .into_iter()
            .filter_map(|tag| tag_at(&lower[at..], tag).map(|offset| (at + offset, tag)))
            .min();
        let (start, tag) = next.unwrap_or((chunk.len(), ""));
        if !chunk[at..start].trim().is_empty() {
            found.push(Piece::Text(chunk[at..start].to_string()));
        }
        if tag.is_empty() {
            break;
        }
        let tag_end = lower[start..]
            .find('>')
            .map_or(chunk.len(), |end| start + end + 1);
        at = tag_end;
        match tag {
            "<details" => found.push(Piece::Open {
                default_open: lower[start + tag.len()..tag_end]
                    .trim_end_matches('>')
                    .split_whitespace()
                    .any(|word| word == "open" || word.starts_with("open=")),
            }),
            "<summary" => {
                let end = lower[tag_end..].find("</summary>").map(|end| tag_end + end);
                found.push(Piece::Summary(strip_tags(
                    &chunk[tag_end..end.unwrap_or(chunk.len())],
                )));
                at = end.map_or(chunk.len(), |end| end + "</summary>".len());
            }
            _ => found.push(Piece::Close),
        }
    }
    found
}

fn strip_tags(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

struct Fold {
    summary: Option<String>,
    default_open: bool,
    key: String,
    blocks: Vec<Box<dyn Element>>,
}

/// The blocks of a text as they are drawn, each put inside the fold-out it
/// was written in.
#[derive(Default)]
pub(crate) struct Blocks {
    done: Vec<Box<dyn Element>>,
    open: Vec<Fold>,
}

impl Blocks {
    pub(crate) fn push(&mut self, block: Box<dyn Element>) {
        match self.open.last_mut() {
            Some(fold) => fold.blocks.push(block),
            None => self.done.push(block),
        }
    }

    /// Takes the HTML chunk at event `at`. `render` draws Markdown found
    /// beside the tags.
    pub(crate) fn html(
        &mut self,
        chunk: &str,
        at: usize,
        theme: Theme,
        style: MarkdownStyle,
        render: &mut dyn FnMut(&str) -> Box<dyn Element>,
    ) {
        let pieces = pieces(chunk);
        if let [Piece::Text(_)] = pieces.as_slice() {
            if let Some(block) = raw_html_element(chunk, theme, style) {
                self.push(block);
            }
            return;
        }
        for (index, piece) in pieces.into_iter().enumerate() {
            match piece {
                Piece::Open { default_open } => self.open.push(Fold {
                    summary: None,
                    default_open,
                    key: state_key("fold", at, &format!("{index}:{chunk}")) + &format!(".{index}"),
                    blocks: Vec::new(),
                }),
                Piece::Summary(text) => {
                    if let Some(fold) = self.open.last_mut() {
                        fold.summary = Some(text);
                    }
                }
                Piece::Close => self.close(theme, style),
                Piece::Text(text) => {
                    let block = {
                        let _inside = scope(&format!("html:{at}.{index}"));
                        render(&text)
                    };
                    self.push(block);
                }
            }
        }
    }

    fn close(&mut self, theme: Theme, style: MarkdownStyle) {
        let Some(fold) = self.open.pop() else { return };
        let block = render_fold(fold, theme, style);
        self.push(block);
    }

    /// Every block. A fold-out whose end is not written yet shows what it
    /// has so far.
    pub(crate) fn finish(mut self, theme: Theme, style: MarkdownStyle) -> Vec<Box<dyn Element>> {
        while !self.open.is_empty() {
            self.close(theme, style);
        }
        self.done
    }
}

/// Raw HTML that is only line breaks: a small spacer, not literal text.
fn is_only_brs(chunk: &str) -> bool {
    let words = chunk
        .to_ascii_lowercase()
        .replace("<br />", "<br>")
        .replace("<br/>", "<br>");
    words.contains("<br>") && words.replace("<br>", "").trim().is_empty()
}

/// Unknown raw HTML as plain text in a quiet card, so nothing vanishes.
/// A comment is not shown: whoever wrote it did not mean it to be.
fn raw_html_element(chunk: &str, theme: Theme, style: MarkdownStyle) -> Option<Box<dyn Element>> {
    if is_only_brs(chunk) {
        return Some(
            Container::new(Empty::new().finish())
                .with_padding_top(6.0)
                .finish(),
        );
    }
    let text = chunk.trim();
    let only_comment = text.starts_with("<!--")
        && text
            .find("-->")
            .is_none_or(|end| end + "-->".len() == text.len());
    if text.is_empty() || only_comment {
        return None;
    }
    Some(
        Container::new(
            Text::new(
                text.to_string(),
                style.code_font,
                crate::theme::scaled_mono(12.5),
            )
            .with_color(theme.sub_text())
            .finish(),
        )
        .with_padding_left(10.0)
        .with_padding_right(10.0)
        .with_padding_top(8.0)
        .with_padding_bottom(8.0)
        .with_background_color(theme.surface_1())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
        .finish(),
    )
}

/// A fold-out section: its summary row toggles the body.
fn render_fold(fold: Fold, theme: Theme, style: MarkdownStyle) -> Box<dyn Element> {
    let Fold {
        summary,
        default_open,
        key,
        blocks,
    } = fold;
    let summary = summary
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| dragent_i18n::translate("viewer.markdown.details", "Details"));
    let cell = toggle_cell(&key, default_open);
    let open = cell.get();
    let chevron = if open {
        AppIcon::ChevronDown
    } else {
        AppIcon::ChevronRight
    };
    let row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_size(MainAxisSize::Max)
        .with_spacing(7.0)
        .with_child(render_icon(chevron, theme.sub_text(), 14.0))
        .with_child(
            Expanded::new(
                1.0,
                Text::new(summary, style.body_font, style.body_size)
                    .with_color(theme.main_text())
                    .with_style(Properties {
                        weight: Weight::Semibold,
                        ..Default::default()
                    })
                    .finish(),
            )
            .finish(),
        )
        .finish();
    let header = Hoverable::new(mouse_handle(&format!("{key}:head")), move |_| row)
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event, _, _| {
            cell.set(!cell.get());
            event.notify();
        })
        .finish();
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_child(header);
    if open && !blocks.is_empty() {
        let mut body = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Min)
            .with_spacing(6.0);
        for block in blocks {
            body = body.with_child(block);
        }
        column = column.with_child(
            Container::new(body.finish())
                .with_padding_top(8.0)
                .with_padding_left(21.0)
                .finish(),
        );
    }
    Container::new(column.finish())
        .with_padding_left(10.0)
        .with_padding_right(12.0)
        .with_padding_top(8.0)
        .with_padding_bottom(8.0)
        .with_background_color(theme.surface_1())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> Piece {
        Piece::Text(text.into())
    }

    #[test]
    fn a_chunk_is_cut_at_its_fold_out_tags() {
        assert_eq!(
            pieces(
                "<details open>\n<summary>More <b>logs</b></summary>\nbody\n</details>\nafter\n"
            ),
            vec![
                Piece::Open { default_open: true },
                Piece::Summary("More logs".into()),
                text("\nbody\n"),
                Piece::Close,
                text("\nafter\n"),
            ]
        );
        assert_eq!(
            pieces("<DETAILS class=\"opening\"><summary>A</summary><details><summary>B</summary></details></details>"),
            vec![
                Piece::Open { default_open: false },
                Piece::Summary("A".into()),
                Piece::Open { default_open: false },
                Piece::Summary("B".into()),
                Piece::Close,
                Piece::Close,
            ]
        );
    }

    #[test]
    fn half_written_tags_do_not_break() {
        assert_eq!(
            pieces("<details"),
            vec![Piece::Open {
                default_open: false
            }]
        );
        assert_eq!(
            pieces("<details><summary>Mor"),
            vec![
                Piece::Open {
                    default_open: false
                },
                Piece::Summary("Mor".into())
            ]
        );
    }

    #[test]
    fn other_html_is_left_whole() {
        assert_eq!(pieces("<div>hi</div>\n"), vec![text("<div>hi</div>\n")]);
        assert_eq!(pieces("<detailsx>\n"), vec![text("<detailsx>\n")]);
        assert!(is_only_brs("<br/>\n<BR>"));
        assert!(!is_only_brs("<hr>"));
    }

    #[test]
    fn blocks_go_inside_the_fold_out_they_were_written_in() {
        let theme = Theme::dark();
        let font = warpui::fonts::FamilyId(0);
        let style = MarkdownStyle::compact(font);
        let mut render = |_: &str| Empty::new().finish();
        let mut blocks = Blocks::default();
        blocks.html("<details>\n", 0, theme, style, &mut render);
        blocks.html("<summary>Outer</summary>\n", 3, theme, style, &mut render);
        blocks.push(Empty::new().finish());
        blocks.html(
            "<details><summary>Inner</summary>\n",
            6,
            theme,
            style,
            &mut render,
        );
        blocks.push(Empty::new().finish());
        assert_eq!(blocks.open.len(), 2);
        assert_eq!(blocks.open[0].summary.as_deref(), Some("Outer"));
        blocks.html("</details>\n", 9, theme, style, &mut render);
        assert_eq!(blocks.open[0].blocks.len(), 2);
        blocks.html("</details>\ntail\n", 12, theme, style, &mut render);
        assert_eq!(blocks.finish(theme, style).len(), 2);
    }
}
