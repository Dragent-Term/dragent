use super::terminal_cli_chat::{composer_round_button, composer_send, COMPOSER_CONTROL};
use super::terminal_cli_chat_conversation::{chat_lane, CHAT_LANE_WIDE};
use super::terminal_view::TerminalView;
use warpui::elements::{Container, CrossAxisAlignment, Element, Flex, ParentElement, Text};
use warpui::AppContext;

impl TerminalView {
    /// The chat's input, drawn like the phone's message box: one rounded
    /// pill with a soft shadow, floating over the bottom of the conversation.
    /// What you type on top; along the bottom + (attach), the CLI / Chat
    /// switch, the model picker, then on the right the mic and the round
    /// Send / Stop button (shown while there is something to send, or while
    /// the agent works). Typing goes to the rich input editor, which the
    /// chat sends from.
    /// What goes with the next message, in a tab on top of the input: the
    /// input's top edge is its bottom, its top corners round. Files (each
    /// its type icon and name), linked work (its service's mark, number and
    /// title), each with an × to take it off. The chat's and Dragent's.
    pub(crate) fn render_context_tab(
        &self,
        app: &AppContext,
        theme: &crate::theme::Theme,
    ) -> Option<Box<dyn Element>> {
        use crate::terminal::view::actions::TerminalAction;
        use warpui::elements::{ConstrainedBox, DispatchEventResult, EventHandler, Hoverable};
        use warpui_core::assets::asset_cache::AssetSource;
        use warpui_core::image_cache::CacheOption;
        use warpui_core::scene::{Border, CornerRadius, Radius};
        let theme = *theme;
        let font = crate::fonts::ui_role(self.mono_family);
        let chat = self.showing_cli_chat(app);
        let file_icon = |path: &std::path::Path| -> Box<dyn Element> {
            if path.is_dir() {
                crate::icons::render_icon(crate::icons::AppIcon::Folder, theme.sub_text(), 14.0)
            } else {
                ConstrainedBox::new(
                    warpui::elements::Image::new(
                        AssetSource::Bundled {
                            path: dragent_editor::FileKind::from_path(path).icon_asset(),
                        },
                        CacheOption::BySize,
                    )
                    .contain()
                    .finish(),
                )
                .with_width(14.0)
                .with_height(14.0)
                .finish()
            }
        };
        // (icon, words, what the × does)
        let mut items: Vec<(Box<dyn Element>, String, TerminalAction)> = Vec::new();
        if chat {
            for (index, path) in self.chat_files.iter().enumerate() {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                items.push((
                    file_icon(path),
                    name,
                    TerminalAction::RemoveChatFile { index },
                ));
            }
        } else if self.is_builtin_agent_tab() {
            for (index, attachment) in self.pending_attachments.iter().enumerate() {
                let icon = match attachment.any_path() {
                    Some(path) => file_icon(path),
                    None => crate::icons::render_icon(
                        crate::icons::AppIcon::File,
                        theme.sub_text(),
                        14.0,
                    ),
                };
                items.push((
                    icon,
                    attachment.name().to_string(),
                    TerminalAction::RemovePendingAttachment { index },
                ));
            }
        }
        for (index, link) in self.context_links.iter().enumerate() {
            let words = format!("{} {}", link.identifier, link.title)
                .trim()
                .to_string();
            items.push((
                crate::workspace::project_prompt::link_mark(&theme, font, link.kind, 13.0),
                words,
                TerminalAction::RemoveContextLink { index },
            ));
        }
        if items.is_empty() {
            return None;
        }
        let mut row = warpui::elements::Wrap::row()
            .with_spacing(6.0)
            .with_run_spacing(6.0);
        for (i, (icon, words, remove)) in items.into_iter().enumerate() {
            let words: String = if words.chars().count() > 40 {
                words.chars().take(39).chain(std::iter::once('…')).collect()
            } else {
                words
            };
            let close = Hoverable::new(
                self.block_render_context(app)
                    .mouse_state(&format!("context-chip-x-{i}")),
                move |state| {
                    Container::new(crate::icons::render_icon(
                        crate::icons::AppIcon::XClose,
                        if state.is_hovered() {
                            theme.main_text()
                        } else {
                            theme.disabled_text()
                        },
                        10.0,
                    ))
                    .with_uniform_padding(2.0)
                    .finish()
                },
            )
            .finish();
            let close = EventHandler::new(close)
                .on_left_mouse_down(move |event_ctx, _, _| {
                    event_ctx.dispatch_typed_action(remove.clone());
                    DispatchEventResult::StopPropagation
                })
                .finish();
            row = row.with_child(
                Container::new(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(6.0)
                        .with_child(icon)
                        .with_child(
                            Text::new(words, font, crate::theme::type_scale::body())
                                .with_color(theme.main_text())
                                .finish(),
                        )
                        .with_child(close)
                        .finish(),
                )
                .with_background_color(theme.panel_background())
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                .with_padding_left(7.0)
                .with_padding_right(5.0)
                .with_padding_top(4.0)
                .with_padding_bottom(4.0)
                .finish(),
            );
        }
        let mut edge = Border::all(1.0).with_border_color(theme.outline());
        edge.bottom = false;
        Some(
            // Inset so its sides meet the input's straight top edge, clear
            // of its rounded corners.
            Container::new(
                Container::new(row.finish())
                    .with_background_color(theme.surface_1())
                    .with_border(edge)
                    .with_corner_radius(CornerRadius::with_top(Radius::Pixels(14.0)))
                    .with_padding_left(10.0)
                    .with_padding_right(10.0)
                    .with_padding_top(8.0)
                    .with_padding_bottom(8.0)
                    .finish(),
            )
            .with_padding_left(18.0)
            .with_padding_right(18.0)
            .finish(),
        )
    }

