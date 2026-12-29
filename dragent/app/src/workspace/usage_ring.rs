//! Usage rings: which agent accounts have one, what each shows, and how it is
//! drawn. The app rail shows the picked accounts; the Usage popover shows one
//! for every agent.

use std::collections::{HashMap, HashSet};
use std::f32::consts::{FRAC_PI_2, TAU};
use std::rc::Rc;

use dragent_host::agent_usage::{AccountUsage, Window};
use warpui::color::ColorU;
use warpui::elements::{
    Align, ChildAnchor, ConstrainedBox, Container, Element, Empty, OffsetPositioning, ParentAnchor,
    ParentElement, ParentOffsetBounds, Point, SizeConstraint, Stack,
};
use warpui::geometry::rect::RectF;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::{AfterLayoutContext, AppContext, EntityId, EventContext, LayoutContext, PaintContext};
use warpui_core::event::DispatchedEvent;
use warpui_core::scene::{CornerRadius, Radius};

use super::action::PromptAgent;
use crate::settings::{AppSettings, RailUsageWindow};
use crate::theme::Theme;

/// The most rings the rail shows.
pub(crate) const MAX_RAIL_RINGS: usize = 4;
/// The agents whose leading account has a ring until the person picks.
const DEFAULT_RAIL_AGENTS: [PromptAgent; 2] = [PromptAgent::Codex, PromptAgent::Claude];
/// A rail button's box, which a ring sits inside.
const BUTTON_SIZE: f32 = 36.0;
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
    /// Every window as it stands now, for the card.
    pub windows: Vec<Window>,
    /// The account the agent's own ring stands for: its default one, or
    /// the first when the default has been removed.
    pub leads: bool,
    /// There is something to say: a reading, a note, or an installed
    /// agent's leading account. Others show only when picked.
    pub known: bool,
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
    /// How this account is saved among the picked ones.
    pub(crate) fn key(&self) -> String {
        account_key(self.agent.command_key(), &self.account)
    }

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
    (BUTTON_SIZE - diameter) / 2.0
}

// ── Which accounts ───────────────────────────────────────────────────────────

/// How an account is saved among the picked ones.
pub(crate) fn account_key(provider: &str, account: &str) -> String {
    format!("{provider}:{account}")
}

fn windows_of(account: &AccountUsage, now: i64) -> Vec<Window> {
    let usage = account.usage.as_ref();
    usage.map_or_else(Vec::new, |usage| usage.windows_at(now))
}

/// Default accounts first, then ones with a reading.
fn ordered(accounts: &[AccountUsage], now: i64) -> Vec<&AccountUsage> {
    let mut ordered: Vec<_> = accounts.iter().collect();
    ordered.sort_by_key(|account| {
        (
            !account.default,
            windows_of(account, now).is_empty(),
            account.usage.is_none(),
        )
    });
    ordered
}

/// The account an agent's own ring stands for. Its default can name an
/// account that has since been removed: then the first of its others.
fn leading<'a>(ordered: &[&'a AccountUsage], provider: &str) -> Option<&'a AccountUsage> {
    ordered
        .iter()
        .find(|account| account.provider == provider)
        .copied()
}

/// The keys of the accounts with a ring in the rail: the picked ones that
/// still exist, else the leading accounts of Codex and Claude.
pub(crate) fn rail_keys(
    picked: Option<&[String]>,
    accounts: &[AccountUsage],
    now: i64,
) -> Vec<String> {
    let key = |account: &AccountUsage| account_key(&account.provider, &account.account);
    let Some(picked) = picked else {
        let ordered = ordered(accounts, now);
        return DEFAULT_RAIL_AGENTS
            .iter()
            .filter_map(|agent| leading(&ordered, agent.command_key()))
            .map(key)
            .collect();
    };
    let mut keys: Vec<String> = Vec::new();
    for saved in picked {
        if !keys.contains(saved) && accounts.iter().any(|account| key(account) == *saved) {
            keys.push(saved.clone());
        }
    }
    keys.truncate(MAX_RAIL_RINGS);
    keys
}

/// The rail's accounts after switching one on or off; at the limit, turning
/// another on changes nothing.
pub(crate) fn toggled(mut keys: Vec<String>, key: &str, on: bool) -> Vec<String> {
    keys.retain(|shown| on || shown != key);
    if on && keys.len() < MAX_RAIL_RINGS && !keys.iter().any(|shown| shown == key) {
        keys.push(key.to_string());
    }
    keys
}

// ── What each shows ──────────────────────────────────────────────────────────

/// Every account's ring, and the rail's own.
#[derive(Default)]
pub(crate) struct UsageRings {
    pub all: Vec<RailUsage>,
    pub rail: Vec<RailUsage>,
}

