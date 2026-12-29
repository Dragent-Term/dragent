//! Markdown renderer using pulldown-cmark (MIT licensed).
//!
//! Converts LLM markdown output into a warpui element tree with proper
//! styling for headings, bold/italic inline spans, code blocks, lists,
//! and blockquotes.

use dragent_editor::{Language, TokenKind};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Tag, TagEnd};
use std::path::Path;
use warpui::color::ColorU;
use warpui::elements::{
    ClippedScrollable, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded,
    Flex, MainAxisSize, ParentElement, ScrollbarWidth, Text,
};
use warpui::fonts::{FamilyId, Properties, Style, Weight};
use warpui_core::elements::{Highlight, HighlightedRange};

use crate::terminal::render::markdown_find::mark_found;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::{TextAlignment, TextStyle};

use crate::terminal::render::markdown_blocks::MarkdownStyle;
use crate::terminal::render::markdown_code::{header_button, CopiedSource};
use crate::terminal::render::markdown_copy::{table_to_csv, table_to_markdown};
use crate::terminal::render::markdown_inline::collect_inline;
use crate::terminal::render::markdown_inline::CharStyle;
use crate::terminal::render::markdown_links::Inline;
use crate::terminal::render::markdown_state::{copied_cell, state_key, scroll_handle, toggle_cell};
use crate::theme::Theme;

// ── Public API ────────────────────────────────────────────────────────────────

