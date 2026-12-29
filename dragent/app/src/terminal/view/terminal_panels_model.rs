use super::terminal_panels::effort_words;
use super::terminal_view::TerminalView;
use crate::terminal::view::actions::TerminalAction;
use crate::theme::Theme;
use warpui::elements::{
    Align, ChildAnchor, ClippedScrollable, ConstrainedBox, Container, CrossAxisAlignment,
    DispatchEventResult, Element, Empty, EventHandler, Expanded, Flex, Hoverable,
    OffsetPositioning, ParentAnchor, ParentElement, ParentOffsetBounds, SavePosition,
    ScrollbarWidth, Stack, Text,
};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::Vector2F;
use warpui::platform::Cursor;
use warpui::{AppContext, ReadModel};

impl TerminalView {
    /// The agent's effort as a slider under the model list: a plain name
    /// and what it means, over a rail with a knob to drag (or a stop to
    /// click). The level is set when the knob is let go.
    fn render_effort_slider(
        &self,
        effort: &dragent_acp::Picker,
        app: &AppContext,
        theme: &Theme,
        mono: FamilyId,
    ) -> Box<dyn Element> {
        let shown = self
            .effort_drag
            .clone()
            .unwrap_or_else(|| effort.current.clone());
        effort_slider(
            effort,
            &shown,
            self.effort_drag.is_some(),
            self.effort_track_id(),
            self.block_render_context(app).mouse_state("effort-slider"),
            theme,
            mono,
        )
    }

