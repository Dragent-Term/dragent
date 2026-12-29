//! The flat panels: figures, a table, list and steps, a callout, a
//! comparison, choice buttons and tabs. Charts and the calculator have
//! their own files; the shell and entry point live in `mod.rs`.

use warpui::color::ColorU;
use warpui::elements::{
    ClippedScrollable, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded,
    Flex, Hoverable, MainAxisSize, ParentElement, ScrollbarWidth, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::spec::{
    Align as ColAlign, Choice, CompareOption, Figure, Item, Status, Tab, TabBody, Tone,
};
use crate::icons::{render_icon, AppIcon};
use crate::terminal::render::markdown_blocks::MarkdownStyle;
use crate::terminal::render::markdown_state::{mouse_handle, scroll_handle, toggle_cell};
use warpui_core::text_layout::TextAlignment;

use crate::terminal::render::markdown_tables::{label_widths, styled_text, table_column_weight};
use crate::theme::Theme;

// ── Figures ───────────────────────────────────────────────────────────────────

fn figures_row(
    figures: &[Figure],
    value_size: f32,
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    let mut row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_main_axis_size(MainAxisSize::Max)
        .with_spacing(14.0);
    for figure in figures {
        let mut block = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_main_axis_size(MainAxisSize::Min)
            .with_spacing(2.0)
            .with_child(super::inline_el(
                &figure.value,
                value_size,
                Weight::Bold,
                theme.main_text(),
                theme,
                style,
            ))
            .with_child(super::inline_el(
                &figure.label,
                crate::theme::type_scale::small(),
                Weight::Normal,
                theme.sub_text(),
                theme,
                style,
            ));
        if let Some(change) = &figure.change {
            let arrow = match figure.up {
                Some(true) => "▲ ",
                Some(false) => "▼ ",
                None => "",
            };
            let color = match figure.good {
                Some(true) => theme.ui_green(),
                Some(false) => theme.ui_red(),
                None => theme.sub_text(),
            };
            block = block.with_child(super::inline_el(
                &format!("{arrow}{change}"),
                crate::theme::type_scale::small(),
                Weight::Semibold,
                color,
                theme,
                style,
            ));
        }
        if let Some(note) = &figure.note {
            block = block.with_child(super::inline_el(
                note,
                crate::theme::type_scale::caption(),
                Weight::Normal,
                theme.disabled_text(),
                theme,
                style,
            ));
        }
        row = row.with_child(Expanded::new(1.0, block.finish()).finish());
    }
    row.finish()
}

pub(crate) fn render_figures(
    title: Option<&str>,
    figures: &[Figure],
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    // Big numbers at full width; one step down when the reply is narrow,
    // so a figure like 12,480 stays on one line beside its neighbours.
    let body = warpui::elements::SizeConstraintSwitch::new(
        figures_row(figures, crate::theme::type_scale::hero(), theme, style),
        [(
            warpui::elements::SizeConstraintCondition::WidthLessThan(560.0),
            figures_row(figures, crate::theme::type_scale::title(), theme, style),
        )],
    )
    .finish();
    super::card_shell(title, body, theme, style)
}

// ── Table ─────────────────────────────────────────────────────────────────────

fn table_body(
    columns: &[super::spec::Column],
    rows: &[Vec<String>],
    use_fixed: bool,
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    let mut col_max: Vec<usize> = columns.iter().map(|c| c.title.chars().count()).collect();
    for row in rows {
        for (index, cell) in row.iter().enumerate() {
            if index < col_max.len() {
                col_max[index] = col_max[index].max(cell.chars().count());
            }
        }
    }
    let weights: Vec<f32> = col_max
        .iter()
        .map(|&chars| table_column_weight(chars, style.document))
        .collect();
    let fixed = if use_fixed {
        label_widths(&col_max, style.document)
    } else {
        vec![None; columns.len()]
    };

    let read_row = |cells: &[String], header: bool| -> Box<dyn Element> {
        let weight = if header { Weight::Bold } else { Weight::Normal };
        let color = if header {
            theme.main_text()
        } else {
            theme.sub_text()
        };
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Max)
            .with_spacing(0.0);
        for (index, cell) in cells.iter().enumerate() {
            let inline = super::inline_of(cell);
            let alignment = match columns.get(index).map(|c| c.align) {
                Some(ColAlign::Right) => TextAlignment::Right,
                Some(ColAlign::Center) => TextAlignment::Center,
                _ => TextAlignment::Left,
            };
            // Drawn directly rather than through Inline::draw so the
            // column's alignment reaches the text; link clicks in cells
            // are the one thing given up for it.
            let text_el = styled_text(
                inline.text,
                &inline.styles,
                style.body_size,
                weight,
                color,
                theme,
                style,
            )
            .with_alignment(alignment)
            .finish();
            let cell_el = Container::new(text_el)
                .with_padding_left(if style.document { 12.0 } else { 8.0 })
                .with_padding_right(if style.document { 12.0 } else { 8.0 })
                .with_padding_top(if style.document { 8.0 } else { 5.0 })
                .with_padding_bottom(if style.document { 8.0 } else { 5.0 })
                .finish();
            row = match fixed.get(index).copied().flatten() {
                Some(width) => {
                    row.with_child(ConstrainedBox::new(cell_el).with_width(width).finish())
                }
                None => row.with_child(Box::new(Expanded::new(
                    weights.get(index).copied().unwrap_or(96.0),
                    cell_el,
                ))),
            };
        }
        row.finish()
    };

    let mut all_rows: Vec<(bool, Vec<String>)> = Vec::with_capacity(rows.len() + 1);
    all_rows.push((true, columns.iter().map(|c| c.title.clone()).collect()));
    for row in rows {
        all_rows.push((false, row.clone()));
    }

    let row_count = all_rows.len();
    let mut body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(0.0);
    for (index, (header, cells)) in all_rows.into_iter().enumerate() {
        let mut cell_container = Container::new(read_row(&cells, header));
        if header {
            cell_container = cell_container.with_background_color(theme.surface_2());
        }
        if index + 1 < row_count {
            cell_container =
                cell_container.with_border(Border::bottom(1.0).with_border_color(theme.outline()));
        }
        body = body.with_child(cell_container.finish());
    }

    Container::new(body.finish())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(if style.document {
            7.0
        } else {
            4.0
        })))
        .finish()
}