impl UsageRings {
    fn new(
        accounts: &[AccountUsage],
        installed: &HashSet<PromptAgent>,
        picked: Option<&[String]>,
        window: RailUsageWindow,
        now: i64,
    ) -> Self {
        let all = usage_rings(accounts, installed, window, now);
        let rail = rail_keys(picked, accounts, now)
            .iter()
            .filter_map(|key| all.iter().find(|ring| ring.key() == *key))
            // Picked by the person: shown whatever is known of it.
            .filter(|ring| ring.known || picked.is_some())
            .cloned()
            .collect();
        Self { all, rail }
    }

    /// The ring that stands for `agent`, when there is anything to show.
    pub(crate) fn of(&self, agent: PromptAgent) -> Option<&RailUsage> {
        self.all
            .iter()
            .find(|ring| ring.agent == agent && ring.leads && ring.known)
    }

    /// Sample data, for `ui_preview`.
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    pub(crate) fn sample(now: i64) -> Self {
        let all = super::rail_usage_card::sample_rings(now);
        let rail = all.iter().take(2).cloned().collect();
        Self { all, rail }
    }

    /// The rings of sample accounts, for `ui_preview`.
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    pub(crate) fn sample_of(accounts: &[AccountUsage], now: i64) -> Self {
        Self::new(accounts, &HashSet::new(), None, RailUsageWindow::Both, now)
    }
}

/// What a workspace's rings were computed from: they stay the same until
/// that changes, or a shown limit window resets.
#[derive(Clone, PartialEq)]
struct Inputs {
    accounts: Vec<AccountUsage>,
    installed: u64,
    picked: Option<Vec<String>>,
    window: RailUsageWindow,
}

struct Memo {
    inputs: Inputs,
    /// The earliest window reset after the rings were computed.
    valid_until: Option<i64>,
    rings: Rc<UsageRings>,
}

thread_local! {
    static USAGE_RINGS: std::cell::RefCell<HashMap<EntityId, Memo>> = Default::default();
}

/// The person's rings, reused across frames: the rail is rebuilt on every
/// workspace frame, the rings only change when usage is re-read.
#[cfg_attr(target_family = "wasm", allow(dead_code))]
pub(crate) fn usage_rings_memo(
    workspace: EntityId,
    accounts: &[AccountUsage],
    installed: &HashSet<PromptAgent>,
    now: i64,
) -> Rc<UsageRings> {
    let settings = AppSettings::global();
    let picked = settings.rail_usage_accounts.as_deref();
    let window = settings.rail_usage_window;
    let installed_bits = PromptAgent::ALL
        .into_iter()
        .enumerate()
        .filter(|(_, agent)| installed.contains(agent))
        .fold(0u64, |bits, (index, _)| bits | (1u64 << (index % 64)));
    let hit = USAGE_RINGS.with(|memo| {
        memo.borrow().get(&workspace).and_then(|memo| {
            let fresh = memo.inputs.installed == installed_bits
                && memo.inputs.window == window
                && memo.valid_until.is_none_or(|until| now < until)
                && memo.inputs.picked.as_deref() == picked
                && memo.inputs.accounts == accounts;
            fresh.then(|| memo.rings.clone())
        })
    });
    if let Some(rings) = hit {
        return rings;
    }
    let rings = Rc::new(UsageRings::new(accounts, installed, picked, window, now));
    let valid_until = accounts
        .iter()
        .flat_map(|account| account.usage.iter())
        .filter_map(|usage| usage.windows_change_at(now))
        .min();
    USAGE_RINGS.with(|memo| {
        memo.borrow_mut().insert(
            workspace,
            Memo {
                inputs: Inputs {
                    accounts: accounts.to_vec(),
                    installed: installed_bits,
                    picked: picked.map(<[String]>::to_vec),
                    window,
                },
                valid_until,
                rings: rings.clone(),
            },
        );
    });
    rings
}

/// The windows a ring shows, outermost first: Weekly round 5-hour, or the
/// one asked for. An agent that reports neither shows its tightest limit.
fn ring_windows(windows: &[Window], window: RailUsageWindow) -> Vec<&Window> {
    let find = |label: &str| windows.iter().find(|window| window.label == label);
    let (weekly, hours) = (find("Weekly"), find("5-hour"));
    let shown: Vec<_> = match window {
        RailUsageWindow::Both => weekly.into_iter().chain(hours).collect(),
        RailUsageWindow::Weekly => weekly.or(hours).into_iter().collect(),
        RailUsageWindow::FiveHour => hours.or(weekly).into_iter().collect(),
    };
    if !shown.is_empty() {
        return shown;
    }
    windows
        .iter()
        .max_by(|a, b| a.used_percent.total_cmp(&b.used_percent))
        .into_iter()
        .collect()
}

