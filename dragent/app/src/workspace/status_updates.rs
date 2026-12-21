//! Updates, in the bottom status bar: a small pill that appears only when
//! something is new (Dragent itself, or an agent's command-line tool), with
//! a popover listing each: what's installed, what's out, and a button that
//! runs the update in a terminal you can watch.
//!
//! Agents' latest versions come from the public npm registry (where most of
//! them, Claude Code included, are published). An agent installed by its own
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
use super::WorkspaceAction;
use crate::autoupdate::UpdateState;
use crate::icons::{render_icon, AppIcon};
use crate::theme::{text_size, Theme};

type States = RefCell<HashMap<String, MouseStateHandle>>;

const BUTTON_TAG: &str = "status_updates_button";
const POPOVER_WIDTH: f32 = 350.0;
/// How often agents are checked again on their own.
const RECHECK: Duration = Duration::from_secs(6 * 3600);

/// One agent tool with a newer version out.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ToolUpdate {
    pub agent: PromptAgent,
    pub installed: String,
    pub latest: String,
    /// The command that updates the copy Dragent runs.
    pub command: Option<String>,
}

#[derive(Default)]
struct Checks {
    tools: Vec<ToolUpdate>,
    checked: Option<Instant>,
    checking: bool,
}

fn checks() -> &'static Mutex<Checks> {
    static CHECKS: std::sync::OnceLock<Mutex<Checks>> = std::sync::OnceLock::new();
    CHECKS.get_or_init(|| Mutex::new(Checks::default()))
}

/// The tool updates last found, and whether a check runs now.
pub(crate) fn tool_updates() -> (Vec<ToolUpdate>, Option<Instant>, bool) {
    checks()
        .lock()
        .map(|c| (c.tools.clone(), c.checked, c.checking))
        .unwrap_or_default()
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

fn show_version(parts: &[u64]) -> String {
    parts
        .iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join(".")
}

/// The newest version on the npm registry for `package`, if it answers.
fn registry_latest(package: &str) -> Option<Vec<u64>> {
    let name = package.replacen('/', "%2F", 1);
    let body: serde_json::Value = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(8))
        .build()
        .ok()?
        .get(format!("https://registry.npmjs.org/{name}/latest"))
        .send()
        .ok()?
        .json()
        .ok()?;
    parse_version(body.get("version")?.as_str()?)
}

/// Check `agents` again, off the UI thread, unless a check is running or
/// one finished less than `RECHECK` ago (`force` skips that wait).
pub(crate) fn check_tools(agents: Vec<PromptAgent>, force: bool) {
    {
        let Ok(mut c) = checks().lock() else { return };
        if c.checking || (!force && c.checked.is_some_and(|t| t.elapsed() < RECHECK)) {
            return;
        }
        c.checking = true;
    }
    crate::bg::detach(move || {
        use crate::settings::tool_catalog;
        let os = tool_catalog::Os::of(std::env::consts::OS);
        let listed: Vec<(PromptAgent, &'static str, String)> = agents
            .into_iter()
            .filter_map(|agent| {
                let tool = agent.cli()?;
                Some((agent, tool, tool_catalog::registry_package(tool)?))
            })
            .collect();
        let queries: Vec<_> = listed
            .iter()
            .map(|(_, tool, _)| tool_catalog::query(tool))
            .collect();
        let report = dragent_host::host_tools::report(&queries);
        let mut found = Vec::new();
        for ((agent, tool, package), tool_report) in listed.iter().zip(report.tools.iter()) {
            let Some(installed) = tool_report.version.as_deref().and_then(parse_version) else {
                continue;
            };
            let Some(latest) = registry_latest(package) else {
                continue;
            };
            if latest > installed {
                found.push(ToolUpdate {
                    agent: *agent,
                    installed: show_version(&installed),
                    latest: show_version(&latest),
                    command: tool_catalog::update_command(tool, tool_report, os)
                        .map(|(command, _)| command),
                });
            }
        }
        if let Ok(mut c) = checks().lock() {
            c.tools = found;
            c.checked = Some(Instant::now());
            c.checking = false;
        }
    });
}

/// A tool updated (or about to be): drop it from the list.
pub(crate) fn forget(agents: &[PromptAgent]) {
    if let Ok(mut c) = checks().lock() {
        c.tools.retain(|t| !agents.contains(&t.agent));
    }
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
fn count(app: &UpdateState, tools: usize) -> usize {
    tools + usize::from(app_listed(app))
}

/// The pill: a small filled disc with an up arrow, and how many updates.
/// Nothing at all while everything is current.
pub(crate) fn render_updates_button(
    app: &UpdateState,
    tools: usize,
    open: bool,
    theme: &Theme,
    font: FamilyId,
    view_id: EntityId,
    states: &States,
) -> Option<Box<dyn Element>> {
    let n = count(app, tools);
    if n == 0 {
        return None;
    }
    let theme = *theme;
    let label = if n == 1 {
        "Update".to_string()
    } else {
        format!("{n} updates")
    };
    let ready = matches!(app, UpdateState::Ready(_));
    let tip = if ready {
        "Dragent is ready to restart into its new version"
    } else {
        "Updates are available"
    };
    let button = Hoverable::new(state(states, "status_updates"), move |hover| {
        let hot = open || hover.is_hovered();
        let a = theme.accent;
        let disc = ConstrainedBox::new(
            Container::new(
                Align::new(render_icon(AppIcon::ArrowUp, theme.solid_background(), 9.0)).finish(),
            )
            .with_background_color(a)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(999.0)))
            .finish(),
        )
        .with_width(14.0)
        .with_height(14.0)
        .finish();
        let chip = Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.0)
                .with_child(disc)
                .with_child(
                    Text::new(label.clone(), font, crate::theme::type_scale::caption())
                        .with_color(theme.main_text())
                        .with_style(Properties::default().weight(Weight::Medium))
                        .finish(),
                )
                .finish(),
        )
        .with_padding_left(5.0)
        .with_padding_right(9.0)
        .with_padding_top(3.0)
        .with_padding_bottom(3.0)
        .with_background_color(ColorU::new(a.r, a.g, a.b, if hot { 52 } else { 30 }))
        .with_border(Border::all(1.0).with_border_color(ColorU::new(a.r, a.g, a.b, 110)))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(999.0)))
        .finish();
        if open {
            chip
        } else {
            super::ide_chrome::tooltip_above(chip, hover.is_hovered(), tip, &theme, font)
        }
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| {
        ctx.dispatch_typed_action_for(view_id, WorkspaceAction::ToggleUpdatesMenu)
    })
    .finish();
    Some(SavePosition::new(button, BUTTON_TAG).finish())
}

