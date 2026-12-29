use super::terminal_cli_chat::{agent_display_name, CHAT_WINDOW};
use super::terminal_view::TerminalView;
use crate::chat::{layout, steps, view as chat_view};
use dragent_host::agent_transcript::Row;
use std::collections::HashSet;
use warpui::elements::{
    ClippedScrollable, Container, CrossAxisAlignment, Element, Flex, ParentElement, ScrollbarWidth,
    SelectableArea, Text,
};
use warpui::AppContext;

impl TerminalView {
    /// The conversation, in place of the terminal picture.
    pub(crate) fn render_cli_chat(&self, app: &AppContext) -> Box<dyn Element> {
        // Follow the newest line unless the person scrolled up to read.
        let offset = self.agent_transcript_scroll.scroll_start().as_f32();
        let (follow, last) = super::terminal_agent_transcript::follow_transition(
            offset,
            self.agent_transcript_last_scroll.get(),
            self.agent_transcript_scroll.max_scroll().as_f32(),
            self.agent_transcript_follow.get(),
        );
        self.agent_transcript_follow.set(follow);
        self.agent_transcript_last_scroll.set(last);
        let theme = self.theme;
        let ui = crate::fonts::ui_role(self.mono_family);
        let mut context = self.block_render_context(app);
        let (lane_side, lane_width) = chat_lane(self.output_viewport_width_px);
        context.content_width_px = lane_width.max(80.0);
        let empty_open = HashSet::new();
        let view = chat_view::ChatView {
            ctx: &context,
            theme,
            ui,
            mono: self.mono_family,
            now_ms: chrono::Utc::now().timestamp_millis(),
            open: if self.chat_open.is_empty() {
                &empty_open
            } else {
                &self.chat_open
            },
            you_extras: None,
        };
        let body: Box<dyn Element> = if let Some(acp) = &self.acp_chat {
            match self.acp_note() {
                Some(text) => note(&text, &view),
                None => {
                    let (rows, hidden) = recent_rows(&acp.conversation.rows, self.chat_window);
                    let entries = steps::entries_from_rows(rows, acp.working);
                    let lines = layout::layout(&entries, acp.working, acp.permission.is_some());
                    let conversation = with_earlier(
                        hidden,
                        chat_view::render(&lines, &view, &|_: &()| {
                            warpui::elements::Empty::new().finish()
                        }),
                        &view,
                    );
                    match self.render_acp_permission(app) {
                        Some(card) => Flex::column()
                            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                            .with_child(conversation)
                            .with_child(Container::new(card).with_padding_top(10.0).finish())
                            .finish(),
                        None => conversation,
                    }
                }
            }
        } else {
            match &self.cli_chat {
                None => note(crate::i18n::translate_static("terminal.cli.reading-conversation", "Reading the conversation…"), &view),
                Some(chat) if chat.unreadable => note(
                    crate::i18n::translate_static(
                        "terminal.cli.unreadable",
                        "This agent's conversation can't be shown as a chat. Switch back to CLI below.",
                    ),
                    &view,
                ),
                Some(chat) if chat.rows.is_empty() && self.cli_chat_sent.is_none() => {
                    let name = self
                        .cli_chat_provider(app)
                        .map(|p| agent_display_name(&p).to_string())
                        .unwrap_or_else(|| crate::i18n::translate("terminal.cli.the-agent", "The agent"));
                    self.render_agent_welcome(&name, app)
                }
                Some(chat) => {
                    let (rows, hidden) = recent_rows(&chat.rows, self.chat_window);
                    let mut entries = steps::entries_from_rows(rows, chat.working);
                    if let Some(sent) = &self.cli_chat_sent {
                        entries.push(layout::Entry::You {
                            id: "chat-sending".into(),
                            text: sent.text.clone(),
                            at: Some(
                                chrono::Utc::now().timestamp_millis()
                                    - sent.at.elapsed().as_millis() as i64,
                            ),
                            note: Some(layout::YouNote::Sending),
                        });
                    }
                    let lines = layout::layout(&entries, chat.working, chat.waiting);
                    let conversation = with_earlier(
                        hidden,
                        chat_view::render(&lines, &view, &|_: &()| {
                            warpui::elements::Empty::new().finish()
                        }),
                        &view,
                    );
                    // What the agent waits on closes the conversation, where it
                    // asked: the same card Dragent's own questions use.
                    match self.render_chat_prompt(app) {
                        Some(card) => Flex::column()
                            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                            .with_spacing(12.0)
                            .with_child(conversation)
                            .with_child(card)
                            .finish(),
                        None => conversation,
                    }
                }
            }
        };
        let document = Container::new(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(body)
                .finish(),
        )
        .with_padding_left(lane_side)
        .with_padding_right(lane_side)
        .with_padding_top(if self.output_viewport_width_px >= CHAT_LANE_WIDE {
            8.0
        } else {
            4.0
        })
        .with_padding_bottom(16.0)
        .finish();
        let selected = self.block_selected_text.clone();
        let pane_view_id = self.pane_view_id;
        let selectable = SelectableArea::new(
            self.block_selectable_handle.clone(),
            move |args: warpui::elements::SelectionUpdateArgs,
                  event_ctx: &mut warpui::EventContext,
                  _: &AppContext| {
                // Highlight to copy, like the terminal output.
                if let Some(text) = args.selection.clone().filter(|t| !t.is_empty()) {
                    event_ctx.dispatch_typed_action_for(
                        pane_view_id,
                        crate::terminal::view::actions::TerminalAction::CopyHighlighted { text },
                    );
                }
                *selected.write() = args.selection;
            },
            document,
        )
        .finish();
        if self.agent_transcript_follow.get() {
            self.agent_transcript_scroll
                .scroll_to(warpui_core::units::Pixels::new(f32::MAX));
        }
        // Scrolled up to read: a "Latest" button brings the newest line back.
        let away = !self.agent_transcript_follow.get()
            && self.agent_transcript_scroll.max_scroll().as_f32() > 0.0;
        let scroller = Container::new(
            ClippedScrollable::vertical(
                self.agent_transcript_scroll.clone(),
                selectable,
                ScrollbarWidth::Auto,
                theme.disabled_text().into(),
                theme.sub_text().into(),
                theme.pane_surface().into(),
            )
            .with_overlayed_scrollbar()
            .finish(),
        )
        .with_background_color(theme.pane_surface())
        .finish();
        if !away {
            return scroller;
        }
        use warpui::elements::{
            ChildAnchor, OffsetPositioning, ParentAnchor, ParentOffsetBounds, Stack,
        };
        Box::new(Stack::new().with_child(scroller).with_positioned_child(
            latest_button(&theme, ui),
            OffsetPositioning::offset_from_parent(
                warpui::geometry::vector::vec2f(0.0, -16.0),
                ParentOffsetBounds::ParentBySize,
                ParentAnchor::BottomMiddle,
                ChildAnchor::BottomMiddle,
            ),
        ))
    }
}

