//! The tour's drawing: the dimmed window, the ring and the card.

use std::cell::RefCell;
use std::collections::HashMap;

use warpui::color::ColorU;
use warpui::elements::{
    Align, Border, ChildAnchor, ConstrainedBox, Container, CrossAxisAlignment, DispatchEventResult,
    Element, Empty, EventHandler, Expanded, Flex, MainAxisSize, OffsetPositioning, ParentAnchor,
    ParentElement, ParentOffsetBounds, SavePosition, Stack, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::geometry::vector::vec2f;
use warpui_core::elements::{Hoverable, MouseStateHandle};
use warpui_core::platform::Cursor;
use warpui_core::scene::{CornerRadius, Radius};

use crate::i18n::{intern_label, translate};
use crate::icons::{render_icon, AppIcon};
use crate::theme::Theme;
use crate::workspace::action::WorkspaceAction;

use super::steps::{about_chat, about_terminal, ask_keys, Step, ASK_AGENT, CHAT_OR_TERMINAL};

pub(super) const NEXT_BUTTON: &str = "tour-next-button";

/// One step as it is drawn.
pub(crate) struct Shown<'a> {
    pub theme: &'a Theme,
    pub ui: FamilyId,
    pub view_id: warpui::EntityId,
    pub hovers: &'a RefCell<HashMap<String, MouseStateHandle>>,
    pub step: &'static Step,
    pub index: usize,
    pub total: usize,
    /// Added since the person last took the tour.
    pub is_new: bool,
    /// The control it points at, and the window it is in.
    pub target: warpui::geometry::rect::RectF,
    pub window: warpui::geometry::vector::Vector2F,
}