/// A table with the Markdown table's column sizing and chrome, drawn from
/// the block's own cells so each column keeps its alignment. Narrow
/// replies share the width by weight instead of overflowing.
pub(crate) fn render_table_card(
    title: Option<&str>,
    columns: &[super::spec::Column],
    rows: &[Vec<String>],
    key: &str,
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    let _ = key;
    let body = warpui::elements::SizeConstraintSwitch::new(
        table_body(columns, rows, true, theme, style),
        [(
            warpui::elements::SizeConstraintCondition::WidthLessThan(560.0),
            table_body(columns, rows, false, theme, style),
        )],
    )
    .finish();
    super::card_shell(title, body, theme, style)
}

// ── List and steps ────────────────────────────────────────────────────────────

fn status_marker(status: Status, theme: Theme, font: warpui::fonts::FamilyId) -> Box<dyn Element> {
    match status {
        Status::Done => render_icon(AppIcon::CircleCheck, theme.ui_green(), 15.0),
        Status::Doing => render_icon(AppIcon::Clock, theme.accent, 15.0),
        Status::Failed => render_icon(AppIcon::CircleX, theme.ui_red(), 15.0),
        Status::Todo => Text::new("○", font, crate::theme::type_scale::body())
            .with_color(theme.disabled_text())
            .finish(),
    }
}

