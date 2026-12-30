//! The Agent chat tab itself, on a made-up host: one state per scene.

use std::path::Path;
use std::sync::Arc;

use dragent_host::chat::{
    Access, Chat, ChatAnswer, ChatEvent, ChatNews, ChatRequest, ChatState, Entry, Goal, GoalState,
    Handing, More, Passed, TurnEnd, Waiting,
};
use dragent_host::client::ChatFollow;
use uuid::Uuid;
use warpui::elements::{
    Align, ChildView, ConstrainedBox, Container, Element, ParentElement, Stack,
};
use warpui::ViewContext;

use super::Preview;
use crate::chat::tab::link::Host;
use crate::chat::tab::view::Opening;
use crate::chat::tab::{close_prompt, Address, ChatTabView};
use crate::theme::Theme;

struct Sample {
    state: &'static str,
}

impl Sample {
    fn goal(&self) -> Option<Goal> {
        let state = match self.state {
            "goal_active" | "goal_narrow" => GoalState::Active,
            "goal_paused" => GoalState::Paused,
            "goal_reached" => GoalState::Reached,
            "goal_stuck" => GoalState::Stuck,
            _ => return None,
        };
        Some(Goal {
            text: "Ship the tour with tests and a changelog entry".into(),
            state,
            started_ms: 0,
            worked_ms: 84_000,
            since_ms: None,
            turns: 3,
            note: match state {
                GoalState::Paused => Some("You paused the goal.".into()),
                GoalState::Reached => Some("All the tests pass.".into()),
                GoalState::Stuck => Some("The API key is missing.".into()),
                GoalState::Active => None,
            },
            resets_at_ms: None,
        })
    }

    fn chat(&self) -> Chat {
        let state = match self.state {
            "approval" => ChatState::NeedsYou,
            "waiting" | "close" | "work_done" | "work_answers" => ChatState::Working,
            "sign_in" => ChatState::NeedsSignIn,
            _ => ChatState::Idle,
        };
        let waiting = |id, text: &str| Waiting {
            id: Uuid::from_u128(id),
            text: text.into(),
            files: Vec::new(),
            from: None,
        };
        Chat {
            id: Uuid::from_u128(7),
            workspace: None,
            folder: "/work/acme-app".into(),
            agent: "claude".into(),
            account: "system".into(),
            session: None,
            title: "Shorten the tour".into(),
            model: None,
            effort: None,
            access: Access::Full,
            created_at_ms: 0,
            updated_at_ms: 0,
            state,
            waiting: if self.state == "waiting" {
                vec![
                    waiting(1, "Then update the changelog"),
                    waiting(2, "And bump the version"),
                ]
            } else {
                Vec::new()
            },
            paused: None,
            sign_ins: if self.state == "workflow" { vec!["linear".into()] } else { Vec::new() },
            more: More {
                goal: self.goal(),
                ..Default::default()
            },
        }
    }
}