/// A small filled or quiet button.
#[allow(clippy::too_many_arguments)]
fn button(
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

fn section_title(text: &str, theme: &Theme, font: FamilyId) -> Box<dyn Element> {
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
            .with_color(theme.accent)
            .finish(),
        )
        .finish()
}

fn agent_image(agent: PromptAgent, theme: &Theme) -> Box<dyn Element> {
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

/// The popover, its click catcher and where it goes.
#[allow(clippy::too_many_arguments)]
pub(crate) fn updates_menu_overlay(
    app: &UpdateState,
    tools: &[ToolUpdate],
    checking: bool,
    theme: &Theme,
    font: FamilyId,
    mono: FamilyId,
    view_id: EntityId,
    states: &States,
) -> (Box<dyn Element>, Box<dyn Element>, OffsetPositioning) {
    let semibold = Properties::default().weight(Weight::Semibold);
    let medium = Properties::default().weight(Weight::Medium);
    let n = count(app, tools.len());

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
                            "Updates".to_string(),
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
                                "Checking for new versions…".to_string()
                            } else if n == 0 {
                                "Everything is up to date.".to_string()
                            } else if n == 1 {
                                "1 new version is ready.".to_string()
                            } else {
                                format!("{n} new versions are ready.")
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
                "Check again",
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

    // Dragent itself.
    if app_listed(app) {
        let quiet = |words: String| -> Box<dyn Element> {
            Text::new(words, font, crate::theme::type_scale::small())
                .with_color(theme.sub_text())
                .finish()
        };
        let (status, action): (String, Box<dyn Element>) = match app {
            UpdateState::Ready(version) => (
                format!("Version {version} is downloaded."),
                button(
                    "Restart",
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
                format!("Getting version {version}…"),
                quiet(percent.map_or("Downloading".to_string(), |p| format!("{p}%"))),
            ),
            UpdateState::Installing(version) => (
                format!("Restarting into version {version}…"),
                quiet("Installing".to_string()),
            ),
            UpdateState::Error(message) => (
                format!("{}.", message.trim_end_matches('.')),
                button(
                    "Retry",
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
                section_title("Agents", theme, font),
            )));
        if tools.len() > 1 {
            title = title.with_child(
                Container::new(button(
                    "Update all",
                    true,
                    WorkspaceAction::UpdateAgentTools(tools.iter().map(|t| t.agent).collect()),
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
            let action: Box<dyn Element> = if tool.command.is_some() {
                button(
                    "Update",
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
                    "Update it by hand".to_string(),
                    font,
                    crate::theme::type_scale::caption(),
                )
                .with_color(theme.disabled_text())
                .finish()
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
                                .with_child(versions(&tool.installed, &tool.latest, theme, mono))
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
        }
    }

    if n == 0 && !checking {
        body = body.with_child(
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(8.0)
                    .with_child(render_icon(AppIcon::CircleCheck, theme.ui_green(), 14.0))
                    .with_child(
                        Text::new(
                            "Dragent and your agents are current.".to_string(),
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
                "Updates run in a terminal so you can watch them and answer any prompt."
                    .to_string(),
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
            .with_background_color(theme.surface_1())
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
        assert_eq!(count(&UpdateState::Idle, 0), 0);
        assert_eq!(count(&UpdateState::Checking, 0), 0);
        assert_eq!(count(&UpdateState::Updated("1.2.0".into()), 0), 0);
        assert_eq!(count(&UpdateState::Ready("1.2.0".into()), 2), 3);
        assert_eq!(
            count(
                &UpdateState::Downloading {
                    version: "1.2.0".into(),
                    percent: None
                },
                0
            ),
            1
        );
        assert_eq!(count(&UpdateState::Error("x".into()), 0), 1);
    }
}