    /// The input with its tab of what goes with the message on top, the
    /// tab's bottom meeting the input's top edge.
    pub(crate) fn with_context_tab(
        &self,
        input: Box<dyn Element>,
        app: &AppContext,
        theme: &crate::theme::Theme,
    ) -> Box<dyn Element> {
        match self.render_context_tab(app, theme) {
            Some(tab) => Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(tab)
                .with_child(input)
                .finish(),
            None => input,
        }
    }

    /// The input whose `@` / `/` menu is open: Dragent's own, else the
    /// chat's.
    pub(crate) fn menu_editor(
        &self,
        app: &AppContext,
    ) -> warpui::ViewHandle<crate::workspace::InputEditor> {
        if self.command_editor.read(app, |e, _| e.mention_active()) {
            self.command_editor.clone()
        } else {
            self.rich_input_editor.clone()
        }
    }

    /// The open `@` / `/` menu, as wide as the input it sits on. Compact
    /// single-line rows, seven at a time, following the highlight (the
    /// wheel scrolls). `/`: commands, then skills. `@`: attach files, the
    /// kinds of work to link, connecting a service, then files and folders
    /// (or, searching one kind, what it found). A small heading over each
    /// group when there's more than one.
    pub(crate) fn render_chat_menu(
        &self,
        app: &AppContext,
        theme: &crate::theme::Theme,
    ) -> Option<Box<dyn Element>> {
        use super::chat_mentions::MENU_VISIBLE_ROWS;
        use crate::console::mention_popup::MentionKind;
        use crate::terminal::view::actions::TerminalAction;
        use warpui::elements::{ConstrainedBox, DispatchEventResult, EventHandler, Expanded};
        use warpui_core::assets::asset_cache::AssetSource;
        use warpui_core::image_cache::CacheOption;
        use warpui_core::scene::{Border, CornerRadius, DropShadow, Radius};
        let theme = *theme;
        let font = crate::fonts::ui_role(self.mono_family);
        let (trigger, query, rows, selected, at_start) =
            self.menu_editor(app).read(app, |editor, _| {
                editor
                    .chat_mention_menu()
                    .map(|(t, q, rows, sel, start)| (t, q, rows.to_vec(), sel, start))
            })?;
        let searching = self.mention_link_kind;
        // Nothing to show yet, or a mid-sentence `/` that may just be text.
        if rows.is_empty()
            && searching.is_none()
            && (query.is_empty() || (trigger == '/' && !at_start))
        {
            return None;
        }
        // The window of rows on show follows the highlight (unless the wheel
        // moved it since the last key).
        let top = rows.len().saturating_sub(MENU_VISIBLE_ROWS);
        let mut offset = self.chat_menu_offset.get().min(top);
        if !self.chat_menu_scrolled.get() {
            if selected < offset {
                offset = selected;
            } else if selected >= offset + MENU_VISIBLE_ROWS {
                offset = selected + 1 - MENU_VISIBLE_ROWS;
            }
        }
        self.chat_menu_offset.set(offset);

        let dim = |text: String, size: f32| -> Box<dyn Element> {
            Text::new(text, font, crate::theme::text_size(size))
                .with_color(theme.sub_text())
                .finish()
        };
        let medium = warpui::fonts::Properties::default().weight(warpui::fonts::Weight::Medium);
        let mut list = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(1.0);
        if let Some(kind) = searching {
            list = list.with_child(
                Container::new(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(6.0)
                        .with_child(crate::workspace::project_prompt::link_mark(
                            &theme, font, kind, 12.0,
                        ))
                        .with_child(dim(
                            format!(
                                "Searching {}s · type to filter · Esc to close",
                                kind.label()
                            ),
                            11.0,
                        ))
                        .finish(),
                )
                .with_padding_left(8.0)
                .with_padding_top(4.0)
                .with_padding_bottom(4.0)
                .finish(),
            );
        }
        if rows.is_empty() {
            let empty = if searching.is_some() {
                if query.is_empty() {
                    "Loading…"
                } else {
                    "Nothing found"
                }
            } else if trigger == '/' {
                "No matching commands or skills"
            } else {
                "No matching files"
            };
            list = list.with_child(
                Container::new(dim(empty.to_string(), 12.5))
                    .with_uniform_padding(8.0)
                    .finish(),
            );
        }
        let group = |r: &crate::console::mention_popup::MentionEntry| -> &'static str {
            match r.kind {
                MentionKind::Skill => "Skills",
                MentionKind::Command => "Commands",
                MentionKind::Action if r.payload == "attach" => "Add",
                MentionKind::Action | MentionKind::LinkKind => "Link work",
                MentionKind::Link => "Results",
                MentionKind::File | MentionKind::Mcp => "Files",
            }
        };
        let groups: std::collections::HashSet<&str> = rows.iter().map(group).collect();
        for (index, row) in rows.iter().enumerate().skip(offset).take(MENU_VISIBLE_ROWS) {
            if groups.len() > 1
                && searching.is_none()
                && (index == offset || group(&rows[index - 1]) != group(row))
            {
                list = list.with_child(
                    Container::new(dim(group(row).to_string(), 11.0))
                        .with_padding_left(8.0)
                        .with_padding_top(if index == offset { 2.0 } else { 6.0 })
                        .with_padding_bottom(2.0)
                        .finish(),
                );
            }
            let icon: Option<Box<dyn Element>> = match row.kind {
                MentionKind::File if row.is_dir => Some(crate::icons::render_icon(
                    crate::icons::AppIcon::Folder,
                    theme.sub_text(),
                    14.0,
                )),
                MentionKind::File => Some(
                    ConstrainedBox::new(
                        warpui::elements::Image::new(
                            AssetSource::Bundled {
                                path: dragent_editor::FileKind::from_path(&row.path).icon_asset(),
                            },
                            CacheOption::BySize,
                        )
                        .contain()
                        .finish(),
                    )
                    .with_width(14.0)
                    .with_height(14.0)
                    .finish(),
                ),
                MentionKind::Skill => Some(crate::icons::render_icon(
                    crate::icons::AppIcon::Sparkle,
                    theme.sub_text(),
                    13.0,
                )),
                MentionKind::Mcp => Some(crate::icons::render_icon(
                    crate::icons::AppIcon::Plug,
                    theme.sub_text(),
                    13.0,
                )),
                MentionKind::Command => None,
                MentionKind::Action => Some(match row.payload.as_str() {
                    "attach" => crate::icons::render_icon(
                        crate::icons::AppIcon::Asset("icons/paperclip.svg"),
                        theme.sub_text(),
                        13.0,
                    ),
                    "connect" => crate::icons::render_icon(
                        crate::icons::AppIcon::Plug,
                        theme.sub_text(),
                        13.0,
                    ),
                    _ => crate::icons::render_icon(
                        crate::icons::AppIcon::TriangleAlert,
                        theme.ui_yellow(),
                        13.0,
                    ),
                }),
                MentionKind::LinkKind | MentionKind::Link => Some(
                    serde_json::from_str::<crate::workspace::project_links::LinkKind>(&row.payload)
                        .ok()
                        .or_else(|| {
                            serde_json::from_str::<crate::workspace::project_links::PromptLink>(
                                &row.payload,
                            )
                            .ok()
                            .map(|l| l.kind)
                        })
                        .map(|kind| {
                            crate::workspace::project_prompt::link_mark(&theme, font, kind, 13.0)
                        })
                        .unwrap_or_else(|| {
                            crate::icons::render_icon(
                                crate::icons::AppIcon::TaskList,
                                theme.sub_text(),
                                13.0,
                            )
                        }),
                ),
            };
            let (name, hint, detail) = if row.kind == MentionKind::File {
                let trimmed = row.label.trim_end_matches('/');
                let name = trimmed.rsplit('/').next().unwrap_or(trimmed).to_string();
                let folder = trimmed
                    .strip_suffix(name.as_str())
                    .unwrap_or("")
                    .trim_end_matches('/')
                    .to_string();
                (
                    if row.is_dir { format!("{name}/") } else { name },
                    String::new(),
                    folder,
                )
            } else if row.kind == MentionKind::LinkKind {
                (row.label.clone(), "›".to_string(), row.detail.clone())
            } else {
                (
                    row.label.clone(),
                    row.hint.clone(),
                    row.detail.lines().next().unwrap_or_default().to_string(),
                )
            };
            let mut line = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0);
            // Every row keeps the icon's room, so names line up.
            line = line.with_child(
                ConstrainedBox::new(
                    icon.unwrap_or_else(|| warpui::elements::Empty::new().finish()),
                )
                .with_width(14.0)
                .finish(),
            );
            line = line.with_child(
                Text::new(name, font, crate::theme::type_scale::body())
                    .with_color(theme.main_text())
                    .with_style(medium)
                    .finish(),
            );
            if !hint.is_empty() {
                line = line.with_child(dim(hint, 11.5));
            }
            line = line.with_child(Box::new(Expanded::new(
                1.0,
                warpui::elements::Clipped::new(dim(detail, 12.0)).finish(),
            )));
            // Where a skill lives (Project, Personal, Plugin), or that a
            // command shows the agent's own screen in the terminal.
            if (row.kind == MentionKind::Skill && !row.tag.is_empty())
                || row.tag == "Terminal"
                || row.tag == "Recent"
            {
                line = line.with_child(dim(row.tag.clone(), 11.0));
            }
            let mut cell = Container::new(line.finish())
                .with_padding_left(8.0)
                .with_padding_right(8.0)
                .with_padding_top(6.0)
                .with_padding_bottom(6.0)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)));
            if index == selected {
                cell = cell.with_background_color(theme.accent_overlay());
            }
            list = list.with_child(
                EventHandler::new(cell.finish())
                    .on_mouse_in(
                        move |event_ctx, _app, pos| {
                            event_ctx.dispatch_typed_action(TerminalAction::HoverChatMention {
                                index,
                                x: pos.x(),
                                y: pos.y(),
                            });
                            DispatchEventResult::PropagateToParent
                        },
                        None,
                    )
                    .on_left_mouse_down(move |event_ctx, _app, _pos| {
                        event_ctx.dispatch_typed_action(TerminalAction::PickChatMention { index });
                        DispatchEventResult::StopPropagation
                    })
                    .finish(),
            );
        }
        // The menu keeps its clicks and wheel to itself.
        let menu = EventHandler::new(
            Container::new(list.finish())
                .with_background_color(theme.surface_1())
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
                .with_drop_shadow(DropShadow {
                    color: theme.shadow(30),
                    offset: warpui::geometry::vector::vec2f(0.0, 3.0),
                    blur_radius: 12.0,
                    spread_radius: 0.0,
                })
                .with_uniform_padding(4.0)
                .finish(),
        )
        .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
        .on_scroll_wheel(|event_ctx, _app, _pos, delta, _precise, _mods| {
            if delta.y().abs() > 0.5 {
                event_ctx.dispatch_typed_action(TerminalAction::ScrollChatMenu {
                    down: delta.y() < 0.0,
                });
            }
            DispatchEventResult::StopPropagation
        })
        .finish();
        // As wide as the input, whatever the pane's width.
        Some(ConstrainedBox::new(menu).with_min_width(100_000.0).finish())
    }

    /// The effort button beside the mic: a strength meter and the level's
    /// name. It opens a popover listing each level with what it means.
    fn render_effort_selector(
        &self,
        app: &AppContext,
        theme: &crate::theme::Theme,
    ) -> Option<Box<dyn Element>> {
        use crate::terminal::view::actions::TerminalAction;
        use warpui::elements::{
            ChildAnchor, ConstrainedBox, DispatchEventResult, EventHandler, Expanded, Hoverable,
            OffsetPositioning, ParentAnchor, ParentOffsetBounds, Stack,
        };
        use warpui_core::scene::{Border, CornerRadius, DropShadow, Radius};
        let effort = self.chat_effort_picker(app)?;
        if effort.choices.is_empty() {
            return None;
        }
        let theme = *theme;
        let font = crate::fonts::ui_role(self.mono_family);
        let count = effort.choices.len();
        let at = effort.choices.iter().position(|c| c.id == effort.current);
        let open = self.effort_menu_open;
        let medium = warpui::fonts::Properties::default().weight(warpui::fonts::Weight::Medium);

        // The button: meter + name, lit while its popover is open or hovered.
        let label = at
            .map(|i| effort.choices[i].name.clone())
            .unwrap_or_else(|| "Effort".to_string());
        let lit_bars = at.map(|i| effort_bars(i, count)).unwrap_or(0);
        let trigger = Hoverable::new(
            self.block_render_context(app)
                .mouse_state("chat-effort-trigger"),
            move |state| {
                let hot = open || state.is_hovered();
                Container::new(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(7.0)
                        .with_child(effort_meter(lit_bars, theme.accent, theme.surface_3()))
                        .with_child(
                            Text::new(label.clone(), font, crate::theme::type_scale::body())
                                .with_color(if hot {
                                    theme.main_text()
                                } else {
                                    theme.sub_text()
                                })
                                .with_style(medium)
                                .finish(),
                        )
                        .finish(),
                )
                .with_padding_left(10.0)
                .with_padding_right(11.0)
                .with_padding_top(8.0)
                .with_padding_bottom(8.0)
                .with_background_color(if hot {
                    theme.panel_background()
                } else {
                    warpui::color::ColorU::transparent_black()
                })
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(
                    COMPOSER_CONTROL / 2.0,
                )))
                .finish()
            },
        )
        .finish();
        let trigger = EventHandler::new(trigger)
            .on_left_mouse_down(|event_ctx, _, _| {
                event_ctx.dispatch_typed_action(TerminalAction::ToggleEffortMenu);
                DispatchEventResult::StopPropagation
            })
            .finish();
        if !open {
            return Some(trigger);
        }

        // The popover: a title and a line on what effort does, then one row
        // per level (meter, name, what it means, a tick on the current one).
        let mut list = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(2.0);
        list = list.with_child(
            Container::new(
                Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Start)
                    .with_spacing(2.0)
                    .with_child(
                        Text::new(
                            "Thinking effort".to_string(),
                            font,
                            crate::theme::type_scale::body(),
                        )
                        .with_color(theme.main_text())
                        .with_style(
                            warpui::fonts::Properties::default()
                                .weight(warpui::fonts::Weight::Semibold),
                        )
                        .finish(),
                    )
                    .with_child(
                        Text::new(
                            "How hard the agent thinks before it answers.".to_string(),
                            font,
                            crate::theme::type_scale::small(),
                        )
                        .with_color(theme.sub_text())
                        .finish(),
                    )
                    .finish(),
            )
            .with_padding_left(10.0)
            .with_padding_right(10.0)
            .with_padding_top(8.0)
            .with_padding_bottom(8.0)
            .finish(),
        );
        for (index, choice) in effort.choices.iter().enumerate() {
            let current = at == Some(index);
            let (_, about) = super::terminal_panels::effort_words(Some(choice.id.as_str()));
            let about = choice
                .description
                .clone()
                .filter(|d| !d.is_empty())
                .unwrap_or_else(|| about.to_string());
            let name = choice.name.clone();
            let level = choice.id.clone();
            let bars = effort_bars(index, count);
            let row = Hoverable::new(
                self.block_render_context(app)
                    .mouse_state(&format!("chat-effort-{level}")),
                move |state| {
                    let mut text = Flex::column()
                        .with_cross_axis_alignment(CrossAxisAlignment::Start)
                        .with_spacing(1.0)
                        .with_child(
                            Text::new(name.clone(), font, crate::theme::type_scale::body())
                                .with_color(theme.main_text())
                                .with_style(medium)
                                .finish(),
                        );
                    if !about.is_empty() {
                        text = text.with_child(
                            Text::new(about.clone(), font, crate::theme::type_scale::small())
                                .with_color(theme.sub_text())
                                .finish(),
                        );
                    }
                    let mut line = Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(10.0)
                        .with_child(effort_meter(
                            bars,
                            if current {
                                theme.accent
                            } else {
                                theme.sub_text()
                            },
                            theme.surface_3(),
                        ))
                        .with_child(Box::new(Expanded::new(1.0, text.finish())));
                    if current {
                        line = line.with_child(crate::icons::render_icon(
                            crate::icons::AppIcon::Check,
                            theme.accent,
                            13.0,
                        ));
                    }
                    let mut cell = Container::new(line.finish())
                        .with_padding_left(10.0)
                        .with_padding_right(10.0)
                        .with_padding_top(7.0)
                        .with_padding_bottom(7.0)
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)));
                    if current {
                        cell = cell.with_background_color(theme.accent_overlay());
                    } else if state.is_hovered() {
                        cell = cell.with_background_color(theme.panel_background());
                    }
                    cell.finish()
                },
            )
            .finish();
            let level_for_click = choice.id.clone();
            list = list.with_child(
                EventHandler::new(row)
                    .on_left_mouse_down(move |event_ctx, _, _| {
                        event_ctx.dispatch_typed_action(TerminalAction::SetChatEffort {
                            level: level_for_click.clone(),
                        });
                        DispatchEventResult::StopPropagation
                    })
                    .finish(),
            );
        }
        let popover = ConstrainedBox::new(
            Container::new(list.finish())
                .with_background_color(theme.surface_1())
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
                .with_drop_shadow(DropShadow {
                    color: theme.shadow(40),
                    offset: warpui::geometry::vector::vec2f(0.0, 4.0),
                    blur_radius: 16.0,
                    spread_radius: 0.0,
                })
                .with_uniform_padding(5.0)
                .finish(),
        )
        .with_width(300.0)
        .finish();
        let popover = Self::dismissible_popover(popover, TerminalAction::ToggleEffortMenu);
        Some(
            Stack::new()
                .with_child(trigger)
                .with_positioned_overlay_child(
                    popover,
                    OffsetPositioning::offset_from_parent(
                        warpui::geometry::vector::vec2f(0.0, -10.0),
                        ParentOffsetBounds::WindowByPosition,
                        ParentAnchor::TopRight,
                        ChildAnchor::BottomRight,
                    ),
                )
                .finish(),
        )
    }

    /// The first screen of an agent conversation (Dragent's and every other
    /// agent's chat): the agent's icon in a soft disc, a title and a line
    /// under it, and three ways to begin as cards. A card puts its words
    /// in the input to edit and send.
    pub(crate) fn render_agent_welcome(&self, name: &str, app: &AppContext) -> Box<dyn Element> {
        use crate::terminal::view::actions::TerminalAction;
        use warpui::elements::{
            Align, ConstrainedBox, DispatchEventResult, EventHandler, Hoverable, MainAxisAlignment,
            MainAxisSize,
        };
        use warpui_core::assets::asset_cache::AssetSource;
        use warpui_core::image_cache::CacheOption;
        use warpui_core::scene::{Border, CornerRadius, Radius};
        let theme = self.theme;
        let ui = crate::fonts::ui_role(self.mono_family);
        let image: Box<dyn Element> = match self.session_agent_image(theme.is_dark) {
            Some(crate::workspace::AgentImage::Bundled(path)) => {
                warpui::elements::Image::new(AssetSource::Bundled { path }, CacheOption::BySize)
                    .contain()
                    .finish()
            }
            Some(crate::workspace::AgentImage::File(path)) => {
                warpui::elements::Image::new(AssetSource::LocalFile { path }, CacheOption::BySize)
                    .contain()
                    .finish()
            }
            None => warpui::elements::Image::new(
                AssetSource::Bundled {
                    path: "icons/dragent-mark.png",
                },
                CacheOption::BySize,
            )
            .contain()
            .finish(),
        };
        let disc = ConstrainedBox::new(
            Container::new(
                Align::new(
                    ConstrainedBox::new(image)
                        .with_width(28.0)
                        .with_height(28.0)
                        .finish(),
                )
                .finish(),
            )
            .with_background_color(theme.surface_1())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(999.0)))
            .finish(),
        )
        .with_width(56.0)
        .with_height(56.0)
        .finish();

        const STARTS: [(&str, &str, crate::icons::AppIcon); 3] = [
            (
                "Explain this project",
                "How is it organised, and where do things live?",
                crate::icons::AppIcon::FolderOpen,
            ),
            (
                "Find and fix a bug",
                "Look for something broken and repair it",
                crate::icons::AppIcon::Bolt,
            ),
            (
                "Write tests",
                "Cover my recent changes with tests",
                crate::icons::AppIcon::CircleCheck,
            ),
        ];
        let mut cards = warpui::elements::Wrap::row()
            .with_main_axis_alignment(MainAxisAlignment::Center)
            .with_spacing(10.0)
            .with_run_spacing(10.0);
        for (i, (title, about, icon)) in STARTS.into_iter().enumerate() {
            let prompt = match i {
                0 => "Explain how this project is organised and where the main pieces live.",
                1 => "Find a bug in this project and fix it.",
                _ => "Write tests for my recent changes.",
            };
            let card = Hoverable::new(
                self.block_render_context(app)
                    .mouse_state(&format!("welcome-start-{i}")),
                move |state| {
                    let hot = state.is_hovered();
                    ConstrainedBox::new(
                        Container::new(
                            Flex::column()
                                .with_cross_axis_alignment(CrossAxisAlignment::Start)
                                .with_spacing(6.0)
                                .with_child(crate::icons::render_icon(
                                    icon,
                                    if hot { theme.accent } else { theme.sub_text() },
                                    15.0,
                                ))
                                .with_child(
                                    Text::new(
                                        title.to_string(),
                                        ui,
                                        crate::theme::type_scale::body(),
                                    )
                                    .with_color(theme.main_text())
                                    .with_style(
                                        warpui::fonts::Properties::default()
                                            .weight(warpui::fonts::Weight::Medium),
                                    )
                                    .finish(),
                                )
                                .with_child(
                                    Text::new(
                                        about.to_string(),
                                        ui,
                                        crate::theme::type_scale::small(),
                                    )
                                    .with_color(theme.sub_text())
                                    .soft_wrap(true)
                                    .finish(),
                                )
                                .finish(),
                        )
                        .with_uniform_padding(12.0)
                        .with_background_color(if hot {
                            theme.surface_2()
                        } else {
                            theme.surface_1()
                        })
                        .with_border(Border::all(1.0).with_border_color(if hot {
                            theme.accent
                        } else {
                            theme.outline()
                        }))
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
                        .finish(),
                    )
                    .with_width(190.0)
                    .finish()
                },
            )
            .finish();
            cards = cards.with_child(
                EventHandler::new(card)
                    .on_left_mouse_down(move |event_ctx, _, _| {
                        event_ctx.dispatch_typed_action(TerminalAction::UseSuggestion {
                            text: prompt.to_string(),
                        });
                        DispatchEventResult::StopPropagation
                    })
                    .finish(),
            );
        }

        let column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Min)
            .with_spacing(10.0)
            .with_child(disc)
            .with_child(
                Container::new(
                    Text::new(
                        "What should we work on?".to_string(),
                        ui,
                        crate::theme::type_scale::headline(),
                    )
                    .with_color(theme.main_text())
                    .soft_wrap(true)
                    .with_alignment(warpui_core::text_layout::TextAlignment::Center)
                    .with_style(
                        warpui::fonts::Properties::default()
                            .weight(warpui::fonts::Weight::Semibold),
                    )
                    .finish(),
                )
                .with_padding_top(6.0)
                .finish(),
            )
            .with_child(
                Text::new(
                    format!(
                        "{name} works in this workspace. Ask anything, or start with one of these."
                    ),
                    ui,
                    crate::theme::type_scale::body(),
                )
                .with_color(theme.sub_text())
                .soft_wrap(true)
                .with_alignment(warpui_core::text_layout::TextAlignment::Center)
                .finish(),
            )
            .with_child(
                Container::new(cards.finish())
                    .with_padding_top(14.0)
                    .finish(),
            )
            .finish();
        // Align (not a row) so the content learns the pane's real width:
        // the cards wrap onto more lines and the text wraps in a narrow
        // pane instead of running off its edge.
        Container::new(
            Align::new(ConstrainedBox::new(column).with_max_width(640.0).finish())
                .top_center()
                .finish(),
        )
        .with_padding_top(72.0)
        .with_padding_bottom(32.0)
        .with_padding_left(16.0)
        .with_padding_right(16.0)
        .finish()
    }

    /// The composer's mic: plain while idle, a spinner while connecting,
    /// red and ringed while recording. None where voice isn't supported.
    pub(crate) fn composer_mic(&self, theme: &crate::theme::Theme) -> Option<Box<dyn Element>> {
        use crate::terminal::view::actions::TerminalAction;
        if !crate::voice::supported() {
            return None;
        }
        let (glyph, ring) = match self.voice_ui {
            crate::voice::VoiceUiState::Idle => (
                crate::icons::render_icon(
                    crate::icons::AppIcon::Microphone,
                    theme.sub_text(),
                    19.0,
                ),
                None,
            ),
            crate::voice::VoiceUiState::Connecting => (
                crate::icons::render_spinner(self.voice_spin, theme.accent, 17.0),
                Some(theme.accent),
            ),
            crate::voice::VoiceUiState::Recording => (
                crate::icons::render_icon(crate::icons::AppIcon::Microphone, theme.ui_red(), 19.0),
                Some(theme.ui_red()),
            ),
        };
        Some(composer_round_button(
            glyph,
            None,
            ring,
            TerminalAction::ToggleVoiceInput,
        ))
    }

    /// `pill` with the open `@` / `/` menu right on top of it, its full
    /// width (the chat's composer and Dragent's).
    pub(crate) fn with_menu_above(
        &self,
        pill: Box<dyn Element>,
        app: &AppContext,
        theme: &crate::theme::Theme,
    ) -> Box<dyn Element> {
        match self.render_chat_menu(app, theme) {
            Some(menu) => Self::above_full_width(pill, menu),
            None => pill,
        }
    }

    /// `over` placed right on top of `base`, exactly as wide as it.
    pub(crate) fn above_full_width(
        base: Box<dyn Element>,
        over: Box<dyn Element>,
    ) -> Box<dyn Element> {
        use warpui::elements::{
            AnchorPair, OffsetType, ParentOffsetBounds, PositioningAxis, Stack, XAxisAnchor,
            YAxisAnchor,
        };
        let at = warpui::elements::OffsetPositioning::from_axes(
            PositioningAxis::relative_to_parent(
                ParentOffsetBounds::ParentBySize,
                OffsetType::Pixel(0.0),
                AnchorPair::new(XAxisAnchor::Left, XAxisAnchor::Left),
            ),
            PositioningAxis::relative_to_parent(
                ParentOffsetBounds::Unbounded,
                OffsetType::Pixel(-6.0),
                AnchorPair::new(YAxisAnchor::Top, YAxisAnchor::Bottom),
            ),
        );
        Stack::new()
            .with_child(base)
            .with_positioned_child(over, at)
            .finish()
    }

    /// The phone-style pill both composers sit in.
    pub(crate) fn composer_pill(
        theme: &crate::theme::Theme,
        content: Box<dyn Element>,
    ) -> Box<dyn Element> {
        use warpui_core::scene::{Border, CornerRadius, DropShadow, Radius};
        Container::new(content)
            .with_background_color(theme.surface_1())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(26.0)))
            .with_drop_shadow(DropShadow {
                color: theme.shadow(26),
                offset: warpui::geometry::vector::vec2f(0.0, 2.0),
                blur_radius: 6.0,
                spread_radius: 0.0,
            })
            .with_padding_left(7.0)
            .with_padding_right(7.0)
            .with_padding_top(7.0)
            .with_padding_bottom(7.0)
            .finish()
    }

    pub(crate) fn render_chat_composer(&self, app: &AppContext) -> Box<dyn Element> {
        use crate::terminal::view::actions::TerminalAction;
        use warpui::elements::{ChildView, ConstrainedBox, Expanded};
        use warpui_core::scene::{Border, CornerRadius, DropShadow, Radius};
        let theme = self.theme;
        let mono = self.mono_family;

        // What you type: no prompt glyph, padded like the phone's field.
        let editor = ConstrainedBox::new(
            Container::new(ChildView::new(&self.rich_input_editor).finish())
                .with_padding_left(8.0)
                .with_padding_right(8.0)
                .with_padding_top(9.0)
                .with_padding_bottom(9.0)
                .finish(),
        )
        .with_min_height(COMPOSER_CONTROL)
        .finish();

        let mut controls = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0);
        // + opens the `@` menu: attach files, link work, files.
        controls = controls.with_child(composer_round_button(
            crate::icons::render_icon(crate::icons::AppIcon::Plus, theme.sub_text(), 18.0),
            Some(theme.panel_background()),
            None,
            TerminalAction::OpenContextMenu,
        ));
        // The same "CLI | Chat" switch as the CLI view's input: both views in
        // sight, the current one lit.
        let chrome = self.model.read(app, |m, _| {
            m.with_core(|core| {
                crate::terminal::render::sample_ai_chrome(core.active_emulator(), &theme)
            })
        });
        // The switch and pickers share the middle: it takes what the round
        // buttons leave, and cuts off its own end when the pane is narrow,
        // so + and mic / Send always stay inside the box. (Their menus
        // open on their own layer, so the cut never hides a menu.)
        let mut middle = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0);
        middle = middle.with_child(crate::console::ai_toolbar::view_switch_chip(
            self.view_switch(app),
            chrome,
            &theme,
        ));
        if let Some(access) = self.render_access_selector(app, &theme, mono) {
            middle = middle.with_child(access);
        }
        if self.chat_model_picker(app).is_some() {
            middle = middle.with_child(self.render_model_selector(app, &theme, mono));
        }
        controls = controls.with_child(Box::new(Expanded::new(
            1.0,
            warpui::elements::Clipped::new(middle.finish()).finish(),
        )));

        // Effort sits on the right, beside the mic, where it's seen.
        if let Some(effort) = self.render_effort_selector(app, &theme) {
            controls = controls.with_child(effort);
        }
        let busy = self.cli_chat_busy(app);
        let has_text = !self
            .rich_input_editor
            .read(app, |e, _| e.get_text().trim().is_empty())
            || !self.chat_files.is_empty()
            || !self.context_links.is_empty();
        if let Some(mic) = self.composer_mic(&theme) {
            controls = controls.with_child(mic);
        }
        if self.chat_relaunching(app) {
            // Restarting: a spinner where Send sits; nothing is sent yet.
            controls = controls.with_child(composer_round_button(
                crate::icons::render_spinner(self.voice_spin, theme.sub_text(), 17.0),
                Some(theme.panel_background()),
                None,
                TerminalAction::SubmitRichInput,
            ));
        } else if let Some(send) = composer_send(
            busy,
            has_text,
            TerminalAction::SubmitRichInput,
            TerminalAction::StopChatAgent,
            &theme,
        ) {
            controls = controls.with_child(send);
        }

        let pill = Self::composer_pill(
            &theme,
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(2.0)
                .with_child(editor)
                .with_child(controls.finish())
                .finish(),
        );
        // What goes with the message sits in a tab on the box's top edge;
        // the `@` / `/` menu right on top of both, the box's full width.
        let pill = self.with_menu_above(self.with_context_tab(pill, app, &theme), app, &theme);
        // A notice (why a pick didn't apply) sits above the box, as the
        // phone shows its errors.
        let pill: Box<dyn Element> = match self.input_notice.as_deref() {
            Some(notice) => Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.0)
                .with_child(
                    Container::new(
                        Text::new(
                            notice.to_string(),
                            crate::fonts::ui_role(self.mono_family),
                            crate::theme::type_scale::body(),
                        )
                        .with_color(theme.main_text())
                        .finish(),
                    )
                    .with_background_color(theme.surface_1())
                    .with_border(Border::all(1.0).with_border_color(theme.outline()))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(999.0)))
                    .with_padding_left(12.0)
                    .with_padding_right(12.0)
                    .with_padding_top(6.0)
                    .with_padding_bottom(6.0)
                    .finish(),
                )
                .with_child(pill)
                .finish(),
            None => pill,
        };
        // Sits on the conversation's own background, in the same centred
        // lane as the messages.
        let width = self.output_viewport_width_px;
        let (side, _) = chat_lane(width);
        Container::new(pill)
            .with_background_color(theme.pane_surface())
            .with_padding_left(side)
            .with_padding_right(side)
            .with_padding_top(if width >= CHAT_LANE_WIDE { 8.0 } else { 6.0 })
            .with_padding_bottom(8.0)
            .finish()
    }
}