impl Host for Sample {
    fn chat(&self, _: ChatRequest) -> Result<ChatAnswer, String> {
        let mut log = match self.state {
            "waiting" | "close" | "work_done" | "work_answers" => super::chat_rows::running(),
            "approval" => super::chat_rows::approval(),
            "sign_in" => super::chat_rows::failed(),
            "form" => super::chat_work::form(),
            "plan" => super::chat_work::plan(),
            "workflow" => super::chat_work::workflow(),
            "agents" | "inside" | "jobs" => super::chat_work::agents(),
            "comment" | "commented" => super::chat_rows::commented(),
            "asks" | "asks_picked" => super::chat_rows::asks(false),
            "asks_answered" => super::chat_rows::asks(true),
            "narrow" | "find" | "reading" | "go_back" | "undo_question" => super::chat_rows::several(),
            "hand_over_limit" => {
                let mut log = super::chat_rows::finished();
                let (seq, turn, at) = last_of(&log.entries);
                log.entries.push(Entry {
                    seq: seq + 1,
                    turn: turn + 1,
                    at_ms: at,
                    event: ChatEvent::You {
                        id: Uuid::from_u128(99),
                        text: "Then update the changelog too".into(),
                        files: Vec::new(),
                        steered: false,
                        from: None,
                    },
                });
                log.entries.push(Entry {
                    seq: seq + 2,
                    turn: turn + 1,
                    at_ms: at,
                    event: ChatEvent::TurnStarted,
                });
                log.entries.push(Entry {
                    seq: seq + 3,
                    turn: turn + 1,
                    at_ms: at,
                    event: ChatEvent::Text {
                        reply: "r".into(),
                        text: "On it — ".into(),
                    },
                });
                log.entries.push(Entry {
                    seq: seq + 4,
                    turn: turn + 1,
                    at_ms: at,
                    event: ChatEvent::TurnEnded {
                        end: TurnEnd::LimitReached {
                            message: "Usage limit reached".into(),
                            resets_at_ms: Some(chrono::Utc::now().timestamp_millis() + 26 * 3_600_000),
                        },
                    },
                });
                log
            }
            "handed_over" | "handed_over_open" => {
                let mut log = super::chat_rows::finished();
                let (seq, turn, at) = last_of(&log.entries);
                log.entries.push(Entry {
                    seq: seq + 1,
                    turn,
                    at_ms: at,
                    event: ChatEvent::HandedOver {
                        from: "claude".into(),
                        to: "codex".into(),
                        more: Some(Handing {
                            from_model: Some("claude-opus-4-6".into()),
                            to_model: Some("gpt-5.4".into()),
                            passed: Passed {
                                messages: 12,
                                replies: 9,
                                steps: 34,
                                tasks: 3,
                                files: 6,
                                goal: true,
                                subagents: 3,
                                left_out: 4,
                                ..Default::default()
                            },
                            ..Default::default()
                        }),
                    },
                });
                log.entries.push(Entry {
                    seq: seq + 2,
                    turn: turn + 1,
                    at_ms: at,
                    event: ChatEvent::You {
                        id: Uuid::from_u128(100),
                        text: "And the changelog".into(),
                        files: Vec::new(),
                        steered: false,
                        from: None,
                    },
                });
                log.entries.push(Entry {
                    seq: seq + 3,
                    turn: turn + 1,
                    at_ms: at,
                    event: ChatEvent::TurnStarted,
                });
                log.entries.push(Entry {
                    seq: seq + 4,
                    turn: turn + 1,
                    at_ms: at,
                    event: ChatEvent::Text {
                        reply: "r".into(),
                        text: "I picked this up from the conversation so far and updated the changelog.".into(),
                    },
                });
                log.entries.push(Entry {
                    seq: seq + 5,
                    turn: turn + 1,
                    at_ms: at,
                    event: ChatEvent::TurnEnded { end: TurnEnd::Finished },
                });
                log
            }
            _ => super::chat_rows::finished(),
        };
        if let Some(goal) = self.goal() {
            let (seq, turn, at) = last_of(&log.entries);
            log.entries.push(Entry {
                seq: seq + 1,
                turn,
                at_ms: at,
                event: ChatEvent::Goal { goal: Some(goal) },
            });
        }
        // As if it had just happened, so the running clock is short.
        let last = log.entries.last().map_or(0, |entry| entry.at_ms);
        let shift = chrono::Utc::now().timestamp_millis() - last - 12_000;
        for entry in &mut log.entries {
            entry.at_ms += shift;
        }
        Ok(ChatAnswer::Entries {
            entries: log.entries,
            more: self.state == "conversation",
        })
    }