impl Shown<'_> {
    /// Dims the window around the control and draws the card beside it.
    pub(crate) fn over(&self, root: Box<dyn Element>) -> Box<dyn Element> {
        let (theme, view_id) = (self.theme, self.view_id);
        let (width, height) = (self.window.x(), self.window.y());
        let origin = self.target.origin();
        let size = self.target.size();
        let pad = 6.0;
        let spot = (
            origin.x() - pad,
            origin.y() - pad,
            size.x() + pad * 2.0,
            size.y() + pad * 2.0,
        );

        let dim = ColorU::new(0, 0, 0, 150);
        let shade = |w: f32, h: f32| -> Box<dyn Element> {
            blocking(
                ConstrainedBox::new(
                    Container::new(Empty::new().finish())
                        .with_background_color(dim)
                        .finish(),
                )
                .with_width(w.max(0.0))
                .with_height(h.max(0.0))
                .finish(),
            )
        };
        let placed = |child: Box<dyn Element>, x: f32, y: f32| {
            (
                child,
                OffsetPositioning::offset_from_parent(
                    vec2f(x, y),
                    ParentOffsetBounds::WindowByPosition,
                    ParentAnchor::TopLeft,
                    ChildAnchor::TopLeft,
                ),
            )
        };

        let mut stack = Stack::new().with_child(root);
        let rects = [
            placed(shade(width, spot.1), 0.0, 0.0),
            placed(
                shade(width, height - (spot.1 + spot.3)),
                0.0,
                spot.1 + spot.3,
            ),
            placed(shade(spot.0, spot.3), 0.0, spot.1),
            placed(
                shade(width - (spot.0 + spot.2), spot.3),
                spot.0 + spot.2,
                spot.1,
            ),
        ];
        for (child, offset) in rects {
            stack = stack.with_positioned_overlay_child(child, offset);
        }
        let glow = ConstrainedBox::new(
            Container::new(Empty::new().finish())
                .with_border(Border::all(6.0).with_border_color(ColorU::new(
                    theme.accent.r,
                    theme.accent.g,
                    theme.accent.b,
                    36,
                )))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(14.0)))
                .finish(),
        )
        .with_width(spot.2 + 12.0)
        .with_height(spot.3 + 12.0)
        .finish();
        let (glow, offset) = placed(glow, spot.0 - 6.0, spot.1 - 6.0);
        stack = stack.with_positioned_overlay_child(glow, offset);
        let ring = ConstrainedBox::new(
            Container::new(Empty::new().finish())
                // Drawn, so a press here is on the tour and not under it.
                .with_background_color(ColorU::transparent_black())
                .with_border(Border::all(1.5).with_border_color(theme.accent))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
                .finish(),
        )
        .with_width(spot.2)
        .with_height(spot.3)
        .finish();
        let (ring, offset) = placed(blocking(ring), spot.0, spot.1);
        stack = stack.with_positioned_overlay_child(ring, offset);

        let card_width = 340.0_f32.min(width - 16.0);
        let card_height = if self.step.id == CHAT_OR_TERMINAL {
            290.0
        } else if self.step.id == ASK_AGENT {
            275.0
        } else {
            230.0
        };
        // A target taller than half the window (the pane area): sit the card
        // inside its top-right corner instead of pushing it off screen.
        let (card_x, card_y) = if spot.3 > height * 0.5 {
            (
                (spot.0 + spot.2 - card_width - 16.0).max(8.0),
                (spot.1 + 16.0).max(8.0),
            )
        } else if spot.0 + spot.2 + 14.0 + card_width <= width {
            (
                spot.0 + spot.2 + 14.0,
                (spot.1 + spot.3 / 2.0 - card_height / 2.0)
                    .clamp(8.0, (height - card_height - 8.0).max(8.0)),
            )
        } else if spot.0 - 14.0 - card_width >= 8.0 {
            (
                spot.0 - 14.0 - card_width,
                (spot.1 + spot.3 / 2.0 - card_height / 2.0)
                    .clamp(8.0, (height - card_height - 8.0).max(8.0)),
            )
        } else {
            let below = spot.1 + spot.3 + 12.0;
            let above = spot.1 - 24.0 - card_height;
            (
                (spot.0 + spot.2 / 2.0 - card_width / 2.0).clamp(8.0, width - card_width - 8.0),
                // Beside the control, never over it when there is room.
                if below + card_height + 8.0 > height && above >= 8.0 {
                    above
                } else {
                    below.min(height - card_height - 8.0).max(8.0)
                },
            )
        };
        let card = ConstrainedBox::new(self.card())
            .with_width(card_width)
            .finish();
        let card = EventHandler::new(blocking(card))
            .on_keydown(move |ctx, _, key| {
                if key.key != "escape" {
                    return DispatchEventResult::PropagateToParent;
                }
                ctx.dispatch_typed_action_for(view_id, WorkspaceAction::TourDismiss);
                DispatchEventResult::StopPropagation
            })
            .finish();
        let (card, offset) = placed(card, card_x, card_y);
        stack.with_positioned_overlay_child(card, offset).finish()
    }

    fn mouse(&self, key: &str) -> MouseStateHandle {
        self.hovers
            .borrow_mut()
            .entry(key.to_string())
            .or_default()
            .clone()
    }

    fn card(&self) -> Box<dyn Element> {
        let (theme, ui, step) = (self.theme, self.ui, self.step);
        let (index, total) = (self.index, self.total);
        let last = index + 1 >= total;
        let next = tour_button(
            theme,
            ui,
            self.view_id,
            self.mouse("tour_next"),
            if last {
                intern_label(translate("automations.agent-state.done", "Done"))
            } else {
                intern_label(translate("workspace.tour.next", "Next"))
            },
            WorkspaceAction::TourNext,
            true,
        );
        let back = (index > 0).then(|| {
            tour_button(
                theme,
                ui,
                self.view_id,
                self.mouse("tour_back"),
                intern_label(translate("workspace.tour.back", "Back")),
                WorkspaceAction::TourBack,
                false,
            )
        });
        let close = tour_button(
            theme,
            ui,
            self.view_id,
            self.mouse("tour_close"),
            "×",
            WorkspaceAction::TourDismiss,
            false,
        );
        let mut dots = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(4.0);
        for position in 0..total {
            let active = position == index;
            dots = dots.with_child(
                ConstrainedBox::new(
                    Container::new(Empty::new().finish())
                        .with_background_color(if active {
                            theme.accent
                        } else {
                            ColorU::new(
                                theme.sub_text().r,
                                theme.sub_text().g,
                                theme.sub_text().b,
                                70,
                            )
                        })
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(2.0)))
                        .finish(),
                )
                .with_width(if active { 14.0 } else { 5.0 })
                .with_height(4.0)
                .finish(),
            );
        }
        let hero = if step.id == CHAT_OR_TERMINAL {
            chat_and_terminal(theme, ui)
        } else if step.id == ASK_AGENT {
            keys_to_press(theme, ui)
        } else {
            Container::new(Align::new(render_icon(step.icon, theme.accent, 22.0)).finish())
                .with_background_color(theme.surface_1())
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
                .with_padding_top(14.0)
                .with_padding_bottom(14.0)
                .finish()
        };

        let skip = tour_button(
            theme,
            ui,
            self.view_id,
            self.mouse("tour_skip"),
            intern_label(translate("workspace.tour.skip", "Skip")),
            WorkspaceAction::TourDismiss,
            false,
        );
        let mut footer = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(dots.finish())
            .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
            .with_child(skip);
        if let Some(back) = back {
            footer = footer.with_child(back);
        }
        footer = footer.with_child(
            SavePosition::new(next, NEXT_BUTTON)
                .for_single_frame()
                .finish(),
        );

        let title = Text::new(step.title(), ui, crate::theme::type_scale::large())
            .with_color(theme.main_text())
            .with_style(Properties::default().weight(Weight::Semibold))
            .finish();
        let body = Text::new(step.body(), ui, crate::theme::type_scale::body())
            .with_color(theme.sub_text())
            .finish();
        // The picture first, unless it explains what the words announce.
        let middle = if step.id == CHAT_OR_TERMINAL {
            [title, body, hero]
        } else {
            [hero, title, body]
        };
        Container::new(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(12.0)
                .with_child(self.top(close))
                .with_children(middle)
                .with_child(footer.finish())
                .finish(),
        )
        .with_background_color(theme.popover_background())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(14.0)))
        .with_padding_left(16.0)
        .with_padding_right(16.0)
        .with_padding_top(14.0)
        .with_padding_bottom(14.0)
        .finish()
    }

    fn top(&self, close: Box<dyn Element>) -> Box<dyn Element> {
        let (theme, ui) = (self.theme, self.ui);
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(small(
                format!("{} / {}", self.index + 1, self.total),
                theme.sub_text(),
                ui,
            ));
        if self.is_new {
            row = row.with_child(
                Container::new(small(
                    translate("workspace.tour.new", "New"),
                    theme.accent,
                    ui,
                ))
                .with_border(Border::all(1.0).with_border_color(theme.accent))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
                .with_padding_left(6.0)
                .with_padding_right(6.0)
                .with_padding_top(1.0)
                .with_padding_bottom(1.0)
                .finish(),
            );
        }
        row.with_child(Expanded::new(1.0, Empty::new().finish()).finish())
            .with_child(close)
            .finish()
    }
}