pub(crate) fn render_items(
    steps: bool,
    title: Option<&str>,
    items: &[Item],
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(if steps { 0.0 } else { 7.0 });
    let count = items.len();
    for (index, item) in items.iter().enumerate() {
        let mut text = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_main_axis_size(MainAxisSize::Min)
            .with_spacing(1.0);
        if !item.title.is_empty() {
            text = text.with_child(super::inline_el(
                &item.title,
                style.body_size,
                Weight::Semibold,
                theme.main_text(),
                theme,
                style,
            ));
        }
        if !item.text.is_empty() {
            text = text.with_child(super::inline_el(
                &item.text,
                style.body_size,
                Weight::Normal,
                theme.sub_text(),
                theme,
                style,
            ));
        }
        let text_el = text.finish();
        let row = if steps {
            // Status icon in its own column, steps spaced apart below.
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Start)
                .with_main_axis_size(MainAxisSize::Max)
                .with_spacing(9.0)
                .with_child(
                    ConstrainedBox::new(status_marker(item.status, theme, style.body_font))
                        .with_width(18.0)
                        .finish(),
                )
                .with_child(Expanded::new(1.0, text_el).finish())
                .finish()
        } else {
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Start)
                .with_main_axis_size(MainAxisSize::Max)
                .with_spacing(8.0)
                .with_child(
                    ConstrainedBox::new(status_marker(item.status, theme, style.body_font))
                        .with_width(18.0)
                        .finish(),
                )
                .with_child(Expanded::new(1.0, text_el).finish())
                .finish()
        };
        let mut row_container = Container::new(row);
        if steps && index + 1 < count {
            row_container = row_container.with_padding_bottom(10.0);
        }
        column = column.with_child(row_container.finish());
    }
    super::card_shell(title, column.finish(), theme, style)
}

// ── Callout ───────────────────────────────────────────────────────────────────

pub(crate) fn render_callout(
    tone: Tone,
    title: Option<&str>,
    text: &str,
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    use crate::terminal::render::markdown_reply::{alert_color, alert_title};
    use pulldown_cmark::BlockQuoteKind;

    let (kind, icon) = match tone {
        Tone::Note => (BlockQuoteKind::Note, AppIcon::Info),
        Tone::Tip => (BlockQuoteKind::Tip, AppIcon::Lightbulb),
        Tone::Warning => (BlockQuoteKind::Warning, AppIcon::TriangleAlert),
        Tone::Danger => (BlockQuoteKind::Caution, AppIcon::OctagonAlert),
    };
    let edge = alert_color(kind, &theme);
    let heading: Box<dyn Element> = match title {
        Some(title) => super::inline_el(
            title,
            style.body_size,
            Weight::Semibold,
            theme.main_text(),
            theme,
            style,
        ),
        None => Text::new(alert_title(kind), style.body_font, style.body_size)
            .with_color(theme.main_text())
            .with_style(Properties {
                weight: Weight::Semibold,
                ..Default::default()
            })
            .finish(),
    };
    let title_row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(7.0)
        .with_child(render_icon(icon, edge, 15.0))
        .with_child(heading)
        .finish();
    let body = super::markdown_body(text, theme, style);
    let column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(5.0)
        .with_child(title_row)
        .with_child(body)
        .finish();
    Container::new(column)
        .with_padding_left(if style.document { 14.0 } else { 12.0 })
        .with_padding_right(if style.document { 12.0 } else { 10.0 })
        .with_padding_top(9.0)
        .with_padding_bottom(9.0)
        .with_background_color(theme.fg_overlay_1())
        .with_border(Border::left(3.0).with_border_color(edge))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
        .finish()
}

// ── Compare ───────────────────────────────────────────────────────────────────

