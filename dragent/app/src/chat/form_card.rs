//! The card of a question form: one question at a time with its options, a
//! field for the person's own words, or a page to open.

use dragent_host::chat::{Field, Form, Question};
use warpui::elements::{
    ChildView, Container, CrossAxisAlignment, Element, Expanded, Flex, Hoverable,
    MainAxisAlignment, MainAxisSize, ParentElement, Shrinkable, Wrap,
};
use warpui::platform::Cursor;
use warpui::ViewHandle;
use warpui_core::color::ColorU;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::actions::ChatAction;
use super::ask_card::{button, column, asking, framed, heading, Weighting};
use super::form::{options, takes_files, Filling};
use super::form_files::{self, Place};
use super::from_events::Ask;
use super::view::{ink, line_text, text, ChatView, Extras};
use crate::icons::{render_icon, AppIcon};
use crate::workspace::InputEditor;

/// The form being filled in now, and the field its own words go into.
#[derive(Clone, Copy)]
pub struct Fill<'a> {
    pub question: &'a str,
    pub filling: &'a Filling,
    pub field: &'a ViewHandle<InputEditor>,
}

pub(super) fn draw(ask: &Ask, form: &Form, view: &ChatView<'_>, extras: &Extras<'_>) -> Box<dyn Element> {
    let theme = view.theme;
    let question = &ask.question;
    let icon = if form.url.is_some() { AppIcon::Key } else { AppIcon::MessageSquare };
    let mut head = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(10.0)
        .with_child(Expanded::new(1.0, heading(icon, theme.accent, ask.title.clone(), view)).finish());
    let fresh = Filling::new(form);
    let fill = extras.fill.filter(|fill| fill.question == question.id);
    let filling = fill.map_or(&fresh, |fill| fill.filling);
    let total = form.fields.len();
    if total > 1 {
        let place = crate::i18n::translate_fmt(
            "chat.form.place",
            "{number} of {total}",
            &[("number", &(filling.at + 1).to_string()), ("total", &total.to_string())],
        );
        head = head.with_child(line_text(place, view.mono, 11.0, ink(&theme, 0.45)));
    }
    let mut body = column(10.0).with_child(head.finish());
    let field = filling.field(form);
    let said = form.message.trim();
    if !said.is_empty() && field.is_none_or(|field| field.question.trim() != said) {
        body = body.with_child(text(said.to_string(), view.ui, 13.5, theme.main_text()));
    }
    // One at a time: the others wait for the one before them.
    if fill.is_none() && extras.chat.and_then(|chat| chat.pending_question()).is_some_and(|q| q.id != question.id) {
        return framed(body.finish(), view);
    }
    if let Some(field) = field {
        body = body.with_child(one(question, form, field, filling, fill, view, extras));
    }
    body = body.with_child(
        Container::new(buttons(question, form, filling, view, extras)).with_padding_top(2.0).finish(),
    );
    let card = asking(body.finish(), view);
    match field.filter(|field| fill.is_some() && takes_files(form, field)) {
        Some(_) => form_files::takes_drops(card, &Place { question: question.id.clone(), at: filling.at }, extras),
        None => card,
    }
}

