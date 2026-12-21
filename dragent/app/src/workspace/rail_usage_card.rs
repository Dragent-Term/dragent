//! The card a rail usage ring opens on hover: the account and its plan,
//! each limit window as a "left" bar with a pace marker, whether the
//! current pace lasts until the reset, and (folded under Details) the
//! agent's recent token use on this computer.

use std::cell::RefCell;
use std::collections::HashMap;

use dragent_host::agent_usage::Window;
use dragent_host::token_usage::{compact_count, Recent};
use warpui::color::ColorU;
use warpui::elements::{
    ChildAnchor, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded, Flex,
    OffsetPositioning, ParentElement, Point, PositionedElementAnchor,
    PositionedElementOffsetBounds, Shrinkable, SizeConstraint, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::geometry::rect::RectF;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::{AfterLayoutContext, AppContext, EntityId, EventContext, LayoutContext, PaintContext};
use warpui_core::elements::{DispatchEventResult, EventHandler, Hoverable, MouseStateHandle};
use warpui_core::event::DispatchedEvent;
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, DropShadow, Radius};

use super::app_rail::RailUsage;
use super::WorkspaceAction;
use crate::icons::{render_icon, AppIcon};
use crate::theme::{text_size, Theme};

type States = RefCell<HashMap<String, MouseStateHandle>>;

const CARD_WIDTH: f32 = 256.0;
const CARD_PADDING: f32 = 10.0;
const CARD_RADIUS: f32 = 10.0;
const SECTION_GAP: f32 = 8.0;
const ROW_GAP: f32 = 6.0;
const ROW_INNER_GAP: f32 = 4.0;
const BAR_HEIGHT: f32 = 6.0;
const MARKER_CUT: f32 = 8.0;
const MARKER_LINE: f32 = 2.0;
const DOT: f32 = 6.0;
/// Text sizes: the app's UI size and its small size.
const UI: f32 = 13.0;
const SMALL: f32 = 11.0;

/// Token ranges under Details: today, the last 7 days, the last 30 days.
pub(crate) const RECENT_RANGES: [(&str, i32); 3] = [("24h", 1), ("7d", 7), ("30d", 30)];

/// Unix seconds now.
pub(crate) fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or_default()
}

// ── Pace ─────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PaceStatus {
    Ahead,
    OnTrack,
    Behind,
}

/// How a window's use compares with an even spend over the window.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pace {
    /// Percent that would be left at this point with an even spend: where
    /// the marker sits.
    pub expected_remaining: f64,
    pub status: PaceStatus,
    /// "3% in reserve", "4% in deficit", or nothing.
    pub delta: String,
    /// "Lasts until reset", "Runs out in 2h 10m", "Limit reached", or nothing.
    pub outlook: String,
}

/// Minutes in a window by its label, when the length is known.
fn window_minutes(label: &str) -> Option<i64> {
    match label {
        "5-hour" => Some(300),
        "Weekly" => Some(10_080),
        "Daily" => Some(1_440),
        _ => None,
    }
}

/// "2d 4h", "2h 10m", "35m", "<1m".
fn duration(seconds: i64) -> String {
    let (days, hours, minutes) = (
        seconds / 86_400,
        seconds % 86_400 / 3_600,
        seconds % 3_600 / 60,
    );
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {minutes}m")
    } else if minutes > 0 {
        format!("{minutes}m")
    } else {
        "<1m".into()
    }
}

pub(crate) fn pace(window: &Window, now: i64) -> Option<Pace> {
    let length = window_minutes(&window.label)? * 60;
    let reset = window.resets_at?;
    let start = reset - length;
    if now < start || now > reset {
        return None;
    }
    let fraction = ((now - start) as f64 / length as f64).max(0.05);
    let used = window.used_percent.clamp(0.0, 100.0);
    let expected_used = fraction * 100.0;
    let projected = if used == 0.0 { 0.0 } else { used / fraction };
    let status = if used >= 100.0 {
        PaceStatus::Behind
    } else if used == 0.0 || projected <= 80.0 {
        PaceStatus::Ahead
    } else if projected <= 100.0 {
        PaceStatus::OnTrack
    } else {
        PaceStatus::Behind
    };
    let delta = (used - expected_used).round() as i64;
    let delta = match delta {
        d if d > 0 => format!("{d}% in deficit"),
        d if d < 0 => format!("{}% in reserve", -d),
        _ => String::new(),
    };
    let outlook = match status {
        PaceStatus::Ahead | PaceStatus::OnTrack => "Lasts until reset".to_string(),
        PaceStatus::Behind if used >= 100.0 => "Limit reached".to_string(),
        PaceStatus::Behind => {
            let per_second = projected / length as f64;
            let runs_out = ((100.0 - used) / per_second) as i64;
            if runs_out < reset - now {
                format!("Runs out in {}", duration(runs_out))
            } else {
                String::new()
            }
        }
    };
    Some(Pace {
        expected_remaining: 100.0 - expected_used,
        status,
        delta,
        outlook,
    })
}

