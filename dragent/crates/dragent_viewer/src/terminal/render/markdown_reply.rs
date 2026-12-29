//! Shared pieces for reply-only Markdown features: parser options,
//! GitHub callouts, Insight blocks, task checkboxes, fold-out HTML and
//! footnotes. One renderer serves the quick chat, the agent chat and
//! document previews, so these live beside the block dispatch.

use pulldown_cmark::{BlockQuoteKind, Event, Options, Tag};
use warpui::color::ColorU;
use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded, Flex,
    MainAxisSize, ParentElement, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui_core::scene::{Border, CornerRadius, Radius};

use crate::icons::{render_icon, AppIcon};
use crate::terminal::render::markdown_blocks::MarkdownStyle;
use crate::terminal::render::markdown_state::{listed_elsewhere, reply_note_number};
use crate::theme::Theme;

/// The parser features replies use: tables, strikethrough, tick-box lists,
/// footnotes and GitHub alert callouts ([!NOTE] and friends).
pub(crate) fn markdown_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_MATH
        | Options::ENABLE_GFM
}

/// Whether a list item is a tick box, and whether it is ticked. The marker
/// is the item's first event, before its text.
pub(crate) fn item_task_marker(events: &[Event<'_>], start: usize, end: usize) -> Option<bool> {
    let window_end = end.min(start + 4);
    events[start..window_end]
        .iter()
        .find_map(|event| match event {
            Event::TaskListMarker(checked) => Some(*checked),
            _ => None,
        })
}

/// A read-only tick box: an outlined square, filled with a tick when done.
pub(crate) fn task_checkbox(checked: bool, theme: Theme, font: FamilyId) -> Box<dyn Element> {
    let fill = if checked {
        theme.accent_bg()
    } else {
        ColorU::new(0, 0, 0, 0)
    };
    let tick: Box<dyn Element> = if checked {
        Text::new("✓", font, 10.0)
            .with_color(theme.accent)
            .with_style(Properties {
                weight: Weight::Bold,
                ..Default::default()
            })
            .finish()
    } else {
        Empty::new().finish()
    };
    ConstrainedBox::new(
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_main_axis_alignment(warpui::elements::MainAxisAlignment::Center)
                .with_main_axis_size(MainAxisSize::Max)
                .with_child(tick)
                .finish(),
        )
        .with_background_color(fill)
        .with_border(Border::all(1.5).with_border_color(if checked {
            theme.accent
        } else {
            theme.sub_text()
        }))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.0)))
        .finish(),
    )
    .with_width(14.0)
    .with_height(14.0)
    .finish()
}

