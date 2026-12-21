//! The app rail: a narrow, full-height strip of icon buttons at the far left
//! of the window, beside the sidebar panel. It stays put when the panel is
//! hidden.
//!
//! Top: Home (the workspace) and the app's screens (Tasks, Code reviews,
//! Automations, Agent Coordination), each a square icon button with a hover tile, a tile while
//! its screen is open, a name tooltip to the right and the same attention
//! counts the panel rows used to show. Bottom: one usage ring per agent
//! account (hover shows its usage card, a click opens Settings → Usage),
//! Help, and the organisation button (opens the organisation menu). Every
//! menu opens to the right of the rail.

use std::cell::RefCell;
use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, TAU};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use warpui::color::ColorU;
use warpui::elements::{
    Align, ChildAnchor, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded,
    Flex, MainAxisSize, OffsetPositioning, ParentAnchor, ParentElement, ParentOffsetBounds, Point,
    SavePosition, SizeConstraint, Stack,
};
use warpui::fonts::FamilyId;
use warpui::geometry::rect::RectF;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::{AfterLayoutContext, AppContext, EntityId, EventContext, LayoutContext, PaintContext};
use warpui_core::elements::{Fill, Hoverable, MouseStateHandle};
use warpui_core::event::DispatchedEvent;
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::ui_components::components::{Coords, UiComponent, UiComponentStyles};
use warpui_core::ui_components::tool_tip::Tooltip;

use super::action::{PromptAgent, WorkspaceAction};
use super::panel_nav::SidebarNavActive;
use crate::icons::{render_icon, AppIcon};
use crate::theme::Theme;

type States = RefCell<HashMap<String, MouseStateHandle>>;

/// Rail width, including its 1 px seam on the right.
pub(crate) const RAIL_WIDTH: f32 = 51.0;
/// Square button box.
const BUTTON_SIZE: f32 = 36.0;
const BUTTON_RADIUS: f32 = 10.0;
const GLYPH_SIZE: f32 = 20.0;
/// The agents whose usage rings the rail shows, in order; every other
/// agent's usage is in the Usage popover.
pub(crate) const RAIL_USAGE_AGENTS: [PromptAgent; 2] = [PromptAgent::Codex, PromptAgent::Claude];
/// Saved position of the rail's Usage button (the Usage popover opens
/// beside it).
pub(crate) const RAIL_USAGE_TAG: &str = "rail-usage";
/// Space between stacked buttons.
const BUTTON_GAP: f32 = 6.0;
/// Bottom-cluster sizes: the same tiles as the top buttons — the
/// cluster keeps its initial size and position at the window bottom.
const BOTTOM_BUTTON_SIZE: f32 = BUTTON_SIZE;
const BOTTOM_GLYPH_SIZE: f32 = GLYPH_SIZE;
const BOTTOM_BADGE_SIZE: f32 = ORG_BADGE_SIZE;
const BOTTOM_GAP: f32 = BUTTON_GAP;
/// Space above the first and below the last button.
const RAIL_PADDING_Y: f32 = 10.0;
/// Space between a button and the tooltip or menu beside it.
pub(crate) const SIDE_OFFSET: f32 = 6.0;

/// Usage ring sizes: one reading, or two concentric ones.
const RING_SINGLE: f32 = 28.0;
const RING_SINGLE_STROKE: f32 = 2.5;
const RING_SINGLE_GLYPH: f32 = 14.0;
const RING_DOUBLE: f32 = 34.0;
const RING_DOUBLE_STROKE: f32 = 2.25;
const RING_DOUBLE_GLYPH: f32 = 12.0;
/// How much smaller each inner ring's radius is.
const RING_SPACING: f32 = 4.5;
/// The dot marking an account that isn't the agent's default.
const ACCOUNT_DOT: f32 = 6.0;
/// Organisation badge inside its button.
const ORG_BADGE_SIZE: f32 = 26.0;

/// One usage ring: an agent account, what is left of its Weekly (outer)
/// and 5-hour (inner) windows, and what its hover card lists.
#[derive(Clone, Debug)]
pub(crate) struct RailUsage {
    pub agent: PromptAgent,
    /// "system" or the account profile's id.
    pub account: String,
    /// "Claude", or "Claude · Work" when the agent has several accounts.
    pub label: String,
    /// The plan the provider reported ("pro", "plus"…).
    pub plan: Option<String>,
    /// Share left (0..1) per ring, outermost first.
    pub rings: Vec<f32>,
    /// The window label behind each ring.
    pub ring_labels: Vec<String>,
    /// Every window that hasn't reset yet, for the card.
    pub windows: Vec<dragent_host::agent_usage::Window>,
    /// Not the agent's default account (it has several): marked with a dot.
    pub alternate: bool,
    /// No reading could be had: an empty track and a faded glyph.
    pub failed: bool,
    /// The live check's word on the reading (stale, sign in, can't report).
    pub note: Option<String>,
    /// Extra lines the provider reported ("Credits", "Extra usage").
    pub lines: Vec<dragent_host::agent_usage::UsageLine>,
}

impl RailUsage {
    /// SavePosition tag of this ring; its hover card anchors to it.
    pub(crate) fn tag(&self) -> String {
        format!(
            "app_rail_usage_{}_{}",
            self.agent.command_key(),
            self.account
        )
    }

    fn double(&self) -> bool {
        self.rings.len() > 1
    }
}

/// How far the ring sits inside its square button, on each side.
pub(crate) fn ring_inset(ring: &RailUsage) -> f32 {
    let diameter = if ring.double() {
        RING_DOUBLE
    } else {
        RING_SINGLE
    };
    (BOTTOM_BUTTON_SIZE - diameter) / 2.0
}

/// What the organisation button shows.
pub(crate) struct RailOrg {
    pub signed_in: bool,
    pub name: String,
    pub switching: bool,
    /// The signed-in person's display name and avatar URL (as the header
    /// avatar used to show them).
    pub person: (String, String),
}

pub(crate) struct RailProps<'a> {
    pub theme: &'a Theme,
    pub ui: FamilyId,
    pub workspace_id: EntityId,
    pub states: &'a States,
    pub active: SidebarNavActive,
    pub automation_failures: usize,
    pub teams_needing_you: usize,
    /// An Agent Coordination team has a task running: the rail's
    /// Coordination button shows its working loader.
    pub teams_working: bool,
    pub usage: std::rc::Rc<Vec<RailUsage>>,
    /// Tag of the ring whose card shows.
    pub usage_open: Option<String>,
    /// The Usage popover is open.
    pub usage_menu_open: bool,
    pub org: RailOrg,
    pub org_menu_open: bool,
    pub help_menu_open: bool,
    /// The app update control's state (shown only while it has news).
    pub update: RailUpdate,
}