/// Rows in card order: 5-hour, Weekly, then the rest as reported.
pub(crate) fn ordered_windows(windows: &[Window]) -> Vec<&Window> {
    let rank = |window: &&Window| match window.label.as_str() {
        "5-hour" => 0,
        "Weekly" => 1,
        _ => 2,
    };
    let mut rows: Vec<&Window> = windows.iter().collect();
    rows.sort_by_key(rank);
    rows
}

fn row_label(label: &str) -> &str {
    if label == "5-hour" {
        "5h"
    } else {
        label
    }
}

/// Bar fill by what is left: green, then orange, then red.
fn bar_tone(theme: &Theme, remaining: f64) -> ColorU {
    if remaining <= 10.0 {
        theme.ui_red()
    } else if remaining <= 25.0 {
        theme.ui_orange()
    } else {
        theme.ui_green()
    }
}

fn pace_tone(theme: &Theme, status: PaceStatus) -> ColorU {
    match status {
        PaceStatus::Ahead => theme.ui_green(),
        PaceStatus::OnTrack => theme.ui_orange(),
        PaceStatus::Behind => theme.ui_red(),
    }
}

/// "pro" → "Pro", "max_20x" → "Max 20x".
fn plan_label(plan: &str) -> String {
    let plan = plan.replace(['_', '-'], " ");
    let mut chars = plan.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

// ── Pieces ───────────────────────────────────────────────────────────────────

fn label(
    value: impl Into<String>,
    font: FamilyId,
    size: f32,
    color: ColorU,
    medium: bool,
) -> Box<dyn Element> {
    let text = Text::new(value.into(), font, text_size(size))
        .with_color(color)
        .soft_wrap(false);
    if medium {
        text.with_style(Properties::default().weight(Weight::Medium))
            .finish()
    } else {
        text.finish()
    }
}

fn spread(left: Box<dyn Element>, right: Box<dyn Element>) -> Box<dyn Element> {
    Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_child(left)
        .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
        .with_child(right)
        .finish()
}

fn dot(color: ColorU) -> Box<dyn Element> {
    ConstrainedBox::new(
        Container::new(Empty::new().finish())
            .with_background_color(color)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(DOT / 2.0)))
            .finish(),
    )
    .with_width(DOT)
    .with_height(DOT)
    .finish()
}

/// "● Weekly · outer   ● 5h · inner", each dot in its ring's tone.
fn legend(ring: &RailUsage, theme: &Theme, font: FamilyId) -> Box<dyn Element> {
    let mut row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(12.0);
    for (index, remaining) in ring.rings.iter().take(2).enumerate() {
        let name = ring
            .ring_labels
            .get(index)
            .map(|label| row_label(label))
            .unwrap_or_default();
        let place = if index == 0 { "outer" } else { "inner" };
        row = row.with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(5.0)
                .with_child(dot(super::app_rail::remaining_color(theme, *remaining)))
                .with_child(label(
                    format!("{name} · {place}"),
                    font,
                    SMALL,
                    theme.sub_text(),
                    false,
                ))
                .finish(),
        );
    }
    row.finish()
}

