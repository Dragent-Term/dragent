//! "The agent is still working": asked before a chat tab closes.

use std::rc::Rc;

use warpui::elements::{
    Align, ConstrainedBox, Container, CrossAxisAlignment, Element, Flex, Hoverable,
    MainAxisAlignment, MainAxisSize, ParentElement, Text,
};
use warpui::fonts::FamilyId;
use warpui::EventContext;
use warpui_core::color::ColorU;
use warpui_core::elements::MouseStateHandle;
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};

use crate::theme::{type_scale, Theme};

/// `true`: go ahead (stop and close); else everything stays.
pub type Answer = Rc<dyn Fn(&mut EventContext, bool)>;

/// `names`: the agents at work in what is about to close.
pub fn render(
    names: &[String],
    theme: &Theme,
    ui: FamilyId,
    mouse: [MouseStateHandle; 2],
    answer: Answer,
) -> Box<dyn Element> {
    let (title, body) = words(names);
    let keep = crate::i18n::translate("chat.close-prompt.keep-open", "Keep it open");
    let stop = crate::i18n::translate("chat.close-prompt.stop-close", "Stop and close");
    ask([title, body, keep, stop], theme, ui, mouse, answer)
}

/// A question over the whole window: `[title, body, no, yes]`.
pub fn ask(
    [title, body, no, yes]: [String; 4],
    theme: &Theme,
    ui: FamilyId,
    mouse: [MouseStateHandle; 2],
    answer: Answer,
) -> Box<dyn Element> {
    let [keep, stop] = mouse;
    let buttons = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_main_axis_alignment(MainAxisAlignment::End)
        .with_spacing(10.0)
        .with_child(button(
            no,
            theme.main_text(),
            theme.outline(),
            ui,
            keep,
            answer.clone(),
            false,
        ))
        .with_child(button(
            yes,
            theme.ui_red(),
            theme.ui_red(),
            ui,
            stop,
            answer,
            true,
        ))
        .finish();
    let dialog = Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Min)
            .with_spacing(12.0)
            .with_child(
                Text::new(title, ui, type_scale::heading())
                    .with_color(theme.main_text())
                    .finish(),
            )
            .with_child(
                Text::new(body, ui, type_scale::body())
                    .with_color(theme.sub_text())
                    .soft_wrap(true)
                    .finish(),
            )
            .with_child(Container::new(buttons).with_padding_top(4.0).finish())
            .finish(),
    )
    .with_background_color(theme.float_surface())
    .with_border(Border::all(1.0).with_border_color(theme.outline()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
    .with_uniform_padding(20.0)
    .finish();
    Container::new(Align::new(ConstrainedBox::new(dialog).with_max_width(440.0).finish()).finish())
        .with_background_color(theme.shadow(150))
        .finish()
}

fn words(names: &[String]) -> (String, String) {
    match names {
        [name] => (
            crate::i18n::translate_fmt("chat.close-prompt.one-title", "{name} is still working", &[("name", name)]),
            crate::i18n::translate(
                "chat.close-prompt.one-body",
                "Closing the tab stops it. The conversation stays in Past sessions.",
            ),
        ),
        _ => (
            crate::i18n::translate_fmt(
                "chat.close-prompt.many-title",
                "{count} agents are still working",
                &[("count", &names.len().to_string())],
            ),
            crate::i18n::translate(
                "chat.close-prompt.many-body",
                "Closing stops them. Their conversations stay in Past sessions.",
            ),
        ),
    }
}

fn button(
    words: String,
    ink: ColorU,
    edge: ColorU,
    ui: FamilyId,
    mouse: MouseStateHandle,
    answer: Answer,
    stop: bool,
) -> Box<dyn Element> {
    Hoverable::new(mouse, move |state| {
        Container::new(
            Text::new(words, ui, type_scale::body())
                .with_color(ink)
                .finish(),
        )
        .with_padding_left(14.0)
        .with_padding_right(14.0)
        .with_padding_top(7.0)
        .with_padding_bottom(7.0)
        .with_background_color(if state.is_hovered() {
            ColorU { a: 28, ..ink }
        } else {
            ColorU::transparent_black()
        })
        .with_border(Border::all(1.0).with_border_color(edge))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event, _, _| answer(event, stop))
    .finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn german_shows_german_words_in_the_chat_tab() {
        let _guard = crate::i18n::test_lock().lock().unwrap();
        crate::i18n::set_main_ui_language("de");
        let (title, body) = words(&["Claude".to_string()]);
        assert_eq!(title, "Claude arbeitet noch");
        assert!(body.contains("Unterhaltung"), "{body}");
        let (many, _) = words(&["A".to_string(), "B".to_string()]);
        assert_eq!(many, "2 Agents arbeiten noch");
        crate::i18n::set_main_ui_language("en");
    }
}
