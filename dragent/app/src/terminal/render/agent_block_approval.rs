//! Renderer for agent conversation blocks (messages, approval cards, results).

use uuid::Uuid;
use warpui::color::ColorU;
use warpui::elements::{
    ChildView, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded, Flex,
    Hoverable, MainAxisSize, ParentElement, SavePosition, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::markdown::{render_markdown, render_markdown_agent, strip_emoji_str};

use super::agent_block_chrome::status_badge;
use super::agent_block_steps::dot;
use crate::agent::controller::block::{
    AgentBlock, AgentBlockKind, ApprovalStatus, ErrorKind, PlanStatus, QuestionItem,
    QuestionStatus, TodoListItem, ToolStepStatus,
};
use crate::terminal::render::agent_block_element::agent_block_header;
use crate::terminal::render::BlockRenderContext;
use crate::terminal::view::actions::TerminalAction;
use crate::theme::Theme;

// ── Layout constants ──────────────────────────────────────────────────────────

pub(crate) fn build_approval_request(
    action_id: Uuid,
    command: &str,
    reason: &str,
    status: &ApprovalStatus,
    block_id: usize,
    ctx: &BlockRenderContext<'_>,
    theme: Theme,
    mono: FamilyId,
) -> Box<dyn Element> {
    let accent = theme.accent;
    let header = agent_block_header(&crate::i18n::translate(
            crate::terminal::ids::BLOCK_ACTION_REQUIRED,
            "Agent · Action Required",
        ), accent, theme, mono);

    let reason_el = Text::new(
        reason.to_string(),
        crate::fonts::ui_role(mono),
        crate::theme::type_scale::large(),
    )
    .with_color(theme.disabled_text())
    .finish();

    // Copy command button
    let copy_btn_inner = crate::icons::render_icon(
        crate::icons::AppIcon::Copy,
        theme.sub_text(),
        crate::icons::ICON_SIZE_SM,
    );
    let copy_key = format!("copy-cmd-{}", block_id);
    let copied = ctx.is_copied(&copy_key);
    let copy_mouse_state = ctx.mouse_state(&copy_key);
    let copy_btn = Hoverable::new(copy_mouse_state, move |state| {
        let color = if state.is_hovered() {
            theme.main_text()
        } else {
            theme.sub_text()
        };
        let (icon, color) =
            crate::terminal::view::copy_confirmation::copy_glyph(copied, color, theme);
        crate::icons::render_icon(icon, color, crate::icons::ICON_SIZE_SM)
    })
    .with_cursor(Cursor::PointingHand)
    .on_click({
        let command = command.to_string();
        move |event_ctx, _app, _pos| {
            event_ctx.dispatch_typed_action(TerminalAction::CopyWithConfirmation {
                key: copy_key.clone(),
                text: command.clone(),
            });
        }
    });

    let file_change = command.starts_with("write ")
        || command.starts_with("edit ")
        || command.starts_with("batch edit")
        || command.starts_with("patch ")
        || command.starts_with("apply_patch");
    let cmd_text = if file_change {
        Text::new(command.to_string(), mono, crate::theme::type_scale::large())
            .with_color(theme.main_text())
    } else {
        crate::terminal::render::agent_presentation::command_text(
            "$ ",
            command,
            mono,
            crate::theme::type_scale::large(),
            &theme,
        )
    };

    let cmd_el = Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(Box::new(Expanded::new(
                1.0,
                cmd_text
                    .with_style(Properties {
                        weight: Weight::Medium,
                        ..Default::default()
                    })
                    .finish(),
            )))
            .with_child(Box::new(copy_btn))
            .finish(),
    )
    .with_padding_left(10.0)
    .with_padding_right(10.0)
    .with_padding_top(6.0)
    .with_padding_bottom(6.0)
    .with_background_color(theme.surface_3())
    .with_border(Border::all(1.0).with_border_color(theme.outline()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
    .finish();

    let body_inner: Box<dyn Element> = match status {
        ApprovalStatus::Pending => {
            let approve_label = if reason.starts_with("Agent wants to read outside") {
                crate::i18n::translate(crate::terminal::ids::APPROVAL_ALLOW_ONCE, "Allow once")
            } else {
                crate::i18n::translate(crate::terminal::ids::APPROVAL_APPROVE, "Approve")
            };
            let run_btn =
                approval_button(&approve_label, true, action_id, block_id, ctx, theme, mono);
            let always_btn = allow_always_button(action_id, block_id, ctx, theme, mono);

            let reject_btn = {
                let mouse_state = ctx.mouse_state(&format!("agent-{block_id}-Reject"));
                let feedback_editor = ctx.feedback_editor.cloned();

                Box::new(
                    Hoverable::new(mouse_state, move |state| {
                        let bg = if state.is_hovered() {
                            theme.surface_2()
                        } else {
                            theme.surface_3()
                        };
                        Container::new(
                            Text::new(
                                crate::i18n::translate(
                                    crate::terminal::ids::APPROVAL_REJECT,
                                    "Reject",
                                ).to_string(),
                                crate::fonts::ui_role(mono),
                                crate::theme::type_scale::large(),
                            )
                            .with_color(theme.main_text())
                            .with_style(Properties {
                                weight: Weight::Medium,
                                ..Default::default()
                            })
                            .finish(),
                        )
                        .with_padding_left(10.0)
                        .with_padding_right(10.0)
                        .with_padding_top(4.0)
                        .with_padding_bottom(4.0)
                        .with_background_color(bg)
                        .with_border(Border::all(1.0).with_border_color(theme.outline()))
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
                        .finish()
                    })
                    .with_cursor(Cursor::PointingHand)
                    .on_click(move |event_ctx, app, _pos| {
                        let feedback = feedback_editor
                            .as_ref()
                            .map(|fe| fe.read(app, |editor, _| editor.get_text().to_string()));
                        let feedback_opt = feedback.filter(|f| !f.trim().is_empty());
                        event_ctx.dispatch_typed_action(TerminalAction::RejectAgentAction {
                            action_id,
                            feedback: feedback_opt,
                        });
                    }),
                ) as Box<dyn Element>
            };

            let mut col = Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Start)
                .with_spacing(10.0)
                .with_child(reason_el)
                .with_child(cmd_el);

            if let Some(fe) = ctx.feedback_editor {
                let fe_child = ChildView::new(fe).finish();
                let fe_box = Container::new(fe_child)
                    .with_padding_left(8.0)
                    .with_padding_right(8.0)
                    .with_padding_top(4.0)
                    .with_padding_bottom(4.0)
                    .with_background_color(theme.surface_2())
                    .with_border(Border::all(1.0).with_border_color(theme.outline()))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
                    .finish();
                col = col.with_child(fe_box);
            }

            let buttons = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(run_btn)
                .with_child(always_btn)
                .with_child(reject_btn)
                .finish();

            col.with_child(buttons).finish()
        }
        ApprovalStatus::Approved | ApprovalStatus::ApprovedAlways => {
            let label = if matches!(status, ApprovalStatus::ApprovedAlways) {
                crate::i18n::translate(
                    crate::terminal::ids::APPROVAL_ALWAYS_ALLOWED,
                    "Always allowed",
                )
            } else {
                crate::i18n::translate(crate::terminal::ids::APPROVAL_APPROVED, "Approved")
            };
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Start)
                .with_spacing(10.0)
                .with_child(cmd_el)
                .with_child(status_badge(&label, theme.ui_green(), theme, mono))
                .finish()
        }
        ApprovalStatus::Rejected => Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(10.0)
            .with_child(cmd_el)
            .with_child(status_badge(&crate::i18n::translate(crate::terminal::ids::APPROVAL_REJECTED, "Rejected"), theme.ui_red(), theme, mono))
            .finish(),
    };

    Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(header)
            .with_child(
                Container::new(body_inner)
                    .with_padding_left(16.0)
                    .with_padding_right(13.0)
                    .with_padding_top(8.0)
                    .with_padding_bottom(12.0)
                    .finish(),
            )
            .finish(),
    )
    .with_background_color(theme.surface_1())
    .with_border(Border::all(1.0).with_border_color(theme.outline()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
    .finish()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_user_question(
    action_id: Uuid,
    questions: &[QuestionItem],
    current: usize,
    answers: &[Vec<String>],
    status: &QuestionStatus,
    cursor: usize,
    block_id: usize,
    ctx: &BlockRenderContext<'_>,
    theme: Theme,
    mono: FamilyId,
) -> Box<dyn Element> {
    let accent = theme.accent;
    let header = agent_block_header(&crate::i18n::translate(
            crate::terminal::ids::BLOCK_QUESTION_HEADER,
            "Agent · Question",
        ), accent, theme, mono);

    let body_inner: Box<dyn Element> = match status {
        QuestionStatus::Answered | QuestionStatus::Dismissed => {
            question_summary(questions, answers, status, theme, mono)
        }
        QuestionStatus::Pending => match questions.get(current) {
            Some(q) => build_pending_question(
                action_id,
                q,
                current,
                questions.len(),
                answers.get(current).map(|v| v.as_slice()).unwrap_or(&[]),
                cursor,
                block_id,
                ctx,
                theme,
                mono,
            ),
            None => Empty::new().finish(),
        },
    };

    Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(header)
            .with_child(
                Container::new(body_inner)
                    .with_padding_left(16.0)
                    .with_padding_right(13.0)
                    .with_padding_top(10.0)
                    .with_padding_bottom(12.0)
                    .finish(),
            )
            .finish(),
    )
    .with_background_color(theme.surface_1())
    .with_border(Border::all(1.0).with_border_color(theme.outline()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
    .finish()
}

/// The live, answerable question: progress, header chip, question, options.
#[allow(clippy::too_many_arguments)]
fn build_pending_question(
    action_id: Uuid,
    q: &QuestionItem,
    current: usize,
    total: usize,
    selected: &[String],
    cursor: usize,
    block_id: usize,
    ctx: &BlockRenderContext<'_>,
    theme: Theme,
    mono: FamilyId,
) -> Box<dyn Element> {
    let mut col = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(10.0);

    // Progress ("Question 2 of 3" + dots) — only when there is more than one.
    if total > 1 {
        let mut dots = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(5.0)
            .with_child(
                Text::new(
                    crate::i18n::translate_fmt(
                        crate::terminal::ids::APPROVAL_QUESTION,
                        "Question {current} of {total}",
                        &[
                            ("current", &(current + 1).to_string()),
                            ("total", &total.to_string()),
                        ],
                    ),
                    crate::fonts::ui_role(mono),
                    crate::theme::type_scale::small(),
                )
                .with_color(theme.sub_text())
                .finish(),
            );
        for i in 0..total {
            let color = if i < current {
                theme.ui_green()
            } else if i == current {
                theme.accent
            } else {
                theme.outline()
            };
            dots = dots.with_child(dot(color, 6.0));
        }
        col = col.with_child(dots.finish());
    }

    // Header chip. Wrapped in a start-aligned row so the pill hugs its text
    // instead of stretching to the column's full width.
    if !q.header.is_empty() {
        col = col.with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(
                    Container::new(
                        Text::new(
                            q.header.to_uppercase(),
                            crate::fonts::ui_role(mono),
                            crate::theme::type_scale::caption(),
                        )
                        .with_color(theme.accent_ink())
                        .with_style(Properties {
                            weight: Weight::Semibold,
                            ..Default::default()
                        })
                        .finish(),
                    )
                    .with_padding_left(6.0)
                    .with_padding_right(6.0)
                    .with_padding_top(2.0)
                    .with_padding_bottom(2.0)
                    .with_background_color(ColorU::new(
                        theme.accent.r,
                        theme.accent.g,
                        theme.accent.b,
                        28,
                    ))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.0)))
                    .finish(),
                )
                .finish(),
        );
    }

    // Question text.
    col = col.with_child(
        Text::new(
            q.question.clone(),
            crate::fonts::ui_role(mono),
            crate::theme::type_scale::heading(),
        )
        .with_color(theme.main_text())
        .with_style(Properties {
            weight: Weight::Medium,
            ..Default::default()
        })
        .finish(),
    );

    // Options.
    let mut opts = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(6.0);
    for (i, opt) in q.options.iter().enumerate() {
        let is_selected = selected.iter().any(|s| s == &opt.label);
        opts = opts.with_child(option_row(
            action_id,
            &opt.label,
            &opt.description,
            q.multi_select,
            is_selected,
            i == cursor,
            block_id,
            current,
            i,
            ctx,
            theme,
            mono,
        ));
    }
    // Custom (typed) answers that aren't one of the provided options render as
    // selected rows so they're visible and can be toggled off. Only multi-select
    // keeps them on-screen — single-select advances the moment one is entered.
    let opt_count = q.options.len();
    for (j, custom) in selected
        .iter()
        .filter(|s| !q.options.iter().any(|o| &o.label == *s))
        .enumerate()
    {
        opts = opts.with_child(option_row(
            action_id,
            custom,
            &crate::i18n::translate(crate::terminal::ids::BLOCK_CUSTOM_ANSWER, "Your answer"),
            true,
            true,
            false,
            block_id,
            current,
            opt_count + j,
            ctx,
            theme,
            mono,
        ));
    }
    col = col.with_child(opts.finish());

    // "Other" free-text field — available unless the model disabled custom
    // answers for a strict choice. Enter or the send button submits it.
    if q.custom {
        if let Some(editor) = ctx.question_editor {
            let send = send_answer_button(action_id, block_id, current, ctx, theme, mono);
            let field = Container::new(ChildView::new(editor).finish())
                .with_padding_left(10.0)
                .with_padding_right(8.0)
                .with_padding_top(6.0)
                .with_padding_bottom(6.0)
                .with_background_color(theme.surface_2())
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
                .finish();
            col = col.with_child(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(8.0)
                    .with_child(Box::new(Expanded::new(1.0, field)))
                    .with_child(send)
                    .finish(),
            );
        }
    }

    // Multi-select needs an explicit Continue; single-select advances on click.
    if q.multi_select {
        let is_last = current + 1 >= total;
        let enabled = !selected.is_empty();
        let label: &str = if is_last {
            crate::i18n::translate_static(crate::terminal::ids::APPROVAL_DONE, "Done")
        } else {
            crate::i18n::translate_static(crate::terminal::ids::APPROVAL_CONTINUE, "Continue")
        };
        col = col.with_child(continue_button(
            action_id, label, enabled, block_id, current, ctx, theme, mono,
        ));
    }

    // Keyboard hints (Alt-gated so typing, history, and the PTY are untouched).
    col = col.with_child(
        Text::new(
            crate::i18n::translate(
                crate::terminal::ids::APPROVAL_NAV_HINT,
                "Alt+↑↓ navigate · Alt+1–9 pick · Alt+Enter select",
            ).to_string(),
            crate::fonts::ui_role(mono),
            crate::theme::type_scale::small(),
        )
        .with_color(theme.disabled_text())
        .finish(),
    );

    col.finish()
}