/// A small strength meter: four bars rising left to right, the first
/// `filled` lit. Shows an effort level at a glance.
fn effort_meter(
    filled: usize,
    lit: warpui::color::ColorU,
    unlit: warpui::color::ColorU,
) -> Box<dyn Element> {
    use warpui::elements::{ConstrainedBox, Empty};
    use warpui_core::scene::{CornerRadius, Radius};
    let mut bars = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::End)
        .with_spacing(2.0);
    for (i, height) in [5.0, 8.0, 11.0, 14.0].into_iter().enumerate() {
        bars = bars.with_child(
            Container::new(
                ConstrainedBox::new(Empty::new().finish())
                    .with_width(3.0)
                    .with_height(height)
                    .finish(),
            )
            .with_background_color(if i < filled { lit } else { unlit })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(1.0)))
            .finish(),
        );
    }
    ConstrainedBox::new(bars.finish())
        .with_height(14.0)
        .finish()
}

/// How many of the meter's four bars a level lights: spread evenly over
/// the agent's levels, the lowest one bar, the highest all four.
fn effort_bars(index: usize, count: usize) -> usize {
    if count <= 1 {
        return 4;
    }
    1 + (index * 3 + (count - 1) / 2) / (count - 1)
}

#[cfg(test)]
mod effort_meter_tests {
    #[test]
    fn levels_spread_over_the_four_bars() {
        let five: Vec<usize> = (0..5).map(|i| super::effort_bars(i, 5)).collect();
        assert_eq!(five, [1, 2, 3, 3, 4]);
        let three: Vec<usize> = (0..3).map(|i| super::effort_bars(i, 3)).collect();
        assert_eq!(three, [1, 3, 4]);
        assert_eq!(super::effort_bars(0, 1), 4);
    }
}