fn point_row(text: &str, good: bool, theme: Theme, style: MarkdownStyle) -> Box<dyn Element> {
    let (icon, color) = if good {
        (AppIcon::Check, theme.ui_green())
    } else {
        (AppIcon::XClose, theme.ui_red())
    };
    Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(7.0)
        .with_child(
            ConstrainedBox::new(render_icon(icon, color, 13.0))
                .with_width(15.0)
                .finish(),
        )
        .with_child(
            Expanded::new(
                1.0,
                super::inline_el(
                    text,
                    crate::theme::type_scale::small(),
                    Weight::Normal,
                    theme.main_text(),
                    theme,
                    style,
                ),
            )
            .finish(),
        )
        .finish()
}

fn compare_option(option: &CompareOption, theme: Theme, style: MarkdownStyle) -> Box<dyn Element> {
    let mut top = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(super::inline_el(
            &option.name,
            crate::theme::type_scale::large(),
            Weight::Semibold,
            theme.main_text(),
            theme,
            style,
        ));
    if option.recommended {
        let badge = Container::new(
            Text::new(
                dragent_i18n::translate("viewer.cards.recommended", "Recommended"),
                style.body_font,
                crate::theme::type_scale::tiny(),
            )
            .with_color(theme.accent)
            .with_style(Properties {
                weight: Weight::Semibold,
                ..Default::default()
            })
            .finish(),
        )
        .with_padding_left(7.0)
        .with_padding_right(7.0)
        .with_padding_top(2.0)
        .with_padding_bottom(2.0)
        .with_background_color(theme.accent_bg())
        .with_border(Border::all(1.0).with_border_color(theme.accent))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
        .finish();
        top = top.with_child(badge);
    }
    let mut block = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(5.0)
        .with_child(top.finish());
    for point in &option.points_for {
        block = block.with_child(point_row(point, true, theme, style));
    }
    for point in &option.points_against {
        block = block.with_child(point_row(point, false, theme, style));
    }
    Container::new(block.finish())
        .with_padding_left(11.0)
        .with_padding_right(11.0)
        .with_padding_top(10.0)
        .with_padding_bottom(10.0)
        .with_background_color(if option.recommended {
            theme.accent_bg()
        } else {
            ColorU::new(0, 0, 0, 0)
        })
        .with_border(
            Border::all(if option.recommended { 1.5 } else { 1.0 }).with_border_color(
                if option.recommended {
                    theme.accent
                } else {
                    theme.outline()
                },
            ),
        )
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
        .finish()
}

pub(crate) fn render_compare(
    title: Option<&str>,
    options: &[CompareOption],
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    let mut wide = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Max)
        .with_spacing(10.0);
    for option in options {
        wide = wide.with_child(Expanded::new(1.0, compare_option(option, theme, style)).finish());
    }
    let mut narrow = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(8.0);
    for option in options {
        narrow = narrow.with_child(compare_option(option, theme, style));
    }
    let body = warpui::elements::SizeConstraintSwitch::new(
        wide.finish(),
        [(
            warpui::elements::SizeConstraintCondition::WidthLessThan(560.0),
            narrow.finish(),
        )],
    )
    .finish();
    super::card_shell(title, body, theme, style)
}

// ── Choices ───────────────────────────────────────────────────────────────────

fn choice_button(
    choice: &Choice,
    index: usize,
    key: &str,
    handler: Option<super::ChoiceHandler>,
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    let label_text = choice.label.clone();
    let build = move |hovered: bool| -> Box<dyn Element> {
        let label = super::inline_el(
            &label_text,
            crate::theme::type_scale::body(),
            Weight::Normal,
            theme.main_text(),
            theme,
            style,
        );
        Container::new(label)
            .with_padding_left(12.0)
            .with_padding_right(12.0)
            .with_padding_top(6.0)
            .with_padding_bottom(6.0)
            .with_background_color(if hovered {
                theme.accent_bg()
            } else {
                theme.surface_2()
            })
            .with_border(Border::all(1.0).with_border_color(if hovered {
                theme.accent
            } else {
                theme.outline()
            }))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(14.0)))
            .finish()
    };
    let Some(handler) = handler else {
        return build(false);
    };
    let sends = choice.sends.clone();
    Hoverable::new(
        mouse_handle(&format!("{key}:choice:{index}")),
        move |state| build(state.is_hovered()),
    )
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _, _| {
        handler(&sends, event_ctx);
    })
    .finish()
}

