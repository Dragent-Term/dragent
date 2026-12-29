//! The words selected in a block: where the pointer went for them, and the
//! small bar beside them with what can be done.

use warpui::elements::{
    Container, CrossAxisAlignment, Element, Flex, Hoverable, MainAxisSize, ParentElement, Text,
};
use warpui::event::DispatchedEvent;
use warpui::geometry::rect::RectF;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::platform::Cursor;
use warpui::{
    AfterLayoutContext, AppContext, Event, EventContext, LayoutContext, PaintContext,
    SizeConstraint,
};
use warpui_core::elements::{Point, SelectableElement};
use warpui_core::scene::{Border, ClipBounds, CornerRadius, DropShadow, Radius};

use super::card::Card;
use crate::i18n::translate;
use crate::icons::{render_icon, AppIcon};
use crate::terminal::view::actions::{BlockAct, TerminalAction};
use crate::terminal::view::agent_show::{AgentShow, Press, Pressed};
use crate::theme::text_size;

/// Between the words and the bar.
const GAP: f32 = 10.0;

impl Card<'_> {
    /// `block`, with the bar when words of it are selected.
    pub(super) fn with_words(&self, block: Box<dyn Element>, show: &AgentShow) -> Box<dyn Element> {
        let chosen = show
            .chosen
            .as_ref()
            .filter(|chosen| chosen.turn == self.card.turn);
        Box::new(Words {
            child: block,
            turn: self.card.turn,
            pressed: show.pressed.clone(),
            bar: chosen.map(|chosen| (self.word_bar(), chosen.from, chosen.to)),
        })
    }

    fn word_bar(&self) -> Box<dyn Element> {
        let theme = self.ctx.theme;
        let mut row = Flex::row()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(2.0)
            .with_child(self.word_button(
                AppIcon::Copy,
                translate("chat.highlight.copy", "Copy"),
                BlockAct::CopyWords,
            ))
            .with_child(self.word_button(
                AppIcon::Quote,
                translate("chat.highlight.quote", "Quote"),
                BlockAct::QuoteWords,
            ));
        if cfg!(not(target_family = "wasm")) {
            let label = translate("chat.reply.read-aloud", "Read aloud");
            row = row.with_child(self.word_button(
                AppIcon::Asset("icons/speaker.svg"),
                label,
                BlockAct::ReadWords,
            ));
        }
        Container::new(row.finish())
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

    fn word_button(&self, icon: AppIcon, label: String, act: BlockAct) -> Box<dyn Element> {
        let (theme, ui) = (self.ctx.theme, self.ui());
        let (key, act) = (
            self.key(&format!("block-words-{act:?}")),
            self.on_block(act),
        );
        Hoverable::new(self.ctx.mouse_state(&key), move |state| {
            let row = Flex::row()
                .with_main_axis_size(MainAxisSize::Min)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.0)
                .with_child(render_icon(icon, theme.sub_text(), 12.0))
                .with_child(
                    Text::new(label, ui, text_size(12.5))
                        .with_color(theme.main_text())
                        .soft_wrap(false)
                        .finish(),
                );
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
        // On the press: letting go would first take the selection away.
        .on_mouse_down(move |event, _, _| event.dispatch_typed_action(act.clone()))
        .finish()
    }
}

/// A block that notes where the pointer is pressed in it.
struct Words {
    child: Box<dyn Element>,
    turn: u64,
    pressed: Pressed,
    bar: Option<(Box<dyn Element>, Vector2F, Vector2F)>,
}

/// Where a bar of size `bar` goes in a block of size `block`: over the words
/// from `from` to `to`, or under them where there is no room.
fn beside(from: Vector2F, to: Vector2F, bar: Vector2F, block: Vector2F) -> Vector2F {
    let top = from.y().min(to.y()) - GAP - bar.y();
    let y = if top >= 0.0 {
        top
    } else {
        from.y().max(to.y()) + GAP
    };
    let x = (from.x() + to.x() - bar.x()) / 2.0;
    vec2f(x.min(block.x() - bar.x()).max(0.0), y)
}

impl Element for Words {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let size = self.child.layout(constraint, ctx, app);
        if let Some((bar, ..)) = &mut self.bar {
            bar.layout(
                SizeConstraint::new(Vector2F::zero(), vec2f(size.x(), f32::INFINITY)),
                ctx,
                app,
            );
        }
        size
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.child.after_layout(ctx, app);
        if let Some((bar, ..)) = &mut self.bar {
            bar.after_layout(ctx, app);
        }
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.child.paint(origin, ctx, app);
        let block = self.child.size().unwrap_or_default();
        if let Some((bar, from, to)) = &mut self.bar {
            let at = beside(*from, *to, bar.size().unwrap_or_default(), block);
            ctx.scene.start_layer(ClipBounds::ActiveLayer);
            bar.paint(origin + at, ctx, app);
            ctx.scene.stop_layer();
        }
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        if let Some((bar, ..)) = &mut self.bar {
            if bar.dispatch_event(event, ctx, app) {
                return true;
            }
        }
        if let (Some(origin), Some(size)) = (self.child.origin(), self.child.size()) {
            if let Event::LeftMouseDown { position, .. } = event.raw_event() {
                if self.bar.is_some() {
                    ctx.dispatch_typed_action(TerminalAction::OnBlock(
                        self.turn,
                        BlockAct::ForgetWords,
                    ));
                }
                if RectF::new(origin.xy(), size).contains_point(*position) {
                    self.pressed.set(Some(Press {
                        turn: self.turn,
                        block: origin.xy(),
                        from: *position,
                        to: *position,
                    }));
                } else if self
                    .pressed
                    .get()
                    .is_some_and(|press| press.turn == self.turn)
                {
                    self.pressed.set(None);
                }
            }
        }
        self.child.dispatch_event(event, ctx, app)
    }

    fn size(&self) -> Option<Vector2F> {
        self.child.size()
    }

    fn origin(&self) -> Option<Point> {
        self.child.origin()
    }

    fn as_selectable_element(&self) -> Option<&dyn SelectableElement> {
        self.child.as_selectable_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_stays_in_the_block_and_off_the_words() {
        let (bar, block) = (vec2f(200.0, 30.0), vec2f(500.0, 300.0));
        assert_eq!(
            beside(vec2f(200.0, 100.0), vec2f(300.0, 120.0), bar, block),
            vec2f(150.0, 60.0)
        );
        assert_eq!(
            beside(vec2f(0.0, 10.0), vec2f(20.0, 20.0), bar, block),
            vec2f(0.0, 30.0),
            "no room above"
        );
        assert_eq!(
            beside(vec2f(480.0, 100.0), vec2f(490.0, 100.0), bar, block).x(),
            300.0
        );
    }
}