fn limit_row(window: &Window, now: i64, theme: &Theme, font: FamilyId) -> Box<dyn Element> {
    let remaining = (100.0 - window.used_percent).clamp(0.0, 100.0);
    let left = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.0)
        .with_child(label(
            row_label(&window.label),
            font,
            SMALL,
            theme.main_text(),
            true,
        ))
        .with_child(label(
            format!("{remaining:.0}% left"),
            font,
            SMALL,
            theme.main_text(),
            false,
        ))
        .finish();
    let resets = window
        .resets_at
        .map(|at| format!("Resets {}", crate::settings::usage::resets_in(at, now)))
        .unwrap_or_default();
    let pace = pace(window, now);
    let marker = pace
        .as_ref()
        .filter(|_| remaining > 0.0 && remaining < 100.0)
        .map(|pace| {
            (
                (pace.expected_remaining / 100.0) as f32,
                pace_tone(theme, pace.status),
            )
        });
    let mut row = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(ROW_INNER_GAP)
        .with_child(spread(
            left,
            label(resets, font, SMALL, theme.sub_text(), false),
        ))
        .with_child(Box::new(UsageBar {
            remaining: (remaining / 100.0) as f32,
            fill: bar_tone(theme, remaining),
            track: theme.usage_bar_track(),
            cut: theme.sidebar_menu_background(),
            marker,
            origin: None,
            size: None,
        }));
    if let Some(pace) = pace.filter(|pace| !pace.delta.is_empty() || !pace.outlook.is_empty()) {
        row = row.with_child(spread(
            label(pace.delta, font, SMALL, theme.sub_text(), false),
            label(pace.outlook, font, SMALL, theme.disabled_text(), false),
        ));
    }
    row.finish()
}

fn details_toggle(
    open: bool,
    theme: &Theme,
    font: FamilyId,
    view_id: EntityId,
    mouse: MouseStateHandle,
) -> Box<dyn Element> {
    let theme = *theme;
    Hoverable::new(mouse, move |state| {
        let ink = if state.is_hovered() {
            theme.main_text()
        } else {
            theme.sub_text()
        };
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(4.0)
            .with_child(render_icon(
                if open {
                    AppIcon::ChevronDown
                } else {
                    AppIcon::ChevronRight
                },
                ink,
                12.0,
            ))
            .with_child(label("Details", font, SMALL, ink, false))
            .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| {
        ctx.dispatch_typed_action_for(view_id, WorkspaceAction::ToggleRailUsageDetails)
    })
    .finish()
}

fn recent_rows(recent: &[Recent; 3], theme: &Theme, font: FamilyId) -> Box<dyn Element> {
    let mut rows = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(ROW_GAP);
    for ((name, _), totals) in RECENT_RANGES.iter().zip(recent) {
        let sessions = match totals.sessions {
            1 => "1 recent session".to_string(),
            n => format!("{n} recent sessions"),
        };
        rows = rows.with_child(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(1.0)
                .with_child(spread(
                    label(*name, font, SMALL, theme.main_text(), true),
                    label(
                        format!("{} tokens", compact_count(totals.tokens)),
                        font,
                        SMALL,
                        theme.sub_text(),
                        false,
                    ),
                ))
                .with_child(label(sessions, font, SMALL, theme.disabled_text(), false))
                .finish(),
        );
    }
    rows.finish()
}

/// What the card says when an account has no limits to show: the live
/// check's note, or, when nothing at all is known, when they will appear.
fn pending_text(ring: &RailUsage) -> &str {
    if let Some(note) = ring.note.as_deref() {
        note
    } else {
        dragent_host::agent_usage::pending_text(ring.agent.command_key())
    }
}

// ── Card ─────────────────────────────────────────────────────────────────────

pub(crate) struct CardProps<'a> {
    pub theme: &'a Theme,
    pub ui: FamilyId,
    pub view_id: EntityId,
    pub states: &'a States,
    pub ring: &'a RailUsage,
    /// The agent's token use for [`RECENT_RANGES`], when it has any.
    pub recent: Option<[Recent; 3]>,
    pub details_open: bool,
    pub now: i64,
}