pub(crate) fn render_choices(
    question: &str,
    options: &[Choice],
    key: &str,
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    let handler = super::current_choices_handler();
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(9.0)
        .with_child(super::inline_el(
            question,
            crate::theme::type_scale::large(),
            Weight::Semibold,
            theme.main_text(),
            theme,
            style,
        ));
    let per_row = if options.len() <= 3 {
        options.len().max(1)
    } else {
        2
    };
    for chunk_start in (0..options.len()).step_by(per_row) {
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0);
        for (offset, choice) in options[chunk_start..(chunk_start + per_row).min(options.len())]
            .iter()
            .enumerate()
        {
            row = row.with_child(choice_button(
                choice,
                chunk_start + offset,
                key,
                handler.clone(),
                theme,
                style,
            ));
        }
        column = column.with_child(row.finish());
    }
    super::card_shell(None, column.finish(), theme, style)
}

// ── Tabs ──────────────────────────────────────────────────────────────────────

pub(crate) fn render_tabs(
    title: Option<&str>,
    tabs: &[Tab],
    key: &str,
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    let cells: Vec<_> = tabs
        .iter()
        .enumerate()
        .map(|(index, _)| toggle_cell(&format!("{key}:tab:{index}"), index == 0))
        .collect();
    let selected = cells
        .iter()
        .position(|cell| cell.get())
        .unwrap_or(0)
        .min(tabs.len().saturating_sub(1));

    let mut bar = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(4.0);
    for (index, tab) in tabs.iter().enumerate() {
        let active = index == selected;
        let label_text = tab.label.clone();
        let mine = cells[index].clone();
        let all = cells.clone();
        let hoverable = Hoverable::new(mouse_handle(&format!("{key}:tab:{index}")), move |_| {
            let label = super::inline_el(
                &label_text,
                crate::theme::type_scale::small(),
                if active {
                    Weight::Semibold
                } else {
                    Weight::Normal
                },
                if active {
                    theme.main_text()
                } else {
                    theme.sub_text()
                },
                theme,
                style,
            );
            Container::new(label)
                .with_padding_left(9.0)
                .with_padding_right(9.0)
                .with_padding_top(5.0)
                .with_padding_bottom(5.0)
                .with_background_color(if active {
                    theme.fg_overlay_1()
                } else {
                    ColorU::new(0, 0, 0, 0)
                })
                .with_border(Border::bottom(2.0).with_border_color(if active {
                    theme.accent
                } else {
                    ColorU::new(0, 0, 0, 0)
                }))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
                .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event_ctx, _, _| {
            for cell in &all {
                cell.set(false);
            }
            mine.set(true);
            event_ctx.notify();
        })
        .finish();
        bar = bar.with_child(hoverable);
    }
    let transparent = ColorU::new(0, 0, 0, 0);
    let bar_el: Box<dyn Element> = ClippedScrollable::horizontal(
        scroll_handle(&format!("{key}:tabs-scroll")),
        bar.finish(),
        ScrollbarWidth::Auto,
        transparent.into(),
        transparent.into(),
        transparent.into(),
    )
    .finish();

    let body: Box<dyn Element> = match tabs.get(selected) {
        Some(tab) => match &tab.body {
            TabBody::Markdown(text) => super::markdown_body(text, theme, style),
            TabBody::Card(card) => {
                super::render_card_dispatch(card, &format!("{key}:tab:{selected}"), theme, style)
            }
        },
        None => Empty::new().finish(),
    };

    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(8.0)
        .with_child(bar_el)
        .with_child(body);
    let _ = &mut column;
    super::card_shell(title, column.finish(), theme, style)
}
