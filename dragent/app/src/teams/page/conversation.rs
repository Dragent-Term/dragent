/// The lead's question or request to the person, while they haven't
/// answered it. A note or a finding isn't one: nothing waits on a reply.
use super::*;

pub(super) fn open_question<'a>(view: &'a TeamsView, team: &Team) -> Option<&'a Message> {
    view.answering()
        .filter(|message| matches!(message.kind, MessageKind::Question | MessageKind::NeedsUser))
        .filter(|message| unanswered(team, message))
}

/// A message for the person that nothing they sent has followed yet.
pub(super) fn unanswered(team: &Team, message: &Message) -> bool {
    !team
        .messages
        .iter()
        .any(|later| later.id > message.id && later.from == Party::User)
}

pub(super) fn question_card(
    view: &TeamsView,
    theme: &Theme,
    question: &Message,
    reply: bool,
) -> Box<dyn Element> {
    let ui = view.ui_font;
    let asks = matches!(
        question.kind,
        MessageKind::NeedsUser | MessageKind::Question
    );
    // A question waits on the person: the orange every agent waiting on
    // them shows. Anything else is news, in the accent.
    let accent = if asks {
        crate::workspace::worktree_status::needs_input_color(theme)
    } else {
        theme.accent
    };
    let heading = if asks {
        crate::i18n::translate_fmt("teams.question.asks-you", "{who} asks you", &[("who", &party_label(&question.from))])
    } else {
        crate::i18n::translate_fmt("teams.question.from", "From {who}", &[("who", &party_label(&question.from))])
    };
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(10.0)
        .with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(7.0)
                .with_child(render_icon(AppIcon::MessageSquare, accent, 13.0))
                .with_child(medium(ui, &heading, 12.5, accent))
                .with_child(separator(view, theme))
                .with_child(label(ui, &ago(question.at_ms), 11.5, theme.sub_text()))
                .finish(),
        )
        .with_child(card_message(view, theme, question.body.trim()));
    // One click answers: the first is the suggested one.
    if asks && !question.choices.is_empty() {
        let mut row = warpui::elements::Wrap::row()
            .with_spacing(8.0)
            .with_run_spacing(8.0);
        for (index, choice) in question.choices.iter().enumerate() {
            row = row.with_child(choice_button(
                view,
                theme,
                accent,
                question.id,
                choice,
                index == 0,
            ));
        }
        column = column.with_child(row.finish());
    }
    if reply && asks {
        column = column.with_child(card_reply(view, theme, accent));
    }
    Container::new(column.finish())
        .with_background_color(tint(accent, 18))
        .with_border(Border::all(1.0).with_border_color(tint(accent, 110)))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
        .with_padding_left(16.0)
        .with_padding_right(16.0)
        .with_padding_top(14.0)
        .with_padding_bottom(14.0)
        .finish()
}

/// Text an agent wrote, its markdown drawn as formatting rather than
/// shown as `**` and `#`.
pub(super) fn prose(view: &TeamsView, theme: &Theme, text: &str, size: f32) -> Box<dyn Element> {
    crate::terminal::render::markdown::render_markdown_prose(
        &summary::quiet_headings(text),
        *theme,
        view.ui_font,
        view.mono_font,
        crate::theme::text_size(size),
        1.45,
    )
}

/// The message in a card that waits on the person: formatted, and a long
/// one scrolls inside the card instead of pushing the board down.
pub(super) fn card_message(view: &TeamsView, theme: &Theme, text: &str) -> Box<dyn Element> {
    ConstrainedBox::new(
        ClippedScrollable::vertical(
            view.card_scroll.clone(),
            Container::new(prose(view, theme, text, 13.0))
                .with_padding_right(10.0)
                .finish(),
            ScrollbarWidth::Auto,
            theme.outline().into(),
            theme.sub_text().into(),
            ColorU::transparent_black().into(),
        )
        .with_overlayed_scrollbar()
        .finish(),
    )
    .with_max_height(CARD_MESSAGE_MAX)
    .finish()
}

/// How tall a waiting card's message grows before it scrolls.
pub(super) const CARD_MESSAGE_MAX: f32 = 168.0;

