//! The goal of the chat: the slim bar over the message box, its buttons, and
//! `/goal`. A goal is what the agent keeps working towards, turn after turn,
//! until it says it is reached or stuck, or the person pauses or removes it.

use std::collections::HashSet;

use dragent_host::chat::{ChatRequest, Goal, GoalState};
use warpui::elements::{
    Container, CrossAxisAlignment, Element, Expanded, Flex, Hoverable, MainAxisSize, ParentElement,
    Text,
};
use warpui::platform::Cursor;
use warpui::text_layout::ClipConfig;
use warpui::ViewContext;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::acts::Act;
use super::view::ChatTabView;
use super::welcome::{mouse, Look};
use crate::chat::actions::ChatAction;
use crate::chat::layout::{duration_words, first_line};
use crate::icons::{render_icon, AppIcon};
use crate::theme::type_scale;

/// The key under which the whole goal text is open.
const GOAL_TEXT: &str = "goal:text";

#[derive(Clone, Debug, PartialEq)]
pub enum GoalAct {
    Pause,
    Resume,
    Edit,
    Remove,
    /// A reached goal goes away.
    Dismiss,
    /// A stuck goal is tried again.
    TryAgain,
    /// Show the whole text, or one line again.
    OpenText,
}

fn row() -> Flex {
    Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
}

fn column(spacing: f32) -> Flex {
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(spacing)
}

fn words(
    look: &Look<'_>,
    content: String,
    size: f32,
    color: warpui_core::color::ColorU,
) -> Box<dyn Element> {
    Text::new(content, look.ui, size)
        .with_color(color)
        .soft_wrap(false)
        .with_clip(ClipConfig::ellipsis())
        .finish()
}

fn clickable(
    look: &Look<'_>,
    key: &str,
    body: Box<dyn Element>,
    action: ChatAction,
) -> Box<dyn Element> {
    let tell = look.tell.clone();
    Hoverable::new(mouse(look, key), move |_| body)
        .with_cursor(Cursor::PointingHand)
        .on_click(move |_, _, _| tell.act(Act::Row(action.clone())))
        .finish()
}