    pub(crate) fn render_model_selector(
        &self,
        app: &AppContext,
        theme: &Theme,
        mono: FamilyId,
    ) -> Box<dyn Element> {
        use warpui::SingletonEntity;
        let open = self.model_menu_open;
        let (models, selected_id, selected_effort) = self.model_menu(app);
        let account = crate::settings::AccountStore::handle(app);
        let has_byok = crate::settings::AppSettings::global().has_any_user_credential();
        let acp_picker = self.chat_model_picker(app);

        let display = models
            .iter()
            .find(|(id, _, e)| *id == selected_id && *e == selected_effort)
            .map(|(_, name, _)| name.clone())
            .unwrap_or_else(|| selected_id.clone());
        let display: String = if display.chars().count() > 22 {
            let mut s: String = display.chars().take(21).collect();
            s.push('…');
            s
        } else {
            display
        };

        let theme = *theme;

        // ── Free-model lock ───────────────────────────────────────────────────
        // When the user has no premium-capable funds (paid allowance gone AND
        // credits off/empty) the server forces the free model — so the selector
        // LOCKS: it shows the free model, never opens the picker, and explains
        // why on hover. Enabling/buying credits (or the allowance resetting)
        // unlocks it. The server (account API) is authoritative on the flag.
        let (restricted, credits_offered, is_free_tier, _free_model_name) =
            app.read_model(&account, |store, _| {
                store
                    .data
                    .as_ref()
                    .map(|d| {
                        let free = d
                            .models
                            .iter()
                            .find(|m| m.min_tier == "free")
                            .map(|m| m.name.clone());
                        (
                            // A free-tier account must not be offered a model
                            // picker, even if its balance metadata temporarily
                            // reports premium-capable funds. The server remains
                            // authoritative for billing; this is the matching
                            // UI entitlement gate.
                            d.usage.model_locked_to_free
                                || d.user.tier.eq_ignore_ascii_case("free"),
                            d.usage.deposit_balance_mc > 0 && !d.usage.allow_credit_usage,
                            d.user.tier == "free",
                            free,
                        )
                    })
                    .unwrap_or((false, false, false, None))
            });

        // Dragent's plan limits Dragent's models, not another agent's.
        let locked = restricted && !has_byok && acp_picker.is_none();
        if locked {
            let lock_name = "Auto".to_string();
            let lock_name: String = if lock_name.chars().count() > 22 {
                let mut s: String = lock_name.chars().take(21).collect();
                s.push('…');
                s
            } else {
                lock_name
            };
            // Tailor the reason: credits held-but-off is the one-toggle fix; a
            // free-tier user never had a paid allowance to "use up"; a paid user
            // here has exhausted theirs.
            let tooltip = if credits_offered {
                "This model is locked. Turn on \u{201C}Use my credits\u{201D} in Settings to use other models."
            } else if is_free_tier {
                "The free plan is limited to this model. Buy credits or upgrade to use other models."
            } else {
                "You've used up your monthly allowance \u{2014} limited to the free model until it resets. Buy credits to keep using other models."
            };
            let ms = self
                .block_render_context(app)
                .mouse_state("model-menu-locked");
            let hovered = ms.lock().unwrap().is_hovered();
            let lock_trigger = Hoverable::new(ms, move |_state| {
                Container::new(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(5.0)
                        .with_child(
                            Text::new(
                                lock_name.clone(),
                                crate::fonts::ui_role(mono),
                                crate::theme::type_scale::small(),
                            )
                            .with_color(theme.sub_text())
                            .finish(),
                        )
                        .with_child(crate::icons::render_icon(
                            crate::icons::AppIcon::Info,
                            theme.sub_text(),
                            11.0,
                        ))
                        .finish(),
                )
                .with_padding_left(4.0)
                .with_padding_right(4.0)
                .with_padding_top(3.0)
                .with_padding_bottom(3.0)
                .finish()
            })
            .with_cursor(Cursor::Arrow)
            .finish();
            // No click handler → the picker never opens; hover shows the reason.
            return self.with_chip_tooltip(lock_trigger, hovered, tooltip);
        }

        // Plain-text trigger (no border/background) — the Antigravity/Cursor
        // look: just the model name and a chevron that brightens on hover.
        let trigger_ms = self
            .block_render_context(app)
            .mouse_state("model-menu-trigger");
        let display_t = display.clone();
        let trigger = EventHandler::new(
            Hoverable::new(trigger_ms, move |state| {
                let bright = open || state.is_hovered();
                let color = if bright {
                    theme.main_text()
                } else {
                    theme.sub_text()
                };
                Container::new(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(5.0)
                        .with_child(
                            Text::new(
                                display_t.clone(),
                                crate::fonts::ui_role(mono),
                                crate::theme::type_scale::small(),
                            )
                            .with_color(color)
                            .finish(),
                        )
                        .with_child(crate::icons::render_icon(
                            if open {
                                crate::icons::AppIcon::ChevronDown
                            } else {
                                crate::icons::AppIcon::ChevronUp
                            },
                            color,
                            11.0,
                        ))
                        .finish(),
                )
                .with_padding_left(4.0)
                .with_padding_right(4.0)
                .with_padding_top(3.0)
                .with_padding_bottom(3.0)
                .finish()
            })
            .with_cursor(Cursor::PointingHand)
            .finish(),
        )
        .on_left_mouse_down(|event_ctx, _app, _pos| {
            event_ctx.dispatch_typed_action(TerminalAction::ToggleModelMenu);
            DispatchEventResult::StopPropagation
        })
        .finish();

        if !open {
            return trigger;
        }

        // The panel ALWAYS opens. Signed-out / not-yet-fetched sessions show the
        // current model plus a hint instead of silently doing nothing.
        let signed_out_fallback = models.len() == 1 && acp_picker.is_none();
        let mut models = models;
        if signed_out_fallback {
            models.push((selected_id.clone(), display.clone(), selected_effort));
        }

        // Filter before rendering. Matching id as well as name lets a user
        // find "claude-opus-4-8" by typing the version even when the display
        // name doesn't contain it.
        let query = self.model_search.trim().to_lowercase();
        let filtered: Vec<(String, String, crate::settings::AgentEffort)> = if query.is_empty() {
            models.clone()
        } else {
            models
                .iter()
                .filter(|(id, name, _)| {
                    name.to_lowercase().contains(&query) || id.to_lowercase().contains(&query)
                })
                .cloned()
                .collect()
        };

        // Search box doubles as the header — it replaces the old static
        // "Model" label rather than adding a row, so the popover keeps its
        // height.
        let header = Container::new(crate::shared_input::shared_input(
            &theme,
            &self.model_search_editor,
            crate::shared_input::SharedInputOpts {
                ..Default::default()
            },
        ))
        .with_padding_left(6.0)
        .with_padding_right(6.0)
        .with_padding_top(4.0)
        .with_padding_bottom(6.0)
        .finish();

        let mut list = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(2.0);
        if filtered.is_empty() {
            list = list.with_child(
                Container::new(
                    Text::new(
                        crate::i18n::translate_fmt(
                            crate::terminal::ids::PANEL_NO_MODEL_MATCH_ONE,
                            "No model matches \"{query}\"",
                            &[("query", self.model_search.trim())],
                        ),
                        crate::fonts::ui_role(mono),
                        crate::theme::type_scale::small(),
                    )
                    .with_color(theme.disabled_text())
                    .finish(),
                )
                .with_uniform_padding(10.0)
                .finish(),
            );
        }
        // No cap. This used to `.take(12)`, which silently hid every model
        // past the twelfth with nothing on screen to say so — the list is
        // scrollable now, so the full set is reachable.
        for (id, name, row_effort) in filtered.iter() {
            // Both must match: the same model appears once per effort level.
            let selected = *id == selected_id
                && (*id == crate::settings::AUTO_MODEL_ID || *row_effort == selected_effort);
            let ms = self
                .block_render_context(app)
                .mouse_state(&format!("model-row-{id}-{}", row_effort.label()));
            let name_c = name.clone();
            let id_click = id.clone();
            let effort_click = if id == crate::settings::AUTO_MODEL_ID {
                crate::settings::AgentEffort::default()
            } else {
                *row_effort
            };
            let row = EventHandler::new(
                Hoverable::new(ms, move |state| {
                    let hovered = state.is_hovered();
                    let bg = if selected {
                        warpui::color::ColorU::new(
                            theme.accent.r,
                            theme.accent.g,
                            theme.accent.b,
                            30,
                        )
                    } else if hovered {
                        theme.surface_3()
                    } else {
                        theme.surface_2()
                    };
                    let check: Box<dyn Element> = if selected {
                        crate::icons::render_icon(crate::icons::AppIcon::Check, theme.accent, 12.0)
                    } else {
                        warpui::elements::ConstrainedBox::new(
                            warpui::elements::Empty::new().finish(),
                        )
                        .with_width(12.0)
                        .with_height(12.0)
                        .finish()
                    };
                    Container::new(
                        Flex::row()
                            .with_cross_axis_alignment(CrossAxisAlignment::Center)
                            .with_spacing(8.0)
                            .with_child(check)
                            .with_child(
                                Text::new(
                                    name_c.clone(),
                                    crate::fonts::ui_role(mono),
                                    crate::theme::type_scale::body(),
                                )
                                .with_color(if selected {
                                    theme.accent
                                } else {
                                    theme.main_text()
                                })
                                .finish(),
                            )
                            .finish(),
                    )
                    .with_padding_left(10.0)
                    .with_padding_right(10.0)
                    .with_padding_top(6.0)
                    .with_padding_bottom(6.0)
                    .with_background_color(bg)
                    .with_corner_radius(warpui_core::scene::CornerRadius::with_all(
                        warpui_core::scene::Radius::Pixels(5.0),
                    ))
                    .finish()
                })
                .with_cursor(Cursor::PointingHand)
                .finish(),
            )
            .on_left_mouse_down(move |event_ctx, _app, _pos| {
                event_ctx.dispatch_typed_action(TerminalAction::SetAgentModel {
                    model_id: id_click.clone(),
                    effort: effort_click,
                });
                DispatchEventResult::StopPropagation
            })
            .finish();
            list = list.with_child(row);
        }

        if signed_out_fallback {
            list = list.with_child(
                Container::new(
                    Text::new(
                        crate::i18n::translate(
                            crate::terminal::ids::PANEL_SIGN_IN_MODELS,
                            "Sign in to load more models",
                        ).to_string(),
                        crate::fonts::ui_role(mono),
                        crate::theme::type_scale::caption(),
                    )
                    .with_color(theme.disabled_text())
                    .finish(),
                )
                .with_padding_left(10.0)
                .with_padding_right(10.0)
                .with_padding_top(5.0)
                .with_padding_bottom(4.0)
                .finish(),
            );
        }

        // Cap the LIST, not the popover: the height stays what twelve rows
        // used to occupy, and anything beyond scrolls.
        let scrolling_list = ConstrainedBox::new(
            ClippedScrollable::vertical(
                self.model_scroll.clone(),
                list.finish(),
                ScrollbarWidth::Auto,
                theme.outline().into(),
                theme.sub_text().into(),
                theme.surface_1().into(),
            )
            .with_overlayed_scrollbar()
            .finish(),
        )
        .with_max_height(340.0)
        .finish();

        let mut body = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(header)
            .with_child(scrolling_list);
        // The chat has its own effort button beside the mic.
        if !self.showing_cli_chat(app) {
            if let Some(effort) = self.chat_effort_picker(app) {
                body = body.with_child(self.render_effort_slider(&effort, app, &theme, mono));
            }
        }
        let body = body.finish();

        let popover = ConstrainedBox::new(
            Container::new(body)
                .with_padding_left(4.0)
                .with_padding_right(4.0)
                .with_padding_top(4.0)
                .with_padding_bottom(4.0)
                .with_background_color(theme.surface_1())
                .with_border(
                    warpui_core::scene::Border::all(1.0).with_border_color(theme.outline()),
                )
                .with_corner_radius(warpui_core::scene::CornerRadius::with_all(
                    warpui_core::scene::Radius::Pixels(8.0),
                ))
                .finish(),
        )
        .with_width(260.0)
        .finish();
        // A click anywhere outside closes it (in the chat, the terminal, or
        // another pane), not only a pick or the trigger.
        let popover = Self::dismissible_popover(popover, TerminalAction::ToggleModelMenu);

        Stack::new()
            .with_child(trigger)
            .with_positioned_overlay_child(
                popover,
                OffsetPositioning::offset_from_parent(
                    Vector2F::new(0.0, -6.0),
                    ParentOffsetBounds::WindowByPosition,
                    ParentAnchor::TopLeft,
                    ChildAnchor::BottomLeft,
                ),
            )
            .finish()
    }
}

