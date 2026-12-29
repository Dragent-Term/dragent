//! Load, in the bottom status bar: a tiny live graph of the processor's
//! recent work and how full memory is. Its panel shows memory split into
//! what agents, Dragent and everything else hold, the processor's last
//! minute, and every agent by workspace with what it holds and what can be
//! done with it (open it, put it to sleep, resume or start it).

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::Duration;

use warpui::color::ColorU;
use warpui::elements::{
    ChildAnchor, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded, Flex,
    OffsetPositioning, ParentElement, PositionedElementAnchor, PositionedElementOffsetBounds,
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

use super::{AgentImage, WorkspaceAction};
use crate::icons::{render_icon, AppIcon};
use crate::theme::{text_size, Theme};

type States = RefCell<HashMap<String, MouseStateHandle>>;

const BUTTON_TAG: &str = "status_load_button";
const POPOVER_WIDTH: f32 = 380.0;
/// Samples kept: one every `SAMPLE_EVERY`, about a minute.
const HISTORY: usize = 30;
const SAMPLE_EVERY: Duration = Duration::from_secs(2);
/// The agent list's tallest; beyond it the list scrolls.
const LIST_MAX_HEIGHT: f32 = 300.0;
/// Height of the bar button's line (graph and number centred in it).
const LINE: f32 = 14.0;

/// The machine, as last measured.
#[derive(Clone, Debug, Default)]
pub(crate) struct Machine {
    /// Processor use, 0–100, oldest first.
    pub cpu: VecDeque<f32>,
    pub memory_used: u64,
    pub memory_total: u64,
    /// Dragent's own processes (the app, its host and terminal daemons).
    pub dragent: u64,
}

impl Machine {
    fn cpu_now(&self) -> f32 {
        self.cpu.back().copied().unwrap_or(0.0)
    }
    fn memory_share(&self) -> f32 {
        if self.memory_total == 0 {
            0.0
        } else {
            self.memory_used as f32 / self.memory_total as f32
        }
    }
}

fn machine() -> &'static Mutex<Machine> {
    static MACHINE: std::sync::OnceLock<Mutex<Machine>> = std::sync::OnceLock::new();
    MACHINE.get_or_init(|| Mutex::new(Machine::default()))
}

/// The latest measurements. The first call starts measuring, every couple
/// of seconds, off the UI thread.
pub(crate) fn measured() -> Machine {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("load-sampler".into())
            .spawn(|| {
                use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System};
                let mut system = System::new_with_specifics(RefreshKind::nothing());
                let me = std::process::id();
                loop {
                    system.refresh_memory();
                    system.refresh_cpu_usage();
                    system.refresh_processes_specifics(
                        ProcessesToUpdate::All,
                        true,
                        ProcessRefreshKind::nothing().with_memory(),
                    );
                    // Dragent: this app, and its helper processes (named so).
                    let dragent: u64 = system
                        .processes()
                        .values()
                        .filter(|p| {
                            p.pid().as_u32() == me
                                || p.name()
                                    .to_string_lossy()
                                    .to_ascii_lowercase()
                                    .starts_with("dragent")
                        })
                        .map(|p| p.memory())
                        .sum();
                    if let Ok(mut m) = machine().lock() {
                        m.cpu.push_back(system.global_cpu_usage().clamp(0.0, 100.0));
                        while m.cpu.len() > HISTORY {
                            m.cpu.pop_front();
                        }
                        m.memory_used = system.used_memory();
                        m.memory_total = system.total_memory();
                        m.dragent = dragent;
                    }
                    std::thread::sleep(SAMPLE_EVERY);
                }
            });
    });
    machine().lock().map(|m| m.clone()).unwrap_or_default()
}

/// What an agent is doing, for its row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AgentPhase {
    Working,
    NeedsYou,
    Idle,
    WaitingForMemory,
    Paused,
    Asleep,
}

impl AgentPhase {
    fn words(self) -> String {
        match self {
            AgentPhase::Working => crate::i18n::translate("workspace.status_load.phase-working", "Working"),
            AgentPhase::NeedsYou => crate::i18n::translate("workspace.status_load.phase-needs-you", "Needs you"),
            AgentPhase::Idle => crate::i18n::translate("workspace.status_load.phase-idle", "Idle"),
            AgentPhase::WaitingForMemory => crate::i18n::translate("workspace.status_load.phase-waiting-for-memory", "Waiting for memory"),
            AgentPhase::Paused => crate::i18n::translate("workspace.status_load.phase-paused", "Paused"),
            AgentPhase::Asleep => crate::i18n::translate("workspace.status_load.phase-asleep", "Asleep"),
        }
    }
}