fn small(text: String, color: ColorU, ui: FamilyId) -> Box<dyn Element> {
    Text::new(text, ui, crate::theme::type_scale::caption())
        .with_color(color)
        .with_style(Properties::default().weight(Weight::Medium))
        .finish()
}

/// Presses stop here, so nothing under the tour reacts to them.
fn blocking(child: Box<dyn Element>) -> Box<dyn Element> {
    EventHandler::new(child)
        .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
        .finish()
}

/// The keys of a shortcut, as large as on a keyboard.
fn keys_to_press(theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
    let keys = ask_keys();
    // "⌘I" is two keys; "Ctrl ⇧ I" has them apart already.
    let caps: Vec<String> = if keys.contains(' ') {
        keys.split(' ').map(String::from).collect()
    } else {
        keys.chars().map(String::from).collect()
    };
    let cap = |label: String| {
        Container::new(
            Text::new(label, ui, crate::theme::text_size(20.0))
                .with_color(theme.main_text())
                .with_style(Properties::default().weight(Weight::Semibold))
                .finish(),
        )
        .with_background_color(theme.popover_background())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
        .with_horizontal_padding(14.0)
        .with_vertical_padding(8.0)
        .finish()
    };
    Container::new(
        Align::new(
            Flex::row()
                .with_main_axis_size(MainAxisSize::Min)
                .with_spacing(8.0)
                .with_children(caps.into_iter().map(cap))
                .finish(),
        )
        .finish(),
    )
    .with_background_color(theme.surface_1())
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
    .with_vertical_padding(14.0)
    .finish()
}

