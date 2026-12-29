//! Web searches and pages read.

use warpui::elements::{CrossAxisAlignment, Element, Flex, ParentElement, Shrinkable};

use crate::chat::actions::ChatAction;
use crate::chat::detail_view;
use crate::chat::step_detail::WebSearch;
use crate::chat::view::{clickable, ink, line_text, text, ChatView, Extras};
use crate::icons::{render_icon, AppIcon};

/// `text`, cut to `max` characters.
fn short(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max).collect();
    out.push('…');
    out
}

fn short_url(url: &str) -> String {
    let url = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url);
    url.trim_end_matches('/').to_string()
}

/// The site a link belongs to: "docs.example.com".
fn site(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.strip_prefix("www.").unwrap_or(host).to_string()
}

/// A search's hits as rows, each opening its link.
pub(crate) fn search(
    search: &WebSearch,
    key: &str,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let theme = view.theme;
    let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    if !search.query.is_empty() {
        column.add_child(text(&search.query, view.ui, 12.5, ink(&theme, 0.6)));
    }
    for (index, hit) in search.hits.iter().enumerate() {
        let site = site(&hit.url);
        let title = if hit.title.trim().is_empty() {
            site.clone()
        } else {
            hit.title.clone()
        };
        let words = Flex::column()
            .with_child(line_text(title, view.ui, 12.5, theme.link()))
            .with_child(line_text(site, view.ui, 11.0, ink(&theme, 0.4)))
            .finish();
        let row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(render_icon(AppIcon::Globe, ink(&theme, 0.5), 13.0))
            .with_child(Shrinkable::new(1.0, words).finish())
            .finish();
        column.add_child(clickable(
            &format!("{key}:hit{index}"),
            row,
            ChatAction::OpenLink(hit.url.clone()),
            view,
            &extras.emit,
        ));
    }
    if !search.answer.is_empty() {
        column.add_child(text(
            short(&search.answer, 8_000),
            view.ui,
            12.5,
            theme.sub_text(),
        ));
    }
    detail_view::column(vec![column.finish()])
}

/// A page read: its address and what the agent made of it.
pub(crate) fn page(
    url: &str,
    answer: &str,
    key: &str,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let theme = view.theme;
    let head = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.0)
        .with_child(render_icon(AppIcon::Globe, ink(&theme, 0.5), 13.0))
        .with_child(
            Shrinkable::new(1.0, line_text(short_url(url), view.ui, 12.5, theme.link())).finish(),
        )
        .finish();
    let head = clickable(
        &format!("{key}:open"),
        head,
        ChatAction::OpenLink(url.to_string()),
        view,
        &extras.emit,
    );
    let mut parts = vec![head];
    if !answer.trim().is_empty() {
        parts.push(text(
            short(answer.trim(), 8_000),
            view.ui,
            12.5,
            theme.sub_text(),
        ));
    }
    detail_view::column(parts)
}
