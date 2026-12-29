//! How full the agent's memory is: the ring in the message box's foot, and
//! what fills it when pointed at.

use dragent_host::chat::ContextPart;
use warpui::color::ColorU;
use warpui::elements::{
    ChildAnchor, ConstrainedBox, Container, CrossAxisAlignment, Element,
    Expanded, Flex, Hoverable, MainAxisSize, MouseStateHandle, OffsetPositioning, ParentAnchor,
    ParentElement, ParentOffsetBounds, Stack,
};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::vec2f;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::render::{ringed, square, words};
use crate::i18n::{translate, translate_fmt};
use crate::theme::{type_scale, Theme};

/// Tokens in use, how many fit, and what they are when the agent says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Memory {
    pub used: u64,
    pub size: u64,
    pub parts: Vec<ContextPart>,
}

impl Memory {
    fn share(&self) -> f32 {
        if self.size == 0 {
            return 0.0;
        }
        (self.used as f64 / self.size as f64).clamp(0.0, 1.0) as f32
    }

    /// "42% of its memory used".
    fn label(&self) -> String {
        let percent = (self.share() * 100.0).round() as u64;
        translate_fmt(
            "chat.composer.memory-used",
            "{percent}% of its memory used",
            &[("percent", &percent.to_string())],
        )
    }

    /// The parts, biggest first.
    fn biggest_first(&self) -> Vec<&ContextPart> {
        let mut parts: Vec<_> = self.parts.iter().collect();
        parts.sort_by_key(|part| std::cmp::Reverse(part.tokens));
        parts
    }
}

/// "84k", "1.2M".
pub fn count(tokens: u64) -> String {
    match tokens {
        ..1_000 => tokens.to_string(),
        1_000..10_000 => format!("{:.1}k", tokens as f64 / 1_000.0),
        10_000..1_000_000 => format!("{:.0}k", tokens as f64 / 1_000.0),
        _ => format!("{:.1}M", tokens as f64 / 1_000_000.0),
    }
}

/// The agent's names are English: the ones we know get our own words.
fn name(part: &ContextPart) -> String {
    match part.id.as_str() {
        "system_prompt" => translate("chat.memory.instructions", "Built-in instructions"),
        "system_tools" => translate("chat.memory.tools", "Built-in tools"),
        "mcp_tools" => translate("chat.memory.mcp", "MCP tools"),
        "custom_agents" | "agents" => translate("chat.memory.agents", "Subagents"),
        "memory_files" => translate("chat.memory.files", "Instruction files"),
        "skills" => translate("chat.memory.skills", "Skills"),
        "messages" => translate("chat.memory.messages", "Messages"),
        "cached" => translate("chat.memory.earlier", "Earlier messages"),
        "input" => translate("chat.memory.new", "New messages"),
        "output" => translate("chat.memory.output", "Reply and thinking"),
        _ => part.name.as_str().into(),
    }
    .to_string()
}

fn row(left: String, right: String, font: FamilyId, colors: (ColorU, ColorU)) -> Box<dyn Element> {
    Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(12.0)
        .with_child(Expanded::new(1.0, words(left, font, type_scale::small(), colors.0).finish()).finish())
        .with_child(words(right, font, type_scale::small(), colors.1).finish())
        .finish()
}

fn card(memory: &Memory, font: FamilyId, theme: &Theme) -> Box<dyn Element> {
    let total = translate_fmt(
        "chat.memory.of",
        "{used} of {size}",
        &[("used", &count(memory.used)), ("size", &count(memory.size))],
    );
    let head = row(memory.label(), total, font, (theme.main_text(), theme.sub_text()));
    let mut body = Flex::column().with_spacing(5.0).with_child(head);
    if !memory.parts.is_empty() {
        body = body.with_child(
            Container::new(
                ConstrainedBox::new(warpui::elements::Empty::new().finish())
                    .with_height(1.0)
                    .finish(),
            )
            .with_background_color(theme.outline())
            .finish(),
        );
    }
    for part in memory.biggest_first() {
        body = body.with_child(row(
            name(part),
            count(part.tokens),
            font,
            (theme.sub_text(), theme.sub_text()),
        ));
    }
    let card = Container::new(body.with_main_axis_size(MainAxisSize::Min).finish())
        .with_background_color(theme.float_surface())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
        .with_padding_left(10.0)
        .with_padding_right(10.0)
        .with_padding_top(7.0)
        .with_padding_bottom(7.0)
        .finish();
    ConstrainedBox::new(card)
        .with_width(crate::theme::scaled(270.0))
        .finish()
}

/// A small ring filling as the agent's memory does.
pub(super) fn ring(
    memory: &Memory,
    hover: MouseStateHandle,
    focused: bool,
    font: FamilyId,
    theme: Theme,
) -> Box<dyn Element> {
    let share = memory.share();
    let color = if share > 0.95 {
        theme.ui_red()
    } else if share > 0.8 {
        theme.ui_yellow()
    } else {
        theme.sub_text()
    };
    let memory = memory.clone();
    Hoverable::new(hover, move |state| {
        let ring = crate::workspace::usage_ring::UsageRing {
            child: square(15.0, ColorU::transparent_black(), 0.0),
            rings: vec![(share, color)],
            track: theme.outline(),
            stroke: 2.2,
            start: 0.0,
            origin: None,
            size: None,
        };
        let cell = Container::new(ring.finish()).with_uniform_padding(5.0).finish();
        let cell = ringed(cell, focused, 13.0, &theme);
        if !(state.is_hovered() || focused) {
            return cell;
        }
        Stack::new()
            .with_child(cell)
            .with_positioned_overlay_child(
                card(&memory, font, &theme),
                OffsetPositioning::offset_from_parent(
                    vec2f(0.0, -8.0),
                    ParentOffsetBounds::WindowByPosition,
                    ParentAnchor::TopRight,
                    ChildAnchor::BottomRight,
                ),
            )
            .finish()
    })
    .finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory(used: u64, size: u64) -> Memory {
        Memory { used, size, parts: Vec::new() }
    }

    #[test]
    fn says_how_full_the_memory_is() {
        assert_eq!(memory(84_000, 200_000).label(), "42% of its memory used");
        assert_eq!(memory(5, 0).label(), "0% of its memory used");
        assert_eq!(memory(300, 200).label(), "100% of its memory used");
    }

    #[test]
    fn counts_stay_short() {
        let words = [950, 3_598, 84_400, 1_000_000].map(count);
        assert_eq!(words, ["950", "3.6k", "84k", "1.0M"]);
    }

    #[test]
    fn the_biggest_part_comes_first() {
        let part = |id: &str, tokens| ContextPart { id: id.into(), name: id.into(), tokens };
        let memory = Memory { used: 9, size: 10, parts: vec![part("skills", 2), part("messages", 7)] };
        let ids: Vec<_> = memory.biggest_first().iter().map(|p| p.id.clone()).collect();
        assert_eq!(ids, ["messages", "skills"]);
        assert_eq!(name(&part("Something new", 1)), "Something new");
    }
}