/// A table's rows from its events (after `Start(Table)`): whether each is
/// the header, and its cells' text and styles. Returns how many events the
/// table took.
pub(crate) fn table_rows(events: &[Event<'_>], start: usize) -> (Vec<TableRow>, usize) {
    let mut rows: Vec<(bool, Vec<Inline>)> = Vec::new(); // (is_header, cells)
    let mut consumed = 0;
    let mut j = start;
    let mut in_header = false;
    let mut current_row: Option<(bool, Vec<Inline>)> = None;

    while j < events.len() {
        let ev = &events[j];
        j += 1;
        consumed += 1;

        match ev {
            Event::End(TagEnd::Table) => break,

            // The head's cells come straight inside it, with no row around
            // them: it is the header row itself.
            Event::Start(Tag::TableHead) => {
                in_header = true;
                current_row = Some((true, Vec::new()));
            }
            Event::End(TagEnd::TableHead) => {
                in_header = false;
                if let Some(row) = current_row.take().filter(|(_, cells)| !cells.is_empty()) {
                    rows.push(row);
                }
            }

            Event::Start(Tag::TableRow) => {
                // (A head that wraps its cells in a row still makes one row.)
                if !(in_header && current_row.is_some()) {
                    current_row = Some((in_header, Vec::new()));
                }
            }
            Event::End(TagEnd::TableRow) => {
                if !in_header {
                    if let Some(row) = current_row.take() {
                        rows.push(row);
                    }
                }
            }

            Event::Start(Tag::TableCell) => {
                let (cell, cell_consumed) =
                    collect_inline(events, j, |e| matches!(e, Event::End(TagEnd::TableCell)));
                j += cell_consumed;
                consumed += cell_consumed;
                if let Some((_, ref mut cells)) = current_row {
                    cells.push(cell);
                }
            }

            _ => {}
        }
    }
    (rows, consumed)
}

/// One table row: whether it is the header, and its cells' text and styles.
pub(crate) type TableRow = (bool, Vec<Inline>);

/// Render markdown text into a warpui column of styled elements.

/// Interactive-state wiring for a table: its stable key, the width it may
/// use before it must scroll sideways, and where its copied ticks come from.
pub(crate) struct TableChrome {
    pub key: String,
    pub available_width: f32,
    pub copied_markdown: Option<CopiedSource>,
    pub copied_csv: Option<CopiedSource>,
}

impl Default for TableChrome {
    fn default() -> Self {
        Self {
            key: String::new(),
            available_width: 720.0,
            copied_markdown: None,
            copied_csv: None,
        }
    }
}

pub(crate) fn render_table(
    events: &[Event<'_>],
    start: usize,
    _alignments: &[Alignment],
    theme: Theme,
    style: MarkdownStyle,
) -> (Box<dyn Element>, usize) {
    render_table_chrome(events, start, theme, style, TableChrome::default())
}

pub(crate) fn render_table_chrome(
    events: &[Event<'_>],
    start: usize,
    theme: Theme,
    style: MarkdownStyle,
    chrome: TableChrome,
) -> (Box<dyn Element>, usize) {
    let TableChrome {
        key: given_key,
        available_width,
        copied_markdown,
        copied_csv,
    } = chrome;
    let (mut rows, consumed) = table_rows(events, start);

    // First, find the maximum number of columns across all rows
    let mut max_cols = 0;
    for (_, cells) in &rows {
        max_cols = max_cols.max(cells.len());
    }

    for (_, cells) in rows.iter_mut() {
        while cells.len() < max_cols {
            cells.push(Inline::default());
        }
    }

    // Now, calculate the maximum character length for each column
    let mut col_max_chars = vec![0; max_cols];
    for (_, cells) in &rows {
        for (col_idx, Inline { text: cell_text, .. }) in cells.iter().enumerate() {
            col_max_chars[col_idx] = col_max_chars[col_idx].max(cell_width_in_chars(cell_text));
        }
    }

    // These values are flex weights, not hard maximums. Keep compact columns
    // wide enough for labels while capping prose-heavy columns so one long
    // cell cannot squeeze every sibling into character-by-character wrapping.
    let col_widths: Vec<f32> = col_max_chars
        .iter()
        .map(|&chars| table_column_weight(chars, style.document))
        .collect();
    // Short label columns keep their natural width so their words never
    // break; only the prose columns share what's left. Weights alone gave a
    // label column a sliver beside two long ones ("Ho/w/it/co/nn…").
    let fixed = label_widths(&col_max_chars, style.document);

    // Plain cell text for the Copy menu, and this table's stable key.
    let plain_rows: Vec<Vec<String>> = rows
        .iter()
        .map(|(_, cells)| cells.iter().map(|cell| cell.text.clone()).collect())
        .collect();
    let key = if given_key.is_empty() {
        state_key("table", start, &plain_rows.concat().join("\u{1}"))
    } else {
        given_key
    };
    let copied_markdown =
        copied_markdown.unwrap_or_else(|| CopiedSource::local(&format!("{key}:copy-md")));
    let copied_csv =
        copied_csv.unwrap_or_else(|| CopiedSource::local(&format!("{key}:copy-csv")));
    let first_is_header = rows.first().is_some_and(|(is_header, _)| *is_header);
    let picture = crate::terminal::render::markdown_picture::PictureCopy::table(
        &format!("{key}:copy-pic"),
        plain_rows.clone(),
        first_is_header,
        theme,
    );

    // Natural width per column (longest cell on one line, capped). Past the
    // available width the table keeps those widths and scrolls sideways.
    let natural: Vec<f32> = col_max_chars
        .iter()
        .map(|&chars| {
            let char_width = crate::theme::scaled(if style.document { 8.2 } else { 9.0 });
            let padding = if style.document { 24.0 } else { 16.0 };
            (chars.max(3) as f32 * char_width + padding).clamp(64.0, 440.0)
        })
        .collect();
    let wide = natural.iter().sum::<f32>() > available_width && max_cols > 1;

    // Build the column of rows
    let mut col = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(0.0);

    let row_count = rows.len();
    for (row_idx, (is_header, cells)) in rows.into_iter().enumerate() {
        let weight = if is_header {
            Weight::Bold
        } else {
            Weight::Normal
        };
        let color = if is_header {
            theme.main_text()
        } else {
            theme.sub_text()
        };
        let is_last = row_idx == row_count - 1;

        let mut row_flex = Flex::row()
            // Stretch every cell to the tallest cell in this row. Otherwise a
            // cell's right border ends at its own text height, leaving broken
            // vertical dividers whenever a neighboring cell wraps.
            // A wide (sideways-scrolling) row sizes to its fixed columns: a
            // Max flex panics under the scrollable's infinite width.
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(if wide {
                MainAxisSize::Min
            } else {
                MainAxisSize::Max
            })
            .with_spacing(0.0);

        let cell_count = cells.len();
        for (col_idx, cell) in cells.into_iter().enumerate() {
            let text_el = cell.draw(style.body_size, weight, color, theme, style);
            let _ = cell_count;
            let cell_builder = Container::new(text_el)
                .with_padding_left(if style.document { 12.0 } else { 8.0 })
                .with_padding_right(if style.document { 12.0 } else { 8.0 })
                .with_padding_top(if style.document { 8.0 } else { 5.0 })
                .with_padding_bottom(if style.document { 8.0 } else { 5.0 });
            let cell_el = cell_builder.finish();
            let cell_width = col_widths.get(col_idx).copied().unwrap_or(96.0);
            // Expanded supplies a finite allocated width. Do not cap the child
            // to the weight again: that was why a visually wide cell still
            // wrapped "Done" and "Viewport" into multiple lines.
            row_flex = if wide {
                let width = natural.get(col_idx).copied().unwrap_or(120.0);
                row_flex.with_child(ConstrainedBox::new(cell_el).with_width(width).finish())
            } else {
                match fixed.get(col_idx).copied().flatten() {
                    Some(width) => {
                        row_flex.with_child(ConstrainedBox::new(cell_el).with_width(width).finish())
                    }
                    None => row_flex.with_child(Box::new(Expanded::new(cell_width, cell_el))),
                }
            };
        }

        let mut row_builder = Container::new(row_flex.finish());
        if is_header {
            row_builder = row_builder.with_background_color(theme.surface_1());
        }
        if !is_last {
            row_builder =
                row_builder.with_border(Border::bottom(1.0).with_border_color(theme.outline()));
        }
        let row_el = row_builder.finish();
        col = col.with_child(row_el);
    }

    let table_card: Box<dyn Element> = Container::new(col.finish())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(if style.document {
            7.0
        } else {
            4.0
        })))
        .finish();
    let table_el: Box<dyn Element> = if wide {
        // Sideways inside the reply only; the page keeps its width.
        let transparent = ColorU::new(0, 0, 0, 0);
        ClippedScrollable::horizontal(
            scroll_handle(&format!("{key}:scroll")),
            table_card,
            ScrollbarWidth::Auto,
            transparent.into(),
            transparent.into(),
            transparent.into(),
        )
        .finish()
    } else {
        table_card
    };

    // Copy menu: Markdown, CSV or picture, with the tick while a copy confirms.
    let copied_any =
        copied_markdown.is_copied() || copied_csv.is_copied() || picture.is_copied();
    let menu_cell = toggle_cell(&format!("{key}:menu"), false);
    let menu_open = menu_cell.get();
    let menu_click_cell = menu_cell.clone();
    let copy_label = if copied_any {
        format!("✓ {}", dragent_i18n::translate("viewer.markdown.copied", "Copied"))
    } else if menu_open {
        dragent_i18n::translate("viewer.markdown.copy-up", "Copy ▴")
    } else {
        dragent_i18n::translate("viewer.markdown.copy-down", "Copy ▾")
    };
    let copy_button = header_button(
        &format!("{key}:copy-btn"),
        copy_label,
        copied_any,
        theme,
        style.body_font,
        move |event_ctx: &mut warpui_core::EventContext| {
            menu_click_cell.set(!menu_click_cell.get());
            event_ctx.notify();
        },
    );
    let mut outer = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(4.0)
        .with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_main_axis_size(MainAxisSize::Max)
                .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
                .with_child(copy_button)
                .finish(),
        );
    if menu_open {
        let menu = table_copy_menu(
            &key,
            &plain_rows,
            &copied_markdown,
            &copied_csv,
            &picture,
            &menu_cell,
            theme,
            style,
        );
        outer = outer.with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Start)
                .with_main_axis_size(MainAxisSize::Max)
                .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
                .with_child(menu)
                .finish(),
        );
    }
    outer = outer.with_child(table_el);

    (outer.finish(), consumed)
}

