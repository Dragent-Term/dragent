//! Agent quick-access row: a horizontal row at the foot of the
//! Environment card, under the servers, visible only inside an open
//! workspace.
//!
//! It shows only the installed agents (real provider artwork) with name
//! tooltips, scrolling sideways when there are more than fit; clicking one
//! opens it on a brand-new workspace tab. A + pinned at the row's right end
//! opens the install menu, which lists only the agents not installed yet, each with
//! its install action. Installation runs in the background
//! (`installs`) and its completion
//! refreshes `prompt_installed_agents`, so the strip follows with no
//! restart. Launching reuses the workspace-tab system plus the same command
//! resolution as the project prompt — no parallel agent session logic.

use warpui::elements::{
    Align, ChildAnchor, ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox, Container,
    CrossAxisAlignment, DispatchEventResult, Element, Empty, EventHandler, Expanded, Flex, Image,
    MainAxisSize, OffsetPositioning, ParentElement, PositionedElementAnchor,
    PositionedElementOffsetBounds, SavePosition, ScrollbarWidth, Stack, Text,
};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::vec2f;
use warpui::{AppContext, EntityId};
use warpui_core::assets::asset_cache::AssetSource;
use warpui_core::elements::{Fill, Hoverable, MouseStateHandle};
use warpui_core::image_cache::CacheOption;
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::ui_components::components::{Coords, UiComponent, UiComponentStyles};
use warpui_core::ui_components::tool_tip::Tooltip;

use crate::icons::{render_icon, AppIcon};
use crate::theme::{scaled, Theme};

use super::agent_definition::{AgentDefinition, AgentImage};
use super::view::WorkspaceView;
use super::WorkspaceAction;

/// Side of one cell in the agent row.
const AGENT_CELL: f32 = 34.0;
/// The strip's + button, which the install menu opens beside.
const AGENT_INSTALL_MENU_TAG: &str = "agent_strip_plus";
const AGENT_RAIL_ICON: f32 = 15.4;

/// Tooltip opening ABOVE an icon in the agent row, so it never covers (or
/// steals clicks from) the neighbouring icons.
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
    let styles = UiComponentStyles {
        font_family_id: Some(font),
        font_size: Some(crate::theme::type_scale::caption()),
        font_color: Some(theme.main_text()),
        background: Some(Fill::Solid(theme.surface_2())),
        border_color: Some(Fill::Solid(theme.outline())),
        border_width: Some(1.0),
        border_radius: Some(CornerRadius::with_all(Radius::Pixels(5.0))),
        padding: Some(Coords {
            top: 4.0,
            bottom: 4.0,
            left: 7.0,
            right: 7.0,
        }),
        ..Default::default()
    };
    let tooltip = Tooltip::new(label, styles).build().finish();
    Stack::new()
        .with_child(child)
        .with_positioned_overlay_child(
            tooltip,
            warpui::elements::OffsetPositioning::offset_from_parent(
                vec2f(0.0, -6.0),
                warpui::elements::ParentOffsetBounds::WindowByPosition,
                warpui::elements::ParentAnchor::TopMiddle,
                warpui::elements::ChildAnchor::BottomMiddle,
            ),
        )
        .finish()
}

/// Both rail layouts install in the background.
fn install_action(definition: &AgentDefinition) -> WorkspaceAction {
    match definition.builtin {
        Some(agent) => WorkspaceAction::OpenPromptAgentInstall { agent },
        None => WorkspaceAction::OpenCustomAgentInstall {
            agent_id: definition.id.clone(),
        },
    }
}

