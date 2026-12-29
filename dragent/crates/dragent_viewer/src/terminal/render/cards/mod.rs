//! Ready-made blocks an agent can put in a reply: a fenced code block
//! whose language is `dragent` and whose body is JSON with a `"type"`.
//! [`GUIDE`] is the text to give an agent; every example in it is tested
//! to parse. A block that is malformed shows its source with one short
//! line naming the problem; one still arriving shows a placeholder.

pub(crate) mod calculator;
pub(crate) mod chart;
pub(crate) mod panels;
pub(crate) mod spec;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag};
use warpui::color::ColorU;
use warpui::elements::{
    Align, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded, Flex,
    MainAxisSize, ParentElement, Text,
};
use warpui::fonts::Weight;
use warpui_core::scene::{Border, CornerRadius, Radius};

use crate::terminal::render::markdown_blocks::{render_markdown_with_style, MarkdownStyle};
use crate::terminal::render::markdown_inline::{collect_inline, is_end_paragraph};
use crate::terminal::render::markdown_links::Inline;
use crate::terminal::render::markdown_reply::markdown_options;
use crate::terminal::render::markdown_tables::{code_block_body, markdown_code_tag};
use crate::theme::Theme;

/// What to tell an agent about these blocks. Every JSON example below is
/// parsed by a test, so the guide cannot drift from the parser.
pub const GUIDE: &str = "\
Dragent blocks: use only when plain Markdown is not enough. Put JSON in a fenced block whose language is dragent. Texts may use Markdown inline. Keep numbers and lists short; a broken block is shown as code with the problem named.