/// Small send button for the free-text answer field.
fn send_answer_button(
    action_id: Uuid,
    block_id: usize,
    current: usize,
    ctx: &BlockRenderContext<'_>,
    theme: Theme,
    mono: FamilyId,
) -> Box<dyn Element> {
    let ms = ctx.mouse_state(&format!("q-send-{block_id}-{current}"));
    Box::new(
        Hoverable::new(ms, move |state| {
            let hovered = state.is_hovered();
            let color = if hovered {
                theme.accent
            } else {
                theme.sub_text()
            };
            Container::new(
                Text::new(
                    crate::i18n::translate(crate::terminal::ids::APPROVAL_SEND, "Send").to_string(),
                    crate::fonts::ui_role(mono),
                    crate::theme::type_scale::body(),
                )
                .with_color(color)
                .with_style(Properties {
                    weight: Weight::Medium,
                    ..Default::default()
                })
                .finish(),
            )
            .with_padding_left(10.0)
            .with_padding_right(10.0)
            .with_padding_top(5.0)
            .with_padding_bottom(5.0)
            .with_border(Border::all(1.0).with_border_color(if hovered {
                theme.accent
            } else {
                theme.outline()
            }))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event_ctx, _app, _pos| {
            event_ctx.dispatch_typed_action(TerminalAction::SubmitAgentQuestionText { action_id });
        }),
    )
}

/// One clickable option row. Single-select highlights on hover; multi-select
/// shows a checkbox reflecting `is_selected`.
#[allow(clippy::too_many_arguments)]
fn option_row(
    action_id: Uuid,
    label: &str,
    description: &str,
    multi: bool,
    is_selected: bool,
    is_cursor: bool,
    block_id: usize,
    current: usize,
    idx: usize,
    ctx: &BlockRenderContext<'_>,
    theme: Theme,
    mono: FamilyId,
) -> Box<dyn Element> {
    option_row_with(
        label,
        description,
        multi,
        is_selected,
        is_cursor,
        &format!("q-{block_id}-{current}-{idx}"),
        TerminalAction::PickAgentQuestionOption {
            action_id,
            option: label.to_string(),
        },
        ctx,
        theme,
        mono,
    )
}

/// An answer row (radio dot or checkbox, label, description) that sends
/// `on_pick` when clicked: shared by every agent's question card.
#[allow(clippy::too_many_arguments)]
pub(crate) fn option_row_with(
    label: &str,
    description: &str,
    multi: bool,
    is_selected: bool,
    is_cursor: bool,
    mouse_key: &str,
    on_pick: TerminalAction,
    ctx: &BlockRenderContext<'_>,
    theme: Theme,
    mono: FamilyId,
) -> Box<dyn Element> {
    let ms = ctx.mouse_state(mouse_key);
    let label_render = label.to_string();
    let desc_render = description.to_string();

    Box::new(
        Hoverable::new(ms, move |state| {
            let hovered = state.is_hovered();
            // Keyboard cursor shares the hover treatment so Alt+Up/Down
            // movement is visible without touching the mouse.
            let highlighted = hovered || is_cursor;
            let bg = if is_selected {
                ColorU::new(theme.accent.r, theme.accent.g, theme.accent.b, 30)
            } else if highlighted {
                theme.surface_3()
            } else {
                theme.surface_2()
            };
            let border = if is_selected || highlighted {
                theme.accent
            } else {
                theme.outline()
            };

            // Left indicator: checkbox (multi) or radio dot (single).
            let indicator: Box<dyn Element> = {
                let inner: Box<dyn Element> = if is_selected {
                    crate::icons::render_icon(
                        crate::icons::AppIcon::Check,
                        theme.accent_text(),
                        12.0,
                    )
                } else {
                    Empty::new().finish()
                };
                let radius = if multi { 3.0 } else { 7.0 };
                Container::new(
                    ConstrainedBox::new(inner)
                        .with_width(14.0)
                        .with_height(14.0)
                        .finish(),
                )
                .with_background_color(if is_selected {
                    theme.accent
                } else {
                    theme.surface_1()
                })
                .with_border(Border::all(1.0).with_border_color(if is_selected {
                    theme.accent
                } else {
                    theme.outline()
                }))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(radius)))
                .finish()
            };

            let mut text_col = Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Start)
                .with_spacing(2.0)
                .with_child(
                    Text::new(
                        label_render.clone(),
                        crate::fonts::ui_role(mono),
                        crate::theme::type_scale::large(),
                    )
                    .with_color(theme.main_text())
                    .with_style(Properties {
                        weight: Weight::Medium,
                        ..Default::default()
                    })
                    .finish(),
                );
            if !desc_render.is_empty() {
                text_col = text_col.with_child(
                    Text::new(
                        desc_render.clone(),
                        crate::fonts::ui_role(mono),
                        crate::theme::type_scale::body(),
                    )
                    .with_color(theme.sub_text())
                    .finish(),
                );
            }

            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(10.0)
                    .with_child(indicator)
                    .with_child(Box::new(Expanded::new(1.0, text_col.finish())))
                    .finish(),
            )
            .with_padding_left(10.0)
            .with_padding_right(10.0)
            .with_padding_top(8.0)
            .with_padding_bottom(8.0)
            .with_background_color(bg)
            .with_border(Border::all(1.0).with_border_color(border))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event_ctx, _app, _pos| {
            event_ctx.dispatch_typed_action(on_pick.clone());
        }),
    )
}

