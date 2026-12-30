//! A question with answers to click. What is picked, and what was answered,
//! is known by whoever draws the reply ([`Choosing`]); the card shows it.

use std::cell::RefCell;
use std::rc::Rc;

use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag, TagEnd};
use warpui::elements::{
    Align, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded, Flex,
    Hoverable, MainAxisSize, ParentElement, SizeConstraintCondition, SizeConstraintSwitch, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui::EventContext;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::spec::{self, Card, Choice, TabBody};
use crate::icons::{render_icon, AppIcon};
use crate::terminal::render::markdown_blocks::MarkdownStyle;
use crate::terminal::render::markdown_reply::markdown_options;
use crate::terminal::render::markdown_state::mouse_handle;
use crate::theme::{type_scale, Theme};

/// How a question stands.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Standing {
    /// The answers picked and not sent yet.
    pub picked: Vec<String>,
    /// What the person answered, once they did.
    pub answered: Vec<String>,
    /// Under the reply's last question: how many of them have an answer
    /// picked, and how many there are.
    pub progress: Option<(usize, usize)>,
}

/// An answer that was clicked.
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub question: String,
    pub answer: String,
    /// Others can be picked with it.
    pub many: bool,
}

/// Where answers go.
pub trait Choosing {
    fn standing(&self, question: &str) -> Standing;
    /// Pick it, or no longer.
    fn pick(&self, pick: Pick, ctx: &mut EventContext);
    fn send(&self, ctx: &mut EventContext);
}

thread_local! {
    /// Innermost last, like the link handler in `markdown_links`.
    static OPEN: RefCell<Vec<Rc<dyn Choosing>>> = const { RefCell::new(Vec::new()) };
}

/// Leaves its place for answers when dropped.
pub struct ChoicesOpen;

impl Drop for ChoicesOpen {
    fn drop(&mut self) {
        OPEN.with(|held| held.borrow_mut().pop());
    }
}

/// Until the guard goes, questions drawn in the render call hand their
/// answers to `to`. Without it they are only shown.
#[must_use]
pub fn choices_open(to: Rc<dyn Choosing>) -> ChoicesOpen {
    OPEN.with(|held| held.borrow_mut().push(to));
    ChoicesOpen
}

fn current() -> Option<Rc<dyn Choosing>> {
    OPEN.with(|held| held.borrow().last().cloned())
}

/// `words` on one line, as a question or an answer is known by.
pub fn plain(words: &str) -> String {
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn asked_in(card: &Card, found: &mut Vec<String>) {
    match card {
        Card::Choices { question, .. } => found.push(plain(question)),
        Card::Tabs { tabs, .. } => {
            for tab in tabs {
                if let TabBody::Card(card) = &tab.body {
                    asked_in(card, found);
                }
            }
        }
        _ => {}
    }
}

/// The questions a reply asks this way, in order.
pub fn questions(reply: &str) -> Vec<String> {
    let mut found = Vec::new();
    // Most replies ask nothing, and are not read again.
    if !reply.contains("choices") {
        return found;
    }
    let mut body: Option<String> = None;
    for event in Parser::new_ext(reply, markdown_options()) {
        match event {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(tag)))
                if tag.trim().eq_ignore_ascii_case("dragent") =>
            {
                body = Some(String::new());
            }
            Event::Text(text) => {
                if let Some(body) = &mut body {
                    body.push_str(&text);
                }
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some(card) = body.take().and_then(|body| spec::parse_card(&body).ok()) {
                    asked_in(&card, &mut found);
                }
            }
            _ => {}
        }
    }
    found
}

const MARK: f32 = 16.0;
/// Two answers go side by side from this width, when they are short.
const TWO_WIDE: f32 = 520.0;
const SHORT: usize = 34;

/// The round (one answer) or square (several) mark before an answer.
fn mark(picked: bool, many: bool, lit: bool, theme: Theme) -> Box<dyn Element> {
    let radius = if many { 5.0 } else { MARK / 2.0 };
    let inside = match picked {
        true => Align::new(render_icon(AppIcon::Check, theme.accent_text(), 11.0)).finish(),
        false => Empty::new().finish(),
    };
    let edge = if picked || lit { theme.accent } else { theme.disabled_text() };
    let mut mark = Container::new(
        ConstrainedBox::new(inside).with_width(MARK - 2.0).with_height(MARK - 2.0).finish(),
    )
    .with_border(Border::all(1.0).with_border_color(edge))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(radius)));
    if picked {
        mark = mark.with_background_color(theme.accent);
    }
    // Level with the first line of the words.
    Container::new(mark.finish()).with_padding_top(1.5).finish()
}

