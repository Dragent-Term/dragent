//! A file the agent read, and what a search found.

use std::path::Path;

use warpui::elements::{
    Container, CrossAxisAlignment, Element, Expanded, Flex, ParentElement, Shrinkable,
};
use warpui::fonts::Weight;
use warpui_core::scene::{Border, CornerRadius, Radius};

use crate::chat::actions::ChatAction;
use crate::chat::detail_view;
use crate::chat::step_detail::{ReadLines, SearchFile};
use crate::chat::view::{clickable, ink, line_text, text, ChatView, Extras};
use crate::icons::{render_icon, AppIcon};
use crate::theme::type_scale;

/// Lines of a read file shown before "Show all".
const READ_LINES: usize = 20;
/// Search matches shown before "Show all".
const MATCHES: usize = 24;

fn base_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn boxed(child: Box<dyn Element>, view: &ChatView<'_>) -> Box<dyn Element> {
    Container::new(child)
        .with_horizontal_padding(10.0)
        .with_vertical_padding(6.0)
        .with_border(Border::all(1.0).with_border_color(view.theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
        .finish()
}

/// A file's lines, numbered and coloured by its language.
pub(crate) fn read(
    path: &str,
    read: &ReadLines,
    key: &str,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let theme = view.theme;
    let all = view.open.contains(key);
    let shown = read.lines.len().min(if all {
        detail_view::ALL_LINES
    } else {
        READ_LINES
    });
    let language = dragent_editor::Language::from_path(Path::new(path));
    let size = type_scale::small();
    let width = read
        .lines
        .iter()
        .filter_map(|line| line.number)
        .max()
        .map_or(0, |n| n.to_string().len());
    let head = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.0)
        .with_child(render_icon(AppIcon::File, ink(&theme, 0.5), 12.0))
        .with_child(line_text(base_name(path), view.ui, 12.5, theme.link()))
        .finish();
    let head = clickable(
        &format!("{key}:open"),
        head,
        ChatAction::OpenFileAt {
            path: path.into(),
            line: Some(read.first),
        },
        view,
        &extras.emit,
    );
    let mut body = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    for line in &read.lines[..shown] {
        match line.number {
            Some(number) => {
                let code = crate::workspace::highlighted_source(
                    &line.text,
                    language,
                    &theme,
                    view.mono,
                    size,
                    Weight::Normal,
                    false,
                )
                .finish();
                body.add_child(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Start)
                        .with_child(line_text(
                            format!("{number:>width$} "),
                            view.mono,
                            size,
                            ink(&theme, 0.35),
                        ))
                        .with_child(Expanded::new(1.0, code).finish())
                        .finish(),
                );
            }
            None => body.add_child(text(&line.text, view.mono, 11.0, ink(&theme, 0.4))),
        }
    }
    let hidden = read.lines.len() - shown;
    let mut parts = vec![head, body.finish()];
    parts.extend(detail_view::more(key, all, hidden, "line", view, extras));
    boxed(detail_view::column(parts), view)
}

/// `source` with each place `query` appears marked.
fn marked(query: Option<&str>, source: &str, view: &ChatView<'_>) -> Box<dyn Element> {
    let color = ink(&view.theme, 0.62);
    let Some(query) = query.filter(|query| !query.is_empty()) else {
        return text(source, view.mono, 12.0, color);
    };
    let hay = source.to_lowercase();
    let needle = query.to_lowercase();
    let mut paint = Vec::new();
    let mut from = 0;
    while let Some(at) = hay[from..].find(&needle) {
        let start = from + at;
        let end = start + needle.len();
        if source.is_char_boundary(start) && source.is_char_boundary(end) {
            paint.push((start..end, view.theme.ui_yellow(), true));
        }
        from = end.max(start + 1);
    }
    crate::terminal::render::term_colors::painted_text(
        source.to_string(),
        &paint,
        view.mono,
        type_scale::small(),
        color,
    )
    .finish()
}

/// Matches grouped by file, a line opening the file where it matched.
pub(crate) fn search(
    query: Option<&str>,
    files: &[SearchFile],
    key: &str,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let theme = view.theme;
    let all = view.open.contains(key);
    let total: usize = files.iter().map(|file| file.matches.len()).sum();
    let limit = if all { detail_view::ALL_LINES } else { MATCHES };
    let mut drawn = 0;
    let mut body = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    for file in files {
        let count = file.matches.len();
        let header = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(render_icon(AppIcon::File, ink(&theme, 0.45), 12.0))
            .with_child(
                Shrinkable::new(
                    1.0,
                    line_text(base_name(&file.path), view.ui, 12.0, theme.main_text()),
                )
                .finish(),
            )
            .with_child(line_text(
                count.to_string(),
                view.mono,
                11.0,
                ink(&theme, 0.4),
            ));
        body.add_child(clickable(
            &format!("{key}:{}", file.path),
            header.finish(),
            ChatAction::OpenFileAt {
                path: file.path.clone().into(),
                line: file.matches.first().map(|hit| hit.line),
            },
            view,
            &extras.emit,
        ));
        for hit in &file.matches {
            if drawn >= limit {
                break;
            }
            drawn += 1;
            let row = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Start)
                .with_spacing(8.0)
                .with_child(line_text(
                    format!("{:>5}", hit.line),
                    view.mono,
                    11.0,
                    ink(&theme, 0.35),
                ))
                .with_child(Expanded::new(1.0, marked(query, &hit.text, view)).finish());
            body.add_child(clickable(
                &format!("{key}:{}:{}", file.path, hit.line),
                row.finish(),
                ChatAction::OpenFileAt {
                    path: file.path.clone().into(),
                    line: Some(hit.line),
                },
                view,
                &extras.emit,
            ));
        }
        if drawn >= limit && !all {
            break;
        }
    }
    let mut parts = vec![body.finish()];
    parts.extend(detail_view::more(
        key,
        all,
        total.saturating_sub(drawn),
        "line",
        view,
        extras,
    ));
    Container::new(detail_view::column(parts))
        .with_padding_left(10.0)
        .finish()
}

/// Files a search or listing named, each opening it.
pub(crate) fn paths(
    files: &[String],
    key: &str,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let theme = view.theme;
    let all = view.open.contains(key);
    let shown = files.len().min(if all {
        detail_view::ALL_LINES
    } else {
        READ_LINES
    });
    let mut body = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    for (index, path) in files[..shown].iter().enumerate() {
        let row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(render_icon(AppIcon::File, ink(&theme, 0.45), 12.0))
            .with_child(
                Shrinkable::new(
                    1.0,
                    line_text(base_name(path), view.ui, 12.0, theme.main_text()),
                )
                .finish(),
            )
            .with_child(
                Shrinkable::new(
                    1.0,
                    line_text(path.clone(), view.mono, 11.0, ink(&theme, 0.4)),
                )
                .finish(),
            );
        body.add_child(clickable(
            &format!("{key}:p{index}"),
            row.finish(),
            ChatAction::OpenFileAt {
                path: path.clone().into(),
                line: None,
            },
            view,
            &extras.emit,
        ));
    }
    let mut parts = vec![body.finish()];
    parts.extend(detail_view::more(
        key,
        all,
        files.len() - shown,
        "line",
        view,
        extras,
    ));
    Container::new(detail_view::column(parts))
        .with_padding_left(10.0)
        .finish()
}
