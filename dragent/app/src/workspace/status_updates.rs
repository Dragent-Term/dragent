//! Updates, in the bottom status bar: an icon that takes the accent colour
//! and a count when something is new (Dragent itself, or an agent's
//! command-line tool), with a popover listing each: what's installed, what's
//! out, and a button that updates it in the background (`agent_updates`).
//!
//! Agents' latest versions come from where the installed copy did: Homebrew
//! for a Homebrew copy, else the public npm registry (where most of them,
//! Claude Code included, are published). An agent installed by its own
//! script with no registry entry simply isn't offered an update here.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use warpui::color::ColorU;
use warpui::elements::{
    Align, ChildAnchor, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded,
    Flex, OffsetPositioning, ParentElement, PositionedElementAnchor, PositionedElementOffsetBounds,
    SavePosition, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::geometry::vector::vec2f;
use warpui::EntityId;
use warpui_core::assets::asset_cache::AssetSource;
use warpui_core::elements::{DispatchEventResult, EventHandler, Hoverable, MouseStateHandle};
use warpui_core::image_cache::CacheOption;
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, DropShadow, Radius};

use super::action::PromptAgent;
use super::installs::{spin, Installs};
use super::WorkspaceAction;
use crate::autoupdate::UpdateState;
use crate::icons::{render_icon, AppIcon};
use crate::settings::{tool_catalog, AgentUpdates};
use crate::theme::{text_size, Theme};

type States = RefCell<HashMap<String, MouseStateHandle>>;

const BUTTON_TAG: &str = "status_updates_button";
const POPOVER_WIDTH: f32 = 350.0;
/// How often agents are checked again on their own.
const RECHECK: Duration = Duration::from_secs(6 * 3600);
/// How soon after a check that couldn't reach a registry, or an update
/// started from here (it may fail or be cancelled).
const RETRY: Duration = Duration::from_secs(10 * 60);
/// How often automatic updates look for an agent that is free.
const AUTO_EVERY: Duration = Duration::from_secs(60);
/// An update running this long is called slow. It is never stopped.
const SLOW: Duration = Duration::from_secs(5 * 60);

/// Where one agent's update is.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Job {
    Waiting,
    Running,
    /// Updated, now at this version.
    Done(String),
    /// Why it didn't work.
    Failed(String),
}

impl Job {
    pub fn busy(&self) -> bool {
        matches!(self, Job::Waiting | Job::Running)
    }
}

/// One finished update, for the notice.
pub(crate) struct Outcome {
    pub agent: PromptAgent,
    pub job: Job,
}

/// One agent tool with a newer version out.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ToolUpdate {
    pub agent: PromptAgent,
    pub installed: String,
    pub latest: String,
    /// The command that updates the copy Dragent runs.
    pub command: Option<String>,
    /// Its update, once asked for.
    pub job: Option<Job>,
    /// When that update began to run.
    pub since: Option<Instant>,
}

impl ToolUpdate {
    fn busy(&self) -> bool {
        self.job.as_ref().is_some_and(Job::busy)
    }
    fn failed(&self) -> bool {
        matches!(self.job, Some(Job::Failed(_)))
    }
    fn slow(&self) -> bool {
        self.job == Some(Job::Running) && self.since.is_some_and(|at| at.elapsed() > SLOW)
    }
    fn done(&self) -> bool {
        matches!(self.job, Some(Job::Done(_)))
    }
}

#[derive(Default)]
struct Checks {
    tools: Vec<ToolUpdate>,
    /// The agents the last check covered, and when to check them again.
    covered: Vec<PromptAgent>,
    next: Option<Instant>,
    checking: bool,
    /// The last check was asked for, so it shows even with checks off.
    asked: bool,
    /// Updates that ended since the window last said how they went.
    outcomes: Vec<Outcome>,
    /// Versions already tried. Automatic updates try each one once.
    tried: Vec<(PromptAgent, String)>,
    next_auto: Option<Instant>,
}

impl Checks {
    /// Whether to check `agents` on our own now. Installed agents are only
    /// known a moment after launch, so an agent no check has covered yet is
    /// due at once.
    fn due(&self, agents: &[PromptAgent], now: Instant) -> bool {
        !agents.is_empty()
            && (self.next.is_none_or(|next| now >= next)
                || agents.iter().any(|agent| !self.covered.contains(agent)))
    }

    /// Take in what a check found. An update under way keeps its row, and
    /// one that failed keeps its reason while it is still out of date.
    fn found(&mut self, mut found: Vec<ToolUpdate>) {
        for old in std::mem::take(&mut self.tools) {
            match found.iter_mut().find(|new| new.agent == old.agent) {
                Some(new) if old.busy() => *new = old,
                // Why it failed holds for that version only.
                Some(new) if old.failed() && old.latest == new.latest => new.job = old.job,
                None if old.busy() => found.push(old),
                _ => {}
            }
        }
        self.tools = found;
    }