/// One answer to click: the suggested one solid, the others quiet.
pub(super) fn choice_button(
    view: &TeamsView,
    theme: &Theme,
    color: ColorU,
    message: u64,
    choice: &str,
    first: bool,
) -> Box<dyn Element> {
    let ui = view.ui_font;
    let theme = *theme;
    let view_id = view.view_id;
    let text = choice.to_string();
    let action = TeamsAction::Choose {
        message,
        choice: choice.to_string(),
    };
    Hoverable::new(
        view.mouse(&format!("choice-{message}-{choice}")),
        move |state| {
            let hovered = state.is_hovered();
            let (background, foreground) = if first {
                (
                    if hovered { tint(color, 235) } else { color },
                    theme.text_on(color),
                )
            } else {
                (
                    if hovered {
                        theme.surface_3()
                    } else {
                        theme.surface_2()
                    },
                    theme.main_text(),
                )
            };
            Container::new(medium(ui, &text, 12.5, foreground))
                .with_background_color(background)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
                .with_padding_left(12.0)
                .with_padding_right(12.0)
                .with_padding_top(6.0)
                .with_padding_bottom(6.0)
                .finish()
        },
    )
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(view_id, action.clone()))
    .finish()
}

/// The lead's turn ended and it waits on the person, asking in its own
/// terminal rather than on this page (the plan, ready to start; a question
/// to talk over). Nothing the person sent has followed it.
pub(super) fn lead_waiting<'a>(view: &'a TeamsView, team: &Team) -> Option<&'a str> {
    if !matches!(team.status, TeamStatus::Planning | TeamStatus::Running)
        || view.lead.state != Some(WorkerState::Idle)
        || open_question(view, team).is_some()
    {
        return None;
    }
    let text = view
        .replies
        .lead
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())?;
    if view
        .dismissed_waiting
        .as_ref()
        .is_some_and(|(id, at)| *id == team.id && Some(*at) == view.replies.lead_at)
    {
        return None;
    }
    let at = view.replies.lead_at? as i64;
    let answered = team
        .messages
        .iter()
        .any(|message| message.from == Party::User && message.at_ms >= at);
    (!answered).then_some(text)
}

/// "Claude Code is waiting for you": what the lead last said, then the
/// answers to click. While it plans, the go-ahead is one click.
pub(super) fn lead_waiting_card(
    view: &TeamsView,
    theme: &Theme,
    team: &Team,
    said: &str,
    reply: bool,
) -> Box<dyn Element> {
    let ui = view.ui_font;
    let orange = crate::workspace::worktree_status::needs_input_color(theme);
    let who = team
        .lead
        .as_ref()
        .and_then(|lead| lead.agent.as_deref())
        .map(agent_label)
        .unwrap_or_else(|| crate::i18n::translate("teams.lead-waiting.the-lead", "The lead"));
    // The end of what it said is where it asks.
    const SHOWN: usize = 900;
    let count = said.chars().count();
    let shown = if count > SHOWN {
        format!("…{}", said.chars().skip(count - SHOWN).collect::<String>())
    } else {
        said.to_string()
    };
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(10.0)
        .with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(7.0)
                .with_child(render_icon(AppIcon::MessageSquare, orange, 13.0))
                .with_child(medium(
                    ui,
                    &crate::i18n::translate_fmt("teams.lead-waiting.waiting", "{who} is waiting for you", &[("who", &format!("{who}"))]),
                    12.5,
                    orange,
                ))
                .finish(),
        )
        .with_child(card_message(view, theme, &shown));
    let mut buttons = warpui::elements::Wrap::row()
        .with_spacing(8.0)
        .with_run_spacing(8.0);
    if team.status == TeamStatus::Planning {
        buttons = buttons
            .with_child(say_button(
                view,
                theme,
                orange,
                &crate::i18n::translate("teams.lead-waiting.start-plan", "Start the plan"),
                &crate::i18n::translate("teams.lead-waiting.start-plan-said", "Go ahead: start the plan."),
                true,
            ))
            .with_child(say_button(
                view,
                theme,
                orange,
                &crate::i18n::translate("teams.lead-waiting.change-plan", "Change the plan"),
                &crate::i18n::translate("teams.lead-waiting.change-plan-said", "Not yet: I want to change the plan. Ask me what to change."),
                false,
            ));
    } else {
        // Nothing to tell the lead: the card just closes.
        buttons = buttons.with_child(action_button(
            view,
            theme,
            orange,
            &crate::i18n::translate("teams.lead-waiting.carry-on", "Carry on"),
            TeamsAction::DismissLeadWaiting,
            true,
        ));
    }
    column = column.with_child(buttons.finish());
    column = if reply {
        column.with_child(card_reply(view, theme, orange))
    } else {
        column.with_child(label(
            ui,
            &crate::i18n::translate("teams.lead-waiting.write-below", "Or write back in the box below."),
            11.5,
            theme.sub_text(),
        ))
    };
    Container::new(column.finish())
        .with_background_color(tint(orange, 18))
        .with_border(Border::all(1.0).with_border_color(tint(orange, 110)))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
        .with_padding_left(16.0)
        .with_padding_right(16.0)
        .with_padding_top(14.0)
        .with_padding_bottom(14.0)
        .finish()
}