fn one(
    question: &Question,
    form: &Form,
    field: &Field,
    filling: &Filling,
    fill: Option<Fill<'_>>,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let theme = view.theme;
    let mut body = column(6.0);
    let words = if field.question.trim().is_empty() { &field.title } else { &field.question };
    body = body.with_child(text(words.clone(), view.ui, 14.0, theme.main_text()));
    let hint = match (field.many, field.required) {
        (true, _) => Some(crate::i18n::translate("chat.form.several", "Choose as many as you like")),
        (_, false) => Some(crate::i18n::translate("chat.form.optional", "You can leave this out")),
        _ => None,
    };
    if let Some(hint) = hint {
        body = body.with_child(text(hint, view.ui, 12.0, ink(&theme, 0.5)));
    }
    for (index, option) in options(field).into_iter().enumerate() {
        let picked = filling.is_picked(&option.value);
        let key = format!("chat-pick:{}:{}:{index}", question.id, filling.at);
        let emit = extras.emit.clone();
        let (ui, mono, many) = (view.ui, view.mono, field.many);
        let row = Hoverable::new(view.ctx.mouse_state(&key), move |state| {
            let mark = match (picked, many) {
                (true, _) => render_icon(AppIcon::Check, theme.accent, 13.0),
                (false, true) => render_icon(AppIcon::Square, ink(&theme, 0.4), 13.0),
                (false, false) => line_text((index + 1).to_string(), mono, 11.5, ink(&theme, 0.45)),
            };
            let mut words = Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(1.0)
                .with_child(text(option.label.clone(), ui, 13.5, theme.main_text()));
            if !option.about.is_empty() {
                words = words.with_child(text(option.about.clone(), ui, 12.0, ink(&theme, 0.55)));
            }
            let row = Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(10.0)
                .with_child(mark)
                .with_child(Expanded::new(1.0, words.finish()).finish());
            let edge = if picked { theme.accent } else { theme.outline() };
            let mut cell = Container::new(row.finish())
                .with_horizontal_padding(11.0)
                .with_vertical_padding(7.0)
                .with_border(Border::all(1.0).with_border_color(edge))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)));
            if picked || state.is_hovered() {
                cell = cell.with_background_color(ink(&theme, 0.05));
            }
            cell.finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event, _, _| emit(event, ChatAction::Pick(index)))
        .finish();
        body = body.with_child(row);
    }
    if let Some(fill) = fill.filter(|_| field.other) {
        let place = Place { question: question.id.clone(), at: filling.at };
        let mut inside = ChildView::new(fill.field).finish();
        if takes_files(form, field) {
            inside = form_files::field(inside, fill.field, &place, view, extras);
        }
        body = body.with_child(
            Container::new(inside)
                .with_horizontal_padding(11.0)
                .with_vertical_padding(8.0)
                .with_background_color(theme.pane_surface())
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                .finish(),
        );
        if let Some(chips) = form_files::chips(filling.files(), &place, view, extras) {
            body = body.with_child(chips);
        }
    }
    if field.secret {
        let words = crate::i18n::translate(
            "chat.form.secret",
            "Goes straight to the agent. It is never shown, saved or logged.",
        );
        let row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(render_icon(AppIcon::Lock, ink(&theme, 0.45), 12.0))
            .with_child(Shrinkable::new(1.0, text(words, view.ui, 12.0, ink(&theme, 0.5))).finish());
        body = body.with_child(row.finish());
    }
    body.finish()
}

fn buttons(
    question: &Question,
    form: &Form,
    filling: &Filling,
    view: &ChatView<'_>,
    extras: &Extras<'_>,
) -> Box<dyn Element> {
    let key = |name: &str| format!("chat-form:{name}:{}", question.id);
    let mut row = Wrap::row()
        .with_main_axis_alignment(MainAxisAlignment::Start)
        .with_spacing(8.0)
        .with_run_spacing(8.0);
    let mut parts = Vec::new();
    let (words, action, ready) = match &form.url {
        Some(url) => (
            crate::i18n::translate("chat.form.open-page", "Open the page"),
            ChatAction::OpenPage(url.clone()),
            true,
        ),
        None if filling.is_last(form) => (
            crate::i18n::translate("chat.form.send", "Send answers"),
            ChatAction::FormNext,
            filling.missing(form).is_none(),
        ),
        None => (
            crate::i18n::translate("chat.form.next", "Next"),
            ChatAction::FormNext,
            filling.can_go_on(form),
        ),
    };
    let weight = if ready { Weighting::Primary } else { Weighting::Plain };
    parts.push(button(&key("next"), &words, None, weight, action, view, extras));
    if filling.at > 0 {
        let back = crate::i18n::translate("chat.form.back", "Back");
        parts.push(button(&key("back"), &back, None, Weighting::Plain, ChatAction::FormBack, view, extras));
    }
    let skip = crate::i18n::translate("chat.form.skip", "Don’t answer");
    let action = ChatAction::FormSkip { question: question.id.clone() };
    parts.push(button(&key("skip"), &skip, None, Weighting::Quiet, action, view, extras));
    row.extend(parts);
    row.finish()
}

/// What the person answered, one line each.
pub(super) fn answered(answers: &[(String, String)], view: &ChatView<'_>) -> Box<dyn Element> {
    let theme = view.theme;
    let quiet: ColorU = ink(&theme, 0.5);
    let mut body = column(3.0);
    for (title, answer) in answers {
        let row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(7.0)
            .with_child(Container::new(render_icon(AppIcon::Check, theme.ui_green(), 13.0)).with_padding_top(2.0).finish())
            .with_child(Shrinkable::new(1.0, text(format!("{title} · {answer}"), view.ui, 13.0, quiet)).finish());
        body = body.with_child(row.finish());
    }
    body.finish()
}