/// The open Copy menu: three rows, each copying its format and closing.
fn table_copy_menu(
    key: &str,
    plain_rows: &[Vec<String>],
    copied_markdown: &CopiedSource,
    copied_csv: &CopiedSource,
    picture: &crate::terminal::render::markdown_picture::PictureCopy,
    menu_cell: &std::rc::Rc<std::cell::Cell<bool>>,
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    let markdown_text = table_to_markdown(plain_rows);
    let csv_text = table_to_csv(plain_rows);
    let md_key = format!("{key}:copy-md");
    let csv_key = format!("{key}:copy-csv");
    let md_source = copied_markdown.clone();
    let csv_source = copied_csv.clone();
    let md_menu = menu_cell.clone();
    let csv_menu = menu_cell.clone();

    let markdown_button = header_button(
        &format!("{key}:copy-md-btn"),
        if copied_markdown.is_copied() {
            format!("{} ✓", dragent_i18n::translate("viewer.markdown.copy-as-markdown", "Copy as Markdown"))
        } else {
            dragent_i18n::translate("viewer.markdown.copy-as-markdown", "Copy as Markdown")
        },
        copied_markdown.is_copied(),
        theme,
        style.body_font,
        move |event_ctx: &mut warpui_core::EventContext| {
            md_source.copy(&md_key, &markdown_text, event_ctx);
            md_menu.set(false);
            event_ctx.notify();
        },
    );
    let csv_button = header_button(
        &format!("{key}:copy-csv-btn"),
        if copied_csv.is_copied() {
            format!("{} ✓", dragent_i18n::translate("viewer.markdown.copy-as-csv", "Copy as CSV"))
        } else {
            dragent_i18n::translate("viewer.markdown.copy-as-csv", "Copy as CSV")
        },
        copied_csv.is_copied(),
        theme,
        style.body_font,
        move |event_ctx: &mut warpui_core::EventContext| {
            csv_source.copy(&csv_key, &csv_text, event_ctx);
            csv_menu.set(false);
            event_ctx.notify();
        },
    );
    let pic_source = picture.clone();
    let pic_menu = menu_cell.clone();
    let picture_button = header_button(
        &format!("{key}:copy-pic-btn"),
        if picture.is_copied() {
            format!("{} ✓", dragent_i18n::translate("viewer.markdown.copy-as-picture", "Copy as picture"))
        } else {
            dragent_i18n::translate("viewer.markdown.copy-as-picture", "Copy as picture")
        },
        picture.is_copied(),
        theme,
        style.body_font,
        move |event_ctx: &mut warpui_core::EventContext| {
            pic_source.copy(event_ctx);
            pic_menu.set(false);
            event_ctx.notify();
        },
    );

    let menu = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(2.0)
        .with_child(markdown_button)
        .with_child(csv_button)
        .with_child(picture_button)
        .finish();
    ConstrainedBox::new(
        Container::new(menu)
            .with_padding_left(6.0)
            .with_padding_right(6.0)
            .with_padding_top(6.0)
            .with_padding_bottom(6.0)
            .with_background_color(theme.surface_1())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
            .finish(),
    )
    .with_width(190.0)
    .finish()
}