/// The widest the conversation and its input get; wider panes centre them.
const CHAT_LANE_MAX: f32 = 736.0;
/// From this pane width the lane keeps a roomier side margin.
pub(super) const CHAT_LANE_WIDE: f32 = 640.0;

/// The chat lane in a pane `width` wide: the margin each side and the
/// width left between. Narrow panes keep 12 a side, wide ones 48, and the
/// lane never grows past [`CHAT_LANE_MAX`] — what's left over is shared
/// equally so the lane stays centred.
pub(crate) fn chat_lane(width: f32) -> (f32, f32) {
    let inset = if width >= CHAT_LANE_WIDE { 48.0 } else { 12.0 };
    let lane = (width - 2.0 * inset).clamp(0.0, CHAT_LANE_MAX);
    let side = ((width - lane) / 2.0).max(inset);
    (side, lane)
}

/// The floating "↓ Latest" pill over a chat scrolled away from its end.
fn latest_button(theme: &crate::theme::Theme, ui: warpui::fonts::FamilyId) -> Box<dyn Element> {
    use crate::terminal::view::actions::TerminalAction;
    use warpui::elements::{DispatchEventResult, EventHandler};
    use warpui_core::scene::{Border, CornerRadius, DropShadow, Radius};
    // A little see-through, so it floats over the conversation without
    // hiding it, with a light ring and a soft shadow so it stands out on
    // every theme.
    let tint = |color: warpui::color::ColorU, alpha: u8| {
        warpui::color::ColorU::new(color.r, color.g, color.b, alpha)
    };
    let pill = Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(crate::icons::render_icon(
                crate::icons::AppIcon::ChevronDown,
                theme.main_text(),
                13.0,
            ))
            .with_child(
                Text::new(crate::i18n::translate_static(crate::terminal::ids::CLI_LATEST, "Latest"), ui, crate::theme::type_scale::body())
                    .with_color(theme.main_text())
                    .finish(),
            )
            .finish(),
    )
    .with_background_color(tint(theme.surface_3(), 225))
    .with_border(Border::all(1.0).with_border_color(tint(theme.main_text(), 46)))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(999.0)))
    .with_drop_shadow(DropShadow {
        color: theme.shadow(90),
        offset: warpui::geometry::vector::vec2f(0.0, 2.0),
        blur_radius: 10.0,
        spread_radius: 0.0,
    })
    .with_padding_left(12.0)
    .with_padding_right(14.0)
    .with_padding_top(6.0)
    .with_padding_bottom(6.0)
    .finish();
    EventHandler::new(pill)
        .on_left_mouse_down(|event_ctx, _, _| {
            event_ctx.dispatch_typed_action(TerminalAction::JumpToLatestChat);
            DispatchEventResult::StopPropagation
        })
        .finish()
}