struct Asked<'a> {
    question: &'a str,
    many: bool,
    key: &'a str,
    picked: &'a [String],
    to: Option<Rc<dyn Choosing>>,
    theme: Theme,
    style: MarkdownStyle,
}

fn answer_row(asked: &Asked<'_>, choice: &Choice, index: usize) -> Box<dyn Element> {
    let (theme, style, many) = (asked.theme, asked.style, asked.many);
    let picked = asked.picked.contains(&plain(&choice.label));
    let (label, note) = (choice.label.clone(), choice.note.clone());
    let build = move |lit: bool| -> Box<dyn Element> {
        let weight = if picked { Weight::Medium } else { Weight::Normal };
        let mut words = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Min)
            .with_spacing(2.0)
            .with_child(super::inline_el(&label, type_scale::body(), weight, theme.main_text(), theme, style));
        if let Some(note) = &note {
            words = words.with_child(super::inline_el(
                note,
                type_scale::small(),
                Weight::Normal,
                theme.sub_text(),
                theme,
                style,
            ));
        }
        let row = Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(10.0)
            .with_child(mark(picked, many, lit, theme))
            .with_child(Expanded::new(1.0, words.finish()).finish());
        let (fill, edge) = match (picked, lit) {
            (true, _) => (theme.accent_bg(), theme.accent),
            (false, true) => (theme.surface_2(), theme.outline()),
            (false, false) => (theme.content_background(), theme.outline()),
        };
        Container::new(row.finish())
            .with_horizontal_padding(12.0)
            .with_vertical_padding(9.0)
            .with_background_color(fill)
            .with_border(Border::all(1.0).with_border_color(edge))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(9.0)))
            .finish()
    };
    let Some(to) = asked.to.clone() else {
        return build(false);
    };
    let pick = Pick { question: plain(asked.question), answer: plain(&choice.label), many };
    Hoverable::new(mouse_handle(&format!("{}:choice:{index}", asked.key)), move |state| {
        build(state.is_hovered())
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| to.pick(pick.clone(), ctx))
    .finish()
}

fn quiet(words: String, theme: Theme, style: MarkdownStyle) -> Box<dyn Element> {
    Text::new(words, style.body_font, type_scale::small()).with_color(theme.sub_text()).finish()
}