/// Rail icon from the agent definition: bundled artwork, user-supplied
/// file, or the generic glyph. Same resolution as every other surface.
pub(crate) fn definition_icon(
    definition: &AgentDefinition,
    theme: &Theme,
    size: f32,
    dimmed: bool,
) -> Box<dyn Element> {
    let opacity = if dimmed { 0.45 } else { 1.0 };
    let image: Option<Box<dyn Element>> = match &definition.image {
        Some(AgentImage::Bundled(path)) => Some(
            ConstrainedBox::new(
                Image::new(AssetSource::Bundled { path }, CacheOption::BySize)
                    .contain()
                    .with_opacity(opacity)
                    .finish(),
            )
            .with_width(size)
            .with_height(size)
            .finish(),
        ),
        Some(AgentImage::File(path)) => Some(
            ConstrainedBox::new(
                Image::new(
                    AssetSource::LocalFile { path: path.clone() },
                    CacheOption::BySize,
                )
                .contain()
                .with_opacity(opacity)
                .finish(),
            )
            .with_width(size)
            .with_height(size)
            .finish(),
        ),
        None => None,
    };
    if let Some(image) = image {
        return image;
    }
    ConstrainedBox::new(render_icon(
        AppIcon::Agent,
        if dimmed {
            theme.disabled_text()
        } else {
            theme.sub_text()
        },
        size,
    ))
    .with_width(size)
    .with_height(size)
    .finish()
}

/// One square cell of the agent row (an agent's icon button, or the +).
pub(crate) fn agent_icon_cell(content: Box<dyn Element>) -> Box<dyn Element> {
    // Align fills the box, so the cell holds its size and the content
    // centres in it.
    ConstrainedBox::new(Align::new(content).finish())
        .with_width(AGENT_CELL)
        .with_height(AGENT_CELL)
        .finish()
}

/// The agent row's frame: the installed icons scrolling sideways, then the
/// + pinned at the right end. Free of the view so the preview tool draws
/// the same thing.
pub(crate) fn agent_strip_layout(
    scroll: &ClippedScrollStateHandle,
    icons: Box<dyn Element>,
    plus: Box<dyn Element>,
) -> Box<dyn Element> {
    let clear = warpui::color::ColorU::new(0, 0, 0, 0);
    let scroller = ClippedScrollable::horizontal(
        scroll.clone(),
        icons,
        ScrollbarWidth::None,
        clear.into(),
        clear.into(),
        clear.into(),
    )
    .finish();
    Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Max)
            .with_spacing(4.0)
            .with_child(Expanded::new(1.0, scroller).finish())
            .with_child(plus)
            .finish(),
    )
    .with_padding_left(4.0)
    .with_padding_right(4.0)
    .with_padding_top(4.0)
    .finish()
}

impl WorkspaceView {
    /// Every agent definition with whether it is installed where this
    /// workspace runs (a remote project asks its machine).
    fn agent_install_states(
        &self,
        app: &AppContext,
        theme: &Theme,
    ) -> Vec<(AgentDefinition, bool)> {
        let machine = self.machine_agents(self.active_project_root().as_deref(), app);
        super::agent_definition::all_definitions(&self.cached_custom_agents, theme.is_dark)
            .into_iter()
            .filter(|definition| {
                definition.builtin != Some(super::action::PromptAgent::Dragent)
                    || dragent_agent::autonomy::DRAGENT_OFFERED
            })
            .map(|definition| {
                let installed = match (&machine, definition.builtin) {
                    (_, Some(super::action::PromptAgent::Dragent)) => true,
                    (Some(machine), Some(agent)) => agent.cli().is_some_and(|cli| machine.has(cli)),
                    (Some(machine), None) => self
                        .cached_custom_agents
                        .iter()
                        .find(|custom| {
                            super::agent_definition::custom_id(&custom.id) == definition.id
                        })
                        .and_then(|custom| {
                            custom.cli.clone().or_else(|| {
                                custom
                                    .launch
                                    .command
                                    .split_whitespace()
                                    .next()
                                    .map(str::to_string)
                            })
                        })
                        .is_some_and(|cli| machine.has(&cli)),
                    (None, Some(agent)) => self.prompt_installed_agents.contains(&agent),
                    (None, None) => self.custom_installed_agents.contains(&definition.id),
                };
                (definition, installed)
            })
            .collect()
    }