#[allow(clippy::too_many_arguments)]
fn continue_button(
    action_id: Uuid,
    label: &str,
    enabled: bool,
    block_id: usize,
    current: usize,
    ctx: &BlockRenderContext<'_>,
    theme: Theme,
    mono: FamilyId,
) -> Box<dyn Element> {
    let ms = ctx.mouse_state(&format!("q-continue-{block_id}-{current}"));
    let label = label.to_string();
    Box::new(
        Hoverable::new(ms, move |state| {
            let bg = if !enabled {
                theme.surface_2()
            } else if state.is_hovered() {
                theme.solid_button_hover()
            } else {
                theme.solid_button_background()
            };
            let text_color = if enabled {
                theme.solid_button_text()
            } else {
                theme.disabled_text()
            };
            // Hug content: wrap the button in a start-aligned row.
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(
                    Container::new(
                        Text::new(
                            label.clone(),
                            crate::fonts::ui_role(mono),
                            crate::theme::type_scale::body(),
                        )
                        .with_color(text_color)
                        .with_style(Properties {
                            weight: Weight::Semibold,
                            ..Default::default()
                        })
                        .finish(),
                    )
                    .with_padding_left(14.0)
                    .with_padding_right(14.0)
                    .with_padding_top(5.0)
                    .with_padding_bottom(5.0)
                    .with_background_color(bg)
                    .with_border(Border::all(1.0).with_border_color(if enabled {
                        theme.solid_button_background()
                    } else {
                        theme.outline()
                    }))
                    .with_corner_radius(CornerRadius::with_all(crate::theme::PILL))
                    .finish(),
                )
                .finish()
        })
        .with_cursor(if enabled {
            Cursor::PointingHand
        } else {
            Cursor::Arrow
        })
        .on_click(move |event_ctx, _app, _pos| {
            if enabled {
                event_ctx.dispatch_typed_action(TerminalAction::ConfirmAgentQuestion { action_id });
            }
        }),
    )
}