/// What the rail's update control shows this frame.
#[derive(Clone, Debug)]
pub(crate) struct RailUpdate {
    pub state: crate::autoupdate::UpdateState,
    /// Animation clock in milliseconds: the spinner's frame, the ring's turn.
    pub clock_ms: u64,
    /// How long the "updated" confirmation has shown.
    pub updated_elapsed: Option<std::time::Duration>,
}

impl RailUpdate {
    /// Nothing to show.
    pub(crate) fn idle() -> Self {
        Self {
            state: crate::autoupdate::UpdateState::Idle,
            clock_ms: 0,
            updated_elapsed: None,
        }
    }

    /// The live state, read from the updater.
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    pub(crate) fn live() -> Self {
        static START: once_cell::sync::Lazy<std::time::Instant> =
            once_cell::sync::Lazy::new(std::time::Instant::now);
        Self {
            state: crate::autoupdate::update_state(),
            clock_ms: START.elapsed().as_millis() as u64,
            updated_elapsed: crate::autoupdate::updated_elapsed(),
        }
    }
}

fn mouse(states: &States, key: impl Into<String>) -> MouseStateHandle {
    states.borrow_mut().entry(key.into()).or_default().clone()
}

/// The rail below the window's header band.
pub(crate) fn render_app_rail(props: RailProps<'_>) -> Box<dyn Element> {
    let RailProps {
        theme,
        ui,
        workspace_id,
        states,
        active,
        automation_failures,
        teams_needing_you,
        teams_working,
        usage,
        usage_open,
        usage_menu_open,
        org,
        org_menu_open,
        help_menu_open,
        update,
    } = props;
    let enabled = cfg!(not(target_family = "wasm"));
    let screen =
        |key: &str, icon: AppIcon, label: &str, action: WorkspaceAction, on: bool, count: usize| {
            let glyph = move |color: ColorU| render_icon(icon, color, GLYPH_SIZE);
            SavePosition::new(
                rail_button(
                    theme,
                    ui,
                    workspace_id,
                    mouse(states, key),
                    Box::new(glyph),
                    label.to_string(),
                    on,
                    enabled.then_some(action),
                    count,
                ),
                key,
            )
            .finish()
        };
    let top = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(BUTTON_GAP)
        .with_child(screen(
            "rail-home",
            AppIcon::Asset("icons/house.svg"),
            "Home",
            WorkspaceAction::GoHome,
            active == SidebarNavActive::Home,
            0,
        ))
        .with_child(screen(
            "rail-tasks",
            AppIcon::TaskList,
            "Tasks",
            WorkspaceAction::OpenTasks,
            active == SidebarNavActive::Tasks,
            0,
        ))
        .with_child(screen(
            "rail-pull-requests",
            AppIcon::PullRequest,
            "Code reviews",
            WorkspaceAction::OpenPullRequests,
            active == SidebarNavActive::PullRequests,
            0,
        ))
        .with_child(screen(
            "rail-automations",
            AppIcon::Clock,
            "Automations",
            WorkspaceAction::OpenAutomations,
            active == SidebarNavActive::Automations,
            automation_failures,
        ))
        .with_child({
            // While a team works, the Layers glyph turns orange inside a
            // rotating arc loader, so the rail itself says a coordination
            // has a task running; the needs-you count stays on top.
            let working_theme = *theme;
            let glyph: Box<dyn Fn(ColorU) -> Box<dyn Element>> = Box::new(move |color| {
                let ink = if teams_working {
                    working_theme.ui_orange()
                } else {
                    color
                };
                let glyph = render_icon(AppIcon::Layers, ink, GLYPH_SIZE);
                if teams_working {
                    Box::new(WorkingArc::new(
                        glyph,
                        working_theme.ui_orange(),
                        working_theme.app_rail_ring_track(),
                    )) as Box<dyn Element>
                } else {
                    glyph
                }
            });
            rail_button(
                theme,
                ui,
                workspace_id,
                mouse(states, "rail-teams"),
                glyph,
                if teams_working {
                    "Agent Coordination · working".to_string()
                } else {
                    "Agent Coordination".to_string()
                },
                active == SidebarNavActive::Teams,
                enabled.then_some(WorkspaceAction::OpenTeams { team: None }),
                teams_needing_you,
            )
        })
        .finish();

    let mut bottom = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(BOTTOM_GAP);
    for agent in RAIL_USAGE_AGENTS {
        if let Some(ring) = usage.iter().find(|ring| ring.agent == agent) {
            bottom = bottom.with_child(usage_button(
                theme,
                ui,
                workspace_id,
                states,
                ring,
                usage_open.as_deref(),
            ));
        }
    }
    bottom = bottom.with_child(
        SavePosition::new(
            rail_button_sized(
                theme,
                ui,
                workspace_id,
                mouse(states, RAIL_USAGE_TAG),
                Box::new(|color| {
                    render_icon(
                        AppIcon::Asset("icons/activity.svg"),
                        color,
                        BOTTOM_GLYPH_SIZE,
                    )
                }),
                "Usage".to_string(),
                usage_menu_open,
                Some(WorkspaceAction::ToggleUsageMenu),
                0,
                BOTTOM_BUTTON_SIZE,
            ),
            RAIL_USAGE_TAG,
        )
        .finish(),
    );
    bottom = bottom.with_child(
        SavePosition::new(
            rail_button_sized(
                theme,
                ui,
                workspace_id,
                mouse(states, "rail-help"),
                Box::new(|color| {
                    render_icon(
                        AppIcon::Asset("icons/circle-help.svg"),
                        color,
                        BOTTOM_GLYPH_SIZE,
                    )
                }),
                "Help".to_string(),
                help_menu_open,
                Some(WorkspaceAction::ToggleHelpMenu),
                0,
                BOTTOM_BUTTON_SIZE,
            ),
            super::org_menu::HELP_MENU_TAG,
        )
        .finish(),
    );
    if let Some(button) = update_button(theme, ui, workspace_id, states, &update) {
        bottom = bottom.with_child(button);
    }
    let org_label = if org.switching {
        "Switching…".to_string()
    } else {
        org.name.clone()
    };
    let org_glyph: Box<dyn Fn(ColorU) -> Box<dyn Element>> = if org.signed_in && !org.switching {
        let theme = *theme;
        let (name, avatar_url) = org.person.clone();
        Box::new(move |_| {
            super::share_sheet::avatar_sized(&name, "", &avatar_url, &theme, ui, BOTTOM_BADGE_SIZE)
        })
    } else if org.switching {
        Box::new(|color| {
            render_icon(
                AppIcon::Asset("icons/arrow-left-right.svg"),
                color,
                BOTTOM_GLYPH_SIZE,
            )
        })
    } else {
        Box::new(|color| render_icon(AppIcon::Asset("icons/user.svg"), color, BOTTOM_GLYPH_SIZE))
    };
    bottom = bottom.with_child(
        SavePosition::new(
            rail_button_sized(
                theme,
                ui,
                workspace_id,
                mouse(states, "rail-org"),
                org_glyph,
                org_label,
                org_menu_open,
                Some(WorkspaceAction::ToggleOrgMenu),
                0,
                BOTTOM_BUTTON_SIZE,
            ),
            super::org_menu::ORG_MENU_TAG,
        )
        .finish(),
    );

    let column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_size(MainAxisSize::Max)
        .with_child(top)
        .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
        // The avatar is centred in its taller button; pull the cluster down
        // by that gap so the avatar itself, not its button, ends on the
        // frame's curved bottom line.
        .with_child(
            Container::new(bottom.finish())
                .with_margin_bottom(-(BOTTOM_BUTTON_SIZE - BOTTOM_BADGE_SIZE) / 2.0)
                .finish(),
        )
        .finish();
    ConstrainedBox::new(
        Container::new(column)
            .with_padding_top(RAIL_PADDING_Y)
            // The cluster ends on the frame's curved bottom line (the
            // content's last row, 1px).
            .with_padding_bottom(1.0)
            .with_background_color(theme.app_rail_background())
            // The rail's edge is drawn by the window's chrome frame, which
            // carries it round into the header's bottom edge.
            .finish(),
    )
    .with_width(RAIL_WIDTH)
    .finish()
}