/// The effort slider itself (see [`TerminalView::render_effort_slider`]).
pub(crate) fn effort_slider(
    effort: &dragent_acp::Picker,
    shown: &str,
    dragging: bool,
    track_id: String,
    mouse: warpui_core::elements::MouseStateHandle,
    theme: &Theme,
    mono: FamilyId,
) -> Box<dyn Element> {
    use warpui::elements::{Align, ConstrainedBox, Empty, Expanded, SavePosition, Stack};
    use warpui_core::scene::{CornerRadius, Radius};
    let _ = mono;
    let theme = *theme;
    let ui = mono;
    let at = effort.choices.iter().position(|c| c.id == shown);
    let (name, about) = effort_words(at.map(|_| shown));
    const ROW: f32 = 22.0;
    const RAIL: f32 = 5.0;
    let knob = if dragging { 16.0 } else { 14.0 };
    let last = effort.choices.len().saturating_sub(1);
    let filled_color = theme.accent;
    let empty_color = theme.surface_3();
    let rail =
        |color: warpui::color::ColorU, round_left: bool, round_right: bool| -> Box<dyn Element> {
            let mut corners =
                CornerRadius::with_left(Radius::Pixels(if round_left { RAIL / 2.0 } else { 0.0 }));
            corners.merge(CornerRadius::with_right(Radius::Pixels(if round_right {
                RAIL / 2.0
            } else {
                0.0
            })));
            Expanded::new(
                1.0,
                Align::new(
                    Container::new(
                        ConstrainedBox::new(Empty::new().finish())
                            .with_height(RAIL)
                            .finish(),
                    )
                    .with_background_color(color)
                    .with_corner_radius(corners)
                    .finish(),
                )
                .finish(),
            )
            .finish()
        };
    let mut stops = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center);
    for index in 0..=last {
        let before = at.is_some_and(|at| index <= at);
        let after = at.is_some_and(|at| index < at);
        // The rail runs from the first stop's middle to the last's.
        let left: Box<dyn Element> = if index == 0 {
            Expanded::new(1.0, Empty::new().finish()).finish()
        } else {
            rail(
                if before { filled_color } else { empty_color },
                false,
                false,
            )
        };
        let right: Box<dyn Element> = if index == last {
            Expanded::new(1.0, Empty::new().finish()).finish()
        } else {
            rail(if after { filled_color } else { empty_color }, false, false)
        };
        let halves = ConstrainedBox::new(Flex::row().with_child(left).with_child(right).finish())
            .with_height(ROW)
            .finish();
        let mark: Box<dyn Element> = if at == Some(index) {
            Container::new(
                ConstrainedBox::new(Empty::new().finish())
                    .with_width(knob)
                    .with_height(knob)
                    .finish(),
            )
            .with_background_color(theme.control_knob())
            .with_border(warpui_core::scene::Border::all(2.5).with_border_color(filled_color))
            .with_corner_radius(CornerRadius::with_all(Radius::Percentage(50.0)))
            .finish()
        } else {
            let tick = if before {
                theme.accent_text()
            } else {
                theme.disabled_text()
            };
            Container::new(
                ConstrainedBox::new(Empty::new().finish())
                    .with_width(3.0)
                    .with_height(3.0)
                    .finish(),
            )
            .with_background_color(tick)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(1.5)))
            .finish()
        };
        stops = stops.with_child(
            Expanded::new(
                1.0,
                Stack::new()
                    .with_child(halves)
                    .with_child(
                        ConstrainedBox::new(Align::new(mark).finish())
                            .with_height(ROW)
                            .finish(),
                    )
                    .finish(),
            )
            .finish(),
        );
    }
    let track = SavePosition::new(stops.finish(), &track_id).finish();

    let small = |text: &str, color| {
        Text::new(text.to_string(), ui, crate::theme::type_scale::caption())
            .with_color(color)
            .finish()
    };
    let heading = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_size(warpui::elements::MainAxisSize::Max)
        .with_spacing(6.0)
        .with_child(crate::icons::render_icon(
            crate::icons::AppIcon::Sparkle,
            theme.sub_text(),
            11.0,
        ))
        .with_child(
            Expanded::new(
                1.0,
                Text::new(
                    "Thinking".to_string(),
                    ui,
                    crate::theme::type_scale::small(),
                )
                .with_color(theme.sub_text())
                .finish(),
            )
            .finish(),
        )
        .with_child(
            Text::new(name, ui, crate::theme::type_scale::body())
                .with_color(if at.is_some() {
                    theme.main_text()
                } else {
                    theme.sub_text()
                })
                .with_style(
                    warpui::fonts::Properties::default().weight(warpui::fonts::Weight::Semibold),
                )
                .finish(),
        )
        .finish();
    let ends = Flex::row()
        .with_main_axis_size(warpui::elements::MainAxisSize::Max)
        .with_child(small(&crate::i18n::translate("workspace.terminal_panels.faster", "Faster"), theme.disabled_text()))
        .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
        .with_child(small(&crate::i18n::translate("workspace.terminal_panels.smarter", "Smarter"), theme.disabled_text()))
        .finish();
    let section = Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(6.0)
            .with_child(heading)
            .with_child(Container::new(track).with_padding_top(2.0).finish())
            .with_child(ends)
            .with_child(
                Text::new(about.to_string(), ui, crate::theme::type_scale::caption())
                    .with_color(theme.sub_text())
                    .finish(),
            )
            .finish(),
    )
    .with_border(warpui_core::scene::Border::top(1.0).with_border_color(theme.outline()))
    .with_padding_left(10.0)
    .with_padding_right(10.0)
    .with_padding_top(10.0)
    .with_padding_bottom(8.0)
    .with_margin_top(4.0)
    .finish();
    use crate::terminal::view::actions::EffortPointerPhase;
    let pointer = |phase: EffortPointerPhase| {
        move |event_ctx: &mut warpui::EventContext,
              _: &AppContext,
              position: warpui::geometry::vector::Vector2F| {
            event_ctx.dispatch_typed_action(TerminalAction::EffortPointer {
                x: position.x(),
                phase,
            });
            DispatchEventResult::StopPropagation
        }
    };
    let section = EventHandler::new(section)
        .on_left_mouse_down(pointer(EffortPointerPhase::Press))
        .on_mouse_dragged(pointer(EffortPointerPhase::Drag))
        .on_left_mouse_up(pointer(EffortPointerPhase::Release))
        .finish();
    Hoverable::new(mouse, move |_| section)
        .with_cursor(Cursor::PointingHand)
        .finish()
}