/// Compact recap shown once the questions are answered (or dismissed) so the
/// conversation history reads cleanly.
fn question_summary(
    questions: &[QuestionItem],
    answers: &[Vec<String>],
    status: &QuestionStatus,
    theme: Theme,
    mono: FamilyId,
) -> Box<dyn Element> {
    let (badge_label, badge_color) = match status {
        QuestionStatus::Dismissed => (crate::i18n::translate("terminal.blocks.question-dismissed", "Dismissed"), theme.sub_text()),
        _ => (crate::i18n::translate(crate::terminal::ids::BLOCK_QUESTION_ANSWERED, "Answered"), theme.ui_green()),
    };

    let mut col = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(8.0)
        .with_child(status_badge(&badge_label, badge_color, theme, mono));

    for (i, q) in questions.iter().enumerate() {
        let picked = answers.get(i).cloned().unwrap_or_default();
        let answer_text = if picked.is_empty() {
            "—".to_string()
        } else {
            picked.join(", ")
        };
        col = col.with_child(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Start)
                .with_spacing(2.0)
                .with_child(
                    Text::new(
                        q.question.clone(),
                        crate::fonts::ui_role(mono),
                        crate::theme::type_scale::body(),
                    )
                    .with_color(theme.sub_text())
                    .finish(),
                )
                .with_child(
                    Text::new(
                        answer_text,
                        crate::fonts::ui_role(mono),
                        crate::theme::type_scale::body(),
                    )
                    .with_color(theme.main_text())
                    .with_style(Properties {
                        weight: Weight::Medium,
                        ..Default::default()
                    })
                    .finish(),
                )
                .finish(),
        );
    }
    col.finish()
}