/// Index of the `End(BlockQuote)` matching the quote opened just before
/// `start` (nested quotes counted). `events.len()` when unclosed.
pub(crate) fn blockquote_end(events: &[Event<'_>], start: usize) -> usize {
    let mut depth = 1usize;
    for (offset, event) in events[start..].iter().enumerate() {
        match event {
            Event::Start(Tag::BlockQuote(_)) => depth += 1,
            Event::End(pulldown_cmark::TagEnd::BlockQuote(_)) => {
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

/// The hue of a GitHub callout kind.
pub(crate) fn alert_color(kind: BlockQuoteKind, theme: &Theme) -> ColorU {
    match kind {
        BlockQuoteKind::Note => theme.ansi_blue(),
        BlockQuoteKind::Tip => theme.ui_green(),
        // The purple ANSI slot: the theme's blue slot is its orange accent,
        // which would make Important identical to Note.
        BlockQuoteKind::Important => theme.ansi_normal[5],
        BlockQuoteKind::Warning => theme.ui_yellow(),
        BlockQuoteKind::Caution => theme.ui_red(),
    }
}

/// The title shown on a GitHub callout.
pub(crate) fn alert_title(kind: BlockQuoteKind) -> String {
    match kind {
        BlockQuoteKind::Note => dragent_i18n::translate("viewer.markdown.callout.note", "Note"),
        BlockQuoteKind::Tip => dragent_i18n::translate("viewer.markdown.callout.tip", "Tip"),
        BlockQuoteKind::Important => {
            dragent_i18n::translate("viewer.markdown.callout.important", "Important")
        }
        BlockQuoteKind::Warning => {
            dragent_i18n::translate("viewer.markdown.callout.warning", "Warning")
        }
        BlockQuoteKind::Caution => {
            dragent_i18n::translate("viewer.markdown.callout.caution", "Caution")
        }
    }
}

fn alert_icon(kind: BlockQuoteKind) -> AppIcon {
    match kind {
        BlockQuoteKind::Note => AppIcon::Info,
        BlockQuoteKind::Tip => AppIcon::Lightbulb,
        BlockQuoteKind::Important => AppIcon::MessageWarning,
        BlockQuoteKind::Warning => AppIcon::TriangleAlert,
        BlockQuoteKind::Caution => AppIcon::OctagonAlert,
    }
}

/// A coloured-edge callout: icon and title over the body.
fn callout_box(
    title: &str,
    icon: AppIcon,
    edge: ColorU,
    body: Box<dyn Element>,
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    let title_row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(7.0)
        .with_child(render_icon(icon, edge, 15.0))
        .with_child(
            Text::new(title.to_string(), style.body_font, style.body_size)
                .with_color(theme.main_text())
                .with_style(Properties {
                    weight: Weight::Semibold,
                    ..Default::default()
                })
                .finish(),
        )
        .finish();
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

/// A GitHub alert ([!NOTE] …) as a coloured callout.
pub(crate) fn render_alert_callout(
    kind: BlockQuoteKind,
    body: Box<dyn Element>,
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    callout_box(
        &alert_title(kind),
        alert_icon(kind),
        alert_color(kind, &theme),
        body,
        theme,
        style,
    )
}

/// An Insight block as a callout.
pub(crate) fn render_insight_callout(
    body: Box<dyn Element>,
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    callout_box(
        &dragent_i18n::translate("viewer.markdown.callout.insight", "Insight"),
        AppIcon::Star,
        theme.accent,
        body,
        theme,
        style,
    )
}

/// If `text` is an Insight block — a line starting with "★ Insight" and a
/// run of ─, ending with a rule line of ─ — the char range of its body.
///
/// Works on collected paragraph text, where soft breaks have already become
/// spaces, as well as on raw text with newlines.
pub(crate) fn insight_body_range(text: &str) -> Option<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    let is_sep = |c: char| c == ' ' || c == '\t' || c == '\n' || c == '\r';
    let mut i = 0;
    while i < chars.len() && is_sep(chars[i]) {
        i += 1;
    }
    if chars.get(i) != Some(&'★') {
        return None;
    }
    i += 1;
    while i < chars.len() && is_sep(chars[i]) {
        i += 1;
    }
    const MARK: &[char] = &['I', 'n', 's', 'i', 'g', 'h', 't'];
    if chars.get(i..i + MARK.len())? != MARK {
        return None;
    }
    i += MARK.len();
    while i < chars.len() && is_sep(chars[i]) {
        i += 1;
    }
    // The ─ run under the mark.
    let run_start = i;
    while i < chars.len() && (chars[i] == '─' || chars[i] == '-') {
        i += 1;
    }
    if i - run_start < 3 || !chars[run_start..i].iter().any(|&c| c == '─') {
        return None;
    }
    while i < chars.len() && is_sep(chars[i]) {
        i += 1;
    }
    let body_start = i;
    // Optional closing rule: a trailing ─ run on its own.
    let mut end = chars.len();
    while end > body_start && is_sep(chars[end - 1]) {
        end -= 1;
    }
    let mut rule_start = end;
    while rule_start > body_start && chars[rule_start - 1] == '─' {
        rule_start -= 1;
    }
    let body_end =
        if end - rule_start >= 3 && (rule_start == body_start || is_sep(chars[rule_start - 1])) {
            let mut trimmed = rule_start;
            while trimmed > body_start && is_sep(chars[trimmed - 1]) {
                trimmed -= 1;
            }
            trimmed
        } else {
            end
        };
    if chars[body_start..body_end].iter().all(|&c| is_sep(c)) {
        return None;
    }
    Some((body_start, body_end))
}

/// Whether an inline HTML tag is a line break (`<br>`, `<br/>`, `<br />`).
pub(crate) fn is_br_tag(tag: &str) -> bool {
    let tag = tag.trim().to_ascii_lowercase();
    let Some(inner) = tag.strip_prefix("<br") else {
        return false;
    };
    inner == ">" || inner == "/>" || inner == " />"
}

/// Splits footnote definitions out of the event stream so they can be
/// listed at the end. Returns the remaining events, the definitions in
/// display order as (number, label, event range) into the original stream,
/// and the label → number map (numbered by first reference, then any
/// unreferenced definitions in definition order).
pub(crate) fn separate_footnotes<'a>(
    events: &[Event<'a>],
) -> (
    Vec<Event<'a>>,
    Vec<(usize, String, std::ops::Range<usize>)>,
    std::collections::HashMap<String, usize>,
) {
    let mut filtered: Vec<Event<'a>> = Vec::with_capacity(events.len());
    let mut definitions: Vec<(String, std::ops::Range<usize>)> = Vec::new();
    let mut i = 0;
    while i < events.len() {
        if let Event::Start(Tag::FootnoteDefinition(label)) = &events[i] {
            let label = label.to_string();
            let inner_start = i + 1;
            let mut depth = 1usize;
            let mut j = inner_start;
            while j < events.len() {
                match &events[j] {
                    Event::Start(Tag::FootnoteDefinition(_)) => depth += 1,
                    Event::End(pulldown_cmark::TagEnd::FootnoteDefinition) => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            definitions.push((label, inner_start..j));
            i = (j + 1).min(events.len());
        } else {
            filtered.push(events[i].clone());
            i += 1;
        }
    }

    let mut numbers: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut next = 1usize;
    for event in &filtered {
        if let Event::FootnoteReference(label) = event {
            numbers.entry(label.to_string()).or_insert_with(|| {
                let n = next;
                next += 1;
                n
            });
        }
    }
    for (label, _) in &definitions {
        if !numbers.contains_key(label) {
            numbers.insert(label.clone(), next);
            next += 1;
        }
    }

    for (label, number) in &mut numbers {
        if let Some(in_reply) = reply_note_number(label) {
            *number = in_reply;
        }
    }

    let mut ordered: Vec<(usize, String, std::ops::Range<usize>)> = definitions
        .into_iter()
        .filter(|(label, _)| !listed_elsewhere(label))
        .map(|(label, range)| (numbers.get(&label).copied().unwrap_or(0), label, range))
        .filter(|(number, _, _)| *number > 0)
        .collect();
    ordered.sort_by_key(|(number, _, _)| *number);
    (filtered, ordered, numbers)
}

/// The notes at the end of a reply: each definition under its number.
/// Definition events are ranges into the original stream; their blocks are
/// drawn with the plain block renderer.
pub(crate) fn render_footnotes_section(
    events: &[Event<'_>],
    definitions: &[(usize, String, std::ops::Range<usize>)],
    theme: Theme,
    style: MarkdownStyle,
) -> Option<Box<dyn Element>> {
    if definitions.is_empty() {
        return None;
    }
    let _notes = crate::terminal::render::markdown_state::scope("notes");
    let body_style = MarkdownStyle {
        rules: false,
        ..style
    };
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(6.0);
    for (number, _label, range) in definitions {
        let mut body = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Min)
            .with_spacing(4.0);
        let mut cursor = range.start;
        while cursor < range.end {
            let (el, used) = crate::terminal::render::markdown_blocks::render_block_with_style(
                events, cursor, theme, body_style,
            );
            cursor += used.max(1);
            if let Some(el) = el {
                body = body.with_child(el);
            }
        }
        let row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_main_axis_size(MainAxisSize::Max)
            .with_spacing(8.0)
            .with_child(
                Text::new(format!("{number}."), style.body_font, style.body_size)
                    .with_color(theme.accent)
                    .with_style(Properties {
                        weight: Weight::Semibold,
                        ..Default::default()
                    })
                    .finish(),
            )
            .with_child(Expanded::new(1.0, body.finish()).finish())
            .finish();
        column = column.with_child(row);
    }
    // In a reply drawn block by block only the first note starts the list.
    if reply_note_number(&definitions[0].1).is_some_and(|number| number > 1) {
        return Some(column.finish());
    }
    Some(
        Container::new(column.finish())
            .with_padding_top(10.0)
            .with_border(Border::top(1.0).with_border_color(theme.outline()))
            .finish(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insight_range_finds_body_between_rules() {
        let text = "★ Insight ──────────\nThe logs point at the cache.\n────────────";
        let (start, end) = insight_body_range(text).expect("insight block");
        let body: String = text.chars().skip(start).take(end - start).collect();
        assert_eq!(body, "The logs point at the cache.");
    }

    #[test]
    fn insight_range_accepts_collected_text_with_spaces() {
        let text = "★ Insight ─── It passed on the retry. ───";
        let (start, end) = insight_body_range(text).expect("insight block");
        let body: String = text.chars().skip(start).take(end - start).collect();
        assert_eq!(body, "It passed on the retry.");
    }

    #[test]
    fn insight_range_rejects_plain_paragraphs() {
        assert!(insight_body_range("An ordinary paragraph about insights.").is_none());
        assert!(insight_body_range("★ Insight — an em dash, not the block").is_none());
        assert!(insight_body_range("★ Insight ───").is_none());
    }

    #[test]
    fn task_marker_is_the_items_first_event() {
        use pulldown_cmark::{Options, Parser};
        let events: Vec<Event<'_>> = Parser::new_ext(
            "- [x] done\n- [ ] open\n- plain\n",
            Options::ENABLE_TASKLISTS,
        )
        .collect();
        let first_item = events
            .iter()
            .position(|e| matches!(e, Event::Start(Tag::Item)))
            .unwrap();
        assert_eq!(
            item_task_marker(&events, first_item + 1, events.len()),
            Some(true)
        );
        let items: Vec<usize> = events
            .iter()
            .enumerate()
            .filter_map(|(index, e)| matches!(e, Event::Start(Tag::Item)).then_some(index))
            .collect();
        assert_eq!(
            item_task_marker(&events, items[1] + 1, events.len()),
            Some(false)
        );
        assert_eq!(item_task_marker(&events, items[2] + 1, events.len()), None);
    }

    #[test]
    fn footnote_definitions_are_separated_and_numbered_by_reference() {
        use pulldown_cmark::Parser;
        let events: Vec<Event<'_>> = Parser::new_ext(
            "B[^b] then A[^a].\n\n[^a]: first defined\n[^b]: second defined\n",
            markdown_options(),
        )
        .collect();
        let (filtered, definitions, numbers) = separate_footnotes(&events);
        assert_eq!(numbers.get("b"), Some(&1));
        assert_eq!(numbers.get("a"), Some(&2));
        assert_eq!(definitions.len(), 2);
        assert_eq!(definitions[0].0, 1);
        assert_eq!(definitions[0].1, "b");
        // Definitions are gone from the main stream; references remain.
        assert!(filtered
            .iter()
            .all(|e| !matches!(e, Event::Start(Tag::FootnoteDefinition(_)))));
        assert!(filtered
            .iter()
            .any(|e| matches!(e, Event::FootnoteReference(_))));
    }

    #[test]
    fn a_block_of_a_reply_uses_the_replys_numbers_and_lists_only_its_own_notes() {
        use crate::terminal::render::markdown_state::reply_notes;
        use pulldown_cmark::Parser;
        let read = |text: &str| {
            let events: Vec<Event<'_>> = Parser::new_ext(text, markdown_options()).collect();
            let (_, listed, numbers) = separate_footnotes(&events);
            (listed.into_iter().map(|(number, ..)| number).collect::<Vec<_>>(), numbers["b"])
        };
        let elsewhere = "[^b]: The note.\n";
        let block = format!("{elsewhere}\nSee[^b].");
        {
            let _reply = reply_notes(&[("b".to_string(), 2)].into(), elsewhere);
            assert_eq!(read(&block), (vec![], 2));
        }
        {
            let _reply = reply_notes(&[("b".to_string(), 2)].into(), "");
            assert_eq!(read(elsewhere), (vec![2], 2));
        }
        assert_eq!(read(&block), (vec![1], 1));
    }

    #[test]
    fn br_tags_are_recognised() {
        assert!(is_br_tag("<br>"));
        assert!(is_br_tag("<br/>"));
        assert!(is_br_tag("<BR />"));
        assert!(!is_br_tag("<b>"));
        assert!(!is_br_tag("<brx>"));
    }
}