    /// Agents an automatic update may take: not started, and this version
    /// not tried before.
    fn untried(&self) -> Vec<PromptAgent> {
        self.tools
            .iter()
            .filter(|t| t.job.is_none() && t.command.is_some())
            .filter(|t| {
                !self
                    .tried
                    .iter()
                    .any(|(agent, version)| *agent == t.agent && *version == t.latest)
            })
            .map(|t| t.agent)
            .collect()
    }

    fn mark_tried(&mut self, agent: PromptAgent) {
        if let Some(tool) = self.tools.iter().find(|t| t.agent == agent) {
            let version = tool.latest.clone();
            self.tried.retain(|(other, _)| *other != agent);
            self.tried.push((agent, version));
        }
    }
}

fn checks() -> &'static Mutex<Checks> {
    static CHECKS: std::sync::OnceLock<Mutex<Checks>> = std::sync::OnceLock::new();
    CHECKS.get_or_init(|| Mutex::new(Checks::default()))
}

/// Checks on Dragent's own are turned off.
fn off() -> bool {
    crate::settings::AppSettings::global().agent.agent_updates == AgentUpdates::Off
}

/// The tool updates last found, and whether a check runs now.
pub(crate) fn tool_updates() -> (Vec<ToolUpdate>, bool) {
    let off = off();
    checks()
        .lock()
        .map(|c| {
            let shown = |t: &&ToolUpdate| !off || c.asked || t.job.is_some();
            (c.tools.iter().filter(shown).cloned().collect(), c.checking)
        })
        .unwrap_or_default()
}

/// Agents automatic updates could take now; empty until it's time to look.
pub(crate) fn waiting_for_auto() -> Vec<PromptAgent> {
    let Ok(mut c) = checks().lock() else {
        return Vec::new();
    };
    let now = Instant::now();
    if c.checking
        || c.tools.iter().any(ToolUpdate::busy)
        || c.next_auto.is_some_and(|next| now < next)
    {
        return Vec::new();
    }
    let waiting = c.untried();
    if !waiting.is_empty() {
        c.next_auto = Some(now + AUTO_EVERY);
    }
    waiting
}

/// The version in a tool's `--version` output ("2.1.334 (Claude Code)",
/// "codex-cli 0.173.0", "v1.4.2").
pub(crate) fn parse_version(text: &str) -> Option<Vec<u64>> {
    text.split(|c: char| c.is_whitespace() || c == '(' || c == ')' || c == ',')
        .map(|word| word.trim_start_matches('v'))
        .find_map(|word| {
            let core = word.split(['-', '+']).next()?;
            let parts: Vec<u64> = core
                .split('.')
                .map(|p| p.parse().ok())
                .collect::<Option<_>>()?;
            (parts.len() >= 2).then_some(parts)
        })
}

pub(crate) fn show_version(parts: &[u64]) -> String {
    parts
        .iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join(".")
}

/// The newest version published at `from`, if it answers.
fn latest_version(from: &tool_catalog::Latest) -> Option<Vec<u64>> {
    use tool_catalog::Latest;
    let (url, field) = match from {
        Latest::Npm(package) => {
            let name = package.replacen('/', "%2F", 1);
            (
                format!("https://registry.npmjs.org/{name}/latest"),
                "/version",
            )
        }
        Latest::Homebrew {
            package,
            cask: true,
        } => (
            format!("https://formulae.brew.sh/api/cask/{package}.json"),
            "/version",
        ),
        Latest::Homebrew {
            package,
            cask: false,
        } => (
            format!("https://formulae.brew.sh/api/formula/{package}.json"),
            "/versions/stable",
        ),
    };
    let body: serde_json::Value = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(8))
        .build()
        .ok()?
        .get(url)
        .send()
        .ok()?
        .json()
        .ok()?;
    parse_version(body.pointer(field)?.as_str()?)
}