fn approval_button(
    label: &str,
    is_run: bool,
    action_id: Uuid,
    block_id: usize,
    ctx: &BlockRenderContext<'_>,
    theme: Theme,
    mono: FamilyId,
) -> Box<dyn Element> {
    let action: TerminalAction = if is_run {
        TerminalAction::ApproveAgentAction { action_id }
    } else {
        TerminalAction::RejectAgentAction {
            action_id,
            feedback: None,
        }
    };
    approval_button_with(
        label,
        is_run,
        &format!("agent-{block_id}-{label}"),
        action,
        ctx,
        theme,
        mono,
    )
}

/// An action-required button (`is_run`: the filled primary one) that sends
/// `action`: shared by every agent's approval card.
pub(crate) fn approval_button_with(
    label: &str,
    is_run: bool,
    mouse_key: &str,
    action: TerminalAction,
    ctx: &BlockRenderContext<'_>,
    theme: Theme,
    mono: FamilyId,
) -> Box<dyn Element> {
    let mouse_state = ctx.mouse_state(mouse_key);
    Box::new(
        Hoverable::new(mouse_state, move |state| {
            let base_bg = if is_run {
                if state.is_hovered() {
                    theme.solid_button_hover()
                } else {
                    theme.solid_button_background()
                }
            } else {
                if state.is_hovered() {
                    theme.surface_2()
                } else {
                    theme.surface_3()
                }
            };
            let text_color = if is_run {
                theme.solid_button_text()
            } else {
                theme.main_text()
            };
            let border_color = if is_run {
                theme.solid_button_background()
            } else {
                theme.outline()
            };

            Container::new(
                Text::new(
                    label.to_string(),
                    crate::fonts::ui_role(mono),
                    crate::theme::type_scale::large(),
                )
                .with_color(text_color)
                .with_style(Properties {
                    weight: Weight::Medium,
                    ..Default::default()
                })
                .finish(),
            )
            .with_padding_left(10.0)
            .with_padding_right(10.0)
            .with_padding_top(4.0)
            .with_padding_bottom(4.0)
            .with_background_color(base_bg)
            .with_border(Border::all(1.0).with_border_color(border_color))
            .with_corner_radius(CornerRadius::with_all(crate::theme::PILL))
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event_ctx, _app, _pos| {
            event_ctx.dispatch_typed_action(action.clone());
        }),
    )
}

fn allow_always_button(
    action_id: Uuid,
    block_id: usize,
    ctx: &BlockRenderContext<'_>,
    theme: Theme,
    mono: FamilyId,
) -> Box<dyn Element> {
    let action = TerminalAction::AllowToolAlways { action_id };
    let mouse_state = ctx.mouse_state(&format!("agent-{block_id}-allow-always"));
    Box::new(
        Hoverable::new(mouse_state, move |state| {
            let bg = if state.is_hovered() {
                theme.surface_2()
            } else {
                theme.surface_3()
            };
            Container::new(
                Text::new(
                    crate::i18n::translate(
                        crate::terminal::ids::APPROVAL_ALLOW_ALWAYS,
                        "Allow always",
                    ).to_string(),
                    crate::fonts::ui_role(mono),
                    crate::theme::type_scale::large(),
                )
                .with_color(theme.main_text())
                .with_style(Properties {
                    weight: Weight::Medium,
                    ..Default::default()
                })
                .finish(),
            )
            .with_padding_left(10.0)
            .with_padding_right(10.0)
            .with_padding_top(4.0)
            .with_padding_bottom(4.0)
            .with_background_color(bg)
            .with_border(Border::all(1.0).with_border_color(theme.accent))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event_ctx, _app, _pos| {
            event_ctx.dispatch_typed_action(action.clone());
        }),
    )
}

// ── A terminal agent's question / approval, shown in its chat ───────────────

/// A terminal agent's question form in its chat, drawn exactly like
/// Dragent's own: one question at a time ("Question 2 of 3" and dots), its
/// header chip, the question, its option rows and a field for the person's
/// own words. One choice: a click picks it and moves on. Several: clicks
/// toggle, then Continue. After the last question the answers go to the
/// agent. `form`: how the agent's form takes answers (`None`: not known, so
/// the card offers its terminal instead).
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_cli_question(
    agent: &str,
    ask: &dragent_host::agent_transcript::AgentAsk,
    progress: &crate::terminal::view::terminal_cli_chat::CliAskProgress,
    way: crate::terminal::view::terminal_cli_chat::QuestionWay,
    on_pick: &dyn Fn(usize) -> TerminalAction,
    show_terminal: TerminalAction,
    ctx: &BlockRenderContext<'_>,
    theme: Theme,
    mono: FamilyId,
) -> Box<dyn Element> {
    use crate::terminal::view::cli_question::Answer;
    use crate::terminal::view::terminal_cli_chat::QuestionWay;
    let form = match way {
        QuestionWay::Form(form) => Some(form),
        _ => None,
    };
    // Answerable from the card: its form's keys are known, or it goes as a message.
    let answerable = way != QuestionWay::Terminal;
    let several_ok = match way {
        QuestionWay::Form(form) => form.takes_several(),
        QuestionWay::Message => true,
        QuestionWay::Terminal => false,
    };
    let header = agent_block_header(&crate::i18n::translate_fmt(
            crate::terminal::ids::BLOCK_AGENT_QUESTION,
            "{agent} · Question",
            &[("agent", agent)],
        ), theme.accent, theme, mono);
    let total = ask.questions.len();
    let current = progress.current.min(total.saturating_sub(1));
    let mut col = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(10.0);
    let chosen_of = |answer: Option<&Answer>| -> Vec<usize> {
        match answer {
            Some(Answer::Options(chosen)) => chosen.clone(),
            _ => Vec::new(),
        }
    };
    if progress.sending {
        col = col.with_child(
            Text::new(
                crate::i18n::translate_fmt(
                    crate::terminal::ids::APPROVAL_SENDING,
                    "Sending your answers to {agent}…",
                    &[("agent", agent)],
                ),
                crate::fonts::ui_role(mono),
                crate::theme::type_scale::large(),
            )
            .with_color(theme.sub_text())
            .finish(),
        );
        for (question, answer) in ask.questions.iter().zip(&progress.answers) {
            let given = match answer {
                Answer::Words(words) => words.clone(),
                Answer::Options(chosen) => chosen
                    .iter()
                    .filter_map(|&i| question.options.get(i))
                    .map(|o| o.label.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            };
            if !given.is_empty() {
                col = col.with_child(
                    Text::new(
                        format!("{} → {given}", question.question),
                        crate::fonts::ui_role(mono),
                        crate::theme::type_scale::body(),
                    )
                    .with_color(theme.main_text())
                    .finish(),
                );
            }
        }
        return cli_card(header, col.finish(), theme);
    }
    let Some(question) = ask.questions.get(current) else {
        return cli_card(header, col.finish(), theme);
    };
    let chosen = chosen_of(progress.answers.get(current));
    // A reply by message takes any number of picks: tick boxes and Send.
    let ticks = question.multi_select || way == QuestionWay::Message;
    if total > 1 {
        let mut dots = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(5.0)
            .with_child(
                Text::new(
                    crate::i18n::translate_fmt(
                        crate::terminal::ids::APPROVAL_QUESTION,
                        "Question {current} of {total}",
                        &[
                            ("current", &(current + 1).to_string()),
                            ("total", &total.to_string()),
                        ],
                    ),
                    crate::fonts::ui_role(mono),
                    crate::theme::type_scale::small(),
                )
                .with_color(theme.sub_text())
                .finish(),
            );
        for i in 0..total {
            let color = if i < current {
                theme.ui_green()
            } else if i == current {
                theme.accent
            } else {
                theme.outline()
            };
            dots = dots.with_child(dot(color, 6.0));
        }
        col = col.with_child(dots.finish());
    }
    if !question.header.is_empty() {
        col = col.with_child(
            Flex::row()
                .with_child(
                    Container::new(
                        Text::new(
                            question.header.to_uppercase(),
                            crate::fonts::ui_role(mono),
                            crate::theme::type_scale::caption(),
                        )
                        .with_color(theme.accent_ink())
                        .with_style(Properties {
                            weight: Weight::Semibold,
                            ..Default::default()
                        })
                        .finish(),
                    )
                    .with_padding_left(6.0)
                    .with_padding_right(6.0)
                    .with_padding_top(2.0)
                    .with_padding_bottom(2.0)
                    .with_background_color(ColorU::new(
                        theme.accent.r,
                        theme.accent.g,
                        theme.accent.b,
                        28,
                    ))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.0)))
                    .finish(),
                )
                .finish(),
        );
    }
    col = col.with_child(
        Text::new(
            question.question.clone(),
            crate::fonts::ui_role(mono),
            crate::theme::type_scale::heading(),
        )
        .with_color(theme.main_text())
        .with_style(Properties {
            weight: Weight::Medium,
            ..Default::default()
        })
        .finish(),
    );
    if !question.options.is_empty() {
        let mut opts = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(6.0);
        for (i, option) in question.options.iter().enumerate() {
            opts = opts.with_child(option_row_with(
                &option.label,
                &option.description,
                ticks,
                chosen.contains(&i),
                false,
                &format!("cli-q-{current}-{i}"),
                if answerable {
                    on_pick(i)
                } else {
                    show_terminal.clone()
                },
                ctx,
                theme,
                mono,
            ));
        }
        col = col.with_child(opts.finish());
    }
    // Their own words, in Dragent's question field (Enter or Send).
    if answerable && question.custom && (!question.multi_select || way == QuestionWay::Message) {
        if let Some(editor) = ctx.question_editor {
            let field = Container::new(ChildView::new(editor).finish())
                .with_padding_left(10.0)
                .with_padding_right(8.0)
                .with_padding_top(6.0)
                .with_padding_bottom(6.0)
                .with_background_color(theme.surface_2())
                .with_border(Border::all(1.0).with_border_color(theme.outline()))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
                .finish();
            col = col.with_child(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(8.0)
                    .with_child(Box::new(Expanded::new(1.0, field)))
                    .with_child(approval_button_with(
                        crate::i18n::translate_static(crate::terminal::ids::APPROVAL_SEND, "Send"),
                        true,
                        &format!("cli-q-words-{current}"),
                        TerminalAction::ChatQuestionWords,
                        ctx,
                        theme,
                        mono,
                    ))
                    .finish(),
            );
        }
    }
    let last = current + 1 == total;
    let hint = match way {
        QuestionWay::Terminal => crate::i18n::translate_fmt(
            crate::terminal::ids::APPROVAL_HINT_TERMINAL,
            "Answer this in {agent}'s terminal.",
            &[("agent", agent)],
        ),
        QuestionWay::Message => crate::i18n::translate(
            crate::terminal::ids::APPROVAL_HINT_MESSAGE,
            "Tick one or more (or type your own), then send.",
        ).to_string(),
        _ if question.multi_select => crate::i18n::translate(
            crate::terminal::ids::APPROVAL_HINT_MULTI,
            "Pick one or more, then continue.",
        ).to_string(),
        _ if question.options.is_empty() => crate::i18n::translate(
            crate::terminal::ids::APPROVAL_HINT_EMPTY,
            "Type your answer and send it.",
        ).to_string(),
        _ if last => crate::i18n::translate(
            crate::terminal::ids::APPROVAL_HINT_LAST,
            "Pick an option or type your own answer.",
        ).to_string(),
        _ => crate::i18n::translate(
            crate::terminal::ids::APPROVAL_HINT_NEXT,
            "Pick an option to go on to the next question.",
        ).to_string(),
    };
    // The hint on its own line; the buttons in a row that wraps, so a
    // narrow pane moves the last of them to a second line rather than
    // cutting them off.
    col = col.with_child(
        Text::new(
            hint,
            crate::fonts::ui_role(mono),
            crate::theme::type_scale::body(),
        )
        .with_color(theme.sub_text())
        .finish(),
    );
    let mut actions = warpui::elements::Wrap::row()
        .with_spacing(8.0)
        .with_run_spacing(8.0);
    if answerable {
        if current > 0 {
            actions = actions.with_child(approval_button_with(
                &crate::i18n::translate(crate::terminal::ids::APPROVAL_BACK, "Back"),
                false,
                &format!("cli-q-back-{current}"),
                TerminalAction::ChatQuestionBack,
                ctx,
                theme,
                mono,
            ));
        }
        if ticks && !chosen.is_empty() && several_ok {
            let label: &str = match (last, way) {
                (true, QuestionWay::Message) => {
                    crate::i18n::translate_static(crate::terminal::ids::APPROVAL_SEND, "Send")
                }
                (true, _) => &crate::i18n::translate(crate::terminal::ids::APPROVAL_SUBMIT, "Submit"),
                (false, _) => {
                    crate::i18n::translate_static(crate::terminal::ids::APPROVAL_CONTINUE, "Continue")
                }
            };
            actions = actions.with_child(approval_button_with(
                label,
                true,
                &format!("cli-q-next-{current}"),
                TerminalAction::ChatQuestionContinue,
                ctx,
                theme,
                mono,
            ));
        }
    }
    if let Some(leave) = form.and_then(|form| form.leave_label_localized()) {
        actions = actions.with_child(approval_button_with(
            leave.as_str(),
            false,
            "cli-q-leave",
            TerminalAction::ChatQuestionLeave,
            ctx,
            theme,
            mono,
        ));
    }
    actions = actions.with_child(approval_button_with(
        &crate::i18n::translate(
            crate::terminal::ids::APPROVAL_SHOW_TERMINAL,
            "Show terminal",
        ),
        !answerable,
        "cli-q-terminal",
        show_terminal,
        ctx,
        theme,
        mono,
    ));
    col = col.with_child(actions.finish());
    cli_card(header, col.finish(), theme)
}