/// The card itself.
pub(crate) fn usage_card(props: CardProps<'_>) -> Box<dyn Element> {
    let CardProps {
        theme,
        ui,
        view_id,
        states,
        ring,
        recent,
        details_open,
        now,
    } = props;
    let mut header = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_child(
            Shrinkable::new(
                1.0,
                label(ring.label.clone(), ui, UI, theme.main_text(), true),
            )
            .finish(),
        )
        .with_child(Expanded::new(1.0, Empty::new().finish()).finish());
    if let Some(plan) = ring.plan.as_deref().filter(|plan| !plan.is_empty()) {
        header = header.with_child(label(plan_label(plan), ui, SMALL, theme.sub_text(), false));
    }
    let mut card = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(SECTION_GAP)
        .with_child(header.finish());
    let windows = ordered_windows(&ring.windows);
    if windows.is_empty() || ring.failed {
        card = card.with_child(
            Text::new(pending_text(ring).to_string(), ui, text_size(SMALL))
                .with_color(theme.disabled_text())
                .finish(),
        );
    } else {
        if ring.rings.len() > 1 {
            card = card.with_child(legend(ring, theme, ui));
        }
        let mut rows = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(ROW_GAP);
        for window in windows {
            rows = rows.with_child(limit_row(window, now, theme, ui));
        }
        for line in &ring.lines {
            rows = rows.with_child(spread(
                label(line.label.clone(), ui, SMALL, theme.sub_text(), false),
                label(line.value.clone(), ui, SMALL, theme.main_text(), false),
            ));
        }
        card = card.with_child(rows.finish());
        if let Some(note) = ring.note.as_deref() {
            card = card.with_child(
                Text::new(note.to_string(), ui, text_size(SMALL))
                    .with_color(theme.disabled_text())
                    .finish(),
            );
        }
    }
    if let Some(recent) = recent.filter(|recent| recent.iter().any(|range| range.tokens > 0)) {
        let mouse = states
            .borrow_mut()
            .entry("rail-usage-details".into())
            .or_default()
            .clone();
        let mut details = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(ROW_GAP)
            .with_child(
                Flex::row()
                    .with_child(details_toggle(details_open, theme, ui, view_id, mouse))
                    .finish(),
            );
        if details_open {
            details = details.with_child(recent_rows(&recent, theme, ui));
        }
        card = card.with_child(details.finish());
    }
    ConstrainedBox::new(
        Container::new(card.finish())
            .with_uniform_padding(CARD_PADDING)
            .with_background_color(theme.sidebar_menu_background())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(CARD_RADIUS)))
            .with_drop_shadow(DropShadow {
                color: theme.popover_shadow(),
                offset: vec2f(0.0, 4.0),
                blur_radius: 16.0,
                spread_radius: 0.0,
            })
            .finish(),
    )
    .with_width(CARD_WIDTH)
    .finish()
}

/// The card as an overlay beside its ring: 6 px right of the ring, bottoms
/// aligned, growing upward. A clear strip on its left reaches back to the
/// ring's button, so the pointer never crosses a gap on its way in.
pub(crate) fn usage_card_overlay(props: CardProps<'_>) -> (Box<dyn Element>, OffsetPositioning) {
    let view_id = props.view_id;
    let mouse = props
        .states
        .borrow_mut()
        .entry("rail-usage-card".into())
        .or_default()
        .clone();
    let inset = super::app_rail::ring_inset(props.ring);
    let tag = props.ring.tag();
    let bridged = Container::new(usage_card(props))
        .with_padding_left((super::app_rail::SIDE_OFFSET - inset).max(0.0))
        .finish();
    let card = Hoverable::new(mouse, move |_| bridged)
        .on_hover(move |hovered, ctx, _, _| {
            ctx.dispatch_typed_action_for(view_id, WorkspaceAction::RailUsageCardHover(hovered))
        })
        .finish();
    // Clicks inside the card stay inside it.
    let card = EventHandler::new(card)
        .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
        .finish();
    let offset = OffsetPositioning::offset_from_save_position_element(
        tag,
        vec2f(0.0, -inset),
        PositionedElementOffsetBounds::WindowByPosition,
        PositionedElementAnchor::BottomRight,
        ChildAnchor::BottomLeft,
    );
    (card, offset)
}

/// A slim "left" bar: the remaining share filled from the left, and the
/// pace marker (a short gap in the card's colour holding a thin line) where
/// an even spend would be.
struct UsageBar {
    remaining: f32,
    fill: ColorU,
    track: ColorU,
    cut: ColorU,
    /// Marker position (0..1 of the width) and tone.
    marker: Option<(f32, ColorU)>,
    origin: Option<Point>,
    size: Option<Vector2F>,
}