/// A square rail button: idle glyph on nothing, a soft tile on hover or
/// while its screen or menu is open, a name tooltip to the right, and the
/// attention count on its top-right corner.
#[allow(clippy::too_many_arguments)]
fn rail_button(
    theme: &Theme,
    ui: FamilyId,
    workspace_id: EntityId,
    mouse: MouseStateHandle,
    glyph: Box<dyn Fn(ColorU) -> Box<dyn Element>>,
    label: String,
    active: bool,
    action: Option<WorkspaceAction>,
    count: usize,
) -> Box<dyn Element> {
    rail_button_sized(
        theme,
        ui,
        workspace_id,
        mouse,
        glyph,
        label,
        active,
        action,
        count,
        BUTTON_SIZE,
    )
}

/// [`rail_button`] at a smaller tile size (the bottom cluster).
#[allow(clippy::too_many_arguments)]
fn rail_button_sized(
    theme: &Theme,
    ui: FamilyId,
    workspace_id: EntityId,
    mouse: MouseStateHandle,
    glyph: Box<dyn Fn(ColorU) -> Box<dyn Element>>,
    label: String,
    active: bool,
    action: Option<WorkspaceAction>,
    count: usize,
    size: f32,
) -> Box<dyn Element> {
    rail_button_with(
        theme,
        ui,
        workspace_id,
        mouse,
        glyph,
        label,
        active,
        action,
        count,
        None,
        size,
    )
}

/// [`rail_button`] that also reports hovering (and shows no name tooltip
/// when `label` is empty).
#[allow(clippy::too_many_arguments)]
fn rail_button_with(
    theme: &Theme,
    ui: FamilyId,
    workspace_id: EntityId,
    mouse: MouseStateHandle,
    glyph: Box<dyn Fn(ColorU) -> Box<dyn Element>>,
    label: String,
    active: bool,
    action: Option<WorkspaceAction>,
    count: usize,
    on_hover: Option<Box<dyn Fn(bool) -> WorkspaceAction>>,
    size: f32,
) -> Box<dyn Element> {
    let theme = *theme;
    let enabled = action.is_some();
    let hoverable = Hoverable::new(mouse, move |state| {
        let lit = enabled && (state.is_hovered() || active);
        let ink = if lit {
            theme.main_text()
        } else {
            theme.app_rail_icon()
        };
        let tile = ConstrainedBox::new(
            Container::new(Align::new(glyph(ink)).finish())
                .with_background_color(if lit {
                    theme.app_rail_button_fill(active)
                } else {
                    ColorU::transparent_black()
                })
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(BUTTON_RADIUS)))
                .finish(),
        )
        .with_width(size)
        .with_height(size)
        .finish();
        let tile = if count > 0 {
            let mut stack = Stack::new().with_child(tile);
            stack.add_positioned_overlay_child(
                super::panel_nav::count_badge(ui, &theme, count),
                OffsetPositioning::offset_from_parent(
                    vec2f(4.0, -4.0),
                    ParentOffsetBounds::WindowByPosition,
                    ParentAnchor::TopRight,
                    ChildAnchor::TopRight,
                ),
            );
            stack.finish()
        } else {
            tile
        };
        rail_tooltip(
            tile,
            state.is_hovered() && !label.is_empty(),
            label.clone(),
            &theme,
            ui,
        )
    });
    let hoverable = match on_hover {
        Some(on_hover) => hoverable.on_hover(move |hovered, ctx, _, _| {
            ctx.dispatch_typed_action_for(workspace_id, on_hover(hovered))
        }),
        None => hoverable,
    };
    match action {
        Some(action) => hoverable
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(workspace_id, action.clone()))
            .finish(),
        None => hoverable.finish(),
    }
}

/// One agent account's usage: its agent's mark inside a ring per limit
/// window, filled by what is left. Hovering shows its card beside it; a
/// click opens Settings → Usage.
fn usage_button(
    theme: &Theme,
    ui: FamilyId,
    workspace_id: EntityId,
    states: &States,
    ring: &RailUsage,
    open_tag: Option<&str>,
) -> Box<dyn Element> {
    let tag = ring.tag();
    let open = open_tag == Some(tag.as_str());
    let theme_owned = *theme;
    let double = ring.double();
    let remaining: Vec<f32> = ring.rings.iter().take(2).copied().collect();
    let (agent, failed, alternate) = (ring.agent, ring.failed, ring.alternate);
    let glyph: Box<dyn Fn(ColorU) -> Box<dyn Element>> = Box::new(move |_| {
        let (diameter, stroke, glyph_size) = if double {
            (RING_DOUBLE, RING_DOUBLE_STROKE, RING_DOUBLE_GLYPH)
        } else {
            (RING_SINGLE, RING_SINGLE_STROKE, RING_SINGLE_GLYPH)
        };
        let image = super::project_prompt::agent_image(
            agent,
            &theme_owned,
            glyph_size,
            if failed { 0.5 } else { 1.0 },
        );
        let image = if alternate {
            let mut stack = Stack::new().with_child(image);
            stack.add_positioned_overlay_child(
                ConstrainedBox::new(
                    Container::new(Empty::new().finish())
                        .with_background_color(theme_owned.accent)
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(
                            ACCOUNT_DOT / 2.0,
                        )))
                        .finish(),
                )
                .with_width(ACCOUNT_DOT)
                .with_height(ACCOUNT_DOT)
                .finish(),
                OffsetPositioning::offset_from_parent(
                    vec2f(0.0, 0.0),
                    ParentOffsetBounds::Unbounded,
                    ParentAnchor::TopRight,
                    ChildAnchor::Center,
                ),
            );
            stack.finish()
        } else {
            image
        };
        let mark = ConstrainedBox::new(Align::new(image).finish())
            .with_width(diameter)
            .with_height(diameter)
            .finish();
        // Each ring shows what is LEFT of its window, in traffic-light
        // steps; a failed reading shows the bare track.
        let rings = if failed {
            vec![(0.0, theme_owned.app_rail_ring_track())]
        } else {
            remaining
                .iter()
                .map(|left| (*left, remaining_color(&theme_owned, *left)))
                .collect()
        };
        Box::new(UsageRing {
            child: mark,
            rings,
            track: theme_owned.app_rail_ring_track(),
            stroke,
            start: 0.0,
            origin: None,
            size: None,
        })
    });
    let hover_tag = tag.clone();
    let button = rail_button_with(
        theme,
        ui,
        workspace_id,
        mouse(states, format!("rail-usage-{tag}")),
        glyph,
        String::new(),
        open,
        Some(WorkspaceAction::OpenRailUsageSettings),
        0,
        Some(Box::new(move |hovered| WorkspaceAction::RailUsageHover {
            tag: hover_tag.clone(),
            hovered,
        })),
        BOTTOM_BUTTON_SIZE,
    );
    SavePosition::new(button, &tag).finish()
}