/// Check `agents` again, off the UI thread, unless a check is running or
/// none is due yet (`force` skips that wait).
pub(crate) fn check_tools(agents: Vec<PromptAgent>, force: bool) {
    if !force && off() {
        return;
    }
    {
        let Ok(mut c) = checks().lock() else { return };
        if c.checking || !(force || c.due(&agents, Instant::now())) {
            return;
        }
        c.checking = true;
        c.asked = force;
        c.covered = agents.clone();
    }
    crate::bg::detach(move || {
        let os = tool_catalog::Os::of(std::env::consts::OS);
        let listed: Vec<(PromptAgent, &'static str)> = agents
            .into_iter()
            .filter_map(|agent| {
                let tool = agent.cli()?;
                tool_catalog::registry_package(tool)?;
                Some((agent, tool))
            })
            .collect();
        let queries: Vec<_> = listed
            .iter()
            .map(|(_, tool)| tool_catalog::query(tool))
            .collect();
        let report = dragent_host::host_tools::report(&queries);
        let mut found = Vec::new();
        let mut unanswered = false;
        for ((agent, tool), tool_report) in listed.iter().zip(report.tools.iter()) {
            let Some(installed) = tool_report.version.as_deref().and_then(parse_version) else {
                // Installed but slow to answer this time: ask again soon.
                unanswered |= tool_report.resolved.is_some();
                continue;
            };
            let Some(latest) =
                tool_catalog::latest_from(tool, tool_report).and_then(|from| latest_version(&from))
            else {
                log::warn!("[updates] no answer about the newest {tool}");
                unanswered = true;
                continue;
            };
            if latest > installed {
                found.push(ToolUpdate {
                    agent: *agent,
                    installed: show_version(&installed),
                    latest: show_version(&latest),
                    command: tool_catalog::update_command(tool, tool_report, os)
                        .map(|(command, _)| command),
                    job: None,
                    since: None,
                });
            }
        }
        if let Ok(mut c) = checks().lock() {
            c.found(found);
            c.next = Some(Instant::now() + if unanswered { RETRY } else { RECHECK });
            c.checking = false;
        }
    });
}

/// Whether any agent is being updated now.
pub(crate) fn updating() -> bool {
    checks()
        .lock()
        .is_ok_and(|c| c.tools.iter().any(ToolUpdate::busy))
}

/// Line up updates for `agents`, skipping any already under way.
pub(crate) fn queue(agents: &[PromptAgent]) -> Vec<ToolUpdate> {
    let Ok(mut c) = checks().lock() else {
        return Vec::new();
    };
    c.tools
        .iter_mut()
        .filter(|t| agents.contains(&t.agent) && t.command.is_some() && !t.busy() && !t.done())
        .map(|t| {
            t.job = Some(Job::Waiting);
            t.clone()
        })
        .collect()
}

pub(crate) fn set_job(agent: PromptAgent, job: Job) {
    if let Ok(mut c) = checks().lock() {
        if let Some(tool) = c.tools.iter_mut().find(|t| t.agent == agent) {
            if job == Job::Running {
                tool.since = Some(Instant::now());
            }
            tool.job = Some(job.clone());
        }
        if !job.busy() {
            c.mark_tried(agent);
            c.outcomes.push(Outcome { agent, job });
        }
    }
}

/// Take an automatic update back to a plain reminder: the agent is in use
/// (it'll be tried again), or this version can't be done unattended (`tried`).
pub(crate) fn put_back(agent: PromptAgent, tried: bool) {
    if let Ok(mut c) = checks().lock() {
        if let Some(tool) = c.tools.iter_mut().find(|t| t.agent == agent) {
            tool.job = None;
        }
        if tried {
            c.mark_tried(agent);
        }
    }
}

/// How the updates since the last call went.
pub(crate) fn take_outcomes() -> Vec<Outcome> {
    checks()
        .lock()
        .map(|mut c| std::mem::take(&mut c.outcomes))
        .unwrap_or_default()
}

/// The command for updating `agent` by hand in a terminal. It leaves the
/// list; a check once that had time to finish says whether it worked.
pub(crate) fn hand_over(agent: PromptAgent) -> Option<String> {
    let mut c = checks().lock().ok()?;
    let at = c.tools.iter().position(|t| t.agent == agent && !t.busy())?;
    let command = c.tools[at].command.clone()?;
    c.tools.remove(at);
    c.next = Some(Instant::now() + RETRY);
    Some(command)
}

fn state(states: &States, key: &str) -> MouseStateHandle {
    states
        .borrow_mut()
        .entry(key.to_string())
        .or_default()
        .clone()
}

/// Dragent has news for the popover: a download, a ready update, an
/// install under way, or an error to retry.
fn app_listed(app: &UpdateState) -> bool {
    matches!(
        app,
        UpdateState::Downloading { .. }
            | UpdateState::Ready(_)
            | UpdateState::Installing(_)
            | UpdateState::Error(_)
    )
}

/// How many things are new: Dragent counts while it has news.
fn count(app: &UpdateState, tools: &[ToolUpdate]) -> usize {
    tools.iter().filter(|t| !t.done()).count() + usize::from(app_listed(app))
}

/// The icon: quiet while everything is current; in the accent colour with a
/// count beside it when there are updates; a spinner while one installs; red
/// when one failed.
pub(crate) fn render_updates_button(
    app: &UpdateState,
    tools: &[ToolUpdate],
    installs: &Installs,
    open: bool,
    theme: &Theme,
    font: FamilyId,
    view_id: EntityId,
    states: &States,
) -> Box<dyn Element> {
    let n = count(app, tools) + installs.list.len();
    let theme = *theme;
    let updating = tools.iter().find(|t| t.job == Some(Job::Running));
    let failed = tools.iter().find(|t| t.failed());
    let busy = updating.is_some() || installs.busy();
    let bad = failed.is_some() || installs.list.iter().any(|one| !one.state.busy());
    let tip = if let Some(install) = installs.list.first() {
        format!("{} · {}", install.name(), install.status())
    } else if let Some(tool) = updating {
        if tool.slow() {
            crate::i18n::translate_fmt("workspace.status_updates.updating-slow", "Updating {agent} is taking longer than usual", &[("agent", tool.agent.label())])
        } else {
            crate::i18n::translate_fmt("workspace.status_updates.updating-agent", "Updating {agent}…", &[("agent", tool.agent.label())])
        }
    } else if let Some(tool) = failed {
        crate::i18n::translate_fmt("workspace.agent_updates.agent-not-updated", "{agent} wasn't updated", &[("agent", tool.agent.label())])
    } else if matches!(app, UpdateState::Ready(_)) {
        crate::i18n::translate("workspace.status_updates.ready-to-restart", "Dragent is ready to restart into its new version").to_string()
    } else {
        match n {
            0 => crate::i18n::translate("workspace.status_updates.updates", "Updates").to_string(),
            1 => crate::i18n::translate("workspace.status_updates.one-update-available", "1 update available"),
            n => crate::i18n::translate_fmt("workspace.status_updates.updates-available-count", "{count} updates available", &[("count", &n.to_string())]),
        }
    };
    let button = Hoverable::new(state(states, "status_updates"), move |hover| {
        let hot = open || hover.is_hovered();
        let a = if bad && !busy {
            theme.ui_red()
        } else {
            theme.accent
        };
        let icon = if busy {
            crate::icons::render_spinner(spin(), a, 13.0)
        } else {
            render_icon(
                AppIcon::Asset("icons/circle-arrow-up.svg"),
                if n > 0 { a } else { theme.sub_text() },
                13.0,
            )
        };
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(5.0)
            .with_child(icon);
        if n > 0 {
            row = row.with_child(
                ConstrainedBox::new(
                    Container::new(
                        Align::new(
                            Text::new(
                                n.min(99).to_string(),
                                font,
                                crate::theme::type_scale::caption(),
                            )
                            .with_color(if bad && !busy {
                                theme.on_ui_red()
                            } else {
                                theme.accent_text()
                            })
                            .with_style(Properties::default().weight(Weight::Semibold))
                            .finish(),
                        )
                        .finish(),
                    )
                    .with_background_color(a)
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.5)))
                    .finish(),
                )
                .with_width(if n > 9 { 20.0 } else { 15.0 })
                .with_height(15.0)
                .finish(),
            );
        }
        let chip = Container::new(row.finish())
            .with_padding_left(7.0)
            .with_padding_right(if n > 0 { 5.0 } else { 7.0 })
            .with_padding_top(if n > 0 { 3.0 } else { 4.0 })
            .with_padding_bottom(if n > 0 { 3.0 } else { 4.0 })
            .with_background_color(if hot {
                theme.surface_2()
            } else {
                ColorU::transparent_black()
            })
            .with_border(Border::all(1.0).with_border_color(if open {
                theme.outline()
            } else {
                ColorU::transparent_black()
            }))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
            .finish();
        if open {
            chip
        } else {
            super::ide_chrome::tooltip_above(chip, hover.is_hovered(), tip.clone(), &theme, font)
        }
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| {
        ctx.dispatch_typed_action_for(view_id, WorkspaceAction::ToggleUpdatesMenu)
    })
    .finish();
    SavePosition::new(button, BUTTON_TAG).finish()
}

