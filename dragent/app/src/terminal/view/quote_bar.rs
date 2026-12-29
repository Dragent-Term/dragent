//! The bar over words highlighted in the terminal: ask its agent about them.

use std::cell::Cell;
use std::rc::Rc;

use warpui::elements::{
    Border, ChildAnchor, Container, CornerRadius, CrossAxisAlignment, DropShadow, Element, Flex,
    Hoverable, MainAxisSize, OffsetPositioning, ParentAnchor, ParentElement, ParentOffsetBounds,
    Radius, Stack, Text,
};
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::platform::Cursor;
use warpui::{AppContext, ReadModel, ViewContext};

use super::terminal_view::TerminalView;
use crate::terminal::suggestion::key_name;
use crate::terminal::view::actions::{SuggestAct, TerminalAction};
use crate::theme::type_scale;

/// How far the bar keeps from the line it is about.
const GAP: f32 = 16.0;
/// The room the bar needs over the words.
const ROOM: f32 = 48.0;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct QuoteBar {
    words: String,
    /// Where the highlighting ended, in the pane.
    at: Vector2F,
}

/// Where the pointer was in the window when the highlight last grew.
pub(crate) type HighlightEnd = Rc<Cell<Vector2F>>;

impl TerminalView {
    /// The words highlighted in the output, or in a program on the screen.
    pub(crate) fn highlighted_words(&self, app: &AppContext) -> Option<String> {
        let blocks = self
            .block_selected_text
            .read()
            .clone()
            .filter(|words| !words.trim().is_empty());
        blocks.or_else(|| {
            self.model
                .read(app, |model, _| model.selected_text())
                .filter(|words| !words.trim().is_empty())
        })
    }

    /// `words` were just highlighted.
    pub(crate) fn show_quote_bar(&mut self, words: &str, ctx: &mut ViewContext<Self>) {
        self.quote_bar = None;
        if !self.suggests()
            || self.uses_agent_transcript()
            || self.side_selectable_has(words)
            || words.trim().is_empty()
        {
            return;
        }
        let Some(pane) = ctx.element_position_by_id(self.pane_save_position_id()) else {
            return;
        };
        let at = self.highlight_end.get() - pane.origin();
        self.quote_bar = Some(QuoteBar {
            words: words.to_string(),
            at,
        });
        ctx.notify();
    }

    /// The words are of a panel at the side, not of the output.
    fn side_selectable_has(&self, words: &str) -> bool {
        self.block_selected_text.read().as_deref() != Some(words)
    }

    pub(crate) fn with_quote_bar(
        &self,
        root: Box<dyn Element>,
        app: &AppContext,
    ) -> Box<dyn Element> {
        // It goes with the highlight.
        let bar = self
            .quote_bar
            .as_ref()
            .filter(|bar| self.block_selected_text.read().as_deref() == Some(bar.words.as_str()));
        let Some(bar) = bar else {
            return root;
        };
        let (at, anchor) = match bar.at.y() >= ROOM {
            true => (
                vec2f(bar.at.x(), bar.at.y() - GAP),
                ChildAnchor::BottomMiddle,
            ),
            false => (vec2f(bar.at.x(), bar.at.y() + GAP), ChildAnchor::TopMiddle),
        };
        let offset = OffsetPositioning::offset_from_parent(
            at,
            ParentOffsetBounds::ParentByPosition,
            ParentAnchor::TopLeft,
            anchor,
        );
        Stack::new()
            .with_child(root)
            .with_positioned_child(self.quote_button(&bar.words, app), offset)
            .finish()
    }

    fn quote_button(&self, words: &str, app: &AppContext) -> Box<dyn Element> {
        let ctx = self.block_render_context(app);
        let (theme, ui, words) = (
            ctx.theme,
            crate::fonts::ui_role(ctx.mono),
            words.to_string(),
        );
        let agent = self.terminal_agent();
        let label = match agent {
            Some(agent) => crate::i18n::translate_fmt(
                "terminal.suggest.ask-agent",
                "Ask {agent}",
                &[("agent", agent.label())],
            ),
            None => crate::i18n::translate("terminal.suggest.ask-button", "Ask"),
        };
        let button = Hoverable::new(ctx.mouse_state("quote-to-agent"), move |state| {
            let mut row = Flex::row()
                .with_main_axis_size(MainAxisSize::Min)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.0);
            if let Some(agent) = agent {
                row = row.with_child(crate::workspace::prompt_agent_image(
                    agent, &theme, 13.0, 1.0,
                ));
            }
            let words = |words: String, ink| {
                Text::new(words, ui, type_scale::small())
                    .with_color(ink)
                    .soft_wrap(false)
                    .finish()
            };
            let row = row
                .with_child(words(label, theme.main_text()))
                .with_child(words(
                    key_name(SuggestAct::Ask).to_string(),
                    theme.sub_text(),
                ));
            Container::new(row.finish())
                .with_horizontal_padding(8.0)
                .with_vertical_padding(5.0)
                .with_background_color(if state.is_hovered() {
                    theme.surface_3()
                } else {
                    theme.surface_2()
                })
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
                .finish()
        })
        .with_cursor(Cursor::PointingHand)
        // On the press: letting go would first take the highlight away.
        .on_mouse_down(move |event, _, _| {
            event.dispatch_typed_action(TerminalAction::QuoteToAgent {
                text: words.clone(),
            })
        });
        Container::new(button.finish())
            .with_uniform_padding(3.0)
            .with_background_color(theme.surface_2())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
            .with_drop_shadow(DropShadow {
                color: theme.shadow(90),
                offset: vec2f(0.0, 3.0),
                blur_radius: 14.0,
                spread_radius: 0.0,
            })
            .finish()
    }

    fn terminal_agent(&self) -> Option<crate::workspace::PromptAgent> {
        #[cfg(not(target_family = "wasm"))]
        return crate::agent::terminal_helper::agent();
        #[cfg(target_family = "wasm")]
        None
    }
}