/// A ring for every account, default accounts first. With nothing read (or
/// an error) it is a failed one: an empty track.
fn usage_rings(
    accounts: &[AccountUsage],
    installed: &HashSet<PromptAgent>,
    window: RailUsageWindow,
    now: i64,
) -> Vec<RailUsage> {
    let ordered = ordered(accounts, now);
    ordered
        .iter()
        .filter_map(|account| {
            let agent = PromptAgent::ALL
                .into_iter()
                .find(|agent| agent.command_key() == account.provider)?;
            let several = accounts
                .iter()
                .filter(|other| other.provider == account.provider)
                .count()
                > 1;
            let leads = leading(&ordered, &account.provider)
                .is_some_and(|leader| leader.account == account.account);
            let windows = windows_of(account, now);
            let failed = windows.is_empty();
            let usage = account.usage.as_ref();
            let note = usage.and_then(|usage| usage.note.clone());
            let shown = ring_windows(&windows, window);
            let label = if several && !account.label.is_empty() {
                format!(
                    "{} · {}",
                    agent_name(agent),
                    super::usage_words::account_name(&account.label)
                )
            } else {
                agent_name(agent).to_string()
            };
            Some(RailUsage {
                agent,
                account: account.account.clone(),
                label,
                plan: usage.and_then(|usage| usage.plan.clone()),
                rings: shown
                    .iter()
                    .map(|window| ((100.0 - window.used_percent) / 100.0).clamp(0.0, 1.0) as f32)
                    .collect(),
                ring_labels: shown.iter().map(|window| window.label.clone()).collect(),
                leads,
                known: !failed || note.is_some() || (leads && installed.contains(&agent)),
                alternate: several && !leads,
                failed,
                windows,
                note,
                lines: usage.map(|usage| usage.lines.clone()).unwrap_or_default(),
            })
        })
        .collect()
}

/// The name a usage card leads with.
fn agent_name(agent: PromptAgent) -> &'static str {
    match agent {
        PromptAgent::Claude => "Claude",
        other => other.label(),
    }
}

// ── Drawing ──────────────────────────────────────────────────────────────────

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