/// One agent, as its row shows it.
#[derive(Clone, Debug)]
pub(crate) struct LoadAgent {
    pub workspace: String,
    pub workspace_id: Option<usize>,
    pub tab_id: usize,
    pub pane: uuid::Uuid,
    pub name: String,
    pub tool: String,
    pub image: Option<AgentImage>,
    pub phase: AgentPhase,
    pub bytes: Option<u64>,
}

/// "820 MB", "1.4 GB".
pub(crate) fn size(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{:.0} MB", mb.max(1.0))
    }
}

/// The colour a level reads as: calm, then warm, then hot.
fn level_color(share: f32, theme: &Theme) -> ColorU {
    if share >= 0.9 {
        theme.ui_red()
    } else if share >= 0.75 {
        theme.ui_yellow()
    } else {
        theme.accent
    }
}

fn state(states: &States, key: &str) -> MouseStateHandle {
    states
        .borrow_mut()
        .entry(key.to_string())
        .or_default()
        .clone()
}

fn bar(width: f32, height: f32, color: ColorU, radius: f32) -> Box<dyn Element> {
    Container::new(
        ConstrainedBox::new(Empty::new().finish())
            .with_width(width)
            .with_height(height)
            .finish(),
    )
    .with_background_color(color)
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(radius)))
    .finish()
}

/// A run of thin columns, one per sample, rising with the processor's use.
fn sparkline(
    samples: &VecDeque<f32>,
    count: usize,
    column: f32,
    gap: f32,
    height: f32,
    theme: &Theme,
) -> Box<dyn Element> {
    let mut row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::End)
        .with_spacing(gap);
    let skip = samples.len().saturating_sub(count);
    let shown: Vec<f32> = samples.iter().skip(skip).copied().collect();
    for i in 0..count {
        // Older-than-measured columns sit at the left as faint stubs.
        let value = i.checked_sub(count - shown.len()).map(|j| shown[j]);
        let (h, color) = match value {
            Some(v) => {
                let c = level_color(v / 100.0, theme);
                (
                    (v / 100.0 * height).max(2.0),
                    ColorU::new(c.r, c.g, c.b, 210),
                )
            }
            None => (2.0, theme.surface_3()),
        };
        row = row.with_child(bar(column, h, color, column / 2.0));
    }
    ConstrainedBox::new(row.finish())
        .with_height(height)
        .finish()
}

/// The bar's button: the processor's last seconds as a little graph, and
/// how full memory is.
pub(crate) fn render_load_button(
    machine: &Machine,
    open: bool,
    theme: &Theme,
    font: FamilyId,
    mono: FamilyId,
    view_id: EntityId,
    states: &States,
) -> Box<dyn Element> {
    let theme = *theme;
    let share = machine.memory_share();
    let percent = format!("{:.0}%", share * 100.0);
    let samples = machine.cpu.clone();
    let tip = crate::i18n::translate_fmt("workspace.status_load.memory-tip", "Memory {used} of {total} · Processor {cpu}%", &[("used", &size(machine.memory_used)), ("total", &size(machine.memory_total)), ("cpu", &format!("{:.0}", machine.cpu_now()))]);
    let tight = share >= 0.75;
    let button = Hoverable::new(state(states, "status_load"), move |hover| {
        let hot = open || hover.is_hovered();
        // Graph and number share one fixed-height line, each centred in it,
        // so they sit level whatever the text's own line height.
        let line = |child: Box<dyn Element>| -> Box<dyn Element> {
            ConstrainedBox::new(warpui::elements::Align::new(child).finish())
                .with_height(LINE)
                .finish()
        };
        let chip = Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.0)
                .with_child(line(sparkline(&samples, 10, 2.0, 1.5, 11.0, &theme)))
                .with_child(line(
                    Text::new(
                        percent.clone(),
                        crate::fonts::ui_role(mono),
                        crate::theme::type_scale::caption(),
                    )
                    .with_color(if tight {
                        level_color(share, &theme)
                    } else {
                        theme.sub_text()
                    })
                    .finish(),
                ))
                .finish(),
        )
        .with_padding_left(8.0)
        .with_padding_right(8.0)
        .with_padding_top(4.0)
        .with_padding_bottom(4.0)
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
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(999.0)))
        .finish();
        if open {
            chip
        } else {
            super::ide_chrome::tooltip_above(chip, hover.is_hovered(), tip.clone(), &theme, font)
        }
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| {
        ctx.dispatch_typed_action_for(view_id, WorkspaceAction::ToggleLoadMenu)
    })
    .finish();
    SavePosition::new(button, BUTTON_TAG).finish()
}