impl Element for UsageBar {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        _: &mut LayoutContext,
        _: &AppContext,
    ) -> Vector2F {
        let size = vec2f(constraint.max.x().max(constraint.min.x()), BAR_HEIGHT);
        self.size = Some(size);
        size
    }

    fn after_layout(&mut self, _: &mut AfterLayoutContext, _: &AppContext) {}

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, _: &AppContext) {
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        let Some(size) = self.size else { return };
        let round = CornerRadius::with_all(Radius::Pixels(BAR_HEIGHT / 2.0));
        ctx.scene
            .draw_rect_without_hit_recording(RectF::new(origin, size))
            .with_background(self.track)
            .with_corner_radius(round);
        let filled = size.x() * self.remaining.clamp(0.0, 1.0);
        if filled > 0.0 {
            ctx.scene
                .draw_rect_without_hit_recording(RectF::new(
                    origin,
                    vec2f(filled.max(BAR_HEIGHT), BAR_HEIGHT),
                ))
                .with_background(self.fill)
                .with_corner_radius(round);
        }
        if let Some((at, tone)) = self.marker {
            let centre = (size.x() * at.clamp(0.0, 1.0))
                .clamp(MARKER_CUT / 2.0, size.x() - MARKER_CUT / 2.0);
            ctx.scene
                .draw_rect_without_hit_recording(RectF::new(
                    origin + vec2f(centre - MARKER_CUT / 2.0, 0.0),
                    vec2f(MARKER_CUT, BAR_HEIGHT),
                ))
                .with_background(self.cut);
            ctx.scene
                .draw_rect_without_hit_recording(RectF::new(
                    origin + vec2f(centre - MARKER_LINE / 2.0, 0.0),
                    vec2f(MARKER_LINE, BAR_HEIGHT),
                ))
                .with_background(tone)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(MARKER_LINE / 2.0)));
        }
    }

    fn dispatch_event(
        &mut self,
        _: &DispatchedEvent,
        _: &mut EventContext,
        _: &AppContext,
    ) -> bool {
        false
    }

    fn size(&self) -> Option<Vector2F> {
        self.size
    }

    fn origin(&self) -> Option<Point> {
        self.origin
    }
}

// ── Preview ──────────────────────────────────────────────────────────────────

/// Sample rings: Codex (Free, one fresh 5-hour window) and Claude (Pro,
/// 5h 98 % and Weekly 82 % left).
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) fn sample_rings(now: i64) -> Vec<RailUsage> {
    use super::action::PromptAgent;
    let window = |label: &str, used: f64, resets_in: i64| Window {
        label: label.into(),
        used_percent: used,
        resets_at: Some(now + resets_in),
    };
    let ring = |agent, plan: &str, windows: Vec<Window>| {
        let find = |label: &str| windows.iter().find(|w| w.label == label).cloned();
        let shown: Vec<Window> = [find("Weekly"), find("5-hour")]
            .into_iter()
            .flatten()
            .collect();
        RailUsage {
            agent,
            account: "system".into(),
            label: if agent == PromptAgent::Claude {
                "Claude".into()
            } else {
                agent.label().into()
            },
            plan: Some(plan.into()),
            rings: shown
                .iter()
                .map(|w| ((100.0 - w.used_percent) / 100.0) as f32)
                .collect(),
            ring_labels: shown.iter().map(|w| w.label.clone()).collect(),
            windows,
            alternate: false,
            failed: false,
            note: None,
            lines: Vec::new(),
        }
    };
    vec![
        ring(
            PromptAgent::Codex,
            "free",
            vec![window("5-hour", 0.0, 4 * 3600 + 50 * 60)],
        ),
        ring(
            PromptAgent::Claude,
            "pro",
            vec![
                window("5-hour", 2.0, 4 * 3600 + 46 * 60),
                window("Weekly", 18.0, 4 * 86_400 + 9 * 3600 + 20 * 60),
            ],
        ),
        ring(
            PromptAgent::OpenCode,
            "go",
            vec![
                window("5-hour", 0.0, 3 * 3600),
                window("Weekly", 25.0, 3 * 86_400),
            ],
        ),
        ring(
            PromptAgent::Cursor,
            "free",
            vec![window("Weekly", 6.0, 12 * 86_400)],
        ),
        ring(
            PromptAgent::Gemini,
            "free",
            vec![window("5-hour", 40.0, 2 * 3600)],
        ),
    ]
}