/// An account's mark: its agent's icon inside a ring per limit window, each
/// filled by what is LEFT of it in traffic-light steps. A failed reading is
/// the bare track round a faded icon.
pub(crate) fn ring_mark(ring: &RailUsage, theme: &Theme, icon_alpha: f32) -> Box<dyn Element> {
    let (diameter, stroke, glyph_size) = if ring.double() {
        (RING_DOUBLE, RING_DOUBLE_STROKE, RING_DOUBLE_GLYPH)
    } else {
        (RING_SINGLE, RING_SINGLE_STROKE, RING_SINGLE_GLYPH)
    };
    let alpha = if ring.failed { 0.5 } else { icon_alpha };
    let image = super::project_prompt::agent_image(ring.agent, theme, glyph_size, alpha);
    let image = if ring.alternate {
        let mut stack = Stack::new().with_child(image);
        stack.add_positioned_overlay_child(
            ConstrainedBox::new(
                Container::new(Empty::new().finish())
                    .with_background_color(theme.accent)
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(ACCOUNT_DOT / 2.0)))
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
    let track = theme.app_rail_ring_track();
    let rings = if ring.failed {
        vec![(0.0, track)]
    } else {
        ring.rings
            .iter()
            .take(2)
            .map(|left| (*left, remaining_color(theme, *left)))
            .collect()
    };
    Box::new(UsageRing {
        child: mark,
        rings,
        track,
        stroke,
        start: 0.0,
        origin: None,
        size: None,
    })
}

/// Concentric usage rings painted around a child: a faint full track, then
/// the remaining share in its band colour, clockwise from the top.
pub(crate) struct UsageRing {
    pub child: Box<dyn Element>,
    /// (remaining fraction, colour), outermost first.
    pub rings: Vec<(f32, ColorU)>,
    pub track: ColorU,
    pub stroke: f32,
    /// Where the filled part starts, in turns clockwise from the top.
    pub start: f32,
    pub origin: Option<Point>,
    pub size: Option<Vector2F>,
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

#[cfg(test)]
mod tests {
    use super::*;
    use dragent_host::agent_usage::Usage;

    fn window(label: &str, used: f64, resets_at: i64) -> Window {
        Window {
            label: label.into(),
            used_percent: used,
            resets_at: Some(resets_at),
        }
    }

    /// The rings that have something to say.
    fn rings_of(
        accounts: &[AccountUsage],
        installed: &HashSet<PromptAgent>,
        now: i64,
    ) -> Vec<RailUsage> {
        let mut rings = usage_rings(accounts, installed, RailUsageWindow::Both, now);
        rings.retain(|ring| ring.known);
        rings
    }

    fn reading(provider: &str, account: &str, windows: Vec<Window>) -> AccountUsage {
        AccountUsage {
            provider: provider.into(),
            account: account.into(),
            label: account.into(),
            default: account == "system",
            usage: Some(Usage {
                provider: provider.into(),
                account: account.into(),
                windows,
                plan: None,
                updated_at: 0,
                note: None,
                lines: Vec::new(),
            }),
        }
    }

    #[test]
    fn the_rail_shows_the_picked_accounts_of_any_agent() {
        let accounts = [
            reading("claude", "system", vec![window("Weekly", 10.0, 900)]),
            reading("codex", "system", vec![window("Weekly", 20.0, 900)]),
            reading("copilot", "system", vec![window("Chat", 30.0, 900)]),
            AccountUsage {
                usage: None,
                ..reading("cursor-agent", "system", Vec::new())
            },
        ];
        let rail = |picked: Option<&[String]>| -> Vec<String> {
            UsageRings::new(
                &accounts,
                &HashSet::new(),
                picked,
                RailUsageWindow::Both,
                100,
            )
            .rail
            .iter()
            .map(RailUsage::key)
            .collect()
        };
        // Until the person picks: Codex and Claude.
        assert_eq!(rail(None), ["codex:system", "claude:system"]);
        // Then exactly theirs, in their order, even with nothing read yet;
        // removed accounts and repeats are left out.
        let picked = [
            "cursor-agent:system",
            "copilot:system",
            "claude:gone",
            "copilot:system",
        ]
        .map(String::from);
        assert_eq!(
            rail(Some(&picked)),
            ["cursor-agent:system", "copilot:system"]
        );
        assert!(rail(Some(&[])).is_empty());
    }

    #[test]
    fn at_most_four_accounts_are_picked() {
        let keys: Vec<String> = ["a", "b", "c"].map(String::from).into();
        let four = toggled(keys, "d", true);
        assert_eq!(four, ["a", "b", "c", "d"]);
        assert_eq!(toggled(four.clone(), "e", true), four);
        assert_eq!(toggled(four.clone(), "a", true), four);
        assert_eq!(toggled(four, "b", false), ["a", "c", "d"]);
    }

    #[test]
    fn a_ring_shows_the_chosen_limits_or_the_tightest_one() {
        let labels = |windows: &[Window], window| -> Vec<String> {
            ring_windows(windows, window)
                .iter()
                .map(|window| window.label.clone())
                .collect()
        };
        let both = [window("5-hour", 1.0, 9), window("Weekly", 2.0, 9)];
        assert_eq!(labels(&both, RailUsageWindow::Both), ["Weekly", "5-hour"]);
        assert_eq!(labels(&both, RailUsageWindow::FiveHour), ["5-hour"]);
        assert_eq!(labels(&both, RailUsageWindow::Weekly), ["Weekly"]);
        assert_eq!(labels(&both[..1], RailUsageWindow::Weekly), ["5-hour"]);
        let other = [window("Chat", 30.0, 9), window("Completions", 70.0, 9)];
        assert_eq!(labels(&other, RailUsageWindow::Both), ["Completions"]);
        assert!(labels(&[], RailUsageWindow::Both).is_empty());
    }

    #[test]
    fn rings_put_weekly_outside_five_hour_inside_and_mark_other_accounts() {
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
        let rings = rings_of(&accounts, &installed, now);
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
        let rings = rings_of(&empty, &installed, now);
        assert!(rings[0].failed && rings[0].label == "Claude");
        assert!(rings_of(&empty, &Default::default(), now).is_empty());

        // The default account was removed: another one leads, unmarked, and
        // keeps its place even with nothing to show yet.
        let orphaned = [
            account("system", "System login", false, Vec::new()),
            account("work", "Work", false, vec![window("Weekly", 5.0, now + 60)]),
        ];
        let rings = rings_of(&orphaned, &installed, now);
        assert_eq!((rings.len(), rings[0].account.as_str()), (1, "work"));
        assert!(!rings[0].alternate && !rings[0].failed);
        let rings = rings_of(&orphaned[..1], &installed, now);
        assert!(rings[0].failed);

        // Past a window's reset the ring stays, full, until the next check.
        let rings = rings_of(&accounts, &installed, now + 61);
        assert_eq!(rings[0].rings, [1.0, 1.0]);
        assert_eq!(rings[0].ring_labels, ["Weekly", "5-hour"]);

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
        let rings = rings_of(&[noted], &Default::default(), now);
        assert!(rings[0].failed);
        assert_eq!(rings[0].note.as_deref(), Some("Sign in to Claude Code"));
    }
}