#[allow(clippy::too_many_arguments)]
fn small_button(
    label: &str,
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
        Container::new(
            Text::new(label.clone(), font, crate::theme::type_scale::caption())
                .with_color(if hover.is_hovered() {
                    theme.main_text()
                } else {
                    theme.sub_text()
                })
                .finish(),
        )
        .with_padding_left(7.0)
        .with_padding_right(7.0)
        .with_padding_top(3.0)
        .with_padding_bottom(3.0)
        .with_background_color(if hover.is_hovered() {
            theme.surface_3()
        } else {
            theme.surface_2()
        })
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(view_id, action.clone()))
    .finish()
}

fn legend(
    color: ColorU,
    label: &str,
    value: String,
    theme: &Theme,
    font: FamilyId,
) -> Box<dyn Element> {
    Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(5.0)
        .with_child(bar(7.0, 7.0, color, 3.5))
        .with_child(
            Text::new(label.to_string(), font, crate::theme::type_scale::caption())
                .with_color(theme.sub_text())
                .finish(),
        )
        .with_child(
            Text::new(value, font, crate::theme::type_scale::caption())
                .with_color(theme.main_text())
                .finish(),
        )
        .finish()
}

fn phase_color(phase: AgentPhase, theme: &Theme) -> ColorU {
    match phase {
        AgentPhase::Working => theme.accent,
        AgentPhase::NeedsYou => theme.ui_yellow(),
        AgentPhase::WaitingForMemory | AgentPhase::Paused => theme.ui_red(),
        AgentPhase::Idle | AgentPhase::Asleep => theme.disabled_text(),
    }
}