/// The widest a column may be and still count as a label column.
const LABEL_COLUMN_MAX: f32 = 240.0;

/// A cell's width counted in average characters: capitals and other broad
/// letters take more room than most.
pub(crate) fn cell_width_in_chars(text: &str) -> usize {
    let width: f32 = text
        .chars()
        .map(|c| match c {
            'm' | 'w' | '@' | '%' | '—' | 'A'..='H' | 'J'..='Z' => 1.35,
            '\u{1100}'..='\u{11ff}' | '\u{2e80}'..='\u{ffdc}' | '\u{1f000}'.. => 2.0,
            _ => 1.0,
        })
        .sum();
    width.ceil() as usize
}

/// Each column's fixed width when it's a short label column (its longest
/// cell fits on one line within [`LABEL_COLUMN_MAX`]), else None: it
/// shares the remaining width. At least one column always flexes, so the
/// table still fills its space.
pub(crate) fn label_widths(col_max_chars: &[usize], document: bool) -> Vec<Option<f32>> {
    // A little over the body's average glyph, so bold headers fit too.
    let char_width = crate::theme::scaled(if document { 8.2 } else { 9.0 });
    let padding = if document { 24.0 } else { 16.0 };
    let mut widths: Vec<Option<f32>> = col_max_chars
        .iter()
        .map(|&chars| {
            let width = chars.max(3) as f32 * char_width + padding;
            (width <= crate::theme::scaled(LABEL_COLUMN_MAX)).then_some(width)
        })
        .collect();
    if widths.iter().all(Option::is_some) {
        // All short: the last column takes up the slack.
        if let Some(last) = widths.last_mut() {
            *last = None;
        }
    }
    widths
}

pub(crate) fn table_column_weight(max_chars: usize, document: bool) -> f32 {
    let estimated_char_width = if document { 7.4 } else { 8.5 };
    let horizontal_padding = if document { 24.0 } else { 16.0 };
    let minimum = if document { 112.0 } else { 72.0 };
    // High enough that a prose column outweighs label columns by far: the
    // labels keep their natural width and the prose gets the rest.
    let maximum = if document { 900.0 } else { 900.0 };
    ((max_chars as f32) * crate::theme::scaled(estimated_char_width) + horizontal_padding)
        .clamp(minimum, maximum)
}

// ── Element builders ──────────────────────────────────────────────────────────