/// The last `window` rows (moved back to where a turn starts, so a turn is
/// never cut in half) and how many earlier rows are left out.
pub(crate) fn recent_rows(rows: &[Row], window: usize) -> (&[Row], usize) {
    if rows.len() <= window {
        return (rows, 0);
    }
    let mut start = rows.len() - window;
    // Back to your message that opens this turn, within one more window.
    let floor = start.saturating_sub(window);
    while start > floor && rows[start].role != "user" {
        start -= 1;
    }
    if rows[start].role != "user" {
        start = rows.len() - window;
    }
    (&rows[start..], start)
}

/// The conversation with a "Show earlier messages" row above it when rows
/// were left out.
fn with_earlier(
    hidden: usize,
    conversation: Box<dyn Element>,
    view: &chat_view::ChatView<'_>,
) -> Box<dyn Element> {
    use crate::terminal::view::actions::TerminalAction;
    use warpui::elements::{DispatchEventResult, EventHandler};
    if hidden == 0 {
        return conversation;
    }
    let shown = hidden.min(CHAT_WINDOW);
    let label = crate::i18n::translate_fmt(
        if shown == 1 {
            "terminal.cli.show-earlier-one"
        } else {
            "terminal.cli.show-earlier-other"
        },
        if shown == 1 {
            "Show {count} earlier message"
        } else {
            "Show {count} earlier messages"
        },
        &[("count", &shown.to_string())],
    );
    let link = EventHandler::new(
        Container::new(
            Text::new(label, view.ui, crate::theme::type_scale::body())
                .with_color(view.theme.accent)
                .finish(),
        )
        .with_padding_top(4.0)
        .with_padding_bottom(12.0)
        .finish(),
    )
    .on_left_mouse_down(|event_ctx, _, _| {
        event_ctx.dispatch_typed_action(TerminalAction::ShowEarlierChat);
        DispatchEventResult::StopPropagation
    })
    .finish();
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_child(link)
        .with_child(conversation)
        .finish()
}

fn note(words: &str, view: &chat_view::ChatView<'_>) -> Box<dyn Element> {
    Container::new(
        Text::new(words.to_string(), view.ui, crate::theme::type_scale::body())
            .with_color(view.theme.sub_text())
            .finish(),
    )
    .with_padding_top(24.0)
    .finish()
}

#[cfg(test)]
mod window_tests {
    use super::*;

    fn rows(roles: &[&'static str]) -> Vec<Row> {
        roles
            .iter()
            .enumerate()
            .map(|(i, r)| Row::new(i.to_string(), r, String::new()))
            .collect()
    }

    #[test]
    fn a_short_conversation_is_drawn_whole() {
        let all = rows(&["user", "assistant"]);
        assert_eq!(recent_rows(&all, 200), (&all[..], 0));
    }

    #[test]
    fn a_long_one_starts_where_a_turn_starts() {
        // 10 turns of 30 rows: you, then 29 steps and replies.
        let mut roles = Vec::new();
        for _ in 0..10 {
            roles.push("user");
            roles.extend(std::iter::repeat_n("tool", 29));
        }
        let all = rows(&roles);
        let (shown, hidden) = recent_rows(&all, 100);
        assert_eq!(shown[0].role, "user", "never half a turn");
        assert_eq!(hidden + shown.len(), all.len());
        assert!(shown.len() >= 100 && shown.len() < 130);
    }
}

#[cfg(test)]
mod chat_lane_tests {
    use super::chat_lane;

    #[test]
    fn the_lane_keeps_its_margins_and_centres_when_wide() {
        assert_eq!(chat_lane(500.0), (12.0, 476.0));
        assert_eq!(chat_lane(700.0), (48.0, 604.0));
        assert_eq!(chat_lane(1200.0), (232.0, 736.0));
    }
}