/// The update control's glyph sizes.
const UPDATE_RING: f32 = 20.0;
const UPDATE_RING_STROKE: f32 = 2.0;
const UPDATE_DOT: f32 = 7.0;
/// One turn of the installing arc.
const SPIN_TURN_MS: u64 = 700;
/// One turn of the waiting ring.
const RING_TURN_MS: u64 = 1_000;

/// `color` with its alpha scaled by `alpha` (0..1).
fn faded(color: ColorU, alpha: f32) -> ColorU {
    ColorU::new(
        color.r,
        color.g,
        color.b,
        (color.a as f32 * alpha.clamp(0.0, 1.0)).round() as u8,
    )
}

/// A glyph with a small dot on its top-right corner.
fn with_dot(glyph: Box<dyn Element>, color: ColorU) -> Box<dyn Element> {
    let mut stack = Stack::new().with_child(glyph);
    stack.add_positioned_overlay_child(
        ConstrainedBox::new(
            Container::new(Empty::new().finish())
                .with_background_color(color)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(UPDATE_DOT / 2.0)))
                .finish(),
        )
        .with_width(UPDATE_DOT)
        .with_height(UPDATE_DOT)
        .finish(),
        OffsetPositioning::offset_from_parent(
            vec2f(1.0, -1.0),
            ParentOffsetBounds::Unbounded,
            ParentAnchor::TopRight,
            ChildAnchor::TopRight,
        ),
    );
    stack.finish()
}

/// A ring painted round `child` (`UPDATE_RING` across): `fraction` of it
/// filled from `start` turns, over `track`.
fn update_ring(
    child: Box<dyn Element>,
    fraction: f32,
    start: f32,
    color: ColorU,
    track: ColorU,
) -> Box<dyn Element> {
    Box::new(UsageRing {
        child: ConstrainedBox::new(Align::new(child).finish())
            .with_width(UPDATE_RING)
            .with_height(UPDATE_RING)
            .finish(),
        rings: vec![(fraction, color)],
        track,
        stroke: UPDATE_RING_STROKE,
        start,
        origin: None,
        size: None,
    })
}

/// The update control's glyph for a state, in `ink` where it follows the
/// rail's icon colour; `None` while there is nothing to show.
pub(crate) fn update_glyph(
    theme: &Theme,
    _ui: FamilyId,
    update: &RailUpdate,
    ink: ColorU,
) -> Option<Box<dyn Element>> {
    use crate::autoupdate::{UpdateState, UPDATED_FADE, UPDATED_SHOW};
    let arrow = |color: ColorU| {
        render_icon(
            AppIcon::Asset("icons/circle-arrow-up.svg"),
            color,
            BOTTOM_GLYPH_SIZE,
        )
    };
    Some(match &update.state {
        UpdateState::Idle | UpdateState::Checking => return None,
        UpdateState::Downloading { percent, .. } => match percent {
            Some(percent) => update_ring(
                Empty::new().finish(),
                *percent as f32 / 100.0,
                0.0,
                theme.main_text(),
                theme.app_rail_ring_track(),
            ),
            // No progress yet: a quarter ring turning.
            None => {
                let turn = (update.clock_ms % RING_TURN_MS) as f32 / RING_TURN_MS as f32;
                update_ring(
                    Empty::new().finish(),
                    0.25,
                    turn,
                    theme.main_text(),
                    theme.app_rail_ring_track(),
                )
            }
        },
        UpdateState::Ready(_) => with_dot(arrow(ink), theme.ui_green()),
        // Restarting: an orange arc turning quickly (clicks do nothing).
        UpdateState::Installing(_) => {
            let turn = (update.clock_ms % SPIN_TURN_MS) as f32 / SPIN_TURN_MS as f32;
            update_ring(
                Empty::new().finish(),
                0.3,
                turn,
                theme.ui_orange(),
                theme.app_rail_ring_track(),
            )
        }
        UpdateState::Error(_) => arrow(theme.ui_red()),
        UpdateState::Updated(_) => {
            // A ring counts the confirmation down, then it all fades.
            let elapsed = update.updated_elapsed.unwrap_or_default();
            let left = 1.0 - (elapsed.as_secs_f32() / UPDATED_SHOW.as_secs_f32()).min(1.0);
            let alpha = 1.0
                - (elapsed.saturating_sub(UPDATED_SHOW).as_secs_f32() / UPDATED_FADE.as_secs_f32())
                    .min(1.0);
            let green = faded(theme.ui_green(), alpha);
            let check = render_icon(
                AppIcon::Asset("icons/circle-check.svg"),
                green,
                GLYPH_SIZE - 6.0,
            );
            update_ring(check, left, 1.0 - left, green, ColorU::transparent_black())
        }
    })
}