/// The code itself: highlighted text in its padded surface, no border.
/// `wrap` off gives one unwrapped line per code line (for sideways scroll).
pub(crate) fn code_block_body(
    code: &str,
    fence_tag: Option<&str>,
    language: Language,
    theme: Theme,
    style: MarkdownStyle,
    wrap: bool,
) -> Box<dyn Element> {
    // Colouring comes from the cache (content + language + theme) so a
    // finished block is not recoloured on every redraw.
    let cached_lines =
        crate::terminal::render::markdown_code::highlighted_code_lines(code, fence_tag, language, &theme);
    let code_size = crate::theme::scaled_mono(if style.document { 13.0 } else { 12.5 });
    let properties = Properties::default();
    let mut highlighted = Text::new("", style.code_font, code_size)
        .with_color(theme.main_text())
        .soft_wrap(wrap)
        .with_line_height_ratio(if style.document {
            style.line_height_ratio.max(1.45)
        } else {
            1.25
        });
    let mut lines = code.split('\n').peekable();
    let mut line_index = 0usize;
    while let Some(line) = lines.next() {
        let mut cursor = 0usize;
        if let Some(spans) = cached_lines.get(line_index) {
            for span in spans {
                if span.start > cursor {
                    highlighted.add_text_with_highlights(
                        &line[cursor..span.start],
                        theme.main_text(),
                        properties,
                    );
                }
                highlighted.add_text_with_highlights(
                    &line[span.start..span.end],
                    markdown_token_color(span.kind, &theme),
                    properties,
                );
                cursor = span.end;
            }
        }
        if cursor < line.len() {
            highlighted.add_text_with_highlights(&line[cursor..], theme.main_text(), properties);
        }
        if lines.peek().is_some() {
            highlighted.add_text_with_highlights("\n", theme.main_text(), properties);
        }
        line_index += 1;
    }
    Container::new(mark_found(highlighted).finish())
        .with_padding_left(if style.document { 16.0 } else { 12.0 })
        .with_padding_right(if style.document { 16.0 } else { 12.0 })
        .with_padding_top(if style.document { 13.0 } else { 8.0 })
        .with_padding_bottom(if style.document { 13.0 } else { 8.0 })
        .with_background_color(theme.surface_2())
        .finish()
}

/// A fenced block's info-string tag (` ```tsx title=x ` → `tsx`).
pub(crate) fn markdown_code_tag<'a>(kind: &'a CodeBlockKind<'_>) -> Option<&'a str> {
    let CodeBlockKind::Fenced(info) = kind else {
        return None;
    };
    info.split_whitespace().next().filter(|tag| !tag.is_empty())
}

pub(crate) fn markdown_code_language(kind: &CodeBlockKind<'_>) -> Language {
    let CodeBlockKind::Fenced(info) = kind else {
        return Language::PlainText;
    };
    let language = info.split_whitespace().next().unwrap_or_default();
    match language.to_ascii_lowercase().as_str() {
        "rs" | "rust" => Language::Rust,
        "ts" | "tsx" | "typescript" => Language::TypeScript,
        "js" | "jsx" | "javascript" => Language::JavaScript,
        "py" | "python" => Language::Python,
        "go" | "golang" => Language::Go,
        "json" | "jsonc" | "json5" => Language::Json,
        "html" | "htm" => Language::Html,
        "css" | "scss" | "sass" | "less" => Language::Css,
        "sh" | "bash" | "zsh" | "shell" => Language::Shell,
        "yaml" | "yml" => Language::Yaml,
        "toml" => Language::Toml,
        "md" | "markdown" => Language::Markdown,
        other => Language::from_path(Path::new(&format!("preview.{other}"))),
    }
}

fn markdown_token_color(kind: TokenKind, theme: &Theme) -> ColorU {
    theme.code_token_color(kind)
}

/// `text` with the style of each character; none when it is all plain.
pub(crate) fn styled_text(
    text: String,
    char_styles: &[CharStyle],
    font_size: f32,
    global_weight: Weight,
    color: ColorU,
    theme: Theme,
    style: MarkdownStyle,
) -> Text {
    // Direction comes from the first strong character; the platform shaper
    // orders the runs inside the text element itself.
    let rtl = crate::terminal::render::markdown_bidi::first_strong_is_rtl(&text);
    let base = Text::new(text, style.body_font, font_size)
        .with_color(color)
        .with_line_height_ratio(style.line_height_ratio)
        .with_style(Properties {
            weight: global_weight,
            style: Style::Normal,
        })
        .with_selectable(true);
    let base = if rtl {
        base.with_alignment(TextAlignment::Right)
    } else {
        base
    };
    if char_styles.is_empty() {
        return mark_found(base);
    }
    mark_found(base.with_highlights(char_styles_to_highlights(char_styles, global_weight, color, theme)))
}