/// A small filled or quiet button.
#[allow(clippy::too_many_arguments)]
pub(super) fn button(
    label: &str,
    filled: bool,
    action: WorkspaceAction,
    key: &str,
    theme: &Theme,
    font: FamilyId,
    view_id: EntityId,
    states: &States,
) -> Box<dyn Element> {
    let theme = *theme;
    let label = label.to_string();
    Hoverable::new(state(states, key), move |hover| {
        let a = theme.accent;
        let (bg, fg) = if filled {
            (
                if hover.is_hovered() {
                    ColorU::new(a.r, a.g, a.b, 220)
                } else {
                    a
                },
                theme.solid_background(),
            )
        } else {
            (
                if hover.is_hovered() {
                    theme.surface_3()
                } else {
                    theme.surface_2()
                },
                theme.main_text(),
            )
        };
        Container::new(
            Text::new(label.clone(), font, crate::theme::type_scale::small())
                .with_color(fg)
                .with_style(Properties::default().weight(Weight::Medium))
                .finish(),
        )
        .with_padding_left(11.0)
        .with_padding_right(11.0)
        .with_padding_top(5.0)
        .with_padding_bottom(5.0)
        .with_background_color(bg)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(view_id, action.clone()))
    .finish()
}

pub(super) fn section_title(text: &str, theme: &Theme, font: FamilyId) -> Box<dyn Element> {
    Container::new(
        Text::new(text.to_string(), font, crate::theme::type_scale::caption())
            .with_color(theme.sub_text())
            .finish(),
    )
    .with_padding_left(14.0)
    .with_padding_top(10.0)
    .with_padding_bottom(4.0)
    .finish()
}

/// "installed → latest", the new one brighter.
fn versions(installed: &str, latest: &str, theme: &Theme, mono: FamilyId) -> Box<dyn Element> {
    Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(5.0)
        .with_child(
            Text::new(
                installed.to_string(),
                crate::fonts::ui_role(mono),
                crate::theme::type_scale::caption(),
            )
            .with_color(theme.disabled_text())
            .finish(),
        )
        .with_child(render_icon(AppIcon::ArrowRight, theme.disabled_text(), 9.0))
        .with_child(
            Text::new(
                latest.to_string(),
                crate::fonts::ui_role(mono),
                crate::theme::type_scale::caption(),
            )
            .with_color(theme.accent_ink())
            .finish(),
        )
        .finish()
}

pub(super) fn agent_image(agent: PromptAgent, theme: &Theme) -> Box<dyn Element> {
    let image: Box<dyn Element> = match agent.image_path(theme.is_dark) {
        Some(path) => {
            warpui::elements::Image::new(AssetSource::Bundled { path }, CacheOption::BySize)
                .contain()
                .finish()
        }
        None => render_icon(AppIcon::Terminal, theme.sub_text(), 14.0),
    };
    ConstrainedBox::new(image)
        .with_width(18.0)
        .with_height(18.0)
        .finish()
}

/// Under an agent whose update failed: why, and a way to finish it by hand.
fn failure(
    agent: PromptAgent,
    why: &str,
    theme: &Theme,
    font: FamilyId,
    view_id: EntityId,
    states: &States,
) -> Box<dyn Element> {
    Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(7.0)
            .with_child(
                Text::new(
                    if why == super::agent_updates::NEEDS_PASSWORD {
                        crate::i18n::translate("workspace.agent_updates.needs-password", "It needs your administrator password. Finish it in a terminal.")
                    } else {
                        why.to_string()
                    },
                    font,
                    crate::theme::type_scale::small(),
                )
                    .with_color(theme.ui_red())
                    .soft_wrap(true)
                    .finish(),
            )
            .with_child(button(
                &crate::i18n::translate("workspace.status_updates.open-in-terminal", "Open in terminal"),
                false,
                WorkspaceAction::UpdateAgentInTerminal(agent),
                &format!("updates_terminal_{agent:?}"),
                theme,
                font,
                view_id,
                states,
            ))
            .finish(),
    )
    .with_padding_left(42.0)
    .with_padding_right(14.0)
    .with_padding_bottom(8.0)
    .finish()
}