/// The update control at the rail's foot: shown only while a download,
/// install, ready update, error or fresh update has something to say.
/// Clicking installs when ready and retries after an error; otherwise it
/// does nothing.
fn update_button(
    theme: &Theme,
    ui: FamilyId,
    workspace_id: EntityId,
    states: &States,
    update: &RailUpdate,
) -> Option<Box<dyn Element>> {
    use crate::autoupdate::UpdateState;
    if !update.state.visible() {
        return None;
    }
    let action = matches!(update.state, UpdateState::Ready(_) | UpdateState::Error(_))
        .then_some(WorkspaceAction::UpdateAppFromHeader);
    let (theme_owned, owned) = (*theme, update.clone());
    let glyph: Box<dyn Fn(ColorU) -> Box<dyn Element>> = Box::new(move |ink| {
        update_glyph(&theme_owned, ui, &owned, ink).unwrap_or_else(|| Empty::new().finish())
    });
    Some(
        SavePosition::new(
            rail_button_sized(
                theme,
                ui,
                workspace_id,
                mouse(states, "rail-update"),
                glyph,
                crate::autoupdate::tooltip(&update.state),
                false,
                action,
                0,
                BOTTOM_BUTTON_SIZE,
            ),
            UPDATE_TAG,
        )
        .finish(),
    )
}

/// SavePosition tag of the rail's update control.
pub(crate) const UPDATE_TAG: &str = "app_rail_update";

/// Ring colour by the share of a limit window still left: healthy above
/// half, then fair, low and critical.
pub(crate) fn remaining_color(theme: &Theme, remaining: f32) -> ColorU {
    if remaining > 0.5 {
        theme.ui_green()
    } else if remaining > 0.25 {
        theme.ui_yellow()
    } else if remaining > 0.10 {
        theme.ui_orange()
    } else {
        theme.ui_red()
    }
}

/// The rail's tooltip card on its own, for showing beside a saved
/// position (previews draw one without a hover).
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) fn rail_tooltip_beside(
    tag: &str,
    label: String,
    theme: &Theme,
    font: FamilyId,
) -> (Box<dyn Element>, OffsetPositioning) {
    (
        Tooltip::new(label, tooltip_styles(theme, font))
            .build()
            .finish(),
        OffsetPositioning::offset_from_save_position_element(
            tag,
            vec2f(SIDE_OFFSET + 2.0, 0.0),
            warpui::elements::PositionedElementOffsetBounds::WindowByPosition,
            warpui::elements::PositionedElementAnchor::MiddleRight,
            ChildAnchor::MiddleLeft,
        ),
    )
}

fn tooltip_styles(theme: &Theme, font: FamilyId) -> UiComponentStyles {
    UiComponentStyles {
        font_family_id: Some(font),
        font_size: Some(crate::theme::type_scale::small()),
        font_color: Some(theme.main_text()),
        background: Some(Fill::Solid(theme.sidebar_menu_background())),
        border_color: Some(Fill::Solid(theme.border())),
        border_width: Some(1.0),
        border_radius: Some(CornerRadius::with_all(Radius::Pixels(6.0))),
        padding: Some(Coords {
            top: 5.0,
            bottom: 5.0,
            left: 8.0,
            right: 8.0,
        }),
        ..Default::default()
    }
}

/// Opens to the right of a rail button (the rail hugs the window's left
/// edge, so above or below would cover its neighbours).
fn rail_tooltip(
    child: Box<dyn Element>,
    hovered: bool,
    label: String,
    theme: &Theme,
    font: FamilyId,
) -> Box<dyn Element> {
    if !hovered {
        return child;
    }
    let styles = tooltip_styles(theme, font);
    Stack::new()
        .with_child(child)
        .with_positioned_overlay_child(
            Tooltip::new(label, styles).build().finish(),
            OffsetPositioning::offset_from_parent(
                vec2f(SIDE_OFFSET + 2.0, 0.0),
                ParentOffsetBounds::WindowByPosition,
                ParentAnchor::MiddleRight,
                ChildAnchor::MiddleLeft,
            ),
        )
        .finish()
}

/// Menus opened from the rail: to its right, bottom edges aligned, growing
/// upward (the rail's menus all live near the window's foot).
pub(crate) fn beside_rail_button(tag: impl Into<String>) -> OffsetPositioning {
    OffsetPositioning::offset_from_save_position_element(
        tag,
        vec2f(SIDE_OFFSET, 0.0),
        warpui::elements::PositionedElementOffsetBounds::WindowByPosition,
        warpui::elements::PositionedElementAnchor::BottomRight,
        ChildAnchor::BottomLeft,
    )
}

/// The name a usage card leads with.
fn agent_name(agent: PromptAgent) -> &'static str {
    match agent {
        PromptAgent::Claude => "Claude",
        other => other.label(),
    }
}

/// The rings for every account with a reading or a note from the live
/// check (an error shows as a failed ring), default accounts first, plus a
/// failed ring for an installed agent's default account that has neither. Outer ring = Weekly, inner = 5-hour; one ring when only one of
/// them (or neither, then the first window) is reported.
#[cfg_attr(target_family = "wasm", allow(dead_code))]
/// What [`usage_rings`] was computed from: the rings stay the same until the
/// accounts or installed agents change, or a shown limit window resets.
#[derive(Clone, PartialEq)]
struct UsageRingsInputs {
    accounts: Vec<dragent_host::agent_usage::AccountUsage>,
    installed: u64,
}

struct UsageRingsMemo {
    inputs: UsageRingsInputs,
    /// The earliest window reset after the rings were computed.
    valid_until: Option<i64>,
    rings: std::rc::Rc<Vec<RailUsage>>,
}

thread_local! {
    static USAGE_RINGS: std::cell::RefCell<std::collections::HashMap<warpui::EntityId, UsageRingsMemo>> =
        Default::default();
}

/// [`usage_rings`], reused across frames: the rail is rebuilt on every
/// workspace frame, the rings only change when usage is re-read.
pub(crate) fn usage_rings_memo(
    workspace: warpui::EntityId,
    accounts: &[dragent_host::agent_usage::AccountUsage],
    installed: &std::collections::HashSet<PromptAgent>,
    now: i64,
) -> std::rc::Rc<Vec<RailUsage>> {
    let installed_bits = PromptAgent::ALL
        .into_iter()
        .enumerate()
        .filter(|(_, agent)| installed.contains(agent))
        .fold(0u64, |bits, (index, _)| bits | (1u64 << (index % 64)));
    let hit = USAGE_RINGS.with(|memo| {
        memo.borrow().get(&workspace).and_then(|memo| {
            let fresh = memo.inputs.installed == installed_bits
                && memo.valid_until.is_none_or(|until| now < until)
                && memo.inputs.accounts == accounts;
            fresh.then(|| memo.rings.clone())
        })
    });
    if let Some(rings) = hit {
        return rings;
    }
    let rings = std::rc::Rc::new(usage_rings(accounts, installed, now));
    let valid_until = accounts
        .iter()
        .flat_map(|account| account.usage.iter())
        .flat_map(|usage| usage.windows.iter())
        .filter_map(|window| window.resets_at)
        .filter(|at| *at > now)
        .min();
    USAGE_RINGS.with(|memo| {
        memo.borrow_mut().insert(
            workspace,
            UsageRingsMemo {
                inputs: UsageRingsInputs {
                    accounts: accounts.to_vec(),
                    installed: installed_bits,
                },
                valid_until,
                rings: rings.clone(),
            },
        );
    });
    rings
}