/// The slider at each kind of level, in a menu's width, for the previews.
pub(crate) fn effort_slider_preview(font: FamilyId, theme: &Theme) -> Box<dyn Element> {
    let choices = ["low", "medium", "high", "xhigh", "max"]
        .into_iter()
        .map(|id| dragent_acp::Choice {
            id: id.into(),
            name: id.into(),
            description: None,
        })
        .collect::<Vec<_>>();
    let picker = dragent_acp::Picker {
        current: String::new(),
        choices,
        via: dragent_acp::SetVia::Model,
    };
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(14.0);
    for (shown, dragging) in [
        ("", false),
        ("medium", false),
        ("high", true),
        ("max", false),
    ] {
        column = column.with_child(
            Container::new(effort_slider(
                &picker,
                shown,
                dragging,
                format!("preview-{shown}"),
                Default::default(),
                theme,
                font,
            ))
            .with_background_color(theme.surface_1())
            .with_border(warpui_core::scene::Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(warpui_core::scene::CornerRadius::with_all(
                warpui_core::scene::Radius::Pixels(8.0),
            ))
            .with_padding_left(4.0)
            .with_padding_right(4.0)
            .with_padding_bottom(4.0)
            .finish(),
        );
    }
    Container::new(
        warpui::elements::ConstrainedBox::new(column.finish())
            .with_width(260.0)
            .finish(),
    )
    .with_background_color(theme.solid_background())
    .with_uniform_padding(16.0)
    .finish()
}