    fn follow(
        &self,
        _: Uuid,
        _: u64,
        follow: &ChatFollow,
        on_news: &mut dyn FnMut(ChatNews),
    ) -> Result<(), String> {
        on_news(ChatNews::Chat(self.chat()));
        while !follow.is_stopped() {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        Ok(())
    }

    fn account(&self, _: &str, _: &Path) -> Result<String, String> {
        Ok("system".into())
    }

    fn installed(&self, _: &str) -> bool {
        self.state != "not_installed"
    }
}

fn last_of(entries: &[Entry]) -> (u64, u64, i64) {
    entries
        .last()
        .map_or((0, 1, 0), |entry| (entry.seq, entry.turn, entry.at_ms))
}

/// A team at work, for a chat that leads it.
fn sample_crew() -> crate::chat::workers::Crew {
    use crate::chat::workers::{Crew, Standing, Worker};
    let now = chrono::Utc::now().timestamp_millis();
    let worker = |agent: &str, title: &str, doing: &str, standing, seconds: i64, took: Option<i64>| Worker {
        team: "team-1".into(),
        task: title.into(),
        asks: (standing == Standing::NeedsYou).then(|| "npm install nodemailer".to_string()),
        ended_ms: took.map(|took| now - (seconds - took) * 1_000),
        session: title.into(),
        folder: None,
        agent: agent.into(),
        title: title.into(),
        doing: doing.into(),
        standing,
        started_ms: now - seconds * 1_000,
    };
    Crew {
        team: "team-1".into(),
        running: true,
        done: 2,
        total: 7,
        messages: 1,
        workers: vec![
            worker("codex", "Build the invite endpoint", "working", Standing::Working, 46, None),
            worker("claude", "Invite form in the settings page", "asking the lead", Standing::Working, 44, None),
            worker("opencode", "Send the invitation email", "waiting for your approval", Standing::NeedsYou, 45, None),
            worker("claude", "Database table for invites", "Invites are stored, with their expiry date.", Standing::Done, 70, Some(18)),
            worker("codex", "Check the invites table", "asked for changes", Standing::Done, 52, Some(6)),
        ],
        asks: Vec::new(),
        over: None,
    }
}

fn width_of(state: &str) -> f32 {
    if matches!(state, "narrow" | "goal_narrow") {
        380.0
    } else {
        900.0
    }
}

impl Preview {
    pub(super) fn prepare_chat_tab(
        &mut self,
        state: &'static str,
        dark: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        // Made in the other theme, then changed: what the person sees when
        // they switch while a chat is open.
        let (before, theme) = if dark {
            (Theme::light(), Theme::dark())
        } else {
            (Theme::dark(), Theme::light())
        };
        let (ui, mono) = (self.ui, self.code);
        // The capture is a view's first frame, before it measured itself.
        crate::chat::tab::note_width(width_of(state));
        let fresh = matches!(
            state,
            "welcome"
                | "not_installed"
                | "share_panel"
                | "share_shared"
                | "share_guest"
                | "share_guest_write"
        );
        let view = ctx.add_typed_action_view(move |ctx| {
            let opening = Opening {
                pane_uuid: Uuid::from_u128(70),
                folder: "/work/acme-app".into(),
                project_root: None,
                address: Address {
                    chat: (!fresh).then(|| Uuid::from_u128(7)),
                    agent: "claude".into(),
                    reading: None,
                    seen: 0,
                },
            };
            let mut view =
                ChatTabView::new(opening, Arc::new(Sample { state }), before, ui, mono, ctx);
            view.set_theme(theme, ctx);
            view.preview_controls(state, ctx);
            if state == "account" {
                view.needs_account(ctx);
            }
            if state == "side" {
                view.preview_side(ctx);
            }
            if state == "crew" {
                view.show_crews(vec![sample_crew()], ctx);
            }
            if state == "crew_over" {
                let mut crew = sample_crew();
                (crew.running, crew.done, crew.messages) = (false, crew.total, 0);
                for worker in &mut crew.workers {
                    worker.standing = crate::chat::workers::Standing::Done;
                    worker.asks = None;
                    worker.ended_ms = worker.ended_ms.or(Some(worker.started_ms + 40_000));
                    worker.doing = "It works, and its tests pass.".into();
                }
                crew.over = Some(crate::chat::workers::Over {
                    team: crew.team.clone(),
                    said: "All 7 tasks finished.".into(),
                    at_ms: chrono::Utc::now().timestamp_millis(),
                });
                view.show_crews(vec![crew], ctx);
            }
            if state.starts_with("share_") {
                view.preview_share(state, ctx);
            }
            view
        });
        // The pill's preview helpers exist only in debug builds.
        #[cfg(debug_assertions)]
        {
            self.dictation_pill = state.strip_prefix("dictate_").map(|what| {
                use crate::voice::live::{Live, Phase};
                let place = view.read(ctx, |view, _| view.box_id());
                let (phase, words) = match what {
                    "download" => (Phase::Downloading { model: "Parakeet Unified".into(), percent: 43 }, ""),
                    "finishing" => (Phase::Finishing, ""),
                    "failed" => (Phase::Note { text: crate::voice::try_again_notice(), failed: true }, ""),
                    "review" => (Phase::Listening, "Rename the export button and add a test for it"),
                    _ => (Phase::Listening, ""),
                };
                ctx.add_typed_action_view(move |ctx| {
                    let mut pill = crate::voice::pill::DictationPill::new(ctx);
                    pill.show(Live::drawn(place, phase, words), theme, ui);
                    pill
                })
            });
        }
        self.chat_tab = Some(view);
    }

    pub(super) fn chat_tab_preview(&self, state: &str, dark: bool, app: &warpui::AppContext) -> Box<dyn Element> {
        let theme = if dark { Theme::dark() } else { Theme::light() };
        let Some(view) = &self.chat_tab else {
            return warpui::elements::Empty::new().finish();
        };
        let width = width_of(state);
        let mut root: Box<dyn Element> = ConstrainedBox::new(
            Container::new(ChildView::new(view).finish())
                .with_background_color(theme.pane_surface())
                .finish(),
        )
        .with_width(width)
        .with_height(720.0)
        .finish();
        if let Some(pill) = &self.dictation_pill {
            root = crate::voice::pill::over(root, pill, &theme, self.ui, app);
        }
        if state == "close" {
            let mut stack = Stack::new().with_child(root);
            stack.add_child(close_prompt::render(
                &["Claude Code".to_string()],
                &theme,
                self.ui,
                Default::default(),
                std::rc::Rc::new(|_, _| {}),
            ));
            root = ConstrainedBox::new(stack.finish())
                .with_width(width)
                .with_height(720.0)
                .finish();
        }
        Align::new(root).finish()
    }
}
