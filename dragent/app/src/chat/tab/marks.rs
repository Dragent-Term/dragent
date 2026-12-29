//! The marks along the conversation's edge, one for each message of yours:
//! the one being read about stands out, the pointer shows what it says, and a
//! click goes there.

use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Flex, Hoverable,
    MainAxisAlignment, MainAxisSize, ParentElement, ScrollbarWidth, Text,
};
use warpui::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use super::acts::Act;
use super::welcome::{mouse, Look};
use crate::chat::from_events::Conversation;
use crate::chat::layout::{first_line, Entry};
use crate::chat::look::MARGIN;
use crate::theme::type_scale;

/// How large the marks are and how far from the pane's edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub from_edge: f32,
    /// What takes the pointer, never over the text or the scrollbar.
    width: f32,
    line: f32,
    /// The line of the one being read about, or under the pointer.
    long: f32,
}

/// The marks for a conversation with `margin` beside it. They are always
/// there: a narrow margin makes them smaller.
pub fn fit(margin: f32) -> Fit {
    if margin >= 40.0 {
        Fit { from_edge: 12.0, width: 24.0, line: 10.0, long: 16.0 }
    } else {
        let from_edge = ScrollbarWidth::Auto.as_f32();
        Fit { from_edge, width: MARGIN - from_edge, line: 7.0, long: 11.0 }
    }
}

/// Fewer messages than this are found without marks.
const FEWEST: usize = 3;
/// The most marks shown: those around the one being read about.
const MOST: usize = 24;
const HEIGHT: f32 = 11.0;

/// The messages of yours to mark, `current` among them: key and first words.
pub fn shown(conversation: &Conversation, current: Option<&str>) -> Vec<(String, String)> {
    let yours: Vec<(&str, &str)> = conversation
        .rows()
        .iter()
        .filter_map(|row| match row {
            Entry::You { id, text, .. } => Some((id.as_str(), text.as_str())),
            _ => None,
        })
        .collect();
    if yours.len() < FEWEST {
        return Vec::new();
    }
    let at = current
        .and_then(|key| key.strip_prefix("you:"))
        .and_then(|id| yours.iter().position(|(held, _)| *held == id))
        .unwrap_or(yours.len() - 1);
    let from = at
        .saturating_sub(MOST / 2)
        .min(yours.len().saturating_sub(MOST));
    yours[from..]
        .iter()
        .take(MOST)
        .map(|(id, text)| (format!("you:{id}"), first_line(&crate::chat::composer::quotes::named_by(text), 140)))
        .collect()
}

pub(super) fn render(
    look: &Look<'_>,
    marks: Vec<(String, String)>,
    current: Option<&str>,
    fit: Fit,
) -> Box<dyn Element> {
    let mut column = Flex::column()
        .with_main_axis_size(MainAxisSize::Min)
        .with_cross_axis_alignment(CrossAxisAlignment::End);
    for (key, words) in marks {
        let here = current == Some(key.as_str());
        column = column.with_child(mark(look, key, words, here, fit));
    }
    column.finish()
}

fn mark(look: &Look<'_>, key: String, words: String, here: bool, fit: Fit) -> Box<dyn Element> {
    let (theme, ui, tell) = (look.theme, look.ui, look.tell.clone());
    Hoverable::new(mouse(look, &format!("mark:{key}")), move |state| {
        let on = state.is_hovered();
        let color = match (here, on) {
            (true, _) => theme.main_text(),
            (false, true) => theme.sub_text(),
            (false, false) => theme.disabled_text(),
        };
        let line = Container::new(
            ConstrainedBox::new(Empty::new().finish())
                .with_width(if here || on { fit.long } else { fit.line })
                .with_height(2.0)
                .finish(),
        )
        .with_background_color(color)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(1.0)))
        .finish();
        let line = ConstrainedBox::new(
            Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_main_axis_alignment(MainAxisAlignment::End)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(line)
                .finish(),
        )
        .with_width(fit.width)
        .with_height(HEIGHT)
        .finish();
        if !on || words.is_empty() {
            return line;
        }
        beside(line, preview(words, theme, ui))
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |_, _, _| tell.act(Act::GoTo(key.clone())))
    .finish()
}

fn preview(
    words: String,
    theme: crate::theme::Theme,
    ui: warpui::fonts::FamilyId,
) -> Box<dyn Element> {
    let words = Text::new(words, ui, type_scale::small())
        .with_color(theme.main_text())
        .soft_wrap(false)
        .with_clip(ClipConfig::ellipsis())
        .finish();
    let card = Container::new(words)
        .with_horizontal_padding(10.0)
        .with_vertical_padding(6.0)
        .with_background_color(theme.surface_2())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
        .finish();
    ConstrainedBox::new(card).with_max_width(300.0).finish()
}

/// `card` to the left of `line`, over everything.
fn beside(line: Box<dyn Element>, card: Box<dyn Element>) -> Box<dyn Element> {
    use warpui::elements::{
        ChildAnchor, OffsetPositioning, ParentAnchor, ParentOffsetBounds, Stack,
    };
    Stack::new()
        .with_child(line)
        .with_positioned_overlay_child(
            card,
            OffsetPositioning::offset_from_parent(
                warpui::geometry::vector::vec2f(-6.0, 0.0),
                ParentOffsetBounds::WindowByPosition,
                ParentAnchor::MiddleLeft,
                ChildAnchor::MiddleRight,
            ),
        )
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::look;

    #[test]
    fn the_marks_fit_beside_the_text_in_every_pane() {
        for width in [0.0, 200.0, 380.0, 639.0, 700.0, 780.0, 860.0, 1_600.0] {
            let (margin, _) = look::lane(width);
            let fit = fit(margin);
            assert!(fit.from_edge + fit.width <= margin, "over the text at {width}");
            assert!(fit.from_edge >= ScrollbarWidth::Auto.as_f32());
            assert!(fit.line < fit.long && fit.long <= fit.width);
        }
    }
}