    /// The agent row at the foot of the Environment card: installed agents
    /// only, scrolling sideways when there are more than fit, and a + pinned
    /// at the right that opens the install menu (the uninstalled ones).
    pub(crate) fn render_agent_strip(&self, app: &AppContext, theme: &Theme) -> Box<dyn Element> {
        let ui_font: FamilyId = self.ui_font;
        let view_id: EntityId = self.workspace_view_id;
        let theme_owned = *theme;
        let menu_open = self.agent_rail_expanded;

        let mut icons = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(2.0);
        for (definition, installed) in self.agent_install_states(app, theme) {
            if installed {
                icons = icons.with_child(agent_icon_cell(self.render_agent_icon_collapsed(
                    &definition,
                    true,
                    &theme_owned,
                    ui_font,
                    view_id,
                )));
            }
        }

        let plus_mouse = self
            .header_mouse_states
            .borrow_mut()
            .entry("agent_strip_plus".to_string())
            .or_default()
            .clone();
        let plus_hovered = plus_mouse
            .lock()
            .ok()
            .is_some_and(|state| state.is_hovered());
        let plus = Hoverable::new(plus_mouse, move |state| {
            let hot = state.is_hovered() || menu_open;
            Container::new(
                Align::new(render_icon(
                    AppIcon::Plus,
                    if hot {
                        theme_owned.main_text()
                    } else {
                        theme_owned.sub_text()
                    },
                    14.0,
                ))
                .finish(),
            )
            .with_background_color(if hot {
                theme_owned.surface_1()
            } else {
                warpui::color::ColorU::new(0, 0, 0, 0)
            })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action_for(
                view_id,
                WorkspaceAction::SetAgentRailExpanded {
                    expanded: !menu_open,
                },
            )
        })
        .finish();
        let plus = SavePosition::new(
            rail_tooltip(
                agent_icon_cell(plus),
                plus_hovered && !menu_open,
                crate::i18n::translate("workspace.agent_rail.add-agents", "Add agents"),
                theme,
                ui_font,
            ),
            AGENT_INSTALL_MENU_TAG,
        )
        .finish();

        agent_strip_layout(&self.agent_rail_scroll, icons.finish(), plus)
    }