pub(super) fn say_button(
    view: &TeamsView,
    theme: &Theme,
    color: ColorU,
    text: &str,
    said: &str,
    first: bool,
) -> Box<dyn Element> {
    action_button(
        view,
        theme,
        color,
        text,
        TeamsAction::Say(said.to_string()),
        first,
    )
}

pub(super) fn action_button(
    view: &TeamsView,
    theme: &Theme,
    color: ColorU,
    text: &str,
    action: TeamsAction,
    first: bool,
) -> Box<dyn Element> {
    let ui = view.ui_font;
    let theme = *theme;
    let view_id = view.view_id;
    let shown = text.to_string();
    Hoverable::new(view.mouse(&format!("say-{text}")), move |state| {
        let hovered = state.is_hovered();
        let (background, foreground) = if first {
            (
                if hovered { tint(color, 235) } else { color },
                theme.text_on(color),
            )
        } else {
            (
                if hovered {
                    theme.surface_3()
                } else {
                    theme.surface_2()
                },
                theme.main_text(),
            )
        };
        Container::new(medium(ui, &shown, 12.5, foreground))
            .with_background_color(background)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
            .with_padding_left(12.0)
            .with_padding_right(12.0)
            .with_padding_top(6.0)
            .with_padding_bottom(6.0)
            .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(view_id, action.clone()))
    .finish()
}

/// Agents stopped at a permission prompt (the lead, then workers), each
/// answerable here: the person may never open their terminals.
pub(super) fn approval_cards(
    view: &TeamsView,
    theme: &Theme,
    team: &Team,
) -> Vec<Box<dyn Element>> {
    let mut waiting: Vec<(Option<String>, String)> = Vec::new();
    if view.lead.state == Some(WorkerState::NeedsApproval) {
        let who = team
            .lead
            .as_ref()
            .and_then(|lead| lead.agent.as_deref())
            .map(agent_label)
            .unwrap_or_else(|| crate::i18n::translate("teams.approval.the-lead", "The lead"));
        waiting.push((None, crate::i18n::translate_fmt("teams.approval.lead-who", "{who}, the lead", &[("who", &format!("{who}"))])));
    }
    for task in &team.tasks {
        if view.workers.get(&task.id) == Some(&WorkerState::NeedsApproval) {
            let who = task
                .agent
                .as_deref()
                .map(agent_label)
                .unwrap_or_else(|| crate::i18n::translate("teams.approval.its-agent", "Its agent").into());
            waiting.push((
                Some(task.id.clone()),
                crate::i18n::translate_fmt("teams.approval.worker-who", "{who} on {id} · {title}", &[("who", &who), ("id", &task.id), ("title", &task.title)]),
            ));
        }
    }
    waiting
        .into_iter()
        .map(|(task, who)| approval_card(view, theme, task, &who))
        .collect()
}

pub(super) fn approval_card(
    view: &TeamsView,
    theme: &Theme,
    task: Option<String>,
    who: &str,
) -> Box<dyn Element> {
    let ui = view.ui_font;
    let orange = crate::workspace::worktree_status::needs_input_color(theme);
    let key = task.clone().unwrap_or_else(|| "lead".into());
    let open = match &task {
        Some(id) => TeamsAction::OpenWorker(id.clone()),
        None => TeamsAction::OpenLead,
    };
    let buttons = Flex::row()
        .with_spacing(8.0)
        .with_child(button(
            theme,
            ui,
            view.view_id,
            view.mouse(&format!("allow-{key}")),
            Some(AppIcon::Check),
            &crate::i18n::translate("teams.approval.allow", "Allow"),
            ButtonKind::Primary,
            Some(TeamsAction::Approve {
                task: task.clone(),
                allow: true,
            }),
        ))
        .with_child(button(
            theme,
            ui,
            view.view_id,
            view.mouse(&format!("deny-{key}")),
            None,
            &crate::i18n::translate("teams.approval.deny", "Deny"),
            ButtonKind::Secondary,
            Some(TeamsAction::Approve {
                task: task.clone(),
                allow: false,
            }),
        ))
        .with_child(button(
            theme,
            ui,
            view.view_id,
            view.mouse(&format!("see-{key}")),
            Some(AppIcon::Terminal),
            &crate::i18n::translate("teams.approval.see-asks", "See what it asks"),
            ButtonKind::Ghost,
            Some(open),
        ))
        .finish();
    Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(10.0)
            .with_child(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(7.0)
                    .with_child(render_icon(AppIcon::TriangleAlert, orange, 13.0))
                    .with_child(medium(ui, crate::i18n::translate("teams.approval.waiting", "Waiting for your permission"), 12.5, orange))
                    .finish(),
            )
            .with_child(label(
                ui,
                &crate::i18n::translate_fmt("teams.approval.stopped", "{who} is stopped at a permission prompt. Allow it to carry on, or deny it.", &[("who", who)]),
                13.0,
                theme.main_text(),
            ))
            .with_child(buttons)
            .finish(),
    )
    .with_background_color(tint(orange, 18))
    .with_border(Border::all(1.0).with_border_color(tint(orange, 110)))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
    .with_padding_left(16.0)
    .with_padding_right(16.0)
    .with_padding_top(14.0)
    .with_padding_bottom(14.0)
    .finish()
}