/// The rail's foot with one ring's card open beside it, for `ui_preview`:
/// the Codex card (`claude` false) or the Claude card with Details open.
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) fn usage_card_preview(
    ui: FamilyId,
    theme: &Theme,
    view_id: EntityId,
    claude: bool,
) -> Box<dyn Element> {
    use super::app_rail::{render_app_rail, RailOrg, RailProps, RAIL_WIDTH};
    const HEIGHT: f32 = 520.0;
    let now = now();
    let rings = sample_rings(now);
    let ring = rings[usize::from(claude)].clone();
    let states = States::default();
    let rail = render_app_rail(RailProps {
        theme,
        ui,
        workspace_id: view_id,
        states: &states,
        active: super::panel_nav::SidebarNavActive::None,
        automation_failures: 0,
        teams_needing_you: 0,
        teams_working: false,
        usage: std::rc::Rc::new(rings),
        usage_open: Some(ring.tag()),
        usage_menu_open: false,
        org: RailOrg {
            signed_in: true,
            name: "Acme".into(),
            switching: false,
            person: ("Ada Lovelace".into(), String::new()),
        },
        org_menu_open: false,
        help_menu_open: false,
        update: super::app_rail::RailUpdate::idle(),
    });
    let recent = [
        Recent {
            tokens: 152_000_000,
            sessions: 11,
        },
        Recent {
            tokens: 612_000_000,
            sessions: 16,
        },
        Recent {
            tokens: 8_000_000_000,
            sessions: 77,
        },
    ];
    let (card, offset) = usage_card_overlay(CardProps {
        theme,
        ui,
        view_id,
        states: &states,
        ring: &ring,
        recent: Some(recent),
        details_open: claude,
        now,
    });
    let page = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(ConstrainedBox::new(rail).with_width(RAIL_WIDTH).finish())
        .with_child(
            Expanded::new(
                1.0,
                Container::new(Empty::new().finish())
                    .with_background_color(theme.sidebar_background())
                    .finish(),
            )
            .finish(),
        )
        .finish();
    let mut stack = warpui::elements::Stack::new().with_child(page);
    stack.add_positioned_overlay_child(card, offset);
    ConstrainedBox::new(
        Container::new(stack.finish())
            .with_background_color(theme.solid_background())
            .finish(),
    )
    .with_width(RAIL_WIDTH + 330.0)
    .with_height(HEIGHT)
    .finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(label: &str, used: f64, resets_at: i64) -> Window {
        Window {
            label: label.into(),
            used_percent: used,
            resets_at: Some(resets_at),
        }
    }

    #[test]
    fn spending_slower_than_the_clock_is_reserve() {
        // Two of five hours gone (40 %), 10 % used.
        let now = 1_000_000;
        let pace = pace(&window("5-hour", 10.0, now + 3 * 3600), now).unwrap();
        assert_eq!(pace.status, PaceStatus::Ahead);
        assert_eq!(pace.delta, "30% in reserve");
        assert_eq!(pace.outlook, "Lasts until reset");
        assert!((pace.expected_remaining - 60.0).abs() < 0.01);
    }

    #[test]
    fn spending_faster_than_the_clock_runs_out_before_the_reset() {
        // One of five hours gone (20 %), 40 % used: projected 200 %.
        let now = 1_000_000;
        let pace = pace(&window("5-hour", 40.0, now + 4 * 3600), now).unwrap();
        assert_eq!(pace.status, PaceStatus::Behind);
        assert_eq!(pace.delta, "20% in deficit");
        // 60 % left at 40 % an hour: 1h 30m.
        assert_eq!(pace.outlook, "Runs out in 1h 30m");
    }

    #[test]
    fn close_to_the_clock_is_on_track_and_a_full_window_is_reached() {
        let now = 1_000_000;
        let half = now + 5 * 3600 / 2;
        assert_eq!(
            pace(&window("5-hour", 45.0, half), now).unwrap().status,
            PaceStatus::OnTrack
        );
        let full = pace(&window("5-hour", 100.0, half), now).unwrap();
        assert_eq!(
            (full.status, full.outlook.as_str()),
            (PaceStatus::Behind, "Limit reached")
        );
    }

    #[test]
    fn the_first_moments_count_as_five_percent_and_unknown_windows_have_no_pace() {
        let now = 1_000_000;
        let fresh = pace(&window("Weekly", 0.0, now + 10_080 * 60), now).unwrap();
        assert_eq!(fresh.delta, "5% in reserve");
        assert_eq!(fresh.status, PaceStatus::Ahead);
        assert!(pace(&window("Monthly spend", 10.0, now + 100), now).is_none());
        // A reading from before the window started has none either.
        assert!(pace(&window("5-hour", 10.0, now + 6 * 3600), now).is_none());
    }

    #[test]
    fn rows_list_five_hour_then_weekly_then_the_rest() {
        let windows = [
            window("Monthly spend", 1.0, 0),
            window("Weekly", 1.0, 0),
            window("5-hour", 1.0, 0),
        ];
        let labels: Vec<_> = ordered_windows(&windows)
            .iter()
            .map(|w| row_label(&w.label))
            .collect();
        assert_eq!(labels, ["5h", "Weekly", "Monthly spend"]);
    }

    #[test]
    fn plans_and_durations_read_naturally() {
        assert_eq!(plan_label("pro"), "Pro");
        assert_eq!(plan_label("max_20x"), "Max 20x");
        assert_eq!(duration(2 * 86_400 + 3 * 3600 + 59), "2d 3h");
        assert_eq!(duration(2 * 3600 + 600), "2h 10m");
        assert_eq!(duration(30), "<1m");
    }

    #[test]
    fn rings_put_weekly_outside_five_hour_inside_and_mark_other_accounts() {
        use super::super::action::PromptAgent;
        use dragent_host::agent_usage::{AccountUsage, Usage};
        let now = 1_000_000;
        let account =
            |account: &str, label: &str, default: bool, windows: Vec<Window>| AccountUsage {
                provider: "claude".into(),
                account: account.into(),
                label: label.into(),
                default,
                usage: (!windows.is_empty()).then(|| Usage {
                    provider: "claude".into(),
                    account: account.into(),
                    windows,
                    plan: Some("pro".into()),
                    updated_at: now,
                    note: None,
                    lines: Vec::new(),
                }),
            };
        let accounts = [
            account(
                "work",
                "Work",
                false,
                vec![window("5-hour", 10.0, now + 60)],
            ),
            account(
                "system",
                "System login",
                true,
                vec![
                    window("5-hour", 2.0, now + 60),
                    window("Weekly", 18.0, now + 60),
                ],
            ),
        ];
        let installed = std::collections::HashSet::from([PromptAgent::Claude]);
        let rings = super::super::app_rail::usage_rings(&accounts, &installed, now);
        assert_eq!(rings.len(), 2);
        assert_eq!(rings[0].ring_labels, ["Weekly", "5-hour"]);
        assert!((rings[0].rings[0] - 0.82).abs() < 1e-4 && (rings[0].rings[1] - 0.98).abs() < 1e-4);
        assert_eq!(
            (rings[0].label.as_str(), rings[0].alternate),
            ("Claude · System login", false)
        );
        assert_eq!(
            (rings[1].label.as_str(), rings[1].alternate),
            ("Claude · Work", true)
        );

        // An installed agent's default account with no reading: a failed ring.
        let empty = [account("system", "System login", true, Vec::new())];
        let rings = super::super::app_rail::usage_rings(&empty, &installed, now);
        assert!(rings[0].failed && rings[0].label == "Claude");
        assert!(super::super::app_rail::usage_rings(&empty, &Default::default(), now).is_empty());

        // A live-check note (e.g. needs sign-in) gives a failed ring even when
        // the agent isn't marked installed, and the card shows the note.
        let mut noted = account("work", "Work", false, Vec::new());
        noted.usage = Some(Usage {
            provider: "claude".into(),
            account: "work".into(),
            windows: Vec::new(),
            plan: None,
            updated_at: now,
            note: Some("Sign in to Claude Code".into()),
            lines: Vec::new(),
        });
        let rings = super::super::app_rail::usage_rings(&[noted], &Default::default(), now);
        assert!(rings[0].failed);
        assert_eq!(pending_text(&rings[0]), "Sign in to Claude Code");
    }
}