    /// The + menu: the agents not installed yet, each with its install
    /// action. Anchored under the row's + and closed by a click outside.
    pub(crate) fn render_agent_install_menu(
        &self,
        app: &AppContext,
        theme: &Theme,
    ) -> (Box<dyn Element>, Box<dyn Element>, OffsetPositioning) {
        let ui_font: FamilyId = self.ui_font;
        let view_id: EntityId = self.workspace_view_id;
        let mut list = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Min)
            .with_spacing(4.0);
        let missing: Vec<AgentDefinition> = self
            .agent_install_states(app, theme)
            .into_iter()
            .filter(|(_, installed)| !installed)
            .map(|(definition, _)| definition)
            .collect();
        let title = if self.prompt_agent_checking {
            crate::i18n::translate("workspace.agent_rail.checking-installed-agents", "Checking installed agents…")
        } else if missing.is_empty() {
            crate::i18n::translate("workspace.agent_rail.every-agent-is-installed", "Every agent is installed")
        } else {
            crate::i18n::translate("workspace.agent_rail.install-an-agent", "Install an agent")
        };
        list = list.with_child(
            Container::new(
                Text::new(
                    title.to_string(),
                    ui_font,
                    crate::theme::type_scale::small(),
                )
                .with_color(theme.sub_text())
                .finish(),
            )
            .with_padding_left(4.0)
            .with_padding_top(2.0)
            .with_padding_bottom(4.0)
            .finish(),
        );
        let root = self.active_project_root();
        let machine = root.as_deref().and_then(crate::remote_fs::resolve).map(|there| there.machine_id);
        for definition in &missing {
            let installing = self.installs.installing(&definition.id, machine.as_deref());
            list = list.with_child(
                self.render_agent_row_expanded(definition, false, installing, theme, ui_font, view_id),
            );
        }
        let clear = warpui::color::ColorU::new(0, 0, 0, 0);
        let menu = ConstrainedBox::new(
            Container::new(
                ClippedScrollable::vertical(
                    self.agent_install_menu_scroll.clone(),
                    list.finish(),
                    ScrollbarWidth::Auto,
                    theme.disabled_text().into(),
                    theme.sub_text().into(),
                    clear.into(),
                )
                .with_overlayed_scrollbar()
                .finish(),
            )
            .with_uniform_padding(8.0)
            .with_background_color(theme.popover_background())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
            .finish(),
        )
        .with_width(240.0)
        .with_max_height(420.0)
        .finish();
        let catcher = EventHandler::new(
            Container::new(Empty::new().finish())
                .with_background_color(clear)
                .finish(),
        )
        .on_left_mouse_down(move |ctx, _, _| {
            ctx.dispatch_typed_action_for(
                view_id,
                WorkspaceAction::SetAgentRailExpanded { expanded: false },
            );
            DispatchEventResult::StopPropagation
        })
        .finish();
        let offset = OffsetPositioning::offset_from_save_position_element(
            AGENT_INSTALL_MENU_TAG,
            vec2f(0.0, 6.0),
            PositionedElementOffsetBounds::WindowByPosition,
            PositionedElementAnchor::BottomRight,
            ChildAnchor::TopRight,
        );
        (menu, catcher, offset)
    }

    /// Collapsed icon button with a name tooltip. Installed launches
    /// immediately; uninstalled installs.
    fn render_agent_icon_collapsed(
        &self,
        definition: &AgentDefinition,
        installed: bool,
        theme: &Theme,
        ui_font: FamilyId,
        view_id: EntityId,
    ) -> Box<dyn Element> {
        let agent_id = definition.id.clone();
        let mouse = self
            .header_mouse_states
            .borrow_mut()
            .entry(format!("agent_rail_{agent_id}"))
            .or_default()
            .clone();
        let hover_mouse_key = format!("agent_rail_{agent_id}");
        let theme_owned = *theme;
        let name = definition.name.clone();
        // While detection is running nothing is offered for install yet.
        let installable = !installed && !self.prompt_agent_checking;
        let install_action = install_action(definition);
        let mut icon = definition_icon(definition, theme, AGENT_RAIL_ICON, !installed);
        if installable {
            icon = Stack::new()
                .with_child(icon)
                .with_positioned_child(
                    render_icon(AppIcon::Download, theme.accent, 10.0),
                    warpui::elements::OffsetPositioning::offset_from_parent(
                        vec2f(3.0, 3.0),
                        warpui::elements::ParentOffsetBounds::Unbounded,
                        warpui::elements::ParentAnchor::BottomRight,
                        warpui::elements::ChildAnchor::BottomRight,
                    ),
                )
                .finish();
        }
        let button = Hoverable::new(mouse, move |state| {
            let hovered = state.is_hovered();
            Container::new(Align::new(icon).finish())
                .with_padding_top(8.0)
                .with_padding_bottom(8.0)
                .with_background_color(if hovered {
                    theme_owned.surface_1()
                } else {
                    warpui::color::ColorU::new(0, 0, 0, 0)
                })
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action_for(
                view_id,
                if installable {
                    install_action.clone()
                } else if !installed {
                    WorkspaceAction::SetAgentRailExpanded { expanded: true }
                } else {
                    WorkspaceAction::OpenAgentAccountPicker {
                        agent_id: agent_id.clone(),
                    }
                },
            )
        });
        let tooltip = if installed {
            name
        } else if self.prompt_agent_checking {
            // Detection is still running: never claim "not installed" for a
            // state we have not resolved yet.
            format!("{name} (checking…)")
        } else {
            crate::i18n::translate_fmt("workspace.agent_launch_picker.install-name", "Install {name}", &[("name", name.as_str())])
        };
        // Tooltip needs the live hover state, like the toggle above.
        let hovered = self
            .header_mouse_states
            .borrow_mut()
            .entry(hover_mouse_key)
            .or_default()
            .lock()
            .ok()
            .is_some_and(|state| state.is_hovered());
        rail_tooltip(Box::new(button), hovered, tooltip, theme, ui_font)
    }

    /// Expanded row: icon + name, plus an install action when missing. Row
    /// clicks launch installed agents and install uninstalled ones.
    fn render_agent_row_expanded(
        &self,
        definition: &AgentDefinition,
        installed: bool,
        installing: bool,
        theme: &Theme,
        ui_font: FamilyId,
        view_id: EntityId,
    ) -> Box<dyn Element> {
        let agent_id = definition.id.clone();
        let install_action = install_action(definition);
        let row_install_action = install_action.clone();
        let installable = !installed && !installing && !self.prompt_agent_checking;
        let mouse = self
            .header_mouse_states
            .borrow_mut()
            .entry(format!("agent_rail_row_{agent_id}"))
            .or_default()
            .clone();
        let install_hover_key = format!("agent_rail_install_{agent_id}");
        let theme_owned = *theme;
        let name = definition.name.clone();
        let icon = definition_icon(definition, theme, 14.0, !installed);
        // While detection is running, unresolved rows show no install action:
        // offering to install something that may already be present is the
        // same false state as the collapsed "(not installed)" tooltip.
        let install: Box<dyn Element> = if installing {
            ConstrainedBox::new(
                Align::new(crate::icons::render_spinner(super::installs::spin(), theme.accent, 13.0)).finish(),
            )
            .with_width(28.0)
            .with_height(28.0)
            .finish()
        } else if !installable {
            Empty::new().finish()
        } else {
            let button = EventHandler::new(
                ConstrainedBox::new(
                    Align::new(render_icon(AppIcon::Download, theme_owned.accent, 14.0)).finish(),
                )
                .with_width(28.0)
                .with_height(28.0)
                .finish(),
            )
            .on_left_mouse_down(move |ctx, _, _| {
                ctx.dispatch_typed_action_for(view_id, install_action.clone());
                DispatchEventResult::StopPropagation
            })
            .finish();
            let hovered = self
                .header_mouse_states
                .borrow_mut()
                .entry(install_hover_key)
                .or_default()
                .lock()
                .ok()
                .is_some_and(|state| state.is_hovered());
            rail_tooltip(button, hovered, crate::i18n::translate("workspace.agent_rail.install", "Install").to_string(), theme, ui_font)
        };
        let row = Hoverable::new(mouse, move |state| {
            let hovered = state.is_hovered();
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_main_axis_size(MainAxisSize::Max)
                .with_spacing(10.0)
                .with_child(icon)
                .with_child(
                    Expanded::new(
                        1.0,
                        Text::new(name.clone(), ui_font, crate::theme::type_scale::body())
                            .with_color(if hovered || installed {
                                theme_owned.main_text()
                            } else {
                                theme_owned.sub_text()
                            })
                            .soft_wrap(false)
                            .with_clip(warpui_core::text_layout::ClipConfig::ellipsis())
                            .finish(),
                    )
                    .finish(),
                )
                .with_child(install)
                .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            if installed {
                ctx.dispatch_typed_action_for(
                    view_id,
                    WorkspaceAction::OpenAgentAccountPicker {
                        agent_id: agent_id.clone(),
                    },
                );
            } else if installable {
                ctx.dispatch_typed_action_for(view_id, row_install_action.clone());
            }
        });
        let content = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(3.0)
            .with_child(row.finish());
        Container::new(content.finish())
            .with_padding_left(8.0)
            .with_padding_right(4.0)
            .with_padding_top(5.0)
            .with_padding_bottom(5.0)
            .with_background_color(theme.surface_1())
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
            .finish()
    }
}