/// The panel, its click catcher and where it goes.
#[allow(clippy::too_many_arguments)]
pub(crate) fn load_menu_overlay(
    machine: &Machine,
    agents: &[LoadAgent],
    scroll: &warpui::elements::ClippedScrollStateHandle,
    theme: &Theme,
    font: FamilyId,
    mono: FamilyId,
    view_id: EntityId,
    states: &States,
) -> (Box<dyn Element>, Box<dyn Element>, OffsetPositioning) {
    let semibold = Properties::default().weight(Weight::Semibold);
    let medium = Properties::default().weight(Weight::Medium);
    let share = machine.memory_share();
    let agents_bytes: u64 = agents
        .iter()
        .filter(|a| a.phase != AgentPhase::Asleep)
        .filter_map(|a| a.bytes)
        .sum();
    let dragent = machine.dragent;
    let other = machine.memory_used.saturating_sub(agents_bytes + dragent);
    let total = machine.memory_total.max(1);

    let header = Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(Box::new(Expanded::new(
                1.0,
                Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Start)
                    .with_spacing(2.0)
                    .with_child(
                        Text::new(crate::i18n::translate("workspace.status_load.load", "Load").to_string(), font, crate::theme::type_scale::large())
                            .with_color(theme.main_text())
                            .with_style(semibold)
                            .finish(),
                    )
                    .with_child(
                        Text::new(
                            crate::i18n::translate("workspace.status_load.this-computer-live", "This computer, live").to_string(),
                            font,
                            crate::theme::type_scale::small(),
                        )
                        .with_color(theme.sub_text())
                        .finish(),
                    )
                    .finish(),
            )))
            .finish(),
    )
    .with_padding_left(14.0)
    .with_padding_right(14.0)
    .with_padding_top(12.0)
    .with_padding_bottom(6.0)
    .finish();

    // Memory: one bar split into who holds it.
    let width = POPOVER_WIDTH - 28.0;
    let part = |bytes: u64| (bytes as f32 / total as f32 * width).max(0.0);
    let agents_color = theme.accent;
    let dragent_color = theme.ui_green();
    let other_color = ColorU::new(
        theme.sub_text().r,
        theme.sub_text().g,
        theme.sub_text().b,
        150,
    );
    let mut split = Flex::row();
    for (bytes, color) in [
        (agents_bytes, agents_color),
        (dragent, dragent_color),
        (other, other_color),
    ] {
        if bytes > 0 {
            split = split.with_child(bar(part(bytes), 8.0, color, 0.0));
        }
    }
    let memory_bar = Container::new(
        Container::new(
            ConstrainedBox::new(split.finish())
                .with_width(width)
                .with_height(8.0)
                .finish(),
        )
        .with_background_color(theme.surface_3())
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
        .finish(),
    )
    .finish();
    let memory = Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(7.0)
            .with_child(
                Flex::row()
                    .with_child(Box::new(Expanded::new(
                        1.0,
                        Text::new(
                            crate::i18n::translate("workspace.shape_view_nav.nav-memory", &crate::i18n::translate("workspace.status_load.memory", "Memory")).to_string(),
                            font,
                            crate::theme::type_scale::small(),
                        )
                        .with_color(theme.main_text())
                        .with_style(medium)
                        .finish(),
                    )))
                    .with_child(
                        Text::new(
                            format!(
                                "{} of {}",
                                size(machine.memory_used),
                                size(machine.memory_total)
                            ),
                            crate::fonts::ui_role(mono),
                            crate::theme::type_scale::small(),
                        )
                        .with_color(level_color(share, theme))
                        .finish(),
                    )
                    .finish(),
            )
            .with_child(memory_bar)
            .with_child(
                warpui::elements::Wrap::row()
                    .with_spacing(12.0)
                    .with_run_spacing(4.0)
                    .with_child(legend(
                        agents_color,
                        &crate::i18n::translate("teams.facts.agents", "Agents"),
                        size(agents_bytes),
                        theme,
                        font,
                    ))
                    .with_child(legend(dragent_color, "Dragent", size(dragent), theme, font))
                    .with_child(legend(other_color, &crate::i18n::translate("workspace.status_load.other-apps", "Other apps"), size(other), theme, font))
                    .with_child(legend(
                        theme.surface_3(),
                        &crate::i18n::translate("workspace.status_load.free", "Free"),
                        size(machine.memory_total.saturating_sub(machine.memory_used)),
                        theme,
                        font,
                    ))
                    .finish(),
            )
            .finish(),
    )
    .with_padding_left(14.0)
    .with_padding_right(14.0)
    .with_padding_top(8.0)
    .with_padding_bottom(10.0)
    .finish();

    // Processor: the last minute.
    let cpu = Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(7.0)
            .with_child(
                Flex::row()
                    .with_child(Box::new(Expanded::new(
                        1.0,
                        Text::new(
                            crate::i18n::translate("workspace.status_load.processor", "Processor").to_string(),
                            font,
                            crate::theme::type_scale::small(),
                        )
                        .with_color(theme.main_text())
                        .with_style(medium)
                        .finish(),
                    )))
                    .with_child(
                        Text::new(
                            format!("{:.0}%", machine.cpu_now()),
                            crate::fonts::ui_role(mono),
                            crate::theme::type_scale::small(),
                        )
                        .with_color(level_color(machine.cpu_now() / 100.0, theme))
                        .finish(),
                    )
                    .finish(),
            )
            .with_child(sparkline(&machine.cpu, HISTORY, 8.0, 3.33, 28.0, theme))
            .with_child(
                Text::new(
                    crate::i18n::translate("workspace.status_load.last-minute", "Last minute").to_string(),
                    font,
                    crate::theme::type_scale::caption(),
                )
                .with_color(theme.disabled_text())
                .finish(),
            )
            .finish(),
    )
    .with_padding_left(14.0)
    .with_padding_right(14.0)
    .with_padding_bottom(10.0)
    .finish();

    let mut body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(header)
        .with_child(memory)
        .with_child(cpu);

    // Memory tight and agents idle: say what sleeping them would free.
    let idle: Vec<&LoadAgent> = agents
        .iter()
        .filter(|a| a.phase == AgentPhase::Idle)
        .collect();
    let idle_bytes: u64 = idle.iter().filter_map(|a| a.bytes).sum();
    if share >= 0.8 && !idle.is_empty() {
        let y = theme.ui_yellow();
        let panes: Vec<uuid::Uuid> = idle.iter().map(|a| a.pane).collect();
        body = body.with_child(
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(10.0)
                    .with_child(render_icon(AppIcon::TriangleAlert, y, 13.0))
                    .with_child(Box::new(Expanded::new(
                        1.0,
                        Text::new(
                            if idle.len() == 1 {
                                crate::i18n::translate_fmt("workspace.status_load.memory-tight-one", "Memory is tight. {count} idle agent holds {size}.", &[("count", &idle.len().to_string()), ("size", &size(idle_bytes))])
                            } else {
                                crate::i18n::translate_fmt("workspace.status_load.memory-tight-other", "Memory is tight. {count} idle agents hold {size}.", &[("count", &idle.len().to_string()), ("size", &size(idle_bytes))])
                            },
                            font,
                            crate::theme::type_scale::small(),
                        )
                        .with_color(theme.main_text())
                        .soft_wrap(true)
                        .finish(),
                    )))
                    .with_child(small_button(
                        &crate::i18n::translate("workspace.status_load.sleep-them", "Sleep them"),
                        WorkspaceAction::LoadSleepAgents(panes),
                        "load_sleep_idle",
                        theme,
                        font,
                        view_id,
                        states,
                    ))
                    .finish(),
            )
            .with_uniform_padding(10.0)
            .with_background_color(ColorU::new(y.r, y.g, y.b, 26))
            .with_border(Border::all(1.0).with_border_color(ColorU::new(y.r, y.g, y.b, 80)))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(9.0)))
            .with_margin_left(12.0)
            .with_margin_right(12.0)
            .with_margin_bottom(8.0)
            .finish(),
        );
    }

    // Agents, by workspace.
    let mut list = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    if agents.is_empty() {
        list = list.with_child(
            Container::new(
                Text::new(
                    crate::i18n::translate("workspace.status_load.no-agents-running", "No agents running.").to_string(),
                    font,
                    crate::theme::type_scale::small(),
                )
                .with_color(theme.sub_text())
                .finish(),
            )
            .with_padding_left(14.0)
            .with_padding_top(4.0)
            .with_padding_bottom(10.0)
            .finish(),
        );
    }
    let mut last_workspace: Option<&str> = None;
    for agent in agents {
        if last_workspace != Some(agent.workspace.as_str()) {
            let mut heading = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(Box::new(Expanded::new(
                    1.0,
                    Text::new(
                        agent.workspace.clone(),
                        font,
                        crate::theme::type_scale::caption(),
                    )
                    .with_color(theme.sub_text())
                    .finish(),
                )));
            if let Some(id) = agent.workspace_id {
                heading = heading.with_child(small_button(
                    &crate::i18n::translate("workspace.panel_tabs.sleep-workspace", "Sleep workspace"),
                    WorkspaceAction::SleepProjectWorkspace { workspace_id: id },
                    &format!("load_sleep_ws_{id}"),
                    theme,
                    font,
                    view_id,
                    states,
                ));
            }
            list = list.with_child(
                Container::new(heading.finish())
                    .with_padding_left(14.0)
                    .with_padding_right(12.0)
                    .with_padding_top(8.0)
                    .with_padding_bottom(3.0)
                    .finish(),
            );
            last_workspace = Some(agent.workspace.as_str());
        }
        let image: Box<dyn Element> = match &agent.image {
            Some(AgentImage::Bundled(path)) => {
                warpui::elements::Image::new(AssetSource::Bundled { path }, CacheOption::BySize)
                    .contain()
                    .finish()
            }
            Some(AgentImage::File(path)) => warpui::elements::Image::new(
                AssetSource::LocalFile { path: path.clone() },
                CacheOption::BySize,
            )
            .contain()
            .finish(),
            None => render_icon(AppIcon::Agent, theme.sub_text(), 14.0),
        };
        let pane_id = agent.pane.to_string();
        let action: Option<(String, WorkspaceAction)> = match agent.phase {
            AgentPhase::Paused => Some((
                crate::i18n::translate("workspace.status_load.resume", "Resume"),
                WorkspaceAction::ResumeAgent {
                    id: pane_id.clone(),
                },
            )),
            AgentPhase::WaitingForMemory => Some((
                crate::i18n::translate("workspace.status_load.start-now", "Start now"),
                WorkspaceAction::StartAgentAnyway {
                    id: pane_id.clone(),
                },
            )),
            AgentPhase::Idle => Some((crate::i18n::translate("workspace.status_load.sleep", "Sleep"), WorkspaceAction::LoadSleepAgents(vec![agent.pane]))),
            _ => None,
        };
        let mut right = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0);
        if let Some(bytes) = agent.bytes.filter(|_| agent.phase != AgentPhase::Asleep) {
            right = right.with_child(
                Text::new(
                    size(bytes),
                    crate::fonts::ui_role(mono),
                    crate::theme::type_scale::caption(),
                )
                .with_color(theme.sub_text())
                .finish(),
            );
        }
        if let Some((label, act)) = action {
            right = right.with_child(small_button(
                &label,
                act,
                &format!("load_act_{}", agent.pane),
                theme,
                font,
                view_id,
                states,
            ));
        }
        let tab_id = agent.tab_id;
        let dot = phase_color(agent.phase, theme);
        let name = agent.name.clone();
        let detail = crate::i18n::translate_fmt("workspace.status_load.agent-detail", "{tool} · {phase}", &[("tool", agent.tool.as_str()), ("phase", &agent.phase.words())]);
        let right = right.finish();
        let line = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(10.0)
            .with_child(
                ConstrainedBox::new(image)
                    .with_width(16.0)
                    .with_height(16.0)
                    .finish(),
            )
            .with_child(Box::new(Expanded::new(
                1.0,
                Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Start)
                    .with_spacing(1.0)
                    .with_child(
                        Text::new(name, font, crate::theme::type_scale::body())
                            .with_color(theme.main_text())
                            .with_style(medium)
                            .finish(),
                    )
                    .with_child(
                        Flex::row()
                            .with_cross_axis_alignment(CrossAxisAlignment::Center)
                            .with_spacing(5.0)
                            .with_child(bar(6.0, 6.0, dot, 3.0))
                            .with_child(
                                Text::new(detail, font, crate::theme::type_scale::caption())
                                    .with_color(theme.sub_text())
                                    .finish(),
                            )
                            .finish(),
                    )
                    .finish(),
            )))
            .with_child(right)
            .finish();
        list = list.with_child(
            EventHandler::new(
                Container::new(line)
                    .with_padding_left(14.0)
                    .with_padding_right(12.0)
                    .with_padding_top(5.0)
                    .with_padding_bottom(5.0)
                    .finish(),
            )
            .on_left_mouse_down(move |ectx, _, _| {
                ectx.dispatch_typed_action_for(view_id, WorkspaceAction::LoadOpenAgent { tab_id });
                DispatchEventResult::StopPropagation
            })
            .finish(),
        );
    }
    // However many agents run, the panel keeps its height: the list
    // scrolls inside it.
    let list = ConstrainedBox::new(
        warpui::elements::ClippedScrollable::vertical(
            scroll.clone(),
            Container::new(list.finish())
                .with_padding_bottom(6.0)
                .finish(),
            warpui::elements::ScrollbarWidth::Auto,
            theme.outline().into(),
            theme.sub_text().into(),
            theme.surface_1().into(),
        )
        .with_overlayed_scrollbar()
        .finish(),
    )
    .with_max_height(LIST_MAX_HEIGHT)
    .finish();
    body = body.with_child(
        Container::new(list)
            .with_border(Border::top(1.0).with_border_color(theme.outline()))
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
    // Clicks outside close the panel; scrolling does not: wheel events
    // propagate to the main screen below, like the language tray.
    let catcher = EventHandler::new(
        Container::new(Empty::new().finish())
            .with_background_color(ColorU::new(0, 0, 0, 0))
            .finish(),
    )
    .on_left_mouse_down(move |ectx, _, _| {
        ectx.dispatch_typed_action_for(view_id, WorkspaceAction::CloseLoadMenu);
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
    fn sizes_read_short() {
        assert_eq!(size(820 * 1024 * 1024), "820 MB");
        assert_eq!(size(1536 * 1024 * 1024), "1.5 GB");
        assert_eq!(size(10), "1 MB");
    }

    #[test]
    fn levels_turn_warm_then_hot() {
        let theme = Theme::default();
        assert_eq!(level_color(0.5, &theme), theme.accent);
        assert_eq!(level_color(0.8, &theme), theme.ui_yellow());
        assert_eq!(level_color(0.95, &theme), theme.ui_red());
    }
}