/// Under the last question: how far the person is, and Send.
fn footer(done: usize, of: usize, asked: &Asked<'_>, to: Rc<dyn Choosing>) -> Box<dyn Element> {
    let (theme, style) = (asked.theme, asked.style);
    let words = match (done, of) {
        (0, _) => dragent_i18n::translate(
            "viewer.cards.answer-hint",
            "Pick an answer, or write your own below.",
        ),
        (_, 1) => dragent_i18n::translate("viewer.cards.answer-ready", "Ready to send. You can add words below."),
        _ => dragent_i18n::translate_fmt(
            "viewer.cards.answer-progress",
            "{done} of {of} answered",
            &[("done", &done.to_string()), ("of", &of.to_string())],
        ),
    };
    let mut row = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(Expanded::new(1.0, quiet(words, theme, style)).finish());
    if done > 0 {
        let label = match done {
            1 => dragent_i18n::translate("viewer.cards.send-answer", "Send answer"),
            _ => dragent_i18n::translate("viewer.cards.send-answers", "Send answers"),
        };
        let send = Hoverable::new(mouse_handle(&format!("{}:send", asked.key)), move |state| {
            let label = Text::new(label, style.body_font, type_scale::body())
                .with_color(theme.accent_text())
                .with_style(Properties { weight: Weight::Medium, ..Default::default() })
                .soft_wrap(false)
                .finish();
            let mut fill = theme.accent;
            if state.is_hovered() {
                fill.a = 225;
            }
            Container::new(label)
                .with_horizontal_padding(12.0)
                .with_vertical_padding(5.0)
                .with_background_color(fill)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| to.send(ctx))
        .finish();
        row = row.with_child(send);
    }
    // As tall with the button as without: picking moves nothing.
    Container::new(ConstrainedBox::new(row.finish()).with_min_height(28.0).finish())
        .with_padding_top(2.0)
        .finish()
}

/// The question once it was answered: what was asked, and what was said.
fn answered(question: &str, answers: &[String], theme: Theme, style: MarkdownStyle) -> Box<dyn Element> {
    let words = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(2.0)
        .with_child(super::inline_el(question, type_scale::small(), Weight::Normal, theme.sub_text(), theme, style))
        .with_children(answers.iter().map(|answer| {
            super::inline_el(answer, type_scale::body(), Weight::Medium, theme.main_text(), theme, style)
        }));
    let row = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(10.0)
        .with_child(mark(true, false, false, theme))
        .with_child(Expanded::new(1.0, words.finish()).finish())
        .finish();
    super::card_shell(None, row, theme, style)
}

pub(crate) fn render_choices(
    question: &str,
    many: bool,
    options: &[Choice],
    key: &str,
    theme: Theme,
    style: MarkdownStyle,
) -> Box<dyn Element> {
    let to = current();
    let standing = to.as_ref().map(|to| to.standing(&plain(question))).unwrap_or_default();
    if !standing.answered.is_empty() {
        return answered(question, &standing.answered, theme, style);
    }
    let asked = Asked { question, many, key, picked: &standing.picked, to: to.clone(), theme, style };
    let mut head = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(2.0)
        .with_child(super::inline_el(
            question,
            type_scale::large(),
            Weight::Semibold,
            theme.main_text(),
            theme,
            style,
        ));
    if many {
        let several = dragent_i18n::translate("viewer.cards.pick-several", "Pick as many as you like");
        head = head.with_child(quiet(several, theme, style));
    }

    let stack = |per_row: usize| {
        let mut rows = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Min)
            .with_spacing(6.0);
        for (at, chunk) in options.chunks(per_row).enumerate() {
            let mut row = Flex::row().with_main_axis_size(MainAxisSize::Max).with_spacing(6.0);
            for (offset, choice) in chunk.iter().enumerate() {
                let cell = answer_row(&asked, choice, at * per_row + offset);
                row = row.with_child(Expanded::new(1.0, cell).finish());
            }
            for _ in chunk.len()..per_row {
                row = row.with_child(Expanded::new(1.0, Empty::new().finish()).finish());
            }
            rows = rows.with_child(row.finish());
        }
        rows.finish()
    };
    let short = |choice: &Choice| choice.note.is_none() && choice.label.chars().count() <= SHORT;
    let answers = match options.len() > 1 && options.iter().all(short) {
        true => SizeConstraintSwitch::new(
            stack(2),
            [(SizeConstraintCondition::WidthLessThan(TWO_WIDE), stack(1))],
        )
        .finish(),
        false => stack(1),
    };

    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Min)
        .with_spacing(10.0)
        .with_child(head.finish())
        .with_child(answers);
    if let (Some((done, of)), Some(to)) = (standing.progress, to) {
        column = column.with_child(footer(done, of, &asked, to));
    }
    super::card_shell(None, column.finish(), theme, style)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Nowhere;

    impl Choosing for Nowhere {
        fn standing(&self, _: &str) -> Standing {
            Standing::default()
        }
        fn pick(&self, _: Pick, _: &mut EventContext) {}
        fn send(&self, _: &mut EventContext) {}
    }

    #[test]
    fn answers_have_somewhere_to_go_only_while_the_guard_is_there() {
        assert!(current().is_none());
        let open = choices_open(Rc::new(Nowhere));
        assert!(current().is_some());
        drop(open);
        assert!(current().is_none());
    }

    #[test]
    fn the_questions_of_a_reply_are_found_in_order() {
        let reply = "Two things.\n\n```dragent\n{\"type\":\"choices\",\"question\":\"Which\\n vibe?\",\"options\":[\"a\"]}\n```\n\n\
```json\n{\"type\":\"choices\",\"question\":\"Not one\",\"options\":[\"a\"]}\n```\n\n\
```dragent\n{\"type\":\"tabs\",\"tabs\":[{\"label\":\"t\",\"card\":{\"type\":\"choices\",\"question\":\"Dark?\",\"options\":[\"y\"]}}]}\n```\n";
        assert_eq!(questions(reply), ["Which vibe?", "Dark?"]);
        assert!(questions("There are choices to make.").is_empty());
    }

    #[test]
    fn notes_and_several_answers_are_read() {
        let card = spec::parse_card(
            r#"{"type":"choices","question":"q","many":true,"options":[{"label":"A","value":"a1","note":"Why"},2]}"#,
        );
        let Ok(Card::Choices { many: true, options, .. }) = card else { panic!("not read") };
        assert_eq!((options[0].label.as_str(), options[0].note.as_deref()), ("A", Some("Why")));
        assert_eq!((options[1].label.as_str(), options[1].note.as_deref()), ("2", None));
    }
}
