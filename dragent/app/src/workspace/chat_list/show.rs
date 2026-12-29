//! What the section shows: the last list read, with what this window knows
//! better by now laid over it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use dragent_host::conversations::{ConversationKey, Mark};
use dragent_host::now::Now;
use uuid::Uuid;
use warpui::{UpdateView, ViewContext};

use super::super::pane::WorkspacePane;
use super::super::view::WorkspaceView;
use super::super::worktree_status::WorktreeAgentStatus;
use super::{ChatRow, Shown};
use crate::chat::tab::looked::in_front;

/// Something the person did to a row, shown before the service answered.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Change {
    Title(String),
    /// Its agent looks for another title.
    NameAgain,
    Snoozed(Option<i64>),
    Done(bool),
    Gone,
}

#[derive(Clone, Debug)]
pub(super) struct Pending {
    pub id: u64,
    pub key: ConversationKey,
    /// The computer the row is on.
    pub computer: Option<String>,
    pub change: Change,
    /// The service did it. Lists asked for later have it.
    pub done_at: Option<u64>,
}

/// An agent open in this window.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Open {
    pub pane: Uuid,
    pub chat: Option<Uuid>,
    title: String,
    /// `None`: this window doesn't know.
    pub mark: Option<Mark>,
}

/// The agents open in this window, and the pane in front.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Live {
    pub open: Vec<Open>,
    pub front: Option<Uuid>,
    /// What the open ones are doing, by pane.
    pub now: HashMap<Uuid, Now>,
    /// Sessions of teams' workers, reached from their lead, and of automation
    /// runs, reached from the Automations page.
    pub workers: BTreeSet<Uuid>,
}

fn mark_of(status: &WorktreeAgentStatus) -> Mark {
    match status {
        WorktreeAgentStatus::Idle => Mark::Quiet,
        WorktreeAgentStatus::Review => Mark::Unread,
        WorktreeAgentStatus::Working { .. } => Mark::Working,
        WorktreeAgentStatus::Permission => Mark::NeedsYou,
        WorktreeAgentStatus::Failed => Mark::Failed,
    }
}

/// The same order as [`WorktreeAgentStatus::pick_higher`].
fn weight(mark: Mark) -> u8 {
    match mark {
        Mark::Quiet => 0,
        Mark::Unread => 1,
        Mark::Working => 2,
        Mark::Failed => 3,
        Mark::NeedsYou => 4,
    }
}

/// `rows`, newest first, with `pending` and `live` laid over them. `key_of`:
/// the row an open terminal's conversation is.
pub(super) fn laid_over(
    rows: &[ChatRow],
    pending: &[Pending],
    live: &Live,
    key_of: impl Fn(Uuid) -> ConversationKey,
) -> Shown {
    let key = |open: &Open| match open.chat {
        Some(chat) => ConversationKey::Chat(chat),
        None => key_of(open.pane),
    };
    let mut marks: HashMap<ConversationKey, Mark> = HashMap::new();
    for open in &live.open {
        if let Some(mark) = open.mark {
            let held = marks.entry(key(open)).or_insert(mark);
            if weight(mark) > weight(*held) {
                *held = mark;
            }
        }
    }
    let nows: HashMap<ConversationKey, &Now> = live
        .open
        .iter()
        .filter_map(|open| Some((key(open), live.now.get(&open.pane)?)))
        .collect();
    let front = live
        .front
        .and_then(|front| live.open.iter().find(|open| open.pane == front))
        .map(key);
    let without_rows: HashSet<ConversationKey> = live
        .workers
        .iter()
        .flat_map(|id| [ConversationKey::Chat(*id), ConversationKey::Terminal(*id), key_of(*id)])
        .collect();
    let mut shown = Shown::default();
    'rows: for row in rows {
        let key = row.conversation.key;
        if without_rows.contains(&key) {
            continue;
        }
        let mut row = row.clone();
        for pending in pending.iter().filter(|pending| pending.key == key) {
            match &pending.change {
                Change::Title(title) => row.conversation.title = title.clone(),
                Change::NameAgain => row.conversation.title = super::super::naming::being_named(),
                Change::Snoozed(until) => row.conversation.snoozed_until_ms = *until,
                Change::Done(done) => row.conversation.done = *done,
                Change::Gone => continue 'rows,
            }
        }
        if let Some(mark) = marks.get(&key) {
            row.conversation.mark = *mark;
        }
        if let Some(now) = nows.get(&key) {
            row.conversation.now = (*now).clone();
        }
        row.active = front == Some(key);
        if row.conversation.done {
            shown.done.push(row);
        } else {
            shown.rows.push(row);
        }
    }
    shown
}

