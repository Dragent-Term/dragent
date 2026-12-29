//! Agent launch picker: clicking a rail agent opens this card instead of
//! launching straight away. Top to bottom: the agent's accounts (only when
//! it has more than the system login), a searchable model list with the
//! agent's own choice first, the reasoning-effort slider when the agent takes
//! one, and Chat / Terminal choices that launch with everything picked.
//! Chat opens an agent chat tab and runs no command; an agent that can't
//! work in a chat offers only the terminal.

use warpui::elements::{
    Align, ClippedScrollable, ConstrainedBox, Container, CrossAxisAlignment, DispatchEventResult,
    Element, Empty, EventHandler, Expanded, Flex, MainAxisAlignment, MainAxisSize, ParentElement,
    SavePosition, ScrollbarWidth, Shrinkable, Stack, Text,
};
use warpui::fonts::FamilyId;
use warpui::ViewHandle;
use warpui_core::elements::Hoverable;
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use crate::icons::{render_icon, AppIcon};
use crate::settings::AgentModelFavorite;
use crate::teams::efforts;
use crate::theme::Theme;

use super::agent_definition::AgentDefinition;
use super::agent_rail::definition_icon;
use super::view::WorkspaceView;
use super::{InputEditor, WorkspaceAction};

/// What the launch picker remembers while it is open.
#[derive(Clone)]
pub(crate) struct AgentLaunchPicker {
    pub(crate) agent_id: String,
    pub(crate) account: dragent_host::agent_accounts::Selection,
    /// `None`: not picked; the card shows the one the agent uses by itself.
    pub(crate) model: Option<String>,
    /// `None`: not picked; the card shows the level the agent works at.
    pub(crate) effort: Option<String>,
    pub(crate) search: String,
    pub(crate) editor: ViewHandle<InputEditor>,
}

/// One account row in the strip: the system login first, then saved
/// profiles. `accent` is the colour picked for that account, if any.
pub(crate) struct PickerAccount {
    pub(crate) label: String,
    pub(crate) short: String,
    pub(crate) selection: dragent_host::agent_accounts::Selection,
    pub(crate) accent: Option<warpui::color::ColorU>,
}

/// Extra launch choices from the picker, on top of the account binding.
#[derive(Clone, Default)]
pub(crate) struct AgentLaunchExtras {
    pub(crate) model: Option<String>,
    pub(crate) effort: Option<String>,
}

/// Whether the card offers a chat. Dragent's own tab is one.
fn offers_chat(definition: &AgentDefinition) -> bool {
    definition.builtin.is_some_and(|agent| {
        agent == super::action::PromptAgent::Dragent || super::can_chat(agent)
    })
}

/// The CLI key whose catalog and launch grammar describe this agent.
pub(crate) fn picker_provider_key(definition: &AgentDefinition) -> String {
    definition
        .builtin
        .and_then(|agent| agent.cli().map(str::to_string))
        .unwrap_or_else(|| definition.id.clone())
}

/// A level's name as the pickers show it.
pub(crate) fn effort_stop_label(level: &str) -> String {
    let mut chars = level.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => level.to_string(),
    }
}

/// The picker's model rows before search/favorites: the one the agent uses by
/// itself first, then the others it has.
fn picker_models(
    app: &warpui::AppContext,
    definition: &AgentDefinition,
) -> Vec<(Option<String>, String)> {
    let models = match definition.builtin {
        Some(agent) => crate::teams::models::choices(agent, app),
        None => {
            let key = definition
                .id
                .strip_prefix("custom:")
                .unwrap_or(&definition.id);
            crate::teams::models::choices_for_key(key)
        }
    };
    models.into_iter().map(|(id, label)| (Some(id), label)).collect()
}

fn favorite_key(definition: &AgentDefinition) -> String {
    match definition.builtin {
        Some(agent) => agent.command_key().to_string(),
        None => definition.id.clone(),
    }
}

/// The rows the list shows: search-filtered, favorites first, plus a
/// "use this id" row when the typed text is a valid model id that matches
/// nothing (the way the prompt screen's picker behaves).
pub(crate) fn visible_picker_models(
    app: &warpui::AppContext,
    definition: &AgentDefinition,
    search: &str,
    favorites: &[AgentModelFavorite],
) -> Vec<(Option<String>, String)> {
    let valid = |custom: &str| match definition.builtin {
        Some(super::action::PromptAgent::Dragent) | None => {
            !custom.is_empty()
                && custom
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-._:/@[]".contains(c))
        }
        Some(agent) => crate::cli::model::check(agent.command_key(), custom).is_ok(),
    };
    arranged_models(
        picker_models(app, definition),
        &favorite_key(definition),
        search,
        favorites,
        valid,
    )
}