/// A quiet icon button with its tooltip.
fn button(
    look: &Look<'_>,
    key: &str,
    icon: AppIcon,
    name: String,
    act: GoalAct,
) -> Box<dyn Element> {
    let (theme, ui, tell) = (look.theme, look.ui, look.tell.clone());
    Hoverable::new(mouse(look, key), move |state| {
        let color = if state.is_hovered() {
            theme.main_text()
        } else {
            theme.sub_text()
        };
        let icon = Container::new(render_icon(icon, color, 13.0))
            .with_uniform_padding(4.0)
            .finish();
        crate::workspace::ide_chrome::tooltip_above(
            icon,
            state.is_hovered(),
            name.clone(),
            &theme,
            ui,
        )
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |_, _, _| tell.act(Act::Goal(act.clone())))
    .finish()
}

fn state_words(state: GoalState) -> String {
    match state {
        GoalState::Active => crate::i18n::translate("chat.goal.title", "Goal"),
        GoalState::Paused => crate::i18n::translate("chat.goal.paused", "Goal paused"),
        GoalState::Reached => crate::i18n::translate("chat.goal.reached-title", "Goal reached"),
        GoalState::Stuck => crate::i18n::translate("chat.goal.stuck-title", "Goal stuck"),
    }
}

fn worked(goal: &Goal, now_ms: i64) -> i64 {
    let running = match (goal.state, goal.since_ms) {
        (GoalState::Active, Some(since)) => (now_ms - since).max(0),
        _ => 0,
    };
    goal.worked_ms + running
}

/// The bar over the message box; `None` when the chat has no goal.
pub(super) fn render(
    look: &Look<'_>,
    goal: Option<&Goal>,
    now_ms: i64,
    open: &HashSet<String>,
) -> Option<Box<dyn Element>> {
    let goal = goal?;
    let theme = look.theme;
    let (icon, color) = match goal.state {
        GoalState::Active => (AppIcon::Star, theme.accent),
        GoalState::Paused => (AppIcon::Clock, theme.disabled_text()),
        GoalState::Reached => (AppIcon::CircleCheck, theme.ui_green()),
        GoalState::Stuck => (AppIcon::TriangleAlert, theme.ui_yellow()),
    };
    let time = duration_words(worked(goal, now_ms));
    let meta = match goal.turns {
        0 => time,
        turn => crate::i18n::translate_fmt(
            "chat.goal.meta",
            "{time} · turn {n}",
            &[("time", &time), ("n", &turn.to_string())],
        ),
    };
    let whole = open.contains(GOAL_TEXT);
    let text = first_line(&goal.text, 400);
    let line = row()
        .with_child(render_icon(icon, color, 13.0))
        .with_child(words(
            look,
            state_words(goal.state),
            type_scale::small(),
            theme.sub_text(),
        ))
        .with_child(
            Expanded::new(
                1.0,
                clickable(
                    look,
                    "goal-text",
                    words(look, text, type_scale::body(), theme.main_text()),
                    ChatAction::Toggle(GOAL_TEXT.into()),
                ),
            )
            .finish(),
        )
        .with_child(words(
            look,
            meta,
            type_scale::small(),
            theme.disabled_text(),
        ));
    let mut line = line;
    match goal.state {
        GoalState::Active => {
            let pause = crate::i18n::translate("chat.goal.pause", "Pause");
            let edit = crate::i18n::translate("chat.goal.edit", "Edit");
            let remove = crate::i18n::translate("chat.goal.remove", "Remove");
            line = line
                .with_child(button(
                    look,
                    "goal-pause",
                    AppIcon::Square,
                    pause,
                    GoalAct::Pause,
                ))
                .with_child(button(
                    look,
                    "goal-edit",
                    AppIcon::Edit,
                    edit,
                    GoalAct::Edit,
                ))
                .with_child(button(
                    look,
                    "goal-remove",
                    AppIcon::Trash,
                    remove,
                    GoalAct::Remove,
                ));
        }
        GoalState::Paused => {
            let resume = crate::i18n::translate("chat.goal.resume", "Resume");
            let edit = crate::i18n::translate("chat.goal.edit", "Edit");
            let remove = crate::i18n::translate("chat.goal.remove", "Remove");
            line = line
                .with_child(button(
                    look,
                    "goal-resume",
                    AppIcon::Play,
                    resume,
                    GoalAct::Resume,
                ))
                .with_child(button(
                    look,
                    "goal-edit",
                    AppIcon::Edit,
                    edit,
                    GoalAct::Edit,
                ))
                .with_child(button(
                    look,
                    "goal-remove",
                    AppIcon::Trash,
                    remove,
                    GoalAct::Remove,
                ));
        }
        GoalState::Reached => {
            let dismiss = crate::i18n::translate("chat.goal.dismiss", "Dismiss");
            line = line.with_child(button(
                look,
                "goal-dismiss",
                AppIcon::XClose,
                dismiss,
                GoalAct::Dismiss,
            ));
        }
        GoalState::Stuck => {
            let again = crate::i18n::translate("chat.goal.try-again", "Try again");
            let remove = crate::i18n::translate("chat.goal.remove", "Remove");
            line = line
                .with_child(button(
                    look,
                    "goal-again",
                    AppIcon::RefreshCw,
                    again,
                    GoalAct::TryAgain,
                ))
                .with_child(button(
                    look,
                    "goal-remove",
                    AppIcon::Trash,
                    remove,
                    GoalAct::Remove,
                ));
        }
    }
    let mut body = column(3.0).with_child(line.finish());
    if whole {
        body = body.with_child(
            Text::new(goal.text.clone(), look.ui, type_scale::body())
                .with_color(theme.main_text())
                .soft_wrap(true)
                .finish(),
        );
    }
    if let Some(note) = &goal.note {
        if !note.is_empty() {
            body = body.with_child(words(
                look,
                note.clone(),
                type_scale::small(),
                theme.sub_text(),
            ));
        }
    }
    Some(
        Container::new(body.finish())
            .with_horizontal_padding(12.0)
            .with_vertical_padding(7.0)
            .with_background_color(theme.surface_1())
            .with_border(Border::all(1.0).with_border_color(theme.card_edge()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(crate::theme::CARD_RADIUS)))
            .finish(),
    )
}

impl ChatTabView {
    /// A `/goal` command: set, pause, resume, clear, or edit what is there.
    pub(super) fn goal_command(&mut self, text: String, ctx: &mut ViewContext<Self>) {
        let goal = self.chat.chat().and_then(|chat| chat.more.goal.clone());
        let text = text.trim();
        if text.is_empty() {
            match goal {
                Some(goal) => self.goal_edit(&goal, ctx),
                None => {
                    self.notice = Some(crate::i18n::translate(
                        "chat.goal.write-one",
                        "Write the goal after /goal.",
                    ));
                }
            }
            return;
        }
        match text.to_ascii_lowercase().as_str() {
            "pause" => return self.goal_act(GoalAct::Pause, ctx),
            "resume" => return self.goal_act(GoalAct::Resume, ctx),
            "clear" | "remove" => return self.goal_act(GoalAct::Remove, ctx),
            _ => {}
        }
        match self.chat.id() {
            Some(chat) => self.ask(Some(chat), |chat| ChatRequest::SetGoal {
                chat,
                text: Some(text.to_string()),
            }),
            None => {
                let orders = self.chat.goal_first(text.to_string());
                self.carry_out(orders);
            }
        }
    }

    fn goal_edit(&mut self, goal: &Goal, ctx: &mut ViewContext<Self>) {
        let text = format!("/goal {}", goal.text);
        self.message_box
            .update(ctx, |message_box, ctx| message_box.insert_text(&text, ctx));
        self.focus_box(ctx);
    }

    pub(super) fn goal_act(&mut self, act: GoalAct, ctx: &mut ViewContext<Self>) {
        match act {
            GoalAct::Pause => self.ask(self.chat.id(), |chat| ChatRequest::PauseGoal {
                chat,
                paused: true,
            }),
            GoalAct::Resume | GoalAct::TryAgain => {
                self.ask(self.chat.id(), |chat| ChatRequest::PauseGoal {
                    chat,
                    paused: false,
                })
            }
            GoalAct::Remove | GoalAct::Dismiss => self.ask(self.chat.id(), |chat| {
                ChatRequest::SetGoal { chat, text: None }
            }),
            GoalAct::Edit => {
                if let Some(goal) = self.chat.chat().and_then(|chat| chat.more.goal.clone()) {
                    self.goal_edit(&goal, ctx);
                }
            }
            GoalAct::OpenText => {
                self.chat.toggle(GOAL_TEXT.into());
                ctx.notify();
            }
        }
        self.settle(ctx);
    }
}

#[cfg(test)]
mod tests {
    use dragent_host::chat::{Chat, ChatEvent, ChatState, TurnEnd};
    use uuid::Uuid;
    use warpui::{App, UpdateView, ViewAsRef};

    use crate::chat::from_events::{ChatCard, Conversation};
    use crate::chat::layout::Entry as Row;
    use crate::chat::tab::state::{ChatTab, Happened, News, Order, Page, SEEN_ALL};
    use crate::chat::tab::tests::{chat, entry, turns};
    use crate::chat::tab::view_tests::Screen;

    use super::*;

    fn goal(state: GoalState, note: Option<&str>) -> Goal {
        Goal {
            text: "Ship the tour".into(),
            state,
            started_ms: 0,
            worked_ms: 0,
            since_ms: None,
            turns: 1,
            note: note.map(str::to_string),
            resets_at_ms: None,
        }
    }

    fn with_goal(mut chat: Chat, state: GoalState) -> Chat {
        chat.more.goal = Some(goal(state, None));
        chat
    }

    #[test]
    fn a_goal_in_a_new_chat_is_set_once_the_chat_exists() {
        let mut tab = ChatTab::new("claude");
        assert_eq!(tab.goal_first("Ship it".into()), vec![Order::Create]);
        let orders = tab.created(chat(ChatState::Idle));
        assert!(
            matches!(orders.first(), Some(Order::Ask(ChatRequest::SetGoal { text: Some(text), .. })) if text == "Ship it"),
            "{orders:?}"
        );
    }

    #[test]
    fn a_goal_turn_is_quiet_but_its_end_is_not() {
        let mut tab = ChatTab::reopened(Uuid::from_u128(1), "claude", SEEN_ALL);
        let log = vec![
            entry(
                1,
                1,
                ChatEvent::You {
                    id: Uuid::from_u128(2),
                    text: "Go".into(),
                    files: Vec::new(),
                    steered: false,
                    from: None,
                },
            ),
            entry(2, 1, ChatEvent::TurnStarted),
            entry(
                3,
                1,
                ChatEvent::Goal {
                    goal: Some(goal(GoalState::Active, None)),
                },
            ),
        ];
        tab.take(News::Loaded(Page::new(
            "claude",
            log.into_iter().map(std::sync::Arc::new).collect(),
            false,
        )));
        tab.take(News::Entries(vec![entry(
            4,
            1,
            ChatEvent::TurnEnded {
                end: TurnEnd::Finished,
            },
        )]));
        // The goal's own turn: started with no message of the person.
        let mut quiet = tab.take(News::Entries(vec![entry(5, 2, ChatEvent::TurnStarted)]));
        // Its end comes later, on its own.
        quiet.extend(tab.take(News::Entries(vec![entry(
            6,
            2,
            ChatEvent::TurnEnded {
                end: TurnEnd::Finished,
            },
        )])));
        assert!(quiet.is_empty(), "{quiet:?}");
        let ended = tab.take(News::Entries(vec![entry(
            7,
            2,
            ChatEvent::Goal {
                goal: Some(goal(GoalState::Reached, Some("Tests pass"))),
            },
        )]));
        assert_eq!(
            ended,
            vec![Happened::Finished {
                reply: Some("Tests pass".into())
            }]
        );
    }

    #[test]
    fn goal_lines_are_quiet_and_a_goal_turn_says_it_continues() {
        let entries = vec![
            entry(1, 1, ChatEvent::TurnStarted),
            entry(
                2,
                1,
                ChatEvent::Goal {
                    goal: Some(goal(GoalState::Active, None)),
                },
            ),
            entry(
                3,
                1,
                ChatEvent::TurnEnded {
                    end: TurnEnd::Finished,
                },
            ),
            entry(4, 2, ChatEvent::TurnStarted),
        ];
        let conversation = Conversation::from_entries("Claude Code", &entries);
        let notes: Vec<String> = conversation
            .rows()
            .iter()
            .filter_map(|row| match row {
                Row::Card {
                    card: ChatCard::Note(text),
                    ..
                } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(notes, vec!["Goal set".to_string()]);
        let continued = conversation
            .rows()
            .iter()
            .filter(|row| matches!(row, Row::Woke { id, .. } if id.starts_with("goal:")))
            .count();
        assert_eq!(continued, 1);
    }

    #[test]
    fn goal_commands_ask_for_what_they_say() {
        App::test(dragent_assets::DragentAssets, |app| async move {
            let mut screen = Screen::open(app, turns(1), None);
            screen.until("loaded", |view, _| view.loaded()).await;
            screen.with(|view, ctx| view.goal_command("Ship it".into(), ctx));
            screen
                .until("the goal set", |_, host| {
                    host.requests().iter().any(|request| {
                        matches!(request, ChatRequest::SetGoal { text: Some(text), .. } if text == "Ship it")
                    })
                })
                .await;
            screen.with(|view, ctx| view.goal_act(GoalAct::Pause, ctx));
            screen
                .until("paused", |_, host| {
                    host.requests().iter().any(|request| {
                        matches!(request, ChatRequest::PauseGoal { paused: true, .. })
                    })
                })
                .await;
            screen.with(|view, ctx| view.goal_act(GoalAct::Resume, ctx));
            screen
                .until("resumed", |_, host| {
                    host.requests().iter().any(|request| {
                        matches!(request, ChatRequest::PauseGoal { paused: false, .. })
                    })
                })
                .await;
            screen.with(|view, ctx| view.goal_act(GoalAct::Remove, ctx));
            screen
                .until("removed", |_, host| {
                    host.requests()
                        .iter()
                        .any(|request| matches!(request, ChatRequest::SetGoal { text: None, .. }))
                })
                .await;
        });
    }

    #[test]
    fn slash_goal_alone_puts_the_goal_in_the_box() {
        App::test(dragent_assets::DragentAssets, |app| async move {
            let mut screen = Screen::open(app, turns(1), None);
            screen.until("loaded", |view, _| view.loaded()).await;
            screen.with(|view, ctx| {
                view.hear_news(
                    News::Chat(with_goal(chat(ChatState::Idle), GoalState::Paused)),
                    ctx,
                )
            });
            screen.with(|view, ctx| view.goal_command(String::new(), ctx));
            let text =
                screen.with(|view, ctx| view.message_box.as_ref(ctx).draft(ctx).text.clone());
            assert_eq!(text, "/goal Ship the tour");
            screen.with(|view, ctx| view.clear_for_test(ctx));
            screen.with(|view, ctx| view.hear_news(News::Chat(chat(ChatState::Idle)), ctx));
            screen.with(|view, ctx| view.goal_command(String::new(), ctx));
            let text =
                screen.with(|view, ctx| view.message_box.as_ref(ctx).draft(ctx).text.clone());
            assert_eq!(text, "");
            assert!(screen.with(|view, _| view.notice.is_some()));
        });
    }
}