impl WorkspaceView {
    /// After anything in the window changed: bring the section up to date,
    /// and read the list again when an agent opened, closed or reported
    /// something. Runs often: does nothing when nothing changed.
    pub(crate) fn sync_chat_list(&self, ctx: &mut ViewContext<Self>) {
        self.look_at_front_agent(ctx);
        let live = self.live_conversations(ctx);
        let folded = self
            .left_panel_view
            .read(ctx, |panel, _| panel.chats_folded);
        let reader = &self.chat_list.reader;
        let unfolded = reader.folded.replace(folded) && !folded;
        let before = reader.live.replace(live.clone());
        if !folded && (unfolded || before.open != live.open) {
            self.refresh_chat_list_soon(ctx);
        }
        if before == live && !reader.stale.replace(false) {
            return;
        }
        let now = laid_over(&reader.rows, &reader.pending, &live, |pane| {
            reader.key_of(pane)
        });
        if *self.chat_list.shown.borrow().as_ref() == now {
            return;
        }
        let now = Rc::new(now);
        self.chat_list.shown.replace(now.clone());
        ctx.update_view(&self.left_panel_view, |panel, ctx| {
            panel.chats = now;
            ctx.notify();
        });
    }

    /// The person is looking at the terminal agent in front: what it finished
    /// is seen.
    fn look_at_front_agent(&self, ctx: &mut ViewContext<Self>) {
        let Some(front) = self.pane_in_front(ctx).filter(|_| in_front(ctx)) else {
            return;
        };
        let news = self.left_panel_view.read(ctx, |panel, _| {
            let mut agents = panel.tabs.iter().flat_map(|tab| &tab.agents);
            agents.any(|agent| {
                agent.pane_id == front
                    && agent.cli
                    && matches!(
                        agent.status,
                        WorktreeAgentStatus::Review | WorktreeAgentStatus::Failed
                    )
            })
        });
        if news {
            ctx.update_view(&self.left_panel_view, |panel, ctx| {
                panel.acknowledge_pane_activity(front);
                ctx.notify();
            });
        }
    }

    /// The pane the person sees, unless a whole screen covers it.
    fn pane_in_front(&self, ctx: &ViewContext<Self>) -> Option<Uuid> {
        if self.full_window_screen() || self.kanban_open || self.project_start_visible {
            return None;
        }
        self.tabs
            .iter()
            .find(|tab| tab.id == self.active_tab_id)
            .filter(|tab| !tab.pane.is_settings())
            .map(|tab| tab.pane.pane_uuid(ctx))
    }

    fn live_conversations(&self, ctx: &ViewContext<Self>) -> Live {
        let agents: HashMap<Uuid, Option<Mark>> = self.left_panel_view.read(ctx, |panel, _| {
            let agents = panel.tabs.iter().flat_map(|tab| &tab.agents);
            agents
                .map(|agent| {
                    let mark = mark_of(&agent.status);
                    let known = agent.activity_known || mark != Mark::Quiet;
                    (agent.pane_id, known.then_some(mark))
                })
                .collect()
        });
        let mut now: HashMap<Uuid, Now> = self.left_panel_view.read(ctx, |panel, _| {
            let agents = panel.tabs.iter().flat_map(|tab| &tab.agents);
            let known = agents.filter(|agent| agent.activity_known && agent.cli);
            known.map(|agent| (agent.pane_id, agent.now.now.clone())).collect()
        });
        let mut open: Vec<Open> = self
            .surfaces()
            .flat_map(|(_, panes)| panes)
            .filter_map(|tab| match &tab.pane {
                WorkspacePane::Chat(chat) => {
                    let (pane, id, title) = chat.read(ctx, |chat, _| {
                        (chat.pane_uuid(), chat.chat_id(), chat.title())
                    });
                    now.insert(pane, chat.read(ctx, |chat, _| chat.now().clone()));
                    let stop = self.agent_stop_state.get(&pane);
                    let mark = mark_of(&super::super::chat_tabs::status(chat, stop, ctx));
                    id.map(|id| Open {
                        pane,
                        chat: Some(id),
                        title,
                        mark: Some(mark),
                    })
                }
                WorkspacePane::Terminal(_) => {
                    let pane = tab.pane.pane_uuid(ctx);
                    let mark = *agents.get(&pane)?;
                    Some(Open {
                        pane,
                        chat: None,
                        title: String::new(),
                        mark,
                    })
                }
                _ => None,
            })
            .collect();
        // The surface in front comes first in the window: not news.
        open.sort_by_key(|open| open.pane);
        Live {
            open,
            front: self.pane_in_front(ctx),
            now,
            workers: crate::teams::sidebar::worker_sessions(
                &self.coordination_groups,
                &crate::teams::workers::all(),
            )
            .into_iter()
            .chain(crate::automations::rows::all().sessions())
            .collect(),
        }
    }
}

#[cfg(test)]
impl Open {
    pub(super) fn terminal(pane: Uuid, mark: Option<Mark>) -> Self {
        Open {
            pane,
            chat: None,
            title: String::new(),
            mark,
        }
    }

    pub(super) fn a_chat(chat: Uuid, pane: Uuid, mark: Mark) -> Self {
        Open {
            pane,
            chat: Some(chat),
            title: String::new(),
            mark: Some(mark),
        }
    }
}