pub(crate) fn usage_rings(
    accounts: &[dragent_host::agent_usage::AccountUsage],
    installed: &std::collections::HashSet<PromptAgent>,
    now: i64,
) -> Vec<RailUsage> {
    let mut ordered: Vec<_> = accounts.iter().collect();
    ordered.sort_by_key(|account| !account.default);
    ordered
        .into_iter()
        .filter_map(|account| {
            let agent = PromptAgent::ALL
                .into_iter()
                .find(|agent| agent.command_key() == account.provider)?;
            let several = accounts
                .iter()
                .filter(|other| other.provider == account.provider)
                .count()
                > 1;
            let windows: Vec<_> = account
                .usage
                .iter()
                .flat_map(|usage| usage.windows.iter())
                .filter(|window| window.resets_at.is_none_or(|at| at > now))
                .cloned()
                .collect();
            let failed = windows.is_empty();
            let note = account.usage.as_ref().and_then(|usage| usage.note.clone());
            if failed && note.is_none() && !(account.default && installed.contains(&agent)) {
                return None;
            }
            let find = |label: &str| windows.iter().find(|window| window.label == label);
            let shown: Vec<_> = match (find("Weekly"), find("5-hour")) {
                (Some(weekly), Some(hours)) => vec![weekly, hours],
                (Some(one), None) | (None, Some(one)) => vec![one],
                (None, None) => windows.first().into_iter().collect(),
            };
            let label = if several && !account.label.is_empty() {
                format!("{} · {}", agent_name(agent), account.label)
            } else {
                agent_name(agent).to_string()
            };
            Some(RailUsage {
                agent,
                account: account.account.clone(),
                label,
                plan: account.usage.as_ref().and_then(|usage| usage.plan.clone()),
                rings: shown
                    .iter()
                    .map(|window| ((100.0 - window.used_percent) / 100.0).clamp(0.0, 1.0) as f32)
                    .collect(),
                ring_labels: shown.iter().map(|window| window.label.clone()).collect(),
                alternate: several && !account.default,
                failed,
                windows,
                note,
                lines: account
                    .usage
                    .as_ref()
                    .map(|usage| usage.lines.clone())
                    .unwrap_or_default(),
            })
        })
        .collect()
}

impl super::view::WorkspaceView {
    /// The screen that owns the centre, for the rail's active tile: Home
    /// for the workspace, none for Settings.
    pub(crate) fn rail_active(&self) -> SidebarNavActive {
        if self.settings_open {
            SidebarNavActive::None
        } else if self.automations_open {
            SidebarNavActive::Automations
        } else if self.teams_open {
            SidebarNavActive::Teams
        } else if self.tasks_open || self.kanban_open {
            SidebarNavActive::Tasks
        } else if self.pull_requests_open {
            SidebarNavActive::PullRequests
        } else {
            SidebarNavActive::Home
        }
    }

    /// The rail for this frame.
    pub(crate) fn render_app_rail(&self, app: &AppContext) -> Box<dyn Element> {
        let summary = super::org_menu::OrgSummary::read(app);
        #[cfg(not(target_family = "wasm"))]
        let usage = usage_rings_memo(
            self.workspace_view_id,
            &self.agent_usage,
            &self.prompt_installed_agents,
            super::rail_usage_card::now(),
        );
        #[cfg(target_family = "wasm")]
        let usage = std::rc::Rc::new(Vec::new());
        render_app_rail(RailProps {
            theme: &self.theme,
            ui: self.ui_font,
            workspace_id: self.workspace_view_id,
            states: &self.new_tab_picker_mouse_states,
            active: self.rail_active(),
            automation_failures: self.rail_automation_failures.get(),
            teams_needing_you: self.teams_needing_you,
            teams_working: self.left_panel_view.read(app, |panel, _| {
                panel.coordination.iter().any(|group| {
                    matches!(
                        group.state,
                        super::panel_coordination::CoordinationState::Working
                            | super::panel_coordination::CoordinationState::Planning
                    )
                })
            }),
            usage,
            usage_open: self.rail_usage_card_tag().map(str::to_string),
            usage_menu_open: self.usage_menu_open,
            org: RailOrg {
                signed_in: summary.signed_in,
                name: summary.name.clone(),
                switching: summary.switching,
                person: self.account_identity(app),
            },
            org_menu_open: self.org_menu_open,
            help_menu_open: self.help_menu_open,
            #[cfg(not(target_family = "wasm"))]
            update: RailUpdate::live(),
            #[cfg(target_family = "wasm")]
            update: RailUpdate::idle(),
        })
    }
}

/// The working loader for a rail button whose screen has a task running:
/// a faint full track around the glyph with one arc sweeping clockwise,
/// repainting itself on its own clock so it turns even while the app is
/// otherwise idle. Mounted only while the work is running, so it stops
/// (and the glyph returns to its resting ink) the moment it finishes.
pub(crate) struct WorkingArc {
    child: Box<dyn Element>,
    color: ColorU,
    track: ColorU,
    origin: Option<Point>,
    size: Option<Vector2F>,
}

/// Diameter of the loader ring around its glyph.
const WORKING_ARC_DIAMETER: f32 = 30.0;
const WORKING_ARC_STROKE: f32 = 2.0;
/// Share of the ring the sweeping arc covers.
const WORKING_ARC_FRACTION: f32 = 0.35;
/// One full turn of the arc.
const WORKING_ARC_TURN: Duration = Duration::from_millis(1400);

impl WorkingArc {
    fn new(child: Box<dyn Element>, color: ColorU, track: ColorU) -> Self {
        Self::new_sized(child, color, track, WORKING_ARC_DIAMETER)
    }

    /// The same loader at another diameter: the coordination heading in
    /// the panel reuses it, smaller, around its Layers mark.
    pub(crate) fn new_sized(
        child: Box<dyn Element>,
        color: ColorU,
        track: ColorU,
        diameter: f32,
    ) -> Self {
        Self {
            child: ConstrainedBox::new(Align::new(child).finish())
                .with_width(diameter)
                .with_height(diameter)
                .finish(),
            color,
            track,
            origin: None,
            size: None,
        }
    }
}