figures - a row of big numbers with labels, optional change with direction up|down, good true|false, and note:
{\"type\":\"figures\",\"title\":\"Week\",\"figures\":[{\"value\":\"42\",\"label\":\"tests passed\",\"change\":\"+3\",\"direction\":\"up\",\"good\":true,\"note\":\"since Monday\"}]}

bar - grouped bars; categories or x; named series of values (number or null); unit optional:
{\"type\":\"bar\",\"title\":\"Sales\",\"unit\":\"k\",\"categories\":[\"Jan\",\"Feb\"],\"series\":[{\"name\":\"2026\",\"values\":[3,5]}]}

line - same shape as bar, for trends:
{\"type\":\"line\",\"title\":\"Users\",\"unit\":\"k\",\"x\":[\"Jan\",\"Feb\"],\"series\":[{\"name\":\"2026\",\"values\":[3,5]}]}

table - columns with title and align left|center|right, rows of cell text:
{\"type\":\"table\",\"title\":\"Results\",\"columns\":[{\"title\":\"Check\",\"align\":\"left\"},{\"title\":\"Done\",\"align\":\"center\"}],\"rows\":[[\"build\",\"yes\"]]}

list - items with title, text, optional status done|doing|todo|failed:
{\"type\":\"list\",\"items\":[{\"title\":\"Save order\",\"text\":\"before redirect\",\"status\":\"done\"}]}

steps - the same items along a path with status icons:
{\"type\":\"steps\",\"items\":[{\"title\":\"Read\",\"status\":\"done\"},{\"title\":\"Fix\",\"status\":\"doing\"}]}

callout - tone note|tip|warning|danger, optional title, Markdown text:
{\"type\":\"callout\",\"tone\":\"warning\",\"title\":\"Careful\",\"text\":\"Legacy carts use the old path.\"}

compare - two to four options side by side with for/against points, one recommended:
{\"type\":\"compare\",\"options\":[{\"name\":\"Fast\",\"recommended\":true,\"for\":[\"quick\"],\"against\":[\"risky\"]},{\"name\":\"Safe\",\"for\":[\"tested\"],\"against\":[\"slow\"]}]}

choices - a question with buttons; a click puts the option value, or its label when it has none, in the person's message box to send:
{\"type\":\"choices\",\"question\":\"Ship it?\",\"options\":[{\"label\":\"Yes\",\"value\":\"ship-yes\"},\"Not yet\"]}

tabs - named tabs holding Markdown (\"markdown\") or another block (\"card\"):
{\"type\":\"tabs\",\"tabs\":[{\"label\":\"Notes\",\"markdown\":\"Some **text**.\"},{\"label\":\"Numbers\",\"card\":{\"type\":\"figures\",\"figures\":[{\"value\":\"3\",\"label\":\"open bugs\"}]}}]}

calculator - inputs: number with min/max/step (a slider) or select with valued options; results are formulas over input names using + - * / ^ %, brackets, comparisons, if, min, max, round, abs, sqrt:
{\"type\":\"calculator\",\"title\":\"Loan\",\"inputs\":[{\"name\":\"amount\",\"label\":\"Amount\",\"min\":0,\"max\":10000,\"step\":100,\"value\":1200},{\"name\":\"months\",\"label\":\"Months\",\"kind\":\"select\",\"options\":[{\"label\":\"12\",\"value\":12},{\"label\":\"24\",\"value\":24}]}],\"results\":[{\"label\":\"Each month\",\"formula\":\"amount / months\",\"prefix\":\"$\",\"decimals\":2}]}

Limits: at most 6 figures, 12 categories, 4 series, 6 table columns, 50 rows, 12 items, 4 compare options, 6 choices, 5 tabs; blocks nest at most 3 deep.";

// ── Entry point used by the code-block dispatch ───────────────────────────────

/// Draw a `dragent` fence, or `None` when the fence is not one, so the
/// caller falls back to a plain code block. `key` is the block's stable
/// reply-state key.
///
/// The parser closes a fence at the end of the text even when the reply
/// is still arriving, so an unfinished block is told apart by its JSON:
/// brackets left open (or a string left open) mid-line is still arriving
/// and shows the placeholder; anything else is shown as wrong.
pub(crate) fn try_render_dragent(
    kind: &CodeBlockKind<'_>,
    code: &str,
    key: &str,
    theme: Theme,
    style: MarkdownStyle,
) -> Option<Box<dyn Element>> {
    match markdown_code_tag(kind) {
        Some(tag) if tag.eq_ignore_ascii_case("dragent") => {}
        _ => return None,
    }
    Some(match spec::parse_card(code) {
        Ok(card) => render_card_dispatch(&card, key, theme, style),
        Err(reason) if looks_incomplete(code) => placeholder(theme, style),
        Err(reason) => error_block(code, &reason, theme, style),
    })
}

/// Whether `source` reads as JSON cut off mid-line: still inside a string
/// or with brackets unclosed, and not ending at a line break (a finished
/// fence's body ends with one).
fn looks_incomplete(source: &str) -> bool {
    if source.trim().is_empty() {
        return true;
    }
    if source.ends_with('\n') {
        return false;
    }
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    for ch in source.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' | '[' => depth += 1,
            '}' | ']' => depth -= 1,
            _ => {}
        }
    }
    in_string || depth > 0
}

fn placeholder(theme: Theme, _style: MarkdownStyle) -> Box<dyn Element> {
    let label = Text::new(
        dragent_i18n::translate("viewer.cards.drawing", "Drawing…"),
        _style.body_font,
        crate::theme::type_scale::caption(),
    )
    .with_color(theme.sub_text())
    .finish();
    ConstrainedBox::new(
        Container::new(Align::new(label).finish())
            .with_background_color(theme.surface_1())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
            .finish(),
    )
    .with_height(150.0)
    .finish()
}

fn error_block(code: &str, reason: &str, theme: Theme, style: MarkdownStyle) -> Box<dyn Element> {
    let heading =
        dragent_i18n::translate("viewer.cards.bad-block", "This block could not be shown");
    let line = Text::new(
        format!("{heading}: {reason}"),
        style.body_font,
        crate::theme::type_scale::small(),
    )
    .with_color(theme.ui_red())
    .finish();
    let source = code.trim_end_matches(['\n', '\r']);
    let mut lines: Vec<&str> = source.lines().collect();
    let truncated = lines.len() > 60;
    lines.truncate(60);
    let shown = if truncated {
        format!("{}\n…", lines.join("\n"))
    } else {
        source.to_string()
    };
    let body = code_block_body(
        &shown,
        Some("json"),
        dragent_editor::Language::Json,
        theme,
        style,
        true,
    );
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(6.0)
        .with_child(line)
        .with_child(
            Container::new(body)
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
                .finish(),
        );
    let _ = &mut column;
    column.finish()
}

// ── Drawing one parsed block ──────────────────────────────────────────────────

thread_local! {
    static DEPTH: Cell<usize> = const { Cell::new(0) };
}

struct DepthGuard;

impl DepthGuard {
    fn enter() -> Option<Self> {
        let depth = DEPTH.with(|d| {
            let next = d.get() + 1;
            d.set(next);
            next
        });
        (depth <= 3).then_some(Self)
    }
}

impl Drop for DepthGuard {
    fn drop(&mut self) {
        DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}

/// Draw a parsed block. Used for the top block and for blocks nested in
/// tabs; nesting past three levels draws a quiet placeholder instead.
pub(crate) fn render_card_dispatch(
    card: &spec::Card,
    key: &str,
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    let Some(_guard) = DepthGuard::enter() else {
        return placeholder(theme, style);
    };
    match card {
        spec::Card::Figures { title, figures } => {
            panels::render_figures(title.as_deref(), figures, theme, style)
        }
        spec::Card::Chart {
            kind,
            title,
            unit,
            categories,
            series,
        } => chart::render_chart(
            *kind,
            title.as_deref(),
            unit.as_deref(),
            categories,
            series,
            key,
            theme,
            style,
        ),
        spec::Card::Table {
            title,
            columns,
            rows,
        } => panels::render_table_card(title.as_deref(), columns, rows, key, theme, style),
        spec::Card::Items {
            steps,
            title,
            items,
        } => panels::render_items(*steps, title.as_deref(), items, theme, style),
        spec::Card::Callout { tone, title, text } => {
            panels::render_callout(*tone, title.as_deref(), text, theme, style)
        }
        spec::Card::Compare { title, options } => {
            panels::render_compare(title.as_deref(), options, theme, style)
        }
        spec::Card::Choices { question, options } => {
            panels::render_choices(question, options, key, theme, style)
        }
        spec::Card::Tabs { title, tabs } => {
            panels::render_tabs(title.as_deref(), tabs, key, theme, style)
        }
        spec::Card::Calculator {
            title,
            inputs,
            results,
        } => calculator::render_calculator(title.as_deref(), inputs, results, key, theme, style),
    }
}

// ── Shared chrome and text ────────────────────────────────────────────────────

/// The bordered panel every block but a callout sits in, with an optional
/// title row and an optional right-aligned item in it (a chart's unit).
pub(crate) fn card_shell(
    title: Option<&str>,
    body: Box<dyn Element>,
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    card_shell_with_right(title, None, body, theme, style)
}

pub(crate) fn card_shell_with_right(
    title: Option<&str>,
    right: Option<Box<dyn Element>>,
    body: Box<dyn Element>,
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(9.0);
    if title.is_some() || right.is_some() {
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Max)
            .with_spacing(8.0);
        if let Some(title) = title {
            row = row.with_child(inline_el(
                title,
                crate::theme::type_scale::large(),
                Weight::Semibold,
                theme.main_text(),
                theme,
                style,
            ));
        }
        row = row.with_child(Expanded::new(1.0, Empty::new().finish()).finish());
        if let Some(right) = right {
            row = row.with_child(right);
        }
        column = column.with_child(row.finish());
    }
    column = column.with_child(body);
    Container::new(column.finish())
        .with_padding_left(if style.document { 14.0 } else { 12.0 })
        .with_padding_right(if style.document { 14.0 } else { 12.0 })
        .with_padding_top(11.0)
        .with_padding_bottom(11.0)
        .with_background_color(theme.surface_1())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(if style.document {
            10.0
        } else {
            8.0
        })))
        .finish()
}

/// The Markdown inline runs in a card text: the first paragraph's words
/// with their styles and links.
pub(crate) fn inline_of(text: &str) -> Inline {
    if text.is_empty() {
        return Inline::default();
    }
    let events: Vec<Event<'_>> = Parser::new_ext(text, markdown_options()).collect();
    if let Some(start) = events
        .iter()
        .position(|event| matches!(event, Event::Start(Tag::Paragraph)))
    {
        return collect_inline(&events, start + 1, is_end_paragraph).0;
    }
    Inline {
        text: text.to_string(),
        styles: Vec::new(),
        links: Vec::new(),
        maths: Vec::new(),
    }
}

/// One line of Markdown inline in `size` and `weight`.
pub(crate) fn inline_el(
    text: &str,
    size: f32,
    weight: Weight,
    color: ColorU,
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    inline_of(text).draw(size, weight, color, theme, style)
}

/// Full Markdown (callout and tab bodies) without paragraph rules.
pub(crate) fn markdown_body(text: &str, theme: Theme, style: MarkdownStyle) -> Box<dyn Element> {
    render_markdown_with_style(
        text,
        theme,
        MarkdownStyle {
            rules: false,
            ..style
        },
    )
}

// ── Choice buttons ────────────────────────────────────────────────────────────

/// What a clicked choice button hands its text to.
pub(crate) type ChoiceHandler = Rc<dyn Fn(&str, &mut warpui::EventContext)>;

thread_local! {
    /// Innermost last, like the link handler in `markdown_links`.
    static CHOICES: RefCell<Vec<ChoiceHandler>> = const { RefCell::new(Vec::new()) };
}

/// Leaves its handler when dropped.
pub struct ChoicesOpen;

impl Drop for ChoicesOpen {
    fn drop(&mut self) {
        CHOICES.with(|held| held.borrow_mut().pop());
    }
}

/// Until the guard goes, choice buttons drawn in the render call
/// `handler` with the chosen option's text (its `value` when it has one,
/// else its label). Without a handler the buttons are plain labels. The
/// caller that draws a reply holds this for the draw, and connects the
/// handler to wherever a chosen answer belongs, such as the message box.
#[must_use]
pub fn choices_open(handler: impl Fn(&str, &mut warpui::EventContext) + 'static) -> ChoicesOpen {
    CHOICES.with(|held| held.borrow_mut().push(Rc::new(handler)));
    ChoicesOpen
}

pub(crate) fn current_choices_handler() -> Option<ChoiceHandler> {
    CHOICES.with(|held| held.borrow().last().cloned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::render::markdown_blocks::MarkdownStyle;
    use warpui::fonts::FamilyId;

    #[test]
    fn every_example_in_the_guide_parses() {
        let examples: Vec<&str> = GUIDE
            .lines()
            .filter(|line| line.starts_with("{\"type\""))
            .collect();
        assert_eq!(examples.len(), 11, "one example per block type");
        for example in examples {
            spec::parse_card(example).unwrap_or_else(|error| {
                panic!("guide example does not parse ({error}): {example}")
            });
        }
    }

    #[test]
    fn the_guide_stays_under_sixty_lines() {
        assert!(GUIDE.lines().count() < 60, "{}", GUIDE.lines().count());
    }

    #[test]
    fn the_choices_handler_is_live_only_while_its_guard_is() {
        assert!(current_choices_handler().is_none());
        let _open = choices_open(|_, _| {});
        assert!(current_choices_handler().is_some());
        drop(_open);
        assert!(current_choices_handler().is_none());
    }

    #[test]
    fn only_dragent_fences_become_cards() {
        let theme = Theme::dark();
        let style = MarkdownStyle::compact(FamilyId(1));
        let dragent = CodeBlockKind::Fenced("dragent".into());
        let rust = CodeBlockKind::Fenced("rust".into());
        assert!(try_render_dragent(
            &dragent,
            r#"{"type":"figures","figures":[{"value":"1","label":"one"}]}"#,
            "k",
            theme,
            style,
        )
        .is_some());
        assert!(try_render_dragent(&rust, "fn main() {}", "k", theme, style).is_none());
    }

    #[test]
    fn a_closed_bad_block_and_an_arriving_one_still_draw() {
        let theme = Theme::dark();
        let style = MarkdownStyle::compact(FamilyId(1));
        let dragent = CodeBlockKind::Fenced("dragent".into());
        // Malformed but finished: the error block.
        assert!(try_render_dragent(&dragent, "{\"type\":", "k", theme, style).is_some());
        // Still arriving: the placeholder.
        assert!(try_render_dragent(&dragent, "{\"type\":", "k", theme, style).is_some());
    }

    #[test]
    fn json_cut_off_mid_line_reads_as_still_arriving() {
        assert!(looks_incomplete("{\"type\":\"fig"));
        assert!(looks_incomplete(
            "{\"type\":\"figures\",\"figures\":[{\"value\":\"1\""
        ));
        assert!(looks_incomplete(""));
        assert!(!looks_incomplete("{\"type\":\"figures\"}"));
        assert!(!looks_incomplete("{\"type\":\"figures\"}\n"));
        // Brackets inside a string do not count.
        assert!(!looks_incomplete(
            "{\"type\":\"callout\",\"text\":\"a { brace\"}"
        ));
        // A finished fence's body ends at a line break, however broken.
        assert!(!looks_incomplete("{\"type\":\"fig\n"));
    }
}