/// `rows` as the list shows them; `valid` says whether typed words could be
/// a model id of the agent `key`.
pub(crate) fn arranged_models(
    rows: Vec<(Option<String>, String)>,
    key: &str,
    search: &str,
    favorites: &[AgentModelFavorite],
    valid: impl Fn(&str) -> bool,
) -> Vec<(Option<String>, String)> {
    let is_favorite = |id: &Option<String>| {
        id.as_ref().is_some_and(|id| {
            favorites
                .iter()
                .any(|fav| fav.agent == key && &fav.model == id)
        })
    };
    let needle = search.trim().to_lowercase();
    let mut rows: Vec<(Option<String>, String)> = rows
        .into_iter()
        .filter(|(id, label)| {
            needle.is_empty()
                || label.to_lowercase().contains(&needle)
                || id
                    .as_deref()
                    .is_some_and(|id| id.to_lowercase().contains(&needle))
        })
        .collect();
    if rows.is_empty() && !needle.is_empty() {
        let custom = search.trim();
        if valid(custom) {
            rows.push((
                Some(custom.to_string()),
                crate::i18n::translate_fmt(
                    "workspace.agent_launch_picker.use-custom",
                    "Use {custom}",
                    &[("custom", custom)],
                ),
            ));
        }
    }
    rows.sort_by_key(|(id, _)| !is_favorite(id));
    rows
}

/// Account-name tooltip above the strip icon (the shared helper opens
/// below, where the search row would cover it in this card).
fn picker_tooltip_top(
    theme: &Theme,
    ui: FamilyId,
    child: Box<dyn Element>,
    hovered: bool,
    label: &str,
) -> Box<dyn Element> {
    use warpui::elements::{ChildAnchor, OffsetPositioning, ParentAnchor, ParentOffsetBounds};
    use warpui::geometry::vector::vec2f;
    use warpui::ui_components::components::{Coords, UiComponent, UiComponentStyles};
    use warpui::ui_components::tool_tip::Tooltip;
    if !hovered {
        return child;
    }
    let styles = UiComponentStyles {
        font_family_id: Some(ui),
        font_size: Some(crate::theme::type_scale::small()),
        font_color: Some(theme.main_text()),
        background: Some(warpui_core::elements::Fill::Solid(
            theme.sidebar_menu_background(),
        )),
        border_color: Some(warpui_core::elements::Fill::Solid(theme.border())),
        border_width: Some(1.0),
        border_radius: Some(CornerRadius::with_all(Radius::Pixels(6.0))),
        padding: Some(Coords {
            top: 5.0,
            bottom: 5.0,
            left: 8.0,
            right: 8.0,
        }),
        ..Default::default()
    };
    Stack::new()
        .with_child(child)
        .with_positioned_overlay_child(
            Tooltip::new(label.to_string(), styles).build().finish(),
            OffsetPositioning::offset_from_parent(
                vec2f(0.0, -6.0),
                ParentOffsetBounds::WindowByPosition,
                ParentAnchor::TopMiddle,
                ChildAnchor::BottomMiddle,
            ),
        )
        .finish()
}

impl WorkspaceView {
    fn picker_definition(&self, agent_id: &str, is_dark: bool) -> Option<AgentDefinition> {
        super::agent_definition::definition_by_id(agent_id, &self.cached_custom_agents, is_dark)
    }