/// A terminal agent's permission prompt in its chat, drawn like Dragent's
/// "Action Required": what it wants to do, then Allow / Deny (when its keys
/// are known) and the way to its terminal.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_cli_permission(
    agent: &str,
    what: Option<&str>,
    answers: Option<(TerminalAction, TerminalAction)>,
    show_terminal: TerminalAction,
    ctx: &BlockRenderContext<'_>,
    theme: Theme,
    mono: FamilyId,
) -> Box<dyn Element> {
    let header = agent_block_header(
        &crate::i18n::translate_fmt(
            crate::terminal::ids::APPROVAL_HEADER_ACTION,
            "{agent} · Action Required",
            &[("agent", agent)],
        ),
        theme.accent,
        theme,
        mono,
    );
    let mut col = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(10.0);
    col = col.with_child(
        Text::new(
            crate::i18n::translate_fmt(
                crate::terminal::ids::APPROVAL_WANTS_PERMISSION,
                "{agent} wants your permission to continue.",
                &[("agent", agent)],
            ),
            crate::fonts::ui_role(mono),
            crate::theme::type_scale::large(),
        )
        .with_color(theme.disabled_text())
        .finish(),
    );
    if let Some(what) = what {
        col = col.with_child(
            Container::new(
                Text::new(
                    what.to_string(),
                    crate::fonts::ui_role(mono),
                    crate::theme::type_scale::body(),
                )
                .with_color(theme.main_text())
                .finish(),
            )
            .with_padding_left(10.0)
            .with_padding_right(10.0)
            .with_padding_top(8.0)
            .with_padding_bottom(8.0)
            .with_background_color(theme.surface_2())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
            .finish(),
        );
    }
    let mut buttons = warpui::elements::Wrap::row()
        .with_spacing(8.0)
        .with_run_spacing(8.0);
    if let Some((allow, deny)) = answers {
        buttons = buttons
            .with_child(approval_button_with(
                &crate::i18n::translate(crate::terminal::ids::APPROVAL_ALLOW, "Allow"),
                true,
                "cli-p-allow",
                allow,
                ctx,
                theme,
                mono,
            ))
            .with_child(approval_button_with(
                &crate::i18n::translate(crate::terminal::ids::APPROVAL_DENY, "Deny"),
                false,
                "cli-p-deny",
                deny,
                ctx,
                theme,
                mono,
            ));
    }
    buttons = buttons.with_child(approval_button_with(
        crate::i18n::translate_static(crate::terminal::ids::APPROVAL_SHOW_TERMINAL, "Show terminal"),
        false,
        "cli-p-terminal",
        show_terminal,
        ctx,
        theme,
        mono,
    ));
    col = col.with_child(buttons.finish());
    cli_card(header, col.finish(), theme)
}

/// The card both share: Dragent's block chrome.
fn cli_card(header: Box<dyn Element>, body: Box<dyn Element>, theme: Theme) -> Box<dyn Element> {
    Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(header)
            .with_child(
                Container::new(body)
                    .with_padding_left(16.0)
                    .with_padding_right(13.0)
                    .with_padding_top(10.0)
                    .with_padding_bottom(12.0)
                    .finish(),
            )
            .finish(),
    )
    .with_background_color(theme.surface_1())
    .with_border(Border::all(1.0).with_border_color(theme.outline()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
    .finish()
}