impl Element for WorkingArc {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let size = self.child.layout(constraint, ctx, app);
        self.size = Some(size);
        size
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.child.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        if let Some(size) = self.size {
            static START: OnceLock<Instant> = OnceLock::new();
            let turn = (START.get_or_init(Instant::now).elapsed().as_millis() as f32
                / WORKING_ARC_TURN.as_millis() as f32)
                % 1.0;
            let centre = origin + size * 0.5;
            let radius = size.x().min(size.y()) / 2.0 - WORKING_ARC_STROKE / 2.0;
            let samples = ((TAU * radius) / 0.35).ceil() as usize;
            let filled = (WORKING_ARC_FRACTION * samples as f32).round() as usize;
            for step in 0..samples {
                let angle = -FRAC_PI_2 + TAU * (turn + step as f32 / samples as f32);
                let at = centre + vec2f(radius * angle.cos(), radius * angle.sin());
                let tone = if step < filled {
                    self.color
                } else {
                    self.track
                };
                if tone.a == 0 {
                    continue;
                }
                // Taper the tail so the arc reads as motion, not a block.
                let tone = if step < filled {
                    let t = step as f32 / filled.max(1) as f32;
                    ColorU::new(
                        tone.r,
                        tone.g,
                        tone.b,
                        (tone.a as f32 * (0.35 + 0.65 * t)) as u8,
                    )
                } else {
                    tone
                };
                ctx.scene
                    .draw_rect_without_hit_recording(RectF::new(
                        at - vec2f(WORKING_ARC_STROKE / 2.0, WORKING_ARC_STROKE / 2.0),
                        vec2f(WORKING_ARC_STROKE, WORKING_ARC_STROKE),
                    ))
                    .with_background(tone)
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(
                        WORKING_ARC_STROKE / 2.0,
                    )));
            }
            ctx.repaint_after(Duration::from_millis(33));
        }
        self.child.paint(origin, ctx, app);
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        self.child.dispatch_event(event, ctx, app)
    }

    fn size(&self) -> Option<Vector2F> {
        self.size
    }

    fn origin(&self) -> Option<Point> {
        self.origin
    }
}

/// Concentric usage rings painted around a child: a faint full track, then
/// the remaining share in its band colour, clockwise from the top.
struct UsageRing {
    child: Box<dyn Element>,
    /// (remaining fraction, colour), outermost first.
    rings: Vec<(f32, ColorU)>,
    track: ColorU,
    stroke: f32,
    /// Where the filled part starts, in turns clockwise from the top.
    start: f32,
    origin: Option<Point>,
    size: Option<Vector2F>,
}

impl Element for UsageRing {
    fn layout(
        &mut self,
        constraint: SizeConstraint,
        ctx: &mut LayoutContext,
        app: &AppContext,
    ) -> Vector2F {
        let size = self.child.layout(constraint, ctx, app);
        self.size = Some(size);
        size
    }

    fn after_layout(&mut self, ctx: &mut AfterLayoutContext, app: &AppContext) {
        self.child.after_layout(ctx, app);
    }

    fn paint(&mut self, origin: Vector2F, ctx: &mut PaintContext, app: &AppContext) {
        self.origin = Some(Point::from_vec2f(origin, ctx.scene.z_index()));
        if let Some(size) = self.size {
            let centre = origin + size * 0.5;
            let stroke = self.stroke;
            for (index, (fraction, color)) in self.rings.iter().enumerate() {
                let radius =
                    size.x().min(size.y()) / 2.0 - stroke / 2.0 - index as f32 * RING_SPACING;
                if radius <= stroke {
                    continue;
                }
                // Dots close enough together to read as one smooth line.
                let samples = ((TAU * radius) / 0.35).ceil() as usize;
                let filled = (fraction.clamp(0.0, 1.0) * samples as f32).round() as usize;
                for step in 0..samples {
                    let angle = -FRAC_PI_2 + TAU * (self.start + step as f32 / samples as f32);
                    let at = centre + vec2f(radius * angle.cos(), radius * angle.sin());
                    let tone = if step < filled { *color } else { self.track };
                    if tone.a == 0 {
                        continue;
                    }
                    ctx.scene
                        .draw_rect_without_hit_recording(RectF::new(
                            at - vec2f(stroke / 2.0, stroke / 2.0),
                            vec2f(stroke, stroke),
                        ))
                        .with_background(tone)
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(stroke / 2.0)));
                }
            }
        }
        self.child.paint(origin, ctx, app);
    }

    fn dispatch_event(
        &mut self,
        event: &DispatchedEvent,
        ctx: &mut EventContext,
        app: &AppContext,
    ) -> bool {
        self.child.dispatch_event(event, ctx, app)
    }

    fn size(&self) -> Option<Vector2F> {
        self.size
    }

    fn origin(&self) -> Option<Point> {
        self.origin
    }
}

/// Which menu the rail preview shows open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) enum RailPreviewMenu {
    None,
    Account,
    /// The account menu while signed out (local mode).
    AccountSignedOut,
    Help,
}

/// The rail beside the sidebar panel with sample data, for `ui_preview`:
/// Tasks open, counts on Automations and Agent Coordination, one single and
/// one double usage ring, Help and a signed-in organisation.
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) fn app_rail_preview(
    ui: FamilyId,
    theme: &Theme,
    view_id: EntityId,
    search: &warpui::ViewHandle<crate::workspace::InputEditor>,
    menu: RailPreviewMenu,
) -> Box<dyn Element> {
    app_rail_preview_with(ui, theme, view_id, search, menu, RailUpdate::idle(), None)
}