    /// The picker's accounts: system login, then enabled saved profiles,
    /// from the local registry or the remote machine's cached list.
    pub(crate) fn picker_accounts(
        &self,
        agent_id: &str,
        theme: &Theme,
    ) -> (Vec<PickerAccount>, Option<String>) {
        let provider = dragent_host::provider_accounts::provider_name(agent_id);
        let mut accounts = vec![PickerAccount {
            label: crate::i18n::translate_fmt("workspace.agent_launch_picker.provider-default", "{provider} · Default", &[("provider", provider.as_str())]),
            short: crate::i18n::translate("workspace.agent_launch_picker.system-account", "System"),
            selection: dragent_host::agent_accounts::Selection::System,
            accent: None,
        }];
        let project_root = self.active_project_root();
        let remote = project_root.as_deref().and_then(crate::remote_fs::resolve);
        let mut note = None;
        if let Some(resolved) = remote.as_ref() {
            let cache = self.machine_account_caches.get(&resolved.machine_id);
            match cache {
                Some(cache) => {
                    let mut profiles: Vec<_> = cache
                        .profiles
                        .iter()
                        .filter(|p| p.provider == agent_id && p.enabled)
                        .collect();
                    profiles.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()));
                    for p in profiles {
                        accounts.push(PickerAccount {
                            label: format!("{provider} · {}", p.label),
                            short: p.label.clone(),
                            selection: dragent_host::agent_accounts::Selection::Profile(p.id),
                            accent: p.accent.as_deref().and_then(|a| {
                                crate::settings::agent_accounts::accent_color(theme, a)
                            }),
                        });
                    }
                    if cache.loading && cache.profiles.is_empty() {
                        note = Some(crate::i18n::translate("workspace.render_overlays.loading-accounts", "Loading accounts…").to_string());
                    } else if let Some(error) = &cache.error {
                        let _ = error;
                        note = Some(crate::i18n::translate("workspace.agent_launch_picker.couldnt-read-accounts", "Couldn't read accounts on that machine"));
                    }
                }
                None => note = Some(crate::i18n::translate("workspace.render_overlays.loading-accounts", "Loading accounts…")),
            }
        } else if let Ok(registry) = dragent_host::agent_accounts::Registry::load_cached() {
            if let Some(entry) = registry.system.get(agent_id) {
                accounts[0].accent = entry
                    .accent
                    .as_deref()
                    .and_then(|a| crate::settings::agent_accounts::accent_color(theme, a));
            }
            let mut profiles: Vec<_> = registry
                .profiles
                .iter()
                .filter(|p| p.provider == agent_id && p.enabled)
                .collect();
            profiles.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()));
            for p in profiles {
                accounts.push(PickerAccount {
                    label: format!("{provider} · {}", p.label),
                    short: p.label.clone(),
                    selection: dragent_host::agent_accounts::Selection::Profile(p.id),
                    accent: p
                        .accent
                        .as_deref()
                        .and_then(|a| crate::settings::agent_accounts::accent_color(theme, a)),
                });
            }
        }
        (accounts, note)
    }

    /// The launch picker card (the modal shell — scrim, centering — is the
    /// caller's, in `render_overlays`).
    pub(crate) fn render_agent_launch_picker(
        &self,
        app: &warpui::AppContext,
        theme: &Theme,
        ui: FamilyId,
        picker: &AgentLaunchPicker,
    ) -> Box<dyn Element> {
        let theme_owned = *theme;
        let Some(definition) = self.picker_definition(&picker.agent_id, theme.is_dark) else {
            return Text::new(
                crate::i18n::translate("workspace.agent_launch_picker.agent-unavailable", "Agent unavailable."),
                ui,
                crate::theme::type_scale::body(),
            )
            .with_color(theme.sub_text())
            .finish();
        };
        let agent_name = definition.name.clone();
        let view_id = self.workspace_view_id;
        let (accounts, remote_note) = self.picker_accounts(&picker.agent_id, theme);
        let favorites = crate::settings::AppSettings::global()
            .agent_model_favorites
            .clone();
        let rows = visible_picker_models(app, &definition, &picker.search, &favorites);
        let favorite_key = favorite_key(&definition);

        let mut card = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Min);

        // Accounts strip — only when choosing an account is possible.
        if accounts.len() > 1 {
            let mut strip = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_main_axis_size(MainAxisSize::Max)
                .with_spacing(2.0);
            let mut active_short = String::new();
            for account in &accounts {
                let selected = account.selection == picker.account
                    || (matches!(
                        picker.account,
                        dragent_host::agent_accounts::Selection::Inherit
                    ) && matches!(
                        account.selection,
                        dragent_host::agent_accounts::Selection::System
                    ));
                if selected {
                    active_short = account.short.clone();
                }
                let mouse = self
                    .new_tab_picker_mouse_states
                    .borrow_mut()
                    .entry(format!("alpicker-account-{}", account.label))
                    .or_default()
                    .clone();
                let selection = account.selection.clone();
                let label = account.label.clone();
                let accent = account.accent;
                let is_system =
                    matches!(selection, dragent_host::agent_accounts::Selection::System);
                let def_for_icon = definition.clone();
                let label_for_tip = label.clone();
                let underline_color = accent.unwrap_or(theme_owned.accent);
                let button = Hoverable::new(mouse, move |state| {
                    let theme = theme_owned;
                    let base_icon = definition_icon(&def_for_icon, &theme, 20.0, false);
                    let icon = match accent {
                        Some(color) if !is_system => Stack::new()
                            .with_child(base_icon)
                            .with_positioned_child(
                                Container::new(
                                    ConstrainedBox::new(Empty::new().finish())
                                        .with_width(7.0)
                                        .with_height(7.0)
                                        .finish(),
                                )
                                .with_background_color(color)
                                .with_border(Border::all(1.5).with_border_color(theme.background))
                                .with_corner_radius(CornerRadius::with_all(Radius::Percentage(
                                    50.0,
                                )))
                                .finish(),
                                warpui::elements::OffsetPositioning::offset_from_parent(
                                    warpui::geometry::vector::vec2f(-1.0, -1.0),
                                    warpui::elements::ParentOffsetBounds::Unbounded,
                                    warpui::elements::ParentAnchor::TopRight,
                                    warpui::elements::ChildAnchor::TopRight,
                                ),
                            )
                            .finish(),
                        _ => base_icon,
                    };
                    let button = Container::new(
                        Flex::column()
                            .with_cross_axis_alignment(CrossAxisAlignment::Center)
                            .with_child(
                                Container::new(Align::new(icon).finish())
                                    .with_padding_top(4.0)
                                    .with_padding_bottom(5.0)
                                    .finish(),
                            )
                            .with_child(
                                Container::new(
                                    ConstrainedBox::new(Empty::new().finish())
                                        .with_width(22.0)
                                        .with_height(3.0)
                                        .finish(),
                                )
                                .with_background_color(if selected {
                                    underline_color
                                } else {
                                    warpui::color::ColorU::new(0, 0, 0, 0)
                                })
                                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(1.5)))
                                .finish(),
                            )
                            .finish(),
                    )
                    .with_background_color(if state.is_hovered() && !selected {
                        theme.surface_2()
                    } else {
                        warpui::color::ColorU::new(0, 0, 0, 0)
                    })
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                    .finish();
                    picker_tooltip_top(&theme_owned, ui, button, state.is_hovered(), &label_for_tip)
                })
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action_for(
                        view_id,
                        WorkspaceAction::AgentPickerSelectAccount {
                            account: selection.clone(),
                        },
                    );
                })
                .finish();
                strip = strip.with_child(button);
            }
            strip = strip.with_child(
                Container::new(
                    ConstrainedBox::new(
                        Text::new(active_short, ui, crate::theme::type_scale::body())
                            .with_color(theme.main_text())
                            .with_style(
                                warpui::fonts::Properties::default()
                                    .weight(warpui::fonts::Weight::Semibold),
                            )
                            .soft_wrap(false)
                            .with_clip(ClipConfig::ellipsis())
                            .finish(),
                    )
                    .with_max_width(150.0)
                    .finish(),
                )
                .with_padding_left(8.0)
                .finish(),
            );
            strip = strip.with_child(Expanded::new(1.0, Empty::new().finish()).finish());
            let close_mouse = self
                .new_tab_picker_mouse_states
                .borrow_mut()
                .entry("alpicker-close".to_string())
                .or_default()
                .clone();
            strip = strip.with_child(
                Hoverable::new(close_mouse, move |state| {
                    Container::new(render_icon(
                        AppIcon::XClose,
                        if state.is_hovered() {
                            theme_owned.main_text()
                        } else {
                            theme_owned.sub_text()
                        },
                        14.0,
                    ))
                    .with_padding_left(8.0)
                    .with_padding_right(8.0)
                    .with_padding_top(8.0)
                    .with_padding_bottom(8.0)
                    .finish()
                })
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action_for(
                        view_id,
                        WorkspaceAction::CloseAgentAccountPicker,
                    );
                })
                .finish(),
            );
            card = card.with_child(
                Container::new(strip.finish())
                    .with_padding_left(10.0)
                    .with_padding_right(4.0)
                    .with_padding_top(5.0)
                    .with_padding_bottom(5.0)
                    .with_border(Border::bottom(1.0).with_border_color(theme.outline()))
                    .finish(),
            );
        }

        // Search field.
        let clear = (!picker.search.is_empty()).then(|| {
            let mouse = self
                .new_tab_picker_mouse_states
                .borrow_mut()
                .entry("alpicker-clear".to_string())
                .or_default()
                .clone();
            Hoverable::new(mouse, move |state| {
                render_icon(
                    AppIcon::XClose,
                    if state.is_hovered() {
                        theme_owned.main_text()
                    } else {
                        theme_owned.disabled_text()
                    },
                    12.0,
                )
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action_for(view_id, WorkspaceAction::AgentPickerClearSearch);
            })
            .finish()
        });
        let search = crate::shared_input::shared_input(
            theme,
            &picker.editor,
            crate::shared_input::SharedInputOpts {
                leading_icon: Some(crate::shared_input::SharedInputIcon {
                    icon: AppIcon::Search,
                    size: 14.0,
                }),
                trailing: clear,
                height: Some(34.0),
                radius: 0.0,
                background: Some(warpui::color::ColorU::new(0, 0, 0, 0)),
                border: Some(warpui::color::ColorU::new(0, 0, 0, 0)),
                pad_left: 12.0,
                pad_right: 10.0,
                pad_top: 0.0,
                pad_bottom: 0.0,
                ..Default::default()
            },
        );
        card = card.with_child(
            Container::new(search)
                .with_border(Border::bottom(1.0).with_border_color(theme.outline()))
                .finish(),
        );

        // Group header: the default account's group, or the picked
        // account's name.
        let group_label = match &picker.account {
            dragent_host::agent_accounts::Selection::Profile(_) => accounts
                .iter()
                .find(|a| a.selection == picker.account)
                .map(|a| a.label.clone())
                .unwrap_or_else(|| agent_name.clone()),
            _ => crate::i18n::translate_fmt("workspace.agent_launch_picker.default-slash-agent", "Default / {agent}", &[("agent", agent_name.as_str())]),
        };
        card = card.with_child(
            Container::new(
                Text::new(group_label, ui, crate::theme::type_scale::body())
                    .with_color(theme.sub_text())
                    .finish(),
            )
            .with_padding_left(14.0)
            .with_padding_right(14.0)
            .with_padding_top(10.0)
            .with_padding_bottom(4.0)
            .finish(),
        );

        // Model rows.
        let mut list = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(1.0);
        let query_empty = picker.search.trim().is_empty();
        let any_favorite = rows.iter().any(|(id, _)| {
            id.as_ref().is_some_and(|id| {
                favorites
                    .iter()
                    .any(|f| f.agent == favorite_key && &f.model == id)
            })
        });
        let in_use = crate::teams::usual_model::in_use(&picker_provider_key(&definition), picker.model.as_deref());
        if rows.is_empty() {
            list = list.with_child(crate::workspace::prompt_menu_caption(
                theme,
                ui,
                &crate::i18n::translate("workspace.project_prompt.agent-picks-own-model", "This agent picks its own model"),
            ));
        }
        let mut last_starred: Option<bool> = None;
        for (index, (id, label)) in rows.iter().enumerate() {
            let favorited = id.as_ref().is_some_and(|id| {
                favorites
                    .iter()
                    .any(|f| f.agent == favorite_key && &f.model == id)
            });
            if any_favorite && last_starred != Some(favorited) {
                list = list.with_child(
                    Container::new(
                        Text::new(
                            if favorited { crate::i18n::translate("workspace.agent_launch_picker.favorites", "Favorites") } else { crate::i18n::translate("workspace.agent_launch_picker.all-models", "All models") },
                            ui,
                            crate::theme::type_scale::caption(),
                        )
                        .with_color(theme.disabled_text())
                        .with_style(
                            warpui::fonts::Properties::default()
                                .weight(warpui::fonts::Weight::Semibold),
                        )
                        .finish(),
                    )
                    .with_padding_left(12.0)
                    .with_padding_right(12.0)
                    .with_padding_top(5.0)
                    .with_padding_bottom(3.0)
                    .finish(),
                );
                last_starred = Some(favorited);
            }
            let selected = *id == in_use;
            let model_id = id.clone();
            let mouse = self
                .new_tab_picker_mouse_states
                .borrow_mut()
                .entry(format!("alpicker-model-{index}-{label}"))
                .or_default()
                .clone();
            let star_data = id.as_ref().map(|id| {
                (
                    self.new_tab_picker_mouse_states
                        .borrow_mut()
                        .entry(format!("alpicker-star-{id}"))
                        .or_default()
                        .clone(),
                    AgentModelFavorite {
                        agent: favorite_key.clone(),
                        model: id.clone(),
                        label: label.clone(),
                    },
                )
            });
            let row = Hoverable::new(mouse, move |state| {
                let theme = theme_owned;
                let mut line = Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_spacing(6.0)
                    .with_child(
                        Expanded::new(
                            1.0,
                            Text::new(label.clone(), ui, crate::theme::type_scale::body())
                                .with_color(theme.main_text())
                                .with_style(warpui::fonts::Properties::default().weight(
                                    if selected {
                                        warpui::fonts::Weight::Semibold
                                    } else {
                                        warpui::fonts::Weight::Normal
                                    },
                                ))
                                .soft_wrap(false)
                                .with_clip(ClipConfig::ellipsis())
                                .finish(),
                        )
                        .finish(),
                    );
                if query_empty && index < 9 {
                    line = line.with_child(
                        Container::new(
                            Text::new(
                                format!(
                                    "{}{}",
                                    if cfg!(target_os = "macos") {
                                        "⌘"
                                    } else {
                                        "Ctrl "
                                    },
                                    index + 1
                                ),
                                ui,
                                crate::theme::type_scale::caption(),
                            )
                            .with_color(theme.sub_text())
                            .finish(),
                        )
                        .with_background_color(theme.surface_2())
                        .with_padding_left(4.0)
                        .with_padding_right(4.0)
                        .with_padding_top(2.0)
                        .with_padding_bottom(2.0)
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
                        .finish(),
                    );
                }
                if let Some((star_mouse, favorite)) = &star_data {
                    let star_mouse = star_mouse.clone();
                    let favorite = favorite.clone();
                    let star = EventHandler::new(
                        Hoverable::new(star_mouse, move |state| {
                            ConstrainedBox::new(
                                Align::new(render_icon(
                                    if favorited {
                                        AppIcon::Asset("icons/star-filled.svg")
                                    } else {
                                        AppIcon::Star
                                    },
                                    if favorited {
                                        theme.ui_yellow()
                                    } else if state.is_hovered() {
                                        theme.main_text()
                                    } else {
                                        theme.disabled_text()
                                    },
                                    14.0,
                                ))
                                .finish(),
                            )
                            .with_width(26.0)
                            .with_height(24.0)
                            .finish()
                        })
                        .with_cursor(Cursor::PointingHand)
                        .finish(),
                    )
                    .on_left_mouse_down(move |ctx, _, _| {
                        ctx.dispatch_typed_action_for(
                            view_id,
                            WorkspaceAction::AgentPickerToggleFavorite {
                                favorite: favorite.clone(),
                            },
                        );
                        DispatchEventResult::StopPropagation
                    })
                    .finish();
                    line = line.with_child(star);
                }
                line = line.with_child(
                    ConstrainedBox::new(if selected {
                        render_icon(AppIcon::Check, theme.main_text(), 14.0)
                    } else {
                        Empty::new().finish()
                    })
                    .with_width(20.0)
                    .finish(),
                );
                Container::new(line.finish())
                    .with_padding_left(10.0)
                    .with_padding_right(6.0)
                    .with_padding_top(6.0)
                    .with_padding_bottom(6.0)
                    .with_background_color(if selected {
                        theme.surface_2()
                    } else if state.is_hovered() {
                        theme.surface_1()
                    } else {
                        warpui::color::ColorU::new(0, 0, 0, 0)
                    })
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
                    .finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action_for(
                    view_id,
                    WorkspaceAction::AgentPickerSelectModel {
                        model: model_id.clone(),
                    },
                );
            })
            .finish();
            list = list.with_child(
                Container::new(row)
                    .with_padding_left(6.0)
                    .with_padding_right(6.0)
                    .finish(),
            );
        }
        if rows.is_empty() {
            list = list.with_child(
                Container::new(
                    Text::new(
                        crate::i18n::translate("workspace.agent_launch_picker.no-models-match", "No models match your search."),
                        ui,
                        crate::theme::type_scale::body(),
                    )
                    .with_color(theme.disabled_text())
                    .finish(),
                )
                .with_padding_left(14.0)
                .with_padding_top(8.0)
                .with_padding_bottom(10.0)
                .finish(),
            );
        }
        let scroller = ConstrainedBox::new(
            ClippedScrollable::vertical(
                self.agent_picker_scroll.clone(),
                list.finish(),
                ScrollbarWidth::None,
                warpui::color::ColorU::new(0, 0, 0, 0).into(),
                warpui::color::ColorU::new(0, 0, 0, 0).into(),
                warpui::color::ColorU::new(0, 0, 0, 0).into(),
            )
            .finish(),
        )
        .with_max_height(252.0)
        .finish();
        card = card.with_child(scroller);

        if let Some(note) = remote_note {
            card = card.with_child(
                Container::new(
                    Text::new(note, ui, crate::theme::type_scale::small())
                        .with_color(theme.disabled_text())
                        .finish(),
                )
                .with_padding_left(14.0)
                .with_padding_right(14.0)
                .with_padding_bottom(8.0)
                .finish(),
            );
        }

        // Effort slider card.
        let provider_key = picker_provider_key(&definition);
        let stops = efforts::levels(&provider_key, picker.model.as_deref());
        let level = efforts::in_use(&provider_key, picker.model.as_deref(), picker.effort.as_deref());
        if let Some(level) = level {
            card = card.with_child(self.render_picker_effort(theme, ui, &level, &stops));
        } else if efforts::has_none(&provider_key, picker.model.as_deref()) {
            card = card.with_child(
                Container::new(super::project_prompt::no_effort_note(theme, ui))
                    .with_padding_left(14.0)
                    .with_padding_right(14.0)
                    .with_padding_top(8.0)
                    .finish(),
            );
        }

        // Launch row: two pills — Chat outlined with a ⌘⏎ hint,
        // Terminal filled (the primary action) with an ⏎ hint.
        let launch_pill = |chat: bool, label: &str, icon: AppIcon, hint: &str| {
            let mouse = self
                .new_tab_picker_mouse_states
                .borrow_mut()
                .entry(format!(
                    "alpicker-launch-{}",
                    if chat { "chat" } else { "terminal" }
                ))
                .or_default()
                .clone();
            Hoverable::new(mouse, move |state| {
                let theme = theme_owned;
                let hovered = state.is_hovered();
                let (bg, fg) = if chat {
                    (
                        if hovered {
                            theme.surface_1()
                        } else {
                            warpui::color::ColorU::new(0, 0, 0, 0)
                        },
                        theme.main_text(),
                    )
                } else {
                    (
                        if hovered {
                            theme.accent
                        } else {
                            theme.main_text()
                        },
                        theme.background,
                    )
                };
                let hint_color = if chat { theme.disabled_text() } else { fg };
                Container::new(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_main_axis_size(MainAxisSize::Max)
                        .with_spacing(8.0)
                        .with_child(render_icon(icon, fg, 16.0))
                        .with_child(
                            Expanded::new(
                                1.0,
                                Text::new(label.to_string(), ui, crate::theme::type_scale::body())
                                    .with_color(fg)
                                    .with_style(
                                        warpui::fonts::Properties::default()
                                            .weight(warpui::fonts::Weight::Semibold),
                                    )
                                    .soft_wrap(false)
                                    .with_clip(ClipConfig::ellipsis())
                                    .finish(),
                            )
                            .finish(),
                        )
                        .with_child(
                            Text::new(hint.to_string(), ui, crate::theme::type_scale::small())
                                .with_color(hint_color)
                                .finish(),
                        )
                        .finish(),
                )
                .with_background_color(bg)
                .with_border(Border::all(1.0).with_border_color(if chat {
                    theme.outline()
                } else {
                    bg
                }))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
                .with_padding_left(10.0)
                .with_padding_right(10.0)
                .with_padding_top(9.0)
                .with_padding_bottom(9.0)
                .finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action_for(view_id, WorkspaceAction::AgentPickerLaunch { chat });
            })
            .finish()
        };
        let mut bottom = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Max)
            .with_spacing(8.0);
        if offers_chat(&definition) {
            bottom = bottom.with_child(
                Expanded::new(
                    1.0,
                    launch_pill(true, crate::i18n::intern_label(crate::i18n::translate("workspace.agent_launch_picker.launch-chat", "Launch chat")), AppIcon::MessageSquare, "⌘⏎"),
                )
                .finish(),
            );
        }
        let bottom = bottom
            .with_child(
                Expanded::new(
                    1.0,
                    launch_pill(false, crate::i18n::intern_label(crate::i18n::translate("workspace.agent_launch_picker.launch-terminal", "Launch terminal")), AppIcon::Terminal, "⏎"),
                )
                .finish(),
            )
            .finish();
        card = card.with_child(
            Container::new(
                warpui::elements::SavePosition::new(bottom, super::tour::steps::LAUNCH_BUTTONS)
                    .for_single_frame()
                    .finish(),
            )
                .with_padding_left(12.0)
                .with_padding_right(12.0)
                .with_padding_top(10.0)
                .with_padding_bottom(12.0)
                .finish(),
        );

        card.finish()
    }

    /// The stepped effort slider: the level's name centred in the accent,
    /// and a chunky pill track — accent fill
    /// up to the thumb, a solid white thumb disc, and a dot per stop.
    fn render_picker_effort(
        &self,
        theme: &Theme,
        ui: FamilyId,
        level: &str,
        stops: &[String],
    ) -> Box<dyn Element> {
        let view_id = self.workspace_view_id;
        let at = stops.iter().position(|stop| stop == level).unwrap_or(0);
        let label = effort_stop_label(level);
        let count = stops.len();

        const TRACK_H: f32 = 28.0;
        // Pill track: accent fill up to the thumb's centre, rest empty.
        let filled = Expanded::new(
            at as f32 + 0.5,
            Container::new(
                ConstrainedBox::new(Empty::new().finish())
                    .with_height(TRACK_H)
                    .finish(),
            )
            .with_background_color(theme.accent)
            .with_corner_radius({
                let mut corners = CornerRadius::with_left(Radius::Pixels(TRACK_H / 2.0));
                corners.merge(CornerRadius::with_right(Radius::Pixels(
                    if at + 1 == count { TRACK_H / 2.0 } else { 0.0 },
                )));
                corners
            })
            .finish(),
        )
        .finish();
        let empty = Expanded::new(
            (count - 1 - at) as f32 + 0.5,
            Container::new(
                ConstrainedBox::new(Empty::new().finish())
                    .with_height(TRACK_H)
                    .finish(),
            )
            .with_background_color(theme.surface_3())
            .with_corner_radius({
                let mut corners = CornerRadius::with_right(Radius::Pixels(TRACK_H / 2.0));
                corners.merge(CornerRadius::with_left(Radius::Pixels(if at == 0 {
                    TRACK_H / 2.0
                } else {
                    0.0
                })));
                corners
            })
            .finish(),
        )
        .finish();
        let pill = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Max)
            .with_child(filled)
            .with_child(empty)
            .finish();

        // One share per stop: a dot in each, the white thumb on the active one.
        let mut stops_row = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center);
        for index in 0..count {
            let mark: Box<dyn Element> = if at == index {
                Container::new(
                    ConstrainedBox::new(Empty::new().finish())
                        .with_width(30.0)
                        .with_height(30.0)
                        .finish(),
                )
                .with_background_color(theme.control_knob())
                .with_corner_radius(CornerRadius::with_all(Radius::Percentage(50.0)))
                .finish()
            } else {
                let dot = if index < at {
                    theme.accent_text()
                } else {
                    theme.disabled_text()
                };
                Container::new(
                    ConstrainedBox::new(Empty::new().finish())
                        .with_width(4.0)
                        .with_height(4.0)
                        .finish(),
                )
                .with_background_color(dot)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(2.0)))
                .finish()
            };
            stops_row = stops_row.with_child(
                Expanded::new(
                    1.0,
                    ConstrainedBox::new(Align::new(mark).finish())
                        .with_height(TRACK_H)
                        .finish(),
                )
                .finish(),
            );
        }
        let stops_row = SavePosition::new(stops_row.finish(), "agent-picker-effort-track").finish();
        let track = Stack::new().with_child(pill).with_child(stops_row).finish();
        let pointer = move |event_ctx: &mut warpui::EventContext,
                            _: &warpui::AppContext,
                            position: warpui::geometry::vector::Vector2F| {
            event_ctx.dispatch_typed_action_for(
                view_id,
                WorkspaceAction::AgentPickerEffortPointer { x: position.x() },
            );
            DispatchEventResult::StopPropagation
        };
        let track = EventHandler::new(track)
            .on_left_mouse_down(pointer.clone())
            .on_mouse_dragged(pointer)
            .finish();

        Container::new(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(
                    // As tall as a row of the lists above.
                    ConstrainedBox::new(
                        Align::new(
                            Text::new(label, ui, crate::theme::type_scale::heading())
                                .with_color(theme.accent_ink())
                                .with_style(
                                    warpui::fonts::Properties::default()
                                        .weight(warpui::fonts::Weight::Semibold),
                                )
                                .finish(),
                        )
                        .finish(),
                    )
                    .with_height(26.0)
                    .finish(),
                )
                .with_child(
                    Container::new(track)
                        .with_padding_left(14.0)
                        .with_padding_right(14.0)
                        .with_padding_top(6.0)
                        .with_padding_bottom(7.0)
                        .finish(),
                )
                .finish(),
        )
        .with_border(Border::top(1.0).with_border_color(theme.outline()))
        .with_padding_left(2.0)
        .with_padding_right(2.0)
        .with_padding_top(9.0)
        .with_padding_bottom(4.0)
        .finish()
    }
}

/// The effort stop nearest window x on the picker's slider track.
pub(crate) fn picker_effort_at(
    stops: &[String],
    x: f32,
    track: warpui::geometry::rect::RectF,
) -> Option<String> {
    if stops.is_empty() || track.width() <= 0.0 {
        return None;
    }
    let share = track.width() / stops.len() as f32;
    let index = ((x - track.min_x()) / share)
        .floor()
        .clamp(0.0, (stops.len() - 1) as f32) as usize;
    Some(stops[index].clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_agents_that_can_chat_offer_one() {
        use super::super::action::PromptAgent;
        let offers = |agent| offers_chat(&AgentDefinition::builtin(agent, false));
        assert!(offers(PromptAgent::Claude) && offers(PromptAgent::Codex) && offers(PromptAgent::Antigravity));
        assert!(offers(PromptAgent::Dragent) && !offers(PromptAgent::Letta));
    }
}
