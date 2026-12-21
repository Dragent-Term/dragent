//! The first-run guided tour: a dimmed window with a spotlight on one control
//! at a time and a small card explaining it.
//!
//! Steps anchor to `SavePosition` ids already saved by the UI, so the tour
//! points at the real control. Steps whose anchor is not on screen are
//! skipped, and the tour is shown once (its "seen" flag lives in
//! [`crate::setup::settings::UiSettings`]).

use warpui::color::ColorU;
use warpui::elements::{
    Align, Border, ChildAnchor, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty,
    Expanded, Flex, MainAxisAlignment, MainAxisSize, OffsetPositioning, ParentAnchor,
    ParentElement, ParentOffsetBounds, Stack, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::geometry::vector::vec2f;
use warpui::{AppContext, ViewContext};
use warpui_core::elements::{Hoverable, MouseStateHandle};
use warpui_core::platform::Cursor;
use warpui_core::scene::{CornerRadius, Radius};

use crate::icons::{render_icon, AppIcon};
use crate::theme::Theme;

use super::action::WorkspaceAction;
use super::view::WorkspaceView;

pub(crate) struct TourStep {
    pub anchor: &'static str,
    pub icon: AppIcon,
    pub title: &'static str,
    pub body: &'static str,
}

pub(crate) const TOUR_STEPS: &[TourStep] = &[
    TourStep {
        anchor: "rail-home",
        icon: AppIcon::Layers,
        title: "The rail",
        body: "Workspaces, tasks, code reviews, automations and Agent Coordination live here.",
    },
    TourStep {
        anchor: super::header::NEW_TAB_BUTTON_POSITION,
        icon: AppIcon::Terminal,
        title: "Open a tab",
        body: "The + opens a new terminal, agent or browser tab. Each tab keeps its own panes and layout.",
    },
    TourStep {
        anchor: super::view_render::PANE_AREA_TAG,
        icon: AppIcon::Agent,
        title: "Your workspace",
        body: "Run commands and agents here. Split panes, or switch tabs without losing your layout.",
    },
    TourStep {
        anchor: "workspace_right_panel",
        icon: AppIcon::LayoutRight,
        title: "The right sidebar",
        body: "Files, Changes, Review, Search and the Browser stay open beside your work as you switch tabs.",
    },
    TourStep {
        anchor: "prompt_add",
        icon: AppIcon::Agent,
        title: "The prompt",
        body: "Describe what you want done, or attach files and links. The agent works in this workspace.",
    },
];

impl WorkspaceView {
    fn tour_mouse(&self, key: &str) -> MouseStateHandle {
        self.tour_mouse_states
            .borrow_mut()
            .entry(key.to_string())
            .or_default()
            .clone()
    }

    /// Replay from Settings: close it and show the tour over the workspace.
    pub(crate) fn tour_start(&mut self, ctx: &mut ViewContext<Self>) {
        self.tour_step = Some(0);
        self.close_settings(ctx);
        ctx.notify();
    }

    pub(crate) fn tour_next(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(step) = self.tour_step else {
            return;
        };
        if step + 1 >= TOUR_STEPS.len() {
            self.tour_dismiss(ctx);
        } else {
            self.tour_step = Some(step + 1);
            ctx.notify();
        }
    }

    pub(crate) fn tour_back(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(step) = self.tour_step else {
            return;
        };
        self.tour_step = Some(step.saturating_sub(1));
        ctx.notify();
    }

    pub(crate) fn tour_dismiss(&mut self, ctx: &mut ViewContext<Self>) {
        self.tour_step = None;
        let mut settings = crate::setup::settings::UiSettings::load();
        settings.app_tour_seen = true;
        settings.save();
        ctx.notify();
    }

    /// Dim the window around the current step's anchor and draw its card.
    pub(crate) fn render_tour_overlay(
        &self,
        app: &AppContext,
        theme: &Theme,
        ui: FamilyId,
        root: Box<dyn Element>,
    ) -> Box<dyn Element> {
        let Some(start) = self.tour_step else {
            return root;
        };
        // Skip steps whose control is not on screen.
        let mut chosen = None;
        for (index, step) in TOUR_STEPS.iter().enumerate().skip(start) {
            if let Some(rect) =
                app.element_position_by_id_at_last_frame(self.window_id, step.anchor)
            {
                if rect.width() > 0.0 && rect.height() > 0.0 {
                    chosen = Some((index, rect));
                    break;
                }
            }
        }
        let Some((index, rect)) = chosen else {
            return root;
        };
        let Some(window) = app.windows().platform_window(self.window_id) else {
            return root;
        };
        let window_size = window.size();
        let (width, height) = (window_size.x(), window_size.y());
        let origin = rect.origin();
        let size = rect.size();
        let pad = 6.0;
        let spot = (
            origin.x() - pad,
            origin.y() - pad,
            size.x() + pad * 2.0,
            size.y() + pad * 2.0,
        );

        let dim = ColorU::new(0, 0, 0, 150);
        let shade = |w: f32, h: f32| -> Box<dyn Element> {
            ConstrainedBox::new(
                Container::new(Empty::new().finish())
                    .with_background_color(dim)
                    .finish(),
            )
            .with_width(w.max(0.0))
            .with_height(h.max(0.0))
            .finish()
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
                .with_border(Border::all(1.5).with_border_color(theme.accent))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
                .finish(),
        )
        .with_width(spot.2)
        .with_height(spot.3)
        .finish();
        let (ring, offset) = placed(ring, spot.0, spot.1);
        stack = stack.with_positioned_overlay_child(ring, offset);

        let step = &TOUR_STEPS[index];
        let last = index + 1 >= TOUR_STEPS.len();
        let card_width = 340.0_f32.min(width - 16.0);
        let card_height = 230.0;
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
            (
                (spot.0 + spot.2 / 2.0 - card_width / 2.0).clamp(8.0, width - card_width - 8.0),
                (spot.1 + spot.3 + 12.0)
                    .min(height - card_height - 8.0)
                    .max(8.0),
            )
        };
        let card = ConstrainedBox::new(self.tour_card(theme, ui, index, last))
            .with_width(card_width)
            .finish();
        let (card, offset) = placed(card, card_x, card_y);
        stack.with_positioned_overlay_child(card, offset).finish()
    }

    fn tour_card(&self, theme: &Theme, ui: FamilyId, index: usize, last: bool) -> Box<dyn Element> {
        let step = &TOUR_STEPS[index];
        let total = TOUR_STEPS.len();
        let next = tour_button(
            theme,
            ui,
            self.workspace_view_id,
            self.tour_mouse("tour_next"),
            if last { "Done" } else { "Next" },
            WorkspaceAction::TourNext,
            true,
        );
        let back = (index > 0).then(|| {
            tour_button(
                theme,
                ui,
                self.workspace_view_id,
                self.tour_mouse("tour_back"),
                "Back",
                WorkspaceAction::TourBack,
                false,
            )
        });
        let close = tour_button(
            theme,
            ui,
            self.workspace_view_id,
            self.tour_mouse("tour_close"),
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
        let hero = Container::new(Align::new(render_icon(step.icon, theme.accent, 22.0)).finish())
            .with_background_color(theme.surface_1())
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
            .with_padding_top(14.0)
            .with_padding_bottom(14.0)
            .finish();

        let skip = tour_button(
            theme,
            ui,
            self.workspace_view_id,
            self.tour_mouse("tour_skip"),
            "Skip",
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
        footer = footer.with_child(next);

        Container::new(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(12.0)
                .with_child(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(8.0)
                        .with_child(
                            Text::new(
                                format!("{} / {total}", index + 1),
                                ui,
                                crate::theme::type_scale::caption(),
                            )
                            .with_color(theme.sub_text())
                            .with_style(Properties::default().weight(Weight::Medium))
                            .finish(),
                        )
                        .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
                        .with_child(close)
                        .finish(),
                )
                .with_child(hero)
                .with_child(
                    Text::new(
                        step.title.to_string(),
                        ui,
                        crate::theme::type_scale::large(),
                    )
                    .with_color(theme.main_text())
                    .with_style(Properties::default().weight(Weight::Semibold))
                    .finish(),
                )
                .with_child(
                    Text::new(step.body.to_string(), ui, crate::theme::type_scale::body())
                        .with_color(theme.sub_text())
                        .finish(),
                )
                .with_child(footer.finish())
                .finish(),
        )
        .with_background_color(theme.surface_2())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(14.0)))
        .with_padding_left(16.0)
        .with_padding_right(16.0)
        .with_padding_top(14.0)
        .with_padding_bottom(14.0)
        .finish()
    }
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
                        theme.accent_hover()
                    } else {
                        theme.accent
                    },
                    theme.accent_text(),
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
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(view_id, action.clone())),
    )
}