/// [`app_rail_preview`] with the update control in a given state, its
/// Help menu row reading it, and anything else laid over the rail (a
/// tooltip or notice beside it).
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) fn app_rail_preview_with(
    ui: FamilyId,
    theme: &Theme,
    view_id: EntityId,
    search: &warpui::ViewHandle<crate::workspace::InputEditor>,
    menu: RailPreviewMenu,
    update: RailUpdate,
    overlay: Option<(Box<dyn Element>, OffsetPositioning)>,
) -> Box<dyn Element> {
    const HEIGHT: f32 = 900.0;
    const PANEL_WIDTH: f32 = 252.0;
    let states = States::default();
    let help_state = update.state.clone();
    let rail = render_app_rail(RailProps {
        theme,
        ui,
        workspace_id: view_id,
        states: &states,
        active: SidebarNavActive::Tasks,
        automation_failures: 2,
        teams_needing_you: 1,
        teams_working: true,
        usage: std::rc::Rc::new(super::rail_usage_card::sample_rings(
            super::rail_usage_card::now(),
        )),
        usage_open: None,
        usage_menu_open: false,
        org: RailOrg {
            signed_in: menu != RailPreviewMenu::AccountSignedOut,
            name: "Acme".into(),
            switching: false,
            person: ("Ada Lovelace".into(), String::new()),
        },
        org_menu_open: matches!(
            menu,
            RailPreviewMenu::Account | RailPreviewMenu::AccountSignedOut
        ),
        help_menu_open: menu == RailPreviewMenu::Help,
        update,
    });
    let rail = ConstrainedBox::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Max)
            .with_child(super::header::render_rail_segment(theme))
            .with_child(Expanded::new(1.0, rail).finish())
            .finish(),
    )
    .with_width(RAIL_WIDTH)
    .finish();
    let panel = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Max)
        .with_child(super::header::render_left_segment(
            ui,
            theme,
            8.0,
            view_id,
            super::header::NavState {
                can_back: true,
                can_forward: false,
            },
            |_| MouseStateHandle::default(),
        ))
        .with_child(
            Expanded::new(
                1.0,
                super::panel_coordination::marketing_sidebar(
                    ui,
                    theme,
                    view_id,
                    search,
                    (PANEL_WIDTH, HEIGHT),
                ),
            )
            .finish(),
        )
        .finish();
    let page = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(rail)
        .with_child(ConstrainedBox::new(panel).with_width(PANEL_WIDTH).finish())
        .finish();
    let mut stack = warpui::elements::Stack::new().with_child(page);
    match menu {
        RailPreviewMenu::None => {}
        RailPreviewMenu::Account | RailPreviewMenu::AccountSignedOut => {
            let summary = super::org_menu::OrgSummary {
                signed_in: menu == RailPreviewMenu::Account,
                name: "Acme".into(),
                plan: None,
                email: "ada@acme.dev".into(),
                organisations: Vec::new(),
                active_id: None,
                switching: false,
                free_tier: true,
            };
            let (_, menus) =
                super::org_menu::org_menu_overlays(&summary, None, theme, ui, view_id, &states);
            for (element, offset) in menus {
                stack.add_positioned_overlay_child(element, offset);
            }
        }
        RailPreviewMenu::Help => {
            let (_, element, offset) =
                super::org_menu::help_menu_overlay(help_state, theme, ui, view_id, &states);
            stack.add_positioned_overlay_child(element, offset);
        }
    }
    if let Some((element, offset)) = overlay {
        stack.add_positioned_overlay_child(element, offset);
    }
    ConstrainedBox::new(stack.finish())
        .with_width(RAIL_WIDTH + PANEL_WIDTH)
        .with_height(HEIGHT + crate::theme::HEADER_BAR_HEIGHT)
        .finish()
}

/// Which screen the window preview shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) enum WindowPreviewScreen {
    /// The workspace, with the left panel.
    Home,
    /// A full-window screen (Automations): no panel, Automations active.
    Automations,
    /// Settings: no panel, no rail button active.
    Settings,
}

/// The whole window for `ui_preview`: rail, header and either the left
/// panel beside a workspace (Home) or `content` across everything right of
/// the rail (a full-window screen).
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) fn window_screens_preview(
    ui: FamilyId,
    theme: &Theme,
    view_id: EntityId,
    search: &warpui::ViewHandle<crate::workspace::InputEditor>,
    screen: WindowPreviewScreen,
    content: Box<dyn Element>,
) -> Box<dyn Element> {
    // The preview window's size.
    const WIDTH: f32 = 1180.0;
    const HEIGHT: f32 = 900.0 - crate::theme::HEADER_BAR_HEIGHT;
    const PANEL_WIDTH: f32 = 252.0;
    let home = screen == WindowPreviewScreen::Home;
    let states = States::default();
    let rail = render_app_rail(RailProps {
        theme,
        ui,
        workspace_id: view_id,
        states: &states,
        active: match screen {
            WindowPreviewScreen::Home => SidebarNavActive::Home,
            WindowPreviewScreen::Automations => SidebarNavActive::Automations,
            WindowPreviewScreen::Settings => SidebarNavActive::None,
        },
        automation_failures: 0,
        teams_needing_you: 1,
        teams_working: false,
        usage: std::rc::Rc::new(super::rail_usage_card::sample_rings(
            super::rail_usage_card::now(),
        )),
        usage_open: None,
        usage_menu_open: false,
        org: RailOrg {
            signed_in: true,
            name: "Acme".into(),
            switching: false,
            person: ("Ada Lovelace".into(), String::new()),
        },
        org_menu_open: false,
        help_menu_open: false,
        update: RailUpdate::idle(),
    });
    let rail = ConstrainedBox::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Max)
            .with_child(super::header::render_rail_segment(theme))
            .with_child(Expanded::new(1.0, rail).finish())
            .finish(),
    )
    .with_width(RAIL_WIDTH)
    .finish();
    let mut row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(rail);
    if home {
        let panel = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Max)
            .with_child(super::header::render_left_segment(
                ui,
                theme,
                8.0,
                view_id,
                super::header::NavState {
                    can_back: true,
                    can_forward: false,
                },
                |_| MouseStateHandle::default(),
            ))
            .with_child(
                Expanded::new(
                    1.0,
                    super::panel_coordination::marketing_sidebar(
                        ui,
                        theme,
                        view_id,
                        search,
                        (PANEL_WIDTH, HEIGHT),
                    ),
                )
                .finish(),
            )
            .finish();
        row = row.with_child(ConstrainedBox::new(panel).with_width(PANEL_WIDTH).finish());
    }
    let header = super::header::render_center_segment(
        ui,
        theme,
        view_id,
        home,
        super::header::NavState {
            can_back: true,
            can_forward: false,
        },
        8.0,
        home,
        |_| MouseStateHandle::default(),
        true,
        0,
        0,
        false,
        false,
        false,
        false,
        None,
        None,
        None,
        None,
        false,
        false,
        false,
    );
    let center = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Max)
        .with_child(header)
        .with_child(
            Expanded::new(
                1.0,
                Container::new(content)
                    .with_background_color(theme.content_background())
                    .finish(),
            )
            .finish(),
        )
        .finish();
    row = row.with_child(Expanded::new(1.0, center).finish());
    ConstrainedBox::new(
        Container::new(row.finish())
            .with_background_color(theme.solid_background())
            .finish(),
    )
    .with_width(WIDTH)
    .with_height(HEIGHT + crate::theme::HEADER_BAR_HEIGHT)
    .finish()
}

/// A workspace terminal stand-in for the Home preview.
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) fn home_terminal_preview(ui: FamilyId, theme: &Theme) -> Box<dyn Element> {
    let mut lines = Flex::column().with_spacing(6.0);
    for (line, strong) in [
        ("~/acme-app  feat/team-invites", true),
        ("$ cargo test", false),
        ("   Compiling acme-app v0.4.1", false),
        ("    Finished test profile in 6.2s", false),
        ("test result: ok. 128 passed; 0 failed", false),
    ] {
        lines = lines.with_child(
            warpui::elements::Text::new(line.to_string(), ui, crate::theme::type_scale::body())
                .with_color(if strong {
                    theme.main_text()
                } else {
                    theme.sub_text()
                })
                .finish(),
        );
    }
    Container::new(lines.finish())
        .with_padding_left(20.0)
        .with_padding_top(18.0)
        .finish()
}