/// The box to write to the lead in, drawn as the new workspace's prompt
/// is: the green caret and the text, then the mic and the send button in
/// the box's corner. A line under it says where the message goes.
pub(super) fn composer(
    view: &TeamsView,
    theme: &Theme,
    team: &Team,
    reply: bool,
    height: f32,
) -> Box<dyn Element> {
    let ui = view.ui_font;
    let mono = view.mono_font;
    let view_id = view.view_id;
    let theme = *theme;
    let can_send = !view.message.trim().is_empty() && !view.sending;
    let hint = match (reply, team.lead.is_some()) {
        _ if needs_lead(view, team) => crate::i18n::translate("teams.composer.no-lead", "No lead is running: the next lead reads it."),
        _ if view.lead.state == Some(WorkerState::NeedsApproval) => {
            crate::i18n::translate("teams.composer.waiting-prompt", "The lead is waiting at a permission prompt: your message goes in once that's answered.")
        }
        (true, _) => crate::i18n::translate("teams.composer.answer-direct", "Your answer goes straight to the lead."),
        (false, true) => {
            crate::i18n::translate("teams.composer.goes-direct", "It goes straight to the lead. If the lead is working, it's next in its queue.")
        }
        (false, false) => crate::i18n::translate("teams.composer.no-agent", "There's no lead agent: messages wait in the mailbox."),
    };

    let size = crate::theme::scaled(crate::theme::INPUT_FONT_SIZE);
    let caret = Container::new(
        ConstrainedBox::new(
            Align::new(render_icon(AppIcon::ChevronRight, theme.ansi_green(), size)).finish(),
        )
        .with_width(size)
        .with_height(crate::console::input_layout::line_height_with_spacing(size))
        .finish(),
    )
    .with_padding_right(4.0)
    .finish();
    let editor_id = view.message_editor.id();
    let editor = EventHandler::new(
        ConstrainedBox::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Start)
                .with_child(caret)
                .with_child(
                    Expanded::new(
                        1.0,
                        enter_sends(
                            view,
                            warpui::elements::ChildView::new(&view.message_editor).finish(),
                        ),
                    )
                    .finish(),
                )
                .finish(),
        )
        .with_min_height(height)
        .finish(),
    )
    .on_left_mouse_down(move |ctx, _app, position| {
        ctx.dispatch_typed_action_for(
            editor_id,
            crate::workspace::InputEditorAction::ClickAt(position),
        );
        DispatchEventResult::StopPropagation
    })
    .finish();

    let mut footer = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_size(MainAxisSize::Max)
        .with_spacing(6.0)
        .with_child(Expanded::new(1.0, Empty::new().finish()).finish());
    if let Some(voice) = voice_button(view, &theme) {
        footer = footer.with_child(voice);
    }
    footer = footer.with_child(send_button(view, &theme, can_send));

    let boxed = Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(8.0)
            .with_child(editor)
            .with_child(footer.finish())
            .finish(),
    )
    .with_background_color(theme.surface_1())
    .with_border(Border::all(1.0).with_border_color(theme.outline()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
    .with_padding_left(12.0)
    .with_padding_right(12.0)
    .with_padding_top(10.0)
    .with_padding_bottom(12.0)
    .finish();
    let note = match &view.voice_notice {
        Some(notice) => label(ui, notice, 11.5, theme.ui_yellow()),
        None => label(
            crate::fonts::ui_role(mono),
            &hint,
            11.5,
            theme.disabled_text(),
        ),
    };
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(8.0)
        .with_child(crate::voice::place(view.view_id, boxed))
        .with_child(note)
        .finish()
}

/// The mic, where voice input is supported.
pub(super) fn voice_button(view: &TeamsView, theme: &Theme) -> Option<Box<dyn Element>> {
    if !crate::voice::supported() {
        return None;
    }
    let theme = *theme;
    let view_id = view.view_id;
    let voice = view.voice_ui;
    let spin = view.voice_spin;
    Some(crate::voice::mic(
        Hoverable::new(view.mouse("voice"), move |state| {
            let color = match voice {
                crate::voice::VoiceUiState::Idle if state.is_hovered() => theme.main_text(),
                crate::voice::VoiceUiState::Idle => theme.sub_text(),
                crate::voice::VoiceUiState::Connecting | crate::voice::VoiceUiState::Finishing => theme.accent,
                crate::voice::VoiceUiState::Recording => theme.ui_red(),
            };
            let icon = if voice.waits() {
                crate::icons::render_spinner(spin, color, 15.0)
            } else {
                render_icon(AppIcon::Microphone, color, 15.0)
            };
            Container::new(icon)
                .with_padding_left(5.0)
                .with_padding_right(5.0)
                .with_padding_top(4.0)
                .with_padding_bottom(4.0)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
                .with_background_color(if state.is_hovered() {
                    theme.surface_2()
                } else {
                    ColorU::transparent_black()
                })
                .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _app, _pos| {
            ctx.dispatch_typed_action_for(view_id, TeamsAction::ToggleVoice)
        })
        .finish(),
    ))
}

/// Enter in the message box sends, as the send button does; Shift+Enter
/// stays a new line (the editor keeps it).
pub(super) fn enter_sends(view: &TeamsView, editor: Box<dyn Element>) -> Box<dyn Element> {
    let view_id = view.view_id;
    EventHandler::new(editor)
        .on_keydown(move |ctx, _app, keystroke| {
            if keystroke.key == "enter" && !keystroke.shift && !keystroke.alt {
                ctx.dispatch_typed_action_for(view_id, TeamsAction::Send);
                return DispatchEventResult::StopPropagation;
            }
            DispatchEventResult::PropagateToParent
        })
        .finish()
}

/// The send button: the accent arrow, dim until there's something to send.
pub(super) fn send_button(view: &TeamsView, theme: &Theme, can_send: bool) -> Box<dyn Element> {
    let theme = *theme;
    let view_id = view.view_id;
    let sending = view.sending;
    Hoverable::new(view.mouse("send"), move |state| {
        let accent = theme.accent;
        let background = if !can_send && !sending {
            ColorU::new(accent.r, accent.g, accent.b, 110)
        } else if state.is_hovered() {
            ColorU::new(
                accent.r.saturating_add(15),
                accent.g.saturating_add(15),
                accent.b.saturating_add(15),
                accent.a,
            )
        } else {
            accent
        };
        let glyph = if sending {
            crate::icons::render_spinner(0, theme.background, 16.0)
        } else {
            render_icon(AppIcon::ArrowUp, theme.background, 16.0)
        };
        Container::new(glyph)
            .with_background_color(background)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
            .with_uniform_padding(7.5)
            .finish()
    })
    .with_cursor(if can_send {
        Cursor::PointingHand
    } else {
        Cursor::Arrow
    })
    .on_click(move |ctx, _app, _pos| {
        if can_send {
            ctx.dispatch_typed_action_for(view_id, TeamsAction::Send);
        }
    })
    .finish()
}

/// The answer box inside a card that waits on the person: one line that
/// grows with the text up to three, the mic and send on its right.
pub(super) fn card_reply(view: &TeamsView, theme: &Theme, accent: ColorU) -> Box<dyn Element> {
    let can_send = !view.message.trim().is_empty() && !view.sending;
    let editor_id = view.message_editor.id();
    let editor = EventHandler::new(enter_sends(
        view,
        warpui::elements::ChildView::new(&view.message_editor).finish(),
    ))
    .on_left_mouse_down(move |ctx, _app, position| {
        ctx.dispatch_typed_action_for(
            editor_id,
            crate::workspace::InputEditorAction::ClickAt(position),
        );
        DispatchEventResult::StopPropagation
    })
    .finish();
    let mut row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::End)
        .with_spacing(6.0)
        .with_child(
            Expanded::new(
                1.0,
                Container::new(editor).with_padding_bottom(3.0).finish(),
            )
            .finish(),
        );
    if let Some(voice) = voice_button(view, theme) {
        row = row.with_child(voice);
    }
    let boxed = Container::new(row.with_child(send_button(view, theme, can_send)).finish())
        .with_background_color(theme.surface_1())
        .with_border(Border::all(1.0).with_border_color(tint(accent, 90)))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(9.0)))
        .with_padding_left(10.0)
        .with_padding_right(5.0)
        .with_padding_top(5.0)
        .with_padding_bottom(5.0)
        .finish();
    crate::voice::place(view.view_id, boxed)
}