/// The two ways an agent shows, one under the other.
fn chat_and_terminal(theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
    let row = |icon: AppIcon, name: String, about: String| {
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Start)
                .with_main_axis_size(MainAxisSize::Max)
                .with_spacing(10.0)
                .with_child(
                    Container::new(render_icon(icon, theme.accent, 16.0))
                        .with_padding_top(2.0)
                        .finish(),
                )
                .with_child(
                    Expanded::new(
                        1.0,
                        Flex::column()
                            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                            .with_spacing(2.0)
                            .with_child(
                                Text::new(name, ui, crate::theme::type_scale::body())
                                    .with_color(theme.main_text())
                                    .with_style(Properties::default().weight(Weight::Semibold))
                                    .finish(),
                            )
                            .with_child(
                                Text::new(about, ui, crate::theme::type_scale::small())
                                    .with_color(theme.sub_text())
                                    .finish(),
                            )
                            .finish(),
                    )
                    .finish(),
                )
                .finish(),
        )
        .with_background_color(theme.surface_1())
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
        .with_uniform_padding(10.0)
        .finish()
    };
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(6.0)
        .with_child(row(
            AppIcon::MessageSquare,
            translate("workspace.project_prompt.mode-chat", "Chat"),
            about_chat(),
        ))
        .with_child(row(
            AppIcon::Terminal,
            translate("workspace.render_picker.terminal", "Terminal"),
            about_terminal(),
        ))
        .finish()
}

fn tour_button(
    theme: &Theme,
    ui: FamilyId,
    view_id: warpui::EntityId,
    hover: MouseStateHandle,
    label: &str,
    action: WorkspaceAction,
    primary: bool,
) -> Box<dyn Element> {
    let label = label.to_string();
    let theme = *theme;
    Box::new(
        Hoverable::new(hover, move |state| {
            let hovered = state.is_hovered();
            let (background, foreground) = if primary {
                (
                    if hovered {
                        theme.solid_button_hover()
                    } else {
                        theme.solid_button_background()
                    },
                    theme.solid_button_text(),
                )
            } else if hovered {
                (theme.surface_1(), theme.main_text())
            } else {
                (ColorU::transparent_black(), theme.sub_text())
            };
            Container::new(
                Text::new(label.clone(), ui, crate::theme::type_scale::small())
                    .with_color(foreground)
                    .with_style(Properties::default().weight(Weight::Medium))
                    .finish(),
            )
            .with_background_color(background)
            .with_padding_left(if primary { 12.0 } else { 8.0 })
            .with_padding_right(if primary { 12.0 } else { 8.0 })
            .with_padding_top(6.0)
            .with_padding_bottom(6.0)
            .with_corner_radius(CornerRadius::with_all(crate::theme::PILL))
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(view_id, action.clone())),
    )
}