fn char_styles_to_highlights(
    char_styles: &[CharStyle],
    weight: Weight,
    default_color: ColorU,
    theme: Theme,
) -> Vec<HighlightedRange> {
    let mut out: Vec<HighlightedRange> = Vec::new();

    let mut i = 0;
    while i < char_styles.len() {
        let style = char_styles[i];
        if style.is_default() {
            i += 1;
            continue;
        }
        let run_start = i;
        while i < char_styles.len() && char_styles[i] == style {
            i += 1;
        }
        let run_end = i;
        let indices: Vec<usize> = (run_start..run_end).collect();
        let highlight = make_highlight(style, weight, default_color, theme);
        out.push(HighlightedRange {
            highlight,
            highlight_indices: indices,
        });
    }

    out
}

fn make_highlight(
    style: CharStyle,
    weight: Weight,
    default_color: ColorU,
    theme: Theme,
) -> Highlight {
    let back = f32::from(style.held_back) / 255.0;
    let fade = |color: ColorU| ColorU {
        a: (f32::from(color.a) * (1.0 - back)) as u8,
        ..color
    };
    let color = if style.pull != 0 {
        match style.pull {
            crate::terminal::render::markdown_links::PULL_OPEN => theme.ui_green(),
            crate::terminal::render::markdown_links::PULL_DRAFT => theme.sub_text(),
            crate::terminal::render::markdown_links::PULL_CLOSED => theme.ui_red(),
            _ => theme.accent,
        }
    } else if style.file || style.position {
        crate::terminal::render::term_colors::file_color(&theme)
    } else if style.footnote || style.link {
        theme.link()
    } else {
        default_color
    };
    let mut look = TextStyle::new().with_foreground_color(fade(color));
    if style.selected {
        look = look.with_background_color(theme.link_surface());
    } else if style.code && !style.file && !style.position {
        look = look.with_background_color(fade(ColorU { a: 20, ..default_color }));
    }
    if style.hovered {
        look = look.with_underline_color(fade(color));
    }
    if style.strike {
        look = look.with_show_strikethrough(true);
    }
    Highlight::new()
        .with_properties(Properties {
            weight: if style.bold {
                Weight::Bold
            } else if style.footnote {
                Weight::Semibold
            } else if (style.file || style.position) && weight == Weight::Normal {
                Weight::Medium
            } else {
                weight
            },
            style: if style.italic { Style::Italic } else { Style::Normal },
        })
        .with_text_style(look)
}

#[cfg(test)]
mod table_tests {
    use super::*;
    use pulldown_cmark::{Options, Parser};

    fn rows_of(markdown: &str) -> Vec<TableRow> {
        let events: Vec<Event<'_>> = Parser::new_ext(markdown, Options::ENABLE_TABLES).collect();
        let start = events
            .iter()
            .position(|e| matches!(e, Event::Start(Tag::Table(_))))
            .unwrap()
            + 1;
        table_rows(&events, start).0
    }

    #[test]
    fn broad_letters_get_more_room() {
        assert_eq!(super::cell_width_in_chars("notes.rs"), 8);
        assert!(super::cell_width_in_chars("README.md") >= 11);
        assert_eq!(super::cell_width_in_chars("日本"), 4);
    }

    #[test]
    fn short_label_columns_keep_their_width_beside_prose() {
        // "Browser sign-in" beside two long prose columns.
        let widths = label_widths(&[15, 110, 120], true);
        assert!(
            widths[0].is_some_and(|w| w >= 15.0 * 7.4 + 24.0),
            "{widths:?}"
        );
        assert_eq!(widths[1], None);
        assert_eq!(widths[2], None);
        // All short: the last one still fills the row.
        let widths = label_widths(&[6, 5], false);
        assert!(widths[0].is_some());
        assert_eq!(widths[1], None);
    }

    #[test]
    fn the_header_row_is_kept() {
        let rows = rows_of("| Agent | Same? |\n|---|---|\n| OpenCode | Yes |\n| Claude | No |\n");
        assert_eq!(rows.len(), 3, "header + 2 rows");
        assert!(rows[0].0, "first row is the header");
        assert_eq!(rows[0].1[0].text, "Agent");
        assert_eq!(rows[1].1[0].text, "OpenCode");
        assert!(!rows[1].0);
    }
}