/// The popover, its click catcher and where it goes.
#[allow(clippy::too_many_arguments)]
pub(crate) fn updates_menu_overlay(
    app: &UpdateState,
    tools: &[ToolUpdate],
    installs: &Installs,
    checking: bool,
    theme: &Theme,
    font: FamilyId,
    mono: FamilyId,
    view_id: EntityId,
    states: &States,
) -> (Box<dyn Element>, Box<dyn Element>, OffsetPositioning) {
    let semibold = Properties::default().weight(Weight::Semibold);
    let medium = Properties::default().weight(Weight::Medium);
    let n = count(app, tools);
    let busy = tools.iter().any(ToolUpdate::busy);
    let idle = n == 0 && installs.list.is_empty();
    let unchecked = off() && !checks().lock().is_ok_and(|c| c.asked);

    let header = Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(Box::new(Expanded::new(
                1.0,
                Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Start)
                    .with_spacing(2.0)
                    .with_child(
                        Text::new(
                            crate::i18n::translate("workspace.status_updates.updates", "Updates"),
                            font,
                            crate::theme::type_scale::large(),
                        )
                        .with_color(theme.main_text())
                        .with_style(semibold)
                        .finish(),
                    )
                    .with_child(
                        Text::new(
                            if checking {
                                crate::i18n::translate("workspace.status_updates.checking-for-new-versions", "Checking for new versions…").to_string()
                            } else if installs.busy() && !busy {
                                crate::i18n::translate("workspace.installs.in-background", "Installing in the background…")
                            } else if busy {
                                crate::i18n::translate("workspace.status_updates.updating-in-background", "Updating in the background…")
                            } else if tools.iter().any(ToolUpdate::failed) {
                                crate::i18n::translate("workspace.status_updates.some-updates-didnt-go-through", "Some updates didn't go through.")
                            } else if n == 0 && !idle {
                                crate::i18n::translate("workspace.installs.some-failed", "Something didn't install.")
                            } else if n == 0 && unchecked {
                                crate::i18n::translate("workspace.status_updates.agent-updates-off", "Checking for agent updates is off.")
                            } else if n == 0 {
                                crate::i18n::translate("workspace.status_updates.everything-is-up-to-date", "Everything is up to date.").to_string()
                            } else if n == 1 {
                                crate::i18n::translate("workspace.status_updates.versions-one", "1 new version is ready.").to_string()
                            } else {
                                crate::i18n::translate_fmt("workspace.status_updates.versions-other", "{count} new versions are ready.", &[("count", &n.to_string())])
                            },
                            font,
                            crate::theme::type_scale::small(),
                        )
                        .with_color(theme.sub_text())
                        .finish(),
                    )
                    .finish(),
            )))
            .with_child(button(
                &crate::i18n::translate("workspace.project_prompt.check-again", &crate::i18n::translate("workspace.status_updates.check-again", "Check again")),
                false,
                WorkspaceAction::CheckForUpdates,
                "updates_check",
                theme,
                font,
                view_id,
                states,
            ))
            .finish(),
    )
    .with_padding_left(14.0)
    .with_padding_right(10.0)
    .with_padding_top(12.0)
    .with_padding_bottom(8.0)
    .finish();

    let mut body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(header);
    let look = super::install_rows::Look { theme, font, view_id, states };
    body.extend(super::install_rows::render(&look, installs));

    // Dragent itself.
    if app_listed(app) {
        let quiet = |words: String| -> Box<dyn Element> {
            Text::new(words, font, crate::theme::type_scale::small())
                .with_color(theme.sub_text())
                .finish()
        };
        let (status, action): (String, Box<dyn Element>) = match app {
            UpdateState::Ready(version) => (
                crate::i18n::translate_fmt("workspace.status_updates.version-downloaded", "Version {version} is downloaded.", &[("version", &format!("{version}"))]),
                button(
                    crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.restart", "Restart")),
                    true,
                    WorkspaceAction::UpdateAppFromHeader,
                    "updates_restart",
                    theme,
                    font,
                    view_id,
                    states,
                ),
            ),
            UpdateState::Downloading { version, percent } => (
                crate::i18n::translate_fmt("workspace.status_updates.getting-version", "Getting version {version}…", &[("version", &format!("{version}"))]),
                quiet(percent.map_or_else(|| crate::i18n::translate("workspace.status_updates.downloading", "Downloading"), |p| format!("{p}%"))),
            ),
            UpdateState::Installing(version) => (
                crate::i18n::translate_fmt("workspace.status_updates.restarting-into-version", "Restarting into version {version}…", &[("version", &format!("{version}"))]),
                quiet(crate::i18n::translate("workspace.status_updates.installing", "Installing")),
            ),
            UpdateState::Error(message) => (
                format!("{}.", message.trim_end_matches('.')),
                button(
                    crate::i18n::intern_label(crate::i18n::translate("workspace.status_updates.retry", "Retry")),
                    false,
                    WorkspaceAction::UpdateAppFromHeader,
                    "updates_retry",
                    theme,
                    font,
                    view_id,
                    states,
                ),
            ),
            _ => unreachable!(),
        };
        body = body
            .with_child(section_title("Dragent", theme, font))
            .with_child(
                Container::new(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(10.0)
                        .with_child(agent_image(PromptAgent::Dragent, theme))
                        .with_child(Box::new(Expanded::new(
                            1.0,
                            Flex::column()
                                .with_cross_axis_alignment(CrossAxisAlignment::Start)
                                .with_spacing(1.0)
                                .with_child(
                                    Text::new(
                                        "Dragent".to_string(),
                                        font,
                                        crate::theme::type_scale::body(),
                                    )
                                    .with_color(theme.main_text())
                                    .with_style(medium)
                                    .finish(),
                                )
                                .with_child(
                                    Text::new(status, font, crate::theme::type_scale::small())
                                        .with_color(theme.sub_text())
                                        .finish(),
                                )
                                .finish(),
                        )))
                        .with_child(action)
                        .finish(),
                )
                .with_padding_left(14.0)
                .with_padding_right(12.0)
                .with_padding_top(4.0)
                .with_padding_bottom(8.0)
                .finish(),
            );
    }

    // Agent tools.
    if !tools.is_empty() {
        let mut title = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(Box::new(Expanded::new(
                1.0,
                section_title(&crate::i18n::translate("teams.facts.agents", &crate::i18n::translate("workspace.status_updates.agents-title", "Agents")), theme, font),
            )));
        let ready: Vec<PromptAgent> = tools
            .iter()
            .filter(|t| t.job.is_none() && t.command.is_some())
            .map(|t| t.agent)
            .collect();
        if ready.len() > 1 {
            title = title.with_child(
                Container::new(button(
                    &crate::i18n::translate("workspace.status_updates.update-all", "Update all"),
                    true,
                    WorkspaceAction::UpdateAgentTools(ready),
                    "updates_all",
                    theme,
                    font,
                    view_id,
                    states,
                ))
                .with_padding_right(12.0)
                .with_padding_top(6.0)
                .finish(),
            );
        }
        body = body.with_child(title.finish());
        for tool in tools {
            let words = |text: &str| -> Box<dyn Element> {
                Text::new(text.to_string(), font, crate::theme::type_scale::small())
                    .with_color(theme.sub_text())
                    .finish()
            };
            let with_icon = |icon: Box<dyn Element>, text: &str| -> Box<dyn Element> {
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(6.0)
                    .with_child(icon)
                    .with_child(words(text))
                    .finish()
            };
            let action: Box<dyn Element> = if tool.job == Some(Job::Waiting) {
                words(&crate::i18n::translate("workspace.status_updates.waiting", "Waiting"))
            } else if tool.job == Some(Job::Running) {
                with_icon(
                    crate::icons::render_spinner(spin(), theme.accent, 13.0),
                    if tool.slow() {
                        crate::i18n::intern_label(crate::i18n::translate("workspace.status_updates.taking-longer", "Taking longer than usual"))
                    } else {
                        crate::i18n::intern_label(crate::i18n::translate("workspace.status_updates.updating", "Updating"))
                    },
                )
            } else if tool.done() {
                with_icon(
                    render_icon(AppIcon::CircleCheck, theme.ui_green(), 14.0),
                    crate::i18n::intern_label(crate::i18n::translate("workspace.status_updates.updated", "Updated")),
                )
            } else if tool.command.is_some() {
                button(
                    if tool.failed() { crate::i18n::intern_label(crate::i18n::translate("reviews.empty.retry", "Try again")) } else { crate::i18n::intern_label(crate::i18n::translate("workspace.status_updates.update", "Update")) },
                    false,
                    WorkspaceAction::UpdateAgentTools(vec![tool.agent]),
                    &format!("updates_tool_{:?}", tool.agent),
                    theme,
                    font,
                    view_id,
                    states,
                )
            } else {
                Text::new(
                    crate::i18n::translate("workspace.status_updates.update-it-by-hand", "Update it by hand").to_string(),
                    font,
                    crate::theme::type_scale::caption(),
                )
                .with_color(theme.disabled_text())
                .finish()
            };
            let latest = match &tool.job {
                Some(Job::Done(version)) => version,
                _ => &tool.latest,
            };
            body = body.with_child(
                Container::new(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(10.0)
                        .with_child(agent_image(tool.agent, theme))
                        .with_child(Box::new(Expanded::new(
                            1.0,
                            Flex::column()
                                .with_cross_axis_alignment(CrossAxisAlignment::Start)
                                .with_spacing(2.0)
                                .with_child(
                                    Text::new(
                                        tool.agent.label().to_string(),
                                        font,
                                        crate::theme::type_scale::body(),
                                    )
                                    .with_color(theme.main_text())
                                    .with_style(medium)
                                    .finish(),
                                )
                                .with_child(versions(&tool.installed, latest, theme, mono))
                                .finish(),
                        )))
                        .with_child(action)
                        .finish(),
                )
                .with_padding_left(14.0)
                .with_padding_right(12.0)
                .with_padding_top(5.0)
                .with_padding_bottom(5.0)
                .finish(),
            );
            if let Some(Job::Failed(why)) = &tool.job {
                body = body.with_child(failure(tool.agent, why, theme, font, view_id, states));
            }
        }
    }

    if idle && !checking && !unchecked {
        body = body.with_child(
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(8.0)
                    .with_child(render_icon(AppIcon::CircleCheck, theme.ui_green(), 14.0))
                    .with_child(
                        Text::new(
                            crate::i18n::translate("workspace.status_updates.dragent-and-your-agents-are-current", "Dragent and your agents are current.").to_string(),
                            font,
                            crate::theme::type_scale::small(),
                        )
                        .with_color(theme.sub_text())
                        .finish(),
                    )
                    .finish(),
            )
            .with_padding_left(14.0)
            .with_padding_top(4.0)
            .with_padding_bottom(10.0)
            .finish(),
        );
    }
    body = body.with_child(
        Container::new(
            Text::new(
                crate::i18n::translate("workspace.status_updates.updates-run-in-background", "Updates run in the background. Agents already open keep their version until you start them again."),
                font,
                crate::theme::type_scale::caption(),
            )
            .with_color(theme.disabled_text())
            .soft_wrap(true)
            .finish(),
        )
        .with_padding_left(14.0)
        .with_padding_right(14.0)
        .with_padding_top(8.0)
        .with_padding_bottom(10.0)
        .with_border(Border::top(1.0).with_border_color(theme.outline()))
        .with_margin_top(4.0)
        .finish(),
    );

    let menu = ConstrainedBox::new(
        Container::new(body.finish())
            .with_background_color(theme.float_surface())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(14.0)))
            .with_drop_shadow(DropShadow {
                color: theme.shadow(45),
                offset: vec2f(0.0, 6.0),
                blur_radius: 22.0,
                spread_radius: 0.0,
            })
            .finish(),
    )
    .with_width(POPOVER_WIDTH)
    .finish();
    let catcher = EventHandler::new(
        Container::new(Empty::new().finish())
            .with_background_color(ColorU::new(0, 0, 0, 0))
            .finish(),
    )
    .on_left_mouse_down(move |ectx, _, _| {
        ectx.dispatch_typed_action_for(view_id, WorkspaceAction::CloseUpdatesMenu);
        DispatchEventResult::StopPropagation
    })
    .on_scroll_wheel(|_, _, _, _, _, _| DispatchEventResult::PropagateToParent)
    .finish();
    let offset = OffsetPositioning::offset_from_save_position_element(
        BUTTON_TAG,
        vec2f(0.0, -8.0),
        PositionedElementOffsetBounds::WindowByPosition,
        PositionedElementAnchor::TopRight,
        ChildAnchor::BottomRight,
    );
    (menu, catcher, offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_read_from_what_tools_print() {
        assert_eq!(
            parse_version("2.1.334 (Claude Code)"),
            Some(vec![2, 1, 334])
        );
        assert_eq!(parse_version("codex-cli 0.173.0"), Some(vec![0, 173, 0]));
        assert_eq!(parse_version("v1.4.2"), Some(vec![1, 4, 2]));
        assert_eq!(parse_version("opencode 1.2.3-beta.1"), Some(vec![1, 2, 3]));
        assert_eq!(parse_version("no version here"), None);
        assert!(parse_version("0.10.0").unwrap() > parse_version("0.9.12").unwrap());
    }

    #[test]
    fn the_pill_counts_dragent_once_a_version_is_known() {
        let two = [
            tool(PromptAgent::Claude, None),
            tool(PromptAgent::Codex, Some(Job::Failed("why".into()))),
            tool(PromptAgent::Gemini, Some(Job::Done("2.0".into()))),
        ];
        assert_eq!(count(&UpdateState::Idle, &[]), 0);
        assert_eq!(count(&UpdateState::Checking, &[]), 0);
        assert_eq!(count(&UpdateState::Updated("1.2.0".into()), &[]), 0);
        assert_eq!(count(&UpdateState::Ready("1.2.0".into()), &two), 3);
        assert_eq!(
            count(
                &UpdateState::Downloading {
                    version: "1.2.0".into(),
                    percent: None
                },
                &[]
            ),
            1
        );
        assert_eq!(count(&UpdateState::Error("x".into()), &[]), 1);
    }

    #[test]
    fn a_check_before_the_agents_are_known_does_not_put_off_the_real_one() {
        let now = Instant::now();
        let mut checks = Checks::default();
        assert!(!checks.due(&[], now), "nothing to check yet");
        assert!(checks.due(&[PromptAgent::Claude], now));
        checks.covered = vec![PromptAgent::Claude];
        checks.next = Some(now + RECHECK);
        assert!(!checks.due(&[PromptAgent::Claude], now));
        assert!(checks.due(&[PromptAgent::Claude, PromptAgent::Codex], now));
        assert!(checks.due(&[PromptAgent::Claude], now + RECHECK));
    }

    fn tool(agent: PromptAgent, job: Option<Job>) -> ToolUpdate {
        ToolUpdate {
            agent,
            installed: "1.0".into(),
            latest: "2.0".into(),
            command: Some("true".into()),
            job,
            since: None,
        }
    }

    #[test]
    fn a_check_keeps_updates_under_way_and_reasons_for_failures() {
        let failed = Some(Job::Failed("why".into()));
        let mut checks = Checks {
            tools: vec![
                tool(PromptAgent::Claude, Some(Job::Running)),
                tool(PromptAgent::Codex, failed.clone()),
                tool(PromptAgent::Gemini, Some(Job::Done("2.0".into()))),
                tool(PromptAgent::Qwen, failed.clone()),
            ],
            ..Default::default()
        };
        // Codex is still behind; Qwen was updated some other way.
        checks.found(vec![tool(PromptAgent::Codex, None)]);
        assert_eq!(checks.tools.len(), 2);
        let job = |agent| {
            let found = checks.tools.iter().find(|t| t.agent == agent);
            found.and_then(|t| t.job.clone())
        };
        assert_eq!(job(PromptAgent::Codex), failed);
        assert_eq!(job(PromptAgent::Claude), Some(Job::Running));
    }

    #[test]
    fn automatic_updates_try_each_version_once() {
        let mut checks = Checks {
            tools: vec![
                tool(PromptAgent::Claude, None),
                tool(PromptAgent::Codex, Some(Job::Running)),
                tool(PromptAgent::Gemini, Some(Job::Failed("why".into()))),
            ],
            ..Default::default()
        };
        assert_eq!(checks.untried(), [PromptAgent::Claude]);
        checks.mark_tried(PromptAgent::Claude);
        assert!(checks.untried().is_empty());
        // A newer version is a new chance, and clears the old failure.
        let mut newer = tool(PromptAgent::Claude, None);
        newer.latest = "3.0".into();
        let mut gemini = tool(PromptAgent::Gemini, None);
        gemini.latest = "3.0".into();
        checks.tools.retain(|t| !t.busy());
        checks.found(vec![newer, gemini]);
        assert_eq!(checks.untried(), [PromptAgent::Claude, PromptAgent::Gemini]);
    }
}
