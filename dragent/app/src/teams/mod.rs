//! The Teams page: this organisation's teams, and one team's plan, its
//! workers and its messages, kept up to date while the page is open. It
//! reads the background service's team store (`dragent_host::team`) and
//! acts through the same operations the `dragent` command runs, as the
//! person (`cli::team`).

mod board;
pub(crate) mod crew;
pub(crate) mod efforts;
pub(crate) mod live_models;
pub(crate) mod model_news;
pub(crate) mod usual_model;
pub(crate) mod models;
mod page;
pub(crate) mod prompts;
pub(crate) mod sidebar;
mod summary;
mod view;
pub(crate) mod workers;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use dragent_host::team::{Party, TaskStatus, Team, TeamRequest, TeamResponse, TeamSummary};
use dragent_host::HostClient;
use serde_json::json;
use warpui::elements::ClippedScrollStateHandle;
use warpui::fonts::FamilyId;
use warpui::r#async::Timer;
use warpui::{
    AppContext, Element, Entity, EntityId, TypedActionView, UpdateView, View, ViewContext,
    ViewHandle,
};
use warpui_core::elements::MouseStateHandle;

use crate::theme::Theme;
use crate::workspace::{InputEditor, InputMode};

/// How often an open page looks again.
const REFRESH: Duration = Duration::from_secs(2);

/// What a running worker's agent is doing, from its hook reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WorkerState {
    Working,
    /// Waiting at an approval prompt: the person's to answer.
    NeedsApproval,
    /// Waiting at an approval prompt its lead answers.
    AsksLead,
    /// Its turn ended.
    Idle,
    /// Its agent doesn't report, or isn't running.
    Unknown,
}

#[derive(Clone, Debug)]
pub enum TeamsAction {
    Select(String),
    /// Which coordinations the list shows.
    Filter(ListFilter),
    /// The selected one's Overview or Activity.
    Tab(DetailTab),
    /// Show the lead's terminal.
    OpenLead,
    /// Show the terminal of the worker on this task.
    OpenWorker(String),
    /// Wake a sleeping agent (its session's pane) through the wake request
    /// the sleep sweep answers.
    Wake(String),
    /// Open or close a task's details, or the lead's message.
    ToggleDetails(String),
    AskStop,
    CancelStop,
    ConfirmStop,
    CancelTask(String),
    /// Send what's in the message box to the lead.
    Send,
    /// Start or stop dictating into the message box.
    ToggleVoice,
    /// The dictation shortcut.
    Dictate,
    /// Fold the coordinations list away, or bring it back.
    ToggleList,
    /// A one-click answer to the lead that isn't a reply to a message
    /// (its turn ended asking, in its terminal).
    Say(String),
    /// The person clicked one of the answers a question to them offers:
    /// it goes to the lead as their answer.
    Choose {
        message: u64,
        choice: String,
    },
    /// Answer an agent's permission prompt from the page: allow (Enter)
    /// or deny (Esc). `task` is the worker's; none is the lead's.
    Approve {
        task: Option<String>,
        allow: bool,
    },
    /// How many workers of one agent may run at once.
    SetParallel(u32),
    /// Whether tasks start on their own once what they wait for is done.
    SetAutoStart(bool),
    SetLeadAnswers(bool),
    ChooseTaskModel(String),
    SetTaskModel {
        task: String,
        agent: crate::workspace::PromptAgent,
        model: Option<String>,
    },
    CloseModelPicker,
    ClearModelSearch,
    BrowseModelTab(models::ModelTab),
    ToggleModelFavorite(crate::settings::AgentModelFavorite),
    /// Start another agent as lead, the last one having stopped.
    StartNewLead,
    /// "Carry on" on the lead's waiting card: close it, sending nothing.
    DismissLeadWaiting,
    AskCleanUp,
    CancelCleanUp,
    ConfirmCleanUp,
    /// Delete a coordination that's over: ask first, then close its
    /// workers' tabs and workspaces (their worktrees removed) and take it
    /// off the list. The lead's tab and workspace stay, as ordinary ones.
    AskDelete,
    CancelDelete,
    ConfirmDelete,
    /// Board: open the new-task form, close it, add the task.
    StartAddTask,
    CancelAddTask,
    AddTask,
    ChooseNewTaskAgent(String),
    ToggleNewTaskAfter(String),
    /// Start a ready task now (when tasks don't start on their own).
    StartTask(String),
    /// Show a task's details on the Overview.
    ShowTask(String),
}

#[derive(Clone, Debug)]
pub enum TeamsEvent {
    /// Show the tab holding this agent session (else its workspace).
    OpenPane {
        pane: String,
        workspace: Option<PathBuf>,
    },
    /// Start `agent` in `cwd` on `prompt`, as the new lead of `team`.
    NewLead {
        team: String,
        agent: String,
        model: Option<String>,
        cwd: PathBuf,
        prompt: String,
    },
    /// Close these worktrees' workspaces and remove the worktrees (their
    /// branches stay); `project` is the repository they belong to.
    CleanUp {
        project: PathBuf,
        remove: Vec<PathBuf>,
    },
    /// A coordination is being deleted: close its workers' tabs (sessions
    /// `workers`) and these worktrees' workspaces, removing the worktrees
    /// even with uncommitted work (the person confirmed). The lead's tab
    /// and workspace are never among them.
    Delete {
        project: PathBuf,
        remove: Vec<PathBuf>,
        workers: Vec<String>,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ListFilter {
    #[default]
    All,
    /// Planning or at work.
    Active,
    /// Done or stopped.
    Finished,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DetailTab {
    #[default]
    Overview,
    /// The tasks as cards in columns by where they are.
    Board,
    Activity,
}

/// The lead's agent, as the page sees it.
#[derive(Clone, Debug, Default)]
pub(crate) struct LeadState {
    /// What it's doing; `None` when it isn't running.
    pub(crate) state: Option<WorkerState>,
    /// Put to sleep to save memory: it isn't running, and wakes on request.
    /// The pane it sleeps in (the lead's recorded pane, else the one found
    /// from its terminal), which the page's Wake button wakes.
    pub(crate) asleep: Option<String>,
    /// Where it ran: a new lead starts there.
    pub(crate) cwd: Option<PathBuf>,
}

/// What cleaning up a finished team would do.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Cleanup {
    /// Worktrees that go, by task; their branches stay.
    pub(crate) remove: Vec<(String, PathBuf)>,
    /// Worktrees with uncommitted changes: left alone.
    pub(crate) dirty: Vec<(String, PathBuf)>,
    /// The final tasks' worktrees, kept to look at the result.
    pub(crate) keep: Vec<(String, PathBuf)>,
}

/// What one look at the store found.
struct Loaded {
    teams: Vec<TeamSummary>,
    team: Option<Team>,
    workers: HashMap<String, WorkerState>,
    asleep_workers: std::collections::HashSet<String>,
    lead: LeadState,
    cleanup: Option<Cleanup>,
    replies: AgentReplies,
}

/// The last thing each agent said, as a person would read it.
#[derive(Clone, Debug, Default)]
pub(crate) struct AgentReplies {
    pub(crate) lead: Option<String>,
    /// When the lead said it (its turn's end).
    pub(crate) lead_at: Option<u64>,
    pub(crate) tasks: HashMap<String, String>,
}

pub struct TeamsView {
    pub(crate) view_id: EntityId,
    pub(crate) ui_font: FamilyId,
    pub(crate) mono_font: FamilyId,
    pub(crate) theme: Theme,
    visible: bool,
    pub(crate) teams: Vec<TeamSummary>,
    pub(crate) selected: Option<String>,
    pub(crate) team: Option<Team>,
    pub(crate) workers: HashMap<String, WorkerState>,
    /// Tasks whose worker agent is asleep (local teams only).
    pub(crate) asleep_workers: std::collections::HashSet<String>,
    pub(crate) lead: LeadState,
    pub(crate) cleanup: Option<Cleanup>,
    pub(crate) replies: AgentReplies,
    /// Tasks showing their details, and the lead's full message under `LEAD`.
    pub(crate) expanded: std::collections::HashSet<String>,
    pub(crate) confirm_cleanup: bool,
    /// What deleting the coordination would remove, while the person decides.
    pub(crate) confirm_delete: Option<DeletePlan>,
    /// The first look hasn't come back yet.
    pub(crate) loading: bool,
    pub(crate) error: Option<String>,
    pub(crate) confirm_stop: bool,
    pub(crate) message_editor: ViewHandle<InputEditor>,
    pub(crate) message: String,
    pub(crate) model_task: Option<String>,
    pub(crate) model_tab: models::ModelTab,
    pub(crate) model_editor: ViewHandle<InputEditor>,
    pub(crate) model_query: String,
    pub(crate) model_scroll: ClippedScrollStateHandle,
    pub(crate) sending: bool,
    /// Dictation into the message box, as the new workspace's prompt has.
    voice_session: Option<crate::voice::VoiceSession>,
    pub(crate) voice_ui: crate::voice::VoiceUiState,
    voice_gen: u64,
    pub(crate) voice_spin: usize,
    /// "Start a new lead" was pressed: when, while the new lead comes up.
    pub(crate) starting_lead: Option<std::time::Instant>,
    /// The lead's waiting card closed with "Carry on": the team, and when the
    /// lead said what it showed (a newer word from the lead shows again).
    pub(crate) dismissed_waiting: Option<(String, u64)>,
    pub(crate) lead_spin: usize,
    voice_fold: crate::voice::fold::VoiceFold,
    voice_pending: Option<String>,
    /// What dictation has to say (heard words awaiting a confirm, a failure).
    pub(crate) voice_notice: Option<String>,
    generation: u64,
    refresh_scheduled: bool,
    pub(crate) filter: ListFilter,
    /// The list is folded to a narrow rail, leaving the room to the chosen one.
    pub(crate) list_collapsed: bool,
    pub(crate) tab: DetailTab,
    /// The page's width, as the workspace last laid it out: a narrow page
    /// folds the info column under the header.
    pub(crate) width: std::cell::Cell<f32>,
    pub(crate) mouse: RefCell<HashMap<String, MouseStateHandle>>,
    pub(crate) list_scroll: ClippedScrollStateHandle,
    pub(crate) detail_scroll: ClippedScrollStateHandle,
    /// A long message from the lead scrolls inside its card.
    pub(crate) card_scroll: ClippedScrollStateHandle,
    pub(crate) rail_scroll: ClippedScrollStateHandle,
    /// The Board's new-task form.
    pub(crate) adding_task: bool,
    pub(crate) adding_busy: bool,
    pub(crate) task_title_editor: ViewHandle<InputEditor>,
    pub(crate) task_prompt_editor: ViewHandle<InputEditor>,
    pub(crate) new_task_agent: Option<String>,
    pub(crate) new_task_after: Vec<String>,
    /// The Board scrolls sideways when its columns don't fit.
    pub(crate) board_scroll: ClippedScrollStateHandle,
    /// Each Board column scrolls on its own.
    pub(crate) column_scrolls: [ClippedScrollStateHandle; 5],
}

impl Entity for TeamsView {
    type Event = TeamsEvent;
}

/// Every team, the chosen one (else the most recently active) in full, and
/// what its workers' agents are doing. The person's messages count as read
/// once they're on screen.
fn load(selected: Option<String>) -> Result<Loaded, String> {
    let teams = crate::team_source::list()?;
    if let Some(id) = selected
        .as_deref()
        .filter(|id| crate::team_source::split(id).0.is_some())
    {
        // A disconnected host must never select or act on a local team.
        crate::team_source::client(id)?;
        if !teams.iter().any(|team| team.id == id) {
            return Err(
                crate::i18n::translate("teams.load.ssh-refresh-failed", "Couldn't refresh the selected SSH team. Reconnect its machine to continue.").into(),
            );
        }
    }
    let chosen = selected
        .filter(|id| teams.iter().any(|team| &team.id == id))
        .or_else(|| teams.first().map(|team| team.id.clone()));
    let client = crate::team_source::client(chosen.as_deref().unwrap_or_default())?;
    let machine = chosen
        .as_deref()
        .and_then(|id| crate::team_source::split(id).0)
        .map(str::to_owned);
    let team = match chosen {
        Some(id) => match client.team(TeamRequest::Get {
            team: crate::team_source::split(&id).1.to_string(),
        })? {
            TeamResponse::Team(team) => {
                if team.unread(&Party::User) > 0 {
                    let _ = client.team(TeamRequest::Inbox {
                        team: crate::team_source::split(&id).1.to_string(),
                        party: Party::User,
                        all: false,
                        peek: false,
                    });
                }
                Some(match &machine {
                    Some(machine) => crate::team_source::display_team(*team, machine),
                    None => *team,
                })
            }
            _ => None,
        },
        None => None,
    };
    let (workers, lead) = if let (Some(machine), Some(team)) = (&machine, &team) {
        remote_states(&client, team, machine)?
    } else {
        let lead = team
            .as_ref()
            .map(|team| lead_state(&client, team))
            .unwrap_or_default();
        let led = team.as_ref().is_some_and(|team| leads_prompts(team, &lead));
        let now = now_ms();
        let workers = team
            .as_ref()
            .map(|team| {
                team.tasks
                    .iter()
                    .filter(|task| matches!(task.status, TaskStatus::Running | TaskStatus::Blocked))
                    .filter_map(|task| {
                        let (state, since) =
                            worker_report(task.worker.as_ref()?.pane.as_deref()?);
                        Some((task.id.clone(), prompts::seen(state, since, led, now)))
                    })
                    .collect()
            })
            .unwrap_or_default();
        (workers, lead)
    };
    let cleanup = team.as_ref().and_then(cleanup);
    // Session files only describe agents on this computer.
    let replies = team
        .as_ref()
        .filter(|_| machine.is_none())
        .map(agent_replies)
        .unwrap_or_default();
    // Asleep workers are read from their session files, so only on this computer too.
    let asleep_workers = team
        .as_ref()
        .filter(|_| machine.is_none())
        .map(|team| {
            team.tasks
                .iter()
                // Only workers kept on a task: a finished one's may sleep.
                .filter(|task| matches!(task.status, TaskStatus::Running | TaskStatus::Blocked))
                .filter(|task| {
                    task.worker
                        .as_ref()
                        .and_then(|worker| worker.pane.as_deref())
                        .and_then(|pane| uuid::Uuid::parse_str(pane).ok())
                        .is_some_and(dragent_host::agent_sessions::is_asleep)
                })
                .map(|task| task.id.clone())
                .collect()
        })
        .unwrap_or_default();
    Ok(Loaded {
        teams,
        team,
        workers,
        asleep_workers,
        lead,
        cleanup,
        replies,
    })
}

fn agent_replies(team: &Team) -> AgentReplies {
    let full = |member: Option<&dragent_host::team::Member>| {
        let pane = uuid::Uuid::parse_str(member?.pane.as_deref()?).ok()?;
        dragent_host::agent_sessions::load_reply(pane)
    };
    let reply = |member: Option<&dragent_host::team::Member>| full(member).map(|reply| reply.text);
    let lead = full(team.lead.as_ref());
    AgentReplies {
        lead_at: lead.as_ref().map(|reply| reply.at_ms),
        lead: lead.map(|reply| reply.text),
        tasks: team
            .tasks
            .iter()
            .filter(|task| task.status.is_finished())
            .filter_map(|task| Some((task.id.clone(), reply(task.worker.as_ref())?)))
            .collect(),
    }
}

/// Read session state from its owner; local session files never describe SSH agents.
fn remote_states(
    client: &HostClient,
    team: &Team,
    machine: &str,
) -> Result<(HashMap<String, WorkerState>, LeadState), String> {
    let panes: Vec<_> = team
        .lead
        .iter()
        .filter_map(|lead| lead.pane.clone())
        .chain(
            team.tasks
                .iter()
                .filter_map(|task| task.worker.as_ref()?.pane.clone()),
        )
        .collect();
    let snapshots = client.coordination(
        "host_sessions",
        json!({"panes":panes}),
        serde_json::to_value(crate::cli::team::Caller::person()).unwrap(),
    )?;
    let mut states = HashMap::new();
    let mut cwd = None;
    for row in snapshots.as_array().into_iter().flatten() {
        let Some(pane) = row["pane"].as_str() else {
            continue;
        };
        let record: dragent_host::agent_sessions::AgentSession =
            serde_json::from_value(row["record"].clone()).map_err(|e| e.to_string())?;
        if team.lead.as_ref().and_then(|lead| lead.pane.as_deref()) == Some(pane) {
            cwd = Some(crate::remote_fs::alias(
                machine,
                &record.cwd.to_string_lossy(),
            ));
        }
        if !record.active
            || !client
                .terminal(&record.workspace_id, &record.terminal_id)
                .is_ok_and(|t| t.state == dragent_host::protocol::TerminalState::Running)
        {
            continue;
        }
        let state = state_of(row["activity"]["event"].as_str());
        let since = row["activity"]["at_ms"].as_i64().unwrap_or_default();
        states.insert(pane.to_string(), (state, since));
    }
    let lead = LeadState {
        state: team
            .lead
            .as_ref()
            .and_then(|lead| states.get(lead.pane.as_deref()?))
            .map(|(state, _)| *state),
        cwd,
        asleep: None,
    };
    let led = leads_prompts(team, &lead);
    let now = now_ms();
    let workers = team
        .tasks
        .iter()
        .filter_map(|task| {
            Some((
                task.id.clone(),
                states
                    .get(task.worker.as_ref()?.pane.as_deref()?)
                    .map(|(state, since)| prompts::seen(*state, *since, led, now))
                    .unwrap_or(WorkerState::Unknown),
            ))
        })
        .collect();
    Ok((workers, lead))
}

/// Whether the lead's agent still runs (its session active, its terminal
/// alive), and what it's doing.
fn lead_state(client: &HostClient, team: &Team) -> LeadState {
    let Some(lead) = &team.lead else {
        return LeadState::default();
    };
    // Dragent's own agent: its window says what it's doing.
    if lead.agent.as_deref() == Some(dragent_host::team::DRAGENT_AGENT) {
        let seen = lead.pane.as_deref().and_then(dragent_lead_state);
        return LeadState {
            state: seen.as_ref().map(|(state, _)| *state),
            cwd: Some(
                seen.map(|(_, cwd)| cwd)
                    .unwrap_or_else(|| PathBuf::from(&team.project_root)),
            ),
            asleep: None,
        };
    }
    if let Some(chat) = lead.pane.as_deref().and_then(dragent_host::chat_seat::find) {
        return LeadState {
            state: dragent_host::chat_seat::alive(&chat).then(|| worker_state(&chat.id.to_string())),
            cwd: Some(chat.folder),
            asleep: None,
        };
    }
    let pane = lead.pane.clone().or_else(|| {
        lead.terminal
            .as_deref()
            .and_then(dragent_host::agent_sessions::pane_for_terminal)
            .map(|pane| pane.to_string())
    });
    let record = pane
        .as_deref()
        .and_then(|pane| uuid::Uuid::parse_str(pane).ok())
        .and_then(dragent_host::agent_sessions::load);
    let running = record.as_ref().is_some_and(|record| {
        record.active
            && client
                .terminal(&record.workspace_id, &record.terminal_id)
                .is_ok_and(|terminal| {
                    terminal.state == dragent_host::protocol::TerminalState::Running
                })
    });
    // A sleeping lead's terminal is closed on purpose: not gone, asleep.
    let asleep = pane.clone().filter(|pane| {
        !running && uuid::Uuid::parse_str(pane).is_ok_and(dragent_host::agent_sessions::is_asleep)
    });
    LeadState {
        state: running.then(|| worker_state(pane.as_deref().unwrap_or_default())),
        cwd: record.map(|record| record.cwd),
        asleep,
    }
}

/// How a new lead takes over `team` after its last lead stopped: the same
/// agent (else the team's first), on the lead's model, where the last one
/// ran (`lead_cwd`, else the project), told to pick up from the plan.
pub(crate) struct NewLeadPlan {
    pub(crate) agent: String,
    pub(crate) model: Option<String>,
    pub(crate) cwd: PathBuf,
    pub(crate) prompt: String,
}

pub(crate) fn new_lead_plan(team: &Team, lead_cwd: Option<PathBuf>) -> NewLeadPlan {
    let agent = team
        .lead
        .as_ref()
        .and_then(|lead| lead.agent.clone())
        .or_else(|| team.roster.first().map(|entry| entry.agent.clone()))
        .unwrap_or_else(|| "claude".into());
    let prompt = if agent == dragent_host::team::DRAGENT_AGENT {
        crate::cli::team::dragent_takeover_prompt(team)
    } else {
        crate::cli::team::takeover_prompt(&crate::team_source::native_team(team))
    };
    NewLeadPlan {
        agent,
        model: team.lead_model.clone(),
        cwd: lead_cwd.unwrap_or_else(|| PathBuf::from(&team.project_root)),
        prompt,
    }
}

/// The team is at work but its lead isn't running: nobody follows the
/// workers (the page's "Start a new lead"). Also where the last lead ran.
pub(crate) fn lead_gone(client: &HostClient, team: &Team) -> (bool, Option<PathBuf>) {
    let lead = lead_state(client, team);
    let gone = matches!(
        team.status,
        dragent_host::team::TeamStatus::Planning | dragent_host::team::TeamStatus::Running
    ) && team.lead.is_some()
        && lead.state.is_none()
        && lead.asleep.is_none();
    (gone, lead.cwd)
}

/// What deleting a coordination removes: every worker checkout (never the
/// project itself, nor the lead's), with which hold uncommitted changes, and
/// every worker's session, so their tabs close. The lead stays.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DeletePlan {
    /// Worktrees that go, by the last task in each.
    pub(crate) remove: Vec<(String, PathBuf)>,
    /// Of those, the ones with changes not committed (lost).
    pub(crate) dirty: Vec<String>,
    /// Worker sessions (pane ids) whose tabs close.
    pub(crate) workers: Vec<String>,
}

pub(crate) fn delete_plan(team: &Team) -> DeletePlan {
    let project = std::path::Path::new(&team.project_root);
    let lead = team.lead.as_ref().and_then(|lead| lead.pane.clone());
    let mut plan = DeletePlan::default();
    for task in &team.tasks {
        if let Some(pane) = task.worker.as_ref().and_then(|worker| worker.pane.clone()) {
            if Some(&pane) != lead.as_ref() && !plan.workers.contains(&pane) {
                plan.workers.push(pane);
            }
        }
        let Some(path) = task.workspace.as_deref().map(PathBuf::from) else {
            continue;
        };
        if path == project {
            continue;
        }
        match plan.remove.iter_mut().find(|(_, known)| *known == path) {
            Some(entry) => entry.0 = task.id.clone(),
            None => plan.remove.push((task.id.clone(), path)),
        }
    }
    plan.remove.retain(|(_, path)| {
        if crate::remote_fs::is_remote(path) {
            crate::remote_fs::is_dir(path)
        } else {
            path.is_dir()
        }
    });
    plan.dirty = plan
        .remove
        .iter()
        .filter(|(_, path)| !crate::remote_fs::is_remote(path) && uncommitted(path))
        .map(|(id, _)| id.clone())
        .collect();
    plan
}

/// For a team that's over: which of its worktrees can go. Those holding a
/// final task (nothing builds on it) stay so the result can be looked at,
/// and so does any with uncommitted changes. `None` when there's nothing
/// to do.
pub(crate) fn cleanup(team: &Team) -> Option<Cleanup> {
    use dragent_host::team::TaskKind;
    if !matches!(
        team.status,
        dragent_host::team::TeamStatus::Done | dragent_host::team::TeamStatus::Stopped
    ) {
        return None;
    }
    let project = std::path::Path::new(&team.project_root);
    let built_on = |id: &str| {
        team.tasks.iter().any(|other| {
            other.kind == TaskKind::Work
                && other.depends_on.iter().any(|dependency| dependency == id)
        })
    };
    // Work that followed on shares a checkout: a checkout goes as one,
    // named after the last task in it, and stays if any of them is final.
    let mut checkouts: Vec<(PathBuf, Vec<&str>)> = Vec::new();
    for task in team.tasks.iter().filter(|task| task.kind == TaskKind::Work) {
        let Some(path) = task.workspace.as_deref().map(PathBuf::from) else {
            continue;
        };
        match checkouts.iter_mut().find(|(known, _)| *known == path) {
            Some((_, ids)) => ids.push(&task.id),
            None => checkouts.push((path, vec![&task.id])),
        }
    }
    let mut plan = Cleanup::default();
    for (path, ids) in checkouts {
        if path == project
            || !(if crate::remote_fs::is_remote(&path) {
                crate::remote_fs::is_dir(&path)
            } else {
                path.is_dir()
            })
        {
            continue;
        }
        let last = ids.last().copied().unwrap_or_default().to_string();
        if let Some(result) = ids.iter().rev().find(|id| !built_on(id)) {
            plan.keep.push((result.to_string(), path));
        } else if uncommitted(&path) {
            plan.dirty.push((last, path));
        } else {
            plan.remove.push((last, path));
        }
    }
    (!plan.remove.is_empty()).then_some(plan)
}

/// Changes in the worktree at `path` that aren't committed (or no answer).
fn uncommitted(path: &std::path::Path) -> bool {
    crate::git_cmd::GitCommand::new()
        .arg("-C")
        .arg(path)
        .args(["status", "--porcelain"])
        .output()
        .map(|output| !output.status.success() || !output.stdout.is_empty())
        .unwrap_or(true)
}

fn worker_state(pane: &str) -> WorkerState {
    worker_report(pane).0
}

/// Allow what the worker on `task` asks, or not.
pub(crate) fn answer_worker(team: &str, task: &str, allow: bool) -> Result<(), String> {
    let key = if allow { "enter" } else { "esc" };
    let asked = json!({"team": team, "task": task, "keys": [key]});
    crate::team_source::call("task_keys", &asked, &crate::cli::team::Caller::person()).map(|_| ())
}

/// The person's answer to what the lead of `team` asked in message `asked`.
pub(crate) fn answer_lead(team: &str, asked: u64, text: &str) -> Result<(), String> {
    let said = json!({"team": team, "to": "lead", "text": text, "kind": "answer", "reply_to": asked});
    crate::team_source::call("msg_send", &said, &crate::cli::team::Caller::person()).map(|_| ())
}

/// What session `pane` last said it's doing, and when.
fn worker_report(pane: &str) -> (WorkerState, i64) {
    let report = match dragent_host::chat_seat::find(pane) {
        Some(chat) => Some(dragent_host::chat_seat::activity(&chat)),
        None => uuid::Uuid::parse_str(pane)
            .ok()
            .and_then(dragent_host::agent_sessions::load_activity)
            .map(|activity| (activity.event, activity.at_ms as i64)),
    };
    let (event, at) = report.unzip();
    (state_of(event.as_deref()), at.unwrap_or_default())
}

/// Whether workers' prompts go to the lead first: it answers them in this
/// team, and it runs without waiting at a prompt itself.
fn leads_prompts(team: &Team, lead: &LeadState) -> bool {
    team.lead_answers_prompts
        && lead.state.is_some_and(|state| state != WorkerState::NeedsApproval)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

fn state_of(event: Option<&str>) -> WorkerState {
    match event {
        Some("Start") => WorkerState::Working,
        Some("PermissionRequest") => WorkerState::NeedsApproval,
        Some(_) => WorkerState::Idle,
        None => WorkerState::Unknown,
    }
}

/// Teams whose messages for the person wait unread: (id, title, how
/// many), for the sidebar badge and alerts (off the main thread). Also
/// notes which sessions are teams' workers (see [`is_worker`]).
pub fn overview() -> Overview {
    let noted = workers::teams();
    match crate::team_source::list() {
        Ok(teams) => {
            workers::keep_only(noted, |id| teams.iter().any(|team| team.id == id));
            if let Ok(mut workers) = worker_panes().write() {
                *workers = teams
                    .iter()
                    .flat_map(|team| team.worker_panes.iter().cloned())
                    .collect();
            }
            note_leads(&teams);
            // Work on this computer whose next tasks are due: the window
            // starts them (a remote machine starts its own).
            let now = now_ms();
            let mut led = HashMap::new();
            let mut crews = crew::Crews::new();
            let mut due = Vec::new();
            let mut groups = Vec::new();
            let client = HostClient::connect_existing().ok();
            for (team, needs_you) in sidebar::load(&teams) {
                let here = crate::team_source::split(&team.id).0.is_none();
                let running = here && team.status == dragent_host::team::TeamStatus::Running;
                let leads = running
                    && client
                        .as_ref()
                        .is_some_and(|client| leads_prompts(&team, &lead_state(client, &team)));
                groups.push(sidebar::group_of(&team, crew::waits(&team, needs_you), |task| {
                    running && crew::asks_person(task, leads, now, worker_report)
                }));
                if !here {
                    continue;
                }
                let lead = team.lead.as_ref().and_then(|lead| lead.pane.as_deref());
                if let Some(chat) = lead.and_then(dragent_host::chat_seat::find) {
                    let asked = |pane: &str| {
                        dragent_host::chat_seat::asks(client.as_ref()?, pane)
                    };
                    let crew = crew::of(&team, leads, now, worker_report, asked);
                    crews.entry(chat.id).or_default().push(crew);
                }
                if !running {
                    continue;
                }
                if leads {
                    led.extend(team.tasks.iter().filter(|task| task.under_way()).filter_map(|task| {
                        let worker = prompts::Worker {
                            agent: task.agent.clone().unwrap_or_default(),
                            task: format!("{} · {}", task.id, task.title),
                        };
                        Some((task.worker.as_ref()?.pane.clone()?, worker))
                    }));
                }
                let next = dragent_host::team_commands::due_to_start(
                    &team,
                    now,
                    &dragent_host::team_commands::session_activity,
                );
                if !next.is_empty() {
                    due.push((team.id.clone(), next));
                }
            }
            prompts::note_led(led);
            Overview {
                listed: true,
                unanswered: prompts::overdue(),
                crews,
                groups,
                working: teams
                    .iter()
                    .filter(|team| team.status == dragent_host::team::TeamStatus::Running)
                    .map(|team| team.running)
                    .sum(),
                due,
                dragent_leads: teams
                    .iter()
                    .filter_map(|team| Some((team.id.clone(), team.dragent_lead.clone()?)))
                    .collect(),
                waiting: teams
                    .into_iter()
                    .filter(|team| team.needs_user > 0)
                    .map(|team| (team.id, team.title, team.needs_user))
                    .collect(),
            }
        }
        _ => Overview::default(),
    }
}

/// One look at every team, for a window.
#[derive(Debug, Default)]
pub struct Overview {
    /// The host answered. When it didn't (not started yet, restarting),
    /// the rest is empty and must not replace what the window shows.
    pub listed: bool,
    /// Teams whose messages for the person wait unread: (id, title, how
    /// many).
    pub waiting: Vec<(String, String, usize)>,
    /// Teams Dragent's own agent leads: (id, its session). The window
    /// showing that agent brings it its news.
    pub dragent_leads: Vec<(String, String)>,
    /// Workers' permission prompts their lead left unanswered: (session,
    /// who). The person is told now.
    pub unanswered: Vec<(String, prompts::Worker)>,
    /// The teams chats lead, by the chat.
    pub crews: crew::Crews,
    /// Teams on this computer whose next tasks start now: (id, tasks).
    pub due: Vec<(String, Vec<String>)>,
    /// Each coordination's lead and task checkouts, for the sidebar groups.
    pub groups: Vec<sidebar::CoordinationGroup>,
    /// Workers at work across every coordination (the sidebar's loader).
    pub working: usize,
}

/// How long what a window saw a lead doing counts: it looks every few
/// seconds while the agent's tab is open.
const LEAD_SEEN_FOR: Duration = Duration::from_secs(20);

#[allow(clippy::type_complexity)]
fn dragent_leads(
) -> &'static std::sync::RwLock<HashMap<String, (WorkerState, PathBuf, web_time::Instant)>> {
    static LEADS: std::sync::OnceLock<
        std::sync::RwLock<HashMap<String, (WorkerState, PathBuf, web_time::Instant)>>,
    > = std::sync::OnceLock::new();
    LEADS.get_or_init(Default::default)
}

/// A window saw Dragent's own agent in `pane`, which leads a team, doing
/// `state` in `cwd`.
pub(crate) fn note_dragent_lead(pane: &str, state: WorkerState, cwd: PathBuf) {
    if let Ok(mut leads) = dragent_leads().write() {
        leads.insert(pane.to_string(), (state, cwd, web_time::Instant::now()));
    }
}

/// What Dragent's own agent in `pane` was last seen doing, while a window
/// still shows it.
fn dragent_lead_state(pane: &str) -> Option<(WorkerState, PathBuf)> {
    let leads = dragent_leads().read().ok()?;
    let (state, cwd, at) = leads.get(pane)?;
    (at.elapsed() < LEAD_SEEN_FOR).then(|| (*state, cwd.clone()))
}

/// The news Dragent's own agent leading `team` hasn't had yet, as one
/// message (taking it counts as delivered).
pub(crate) fn take_lead_news(team: &str, busy: bool) -> Option<String> {
    let client = HostClient::connect_existing().ok()?;
    match client.team(TeamRequest::TakeLeadNews {
        team: team.to_string(),
        busy,
    }) {
        Ok(TeamResponse::News(news)) => news,
        _ => None,
    }
}

fn worker_panes() -> &'static std::sync::RwLock<std::collections::HashSet<String>> {
    static PANES: std::sync::OnceLock<std::sync::RwLock<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    PANES.get_or_init(Default::default)
}

/// Whether the agent session `pane` works on a task of a team at work:
/// its turns ending isn't news for the person (the lead reports on it),
/// though its asking for an approval is.
pub fn is_worker(pane: &str) -> bool {
    worker_panes()
        .read()
        .is_ok_and(|workers| workers.contains(pane))
}

/// The teams' leads (session by team), and the teams with a worker at work.
#[derive(Default)]
struct Leads {
    of: HashMap<String, String>,
    at_work: std::collections::HashSet<String>,
}

fn leads() -> &'static std::sync::RwLock<Leads> {
    static LEADS: std::sync::OnceLock<std::sync::RwLock<Leads>> = std::sync::OnceLock::new();
    LEADS.get_or_init(Default::default)
}

fn note_leads(teams: &[TeamSummary]) {
    if let Ok(mut leads) = leads().write() {
        let lead = |team: &TeamSummary| Some((team.id.clone(), team.lead_pane.clone()?));
        leads.of = teams.iter().filter_map(lead).collect();
        leads.at_work = teams.iter().filter(|team| team.running > 0).map(|team| team.id.clone()).collect();
    }
}

/// A worker of `team` just started, known before the next look at the teams.
pub(crate) fn note_at_work(team: &str) {
    if let Ok(mut leads) = leads().write() {
        leads.at_work.insert(team.to_string());
    }
}

/// Whether a turn of `pane` ending is no news for the person: a worker's
/// (its lead reports on it), or that of a lead whose workers are at work,
/// which only rests until they report.
pub fn ends_quietly(pane: &str) -> bool {
    let rests = |leads: &Leads| leads.at_work.iter().any(|team| leads.of.get(team).is_some_and(|lead| lead == pane));
    is_worker(pane) || leads().read().is_ok_and(|leads| rests(&leads))
}

/// Data a team alert carries back when it's clicked.
pub const ALERT_PREFIX: &str = "dragent-team:";

/// The team a clicked alert is about.
pub fn team_from_alert(data: &str) -> Option<&str> {
    data.strip_prefix(ALERT_PREFIX)
        .filter(|team| !team.is_empty())
}

impl View for TeamsView {
    fn ui_name() -> &'static str {
        "TeamsView"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        page::render(self, app)
    }
}

impl TeamsView {
    /// The coordination shown, when `pane` is one of its workers.
    pub(crate) fn team_with_worker(&self, pane: &str) -> Option<String> {
        let team = self.team.as_ref()?;
        let mut workers = team.tasks.iter().filter_map(|task| task.worker.as_ref()?.pane.as_deref());
        workers.any(|worker| worker == pane).then(|| team.id.clone())
    }
}

impl TypedActionView for TeamsView {
    type Action = TeamsAction;

    fn handle_action(&mut self, action: &TeamsAction, ctx: &mut ViewContext<Self>) {
        if !matches!(action, TeamsAction::AskStop | TeamsAction::ConfirmStop) {
            self.confirm_stop = false;
        }
        if !matches!(
            action,
            TeamsAction::AskCleanUp | TeamsAction::ConfirmCleanUp
        ) {
            self.confirm_cleanup = false;
        }
        if !matches!(action, TeamsAction::AskDelete | TeamsAction::ConfirmDelete) {
            self.confirm_delete = None;
        }
        let team = self.team.as_ref().map(|team| team.id.clone());
        match action {
            TeamsAction::BrowseModelTab(tab) => {
                self.model_tab = *tab;
                self.model_query.clear();
                ctx.update_view(&self.model_editor, |editor, ctx| {
                    editor.set_text("", ctx);
                    ctx.focus_self();
                });
            }
            TeamsAction::ToggleModelFavorite(favorite) => {
                models::toggle_favorite(favorite.clone());
                ctx.update_view(&self.model_editor, |_, ctx| ctx.focus_self());
            }
            TeamsAction::ChooseTaskModel(task) => {
                if let Some(agent) = self
                    .team
                    .as_ref()
                    .and_then(|team| team.task(task))
                    .and_then(|task| task.agent.as_deref())
                    .and_then(crate::automations::executor::prompt_agent)
                {
                    self.model_tab = models::ModelTab::Agent(agent);
                }
                self.model_task = Some(task.clone());
                self.model_query.clear();
                self.model_scroll = ClippedScrollStateHandle::new();
                ctx.update_view(&self.model_editor, |editor, ctx| {
                    editor.set_text("", ctx);
                    ctx.focus_self();
                });
            }
            TeamsAction::CloseModelPicker => self.model_task = None,
            TeamsAction::ClearModelSearch => {
                self.model_query.clear();
                ctx.update_view(&self.model_editor, |editor, ctx| {
                    editor.set_text("", ctx);
                    ctx.focus_self();
                });
            }
            TeamsAction::SetTaskModel { task, agent, model } => {
                if let Some(team) = team {
                    self.act("task_model", json!({"team": team, "task": task, "agent": agent.command_key(), "model": model.as_deref().unwrap_or("none")}), ctx);
                }
                self.model_task = None;
            }
            TeamsAction::Select(id) => {
                self.expanded.clear();
                self.model_task = None;
                if self.selected.as_ref() != Some(id) {
                    self.selected = Some(id.clone());
                    self.sending = false;
                    // Another team's loader isn't this one's.
                    self.starting_lead = None;
                    self.team = None;
                    self.workers.clear();
                    self.detail_scroll = ClippedScrollStateHandle::new();
                    self.rail_scroll = ClippedScrollStateHandle::new();
                    self.refresh(ctx);
                }
            }
            TeamsAction::Filter(filter) => self.filter = *filter,
            TeamsAction::Tab(tab) => self.tab = *tab,
            TeamsAction::ToggleDetails(key) => {
                if !self.expanded.remove(key) {
                    self.expanded.insert(key.clone());
                }
            }
            TeamsAction::OpenLead => {
                if let Some(pane) = self
                    .team
                    .as_ref()
                    .and_then(|team| team.lead.as_ref())
                    .and_then(|lead| lead.pane.clone())
                {
                    ctx.emit(TeamsEvent::OpenPane {
                        pane,
                        workspace: self.lead.cwd.clone().or_else(|| {
                            self.team
                                .as_ref()
                                .map(|team| PathBuf::from(&team.project_root))
                        }),
                    });
                }
            }
            TeamsAction::Wake(pane) => self.wake(pane.clone(), ctx),
            TeamsAction::OpenWorker(id) => {
                let task = self.team.as_ref().and_then(|team| team.task(id));
                if let Some(pane) = task
                    .and_then(|task| task.worker.as_ref())
                    .and_then(|worker| worker.pane.clone())
                {
                    ctx.emit(TeamsEvent::OpenPane {
                        pane,
                        workspace: task
                            .and_then(|task| task.workspace.clone())
                            .map(PathBuf::from),
                    });
                }
            }
            TeamsAction::AskStop => self.confirm_stop = true,
            TeamsAction::CancelStop => {}
            TeamsAction::ConfirmStop => {
                self.confirm_stop = false;
                if let Some(team) = team {
                    self.act("team_stop", json!({"team": team}), ctx);
                }
            }
            TeamsAction::StartAddTask => {
                self.adding_task = true;
                self.new_task_agent = None;
                self.new_task_after.clear();
                for editor in [
                    self.task_title_editor.clone(),
                    self.task_prompt_editor.clone(),
                ] {
                    ctx.update_view(&editor, |editor, ectx| editor.set_text("", ectx));
                }
                ctx.focus(&self.task_title_editor);
            }
            TeamsAction::CancelAddTask => self.adding_task = false,
            TeamsAction::ChooseNewTaskAgent(agent) => self.new_task_agent = Some(agent.clone()),
            TeamsAction::ToggleNewTaskAfter(id) => {
                if let Some(at) = self.new_task_after.iter().position(|t| t == id) {
                    self.new_task_after.remove(at);
                } else {
                    self.new_task_after.push(id.clone());
                }
            }
            TeamsAction::AddTask => {
                if let Some(team) = team {
                    self.add_task(team, ctx);
                }
            }
            TeamsAction::StartTask(id) => {
                if let Some(team) = team {
                    self.act("task_start", json!({"team": team, "tasks": [id]}), ctx);
                }
            }
            TeamsAction::ShowTask(id) => {
                self.tab = DetailTab::Overview;
                self.expanded.insert(id.clone());
            }
            TeamsAction::CancelTask(id) => {
                if let Some(team) = team {
                    self.act("task_cancel", json!({"team": team, "task": id}), ctx);
                }
            }
            TeamsAction::ToggleVoice => self.toggle_voice(ctx),
            TeamsAction::Dictate => {
                if crate::voice::keys::pressed() {
                    self.toggle_voice(ctx);
                }
            }
            TeamsAction::Say(text) => {
                if let Some(team) = team {
                    self.answer(
                        "msg_send",
                        json!({"team": team, "to": "lead", "text": text, "kind": "answer"}),
                        ctx,
                    );
                }
            }
            TeamsAction::Choose { message, choice } => {
                if let Some(team) = team {
                    self.answer(
                        "msg_send",
                        json!({"team": team, "to": "lead", "text": choice, "kind": "answer", "reply_to": message}),
                        ctx,
                    );
                }
            }
            TeamsAction::Approve { task, allow } => {
                let key = if *allow { "enter" } else { "esc" };
                match (team, task) {
                    (Some(team), Some(task)) => {
                        self.answer(
                            "task_keys",
                            json!({"team": team, "task": task, "keys": [key]}),
                            ctx,
                        );
                    }
                    (Some(team), None) => self.answer_lead(team, *allow, ctx),
                    _ => {}
                }
            }
            TeamsAction::ToggleList => {
                self.list_collapsed = !self.list_collapsed;
                ctx.notify();
            }
            TeamsAction::Send => {
                let text = self.message.trim().to_string();
                if text.is_empty() || self.sending {
                    return;
                }
                if let Some(team) = team {
                    self.sending = true;
                    let reply_to = self
                        .answering()
                        .filter(|message| message.from == Party::Lead)
                        .map(|message| message.id);
                    self.act(
                        "msg_send",
                        json!({
                            "team": team,
                            "to": "lead",
                            "text": text,
                            "kind": if reply_to.is_some() { "answer" } else { "note" },
                            "reply_to": reply_to,
                        }),
                        ctx,
                    );
                }
            }
            TeamsAction::DismissLeadWaiting => {
                if let (Some(team), Some(at)) = (&self.team, self.replies.lead_at) {
                    self.dismissed_waiting = Some((team.id.clone(), at));
                }
            }
            TeamsAction::StartNewLead => {
                if self.starting_lead.is_some() {
                    return;
                }
                if let Some(team) = &self.team {
                    let plan = new_lead_plan(team, self.lead.cwd.clone());
                    let event = TeamsEvent::NewLead {
                        team: team.id.clone(),
                        agent: plan.agent,
                        model: plan.model,
                        cwd: plan.cwd,
                        prompt: plan.prompt,
                    };
                    // Show the loader first: starting the lead's terminal can
                    // hold the window for a moment, so it starts a frame later.
                    self.starting_lead = Some(std::time::Instant::now());
                    self.lead_spin = 0;
                    self.tick_lead_spinner(ctx);
                    ctx.spawn(
                        Timer::after(std::time::Duration::from_millis(40)),
                        move |_, _, ctx| {
                            ctx.emit(event);
                        },
                    );
                }
            }
            TeamsAction::AskCleanUp => self.confirm_cleanup = true,
            TeamsAction::CancelCleanUp => {}
            TeamsAction::ConfirmCleanUp => {
                self.confirm_cleanup = false;
                if let (Some(team), Some(plan)) = (&self.team, self.cleanup.take()) {
                    ctx.emit(TeamsEvent::CleanUp {
                        project: PathBuf::from(&team.project_root),
                        remove: plan.remove.into_iter().map(|(_, path)| path).collect(),
                    });
                }
            }
            TeamsAction::AskDelete => {
                // Reads folders (remote ones too) and git: off the UI thread.
                if let Some(full) = self.team.clone() {
                    let id = full.id.clone();
                    ctx.spawn(
                        async move {
                            tokio::task::spawn_blocking(move || delete_plan(&full))
                                .await
                                .ok()
                        },
                        move |view, plan, ctx| {
                            if view.team.as_ref().is_some_and(|team| team.id == id) {
                                view.confirm_delete = plan;
                                ctx.notify();
                            }
                        },
                    );
                }
            }
            TeamsAction::CancelDelete => {}
            TeamsAction::ConfirmDelete => {
                let plan = self.confirm_delete.take();
                if let (Some(full), Some(plan)) = (self.team.as_ref(), plan) {
                    ctx.emit(TeamsEvent::Delete {
                        project: PathBuf::from(&full.project_root),
                        remove: plan.remove.into_iter().map(|(_, path)| path).collect(),
                        workers: plan.workers,
                    });
                }
                if let Some(team) = team {
                    self.selected = None;
                    self.team = None;
                    self.act("team_forget", json!({"team": team}), ctx);
                }
            }
            TeamsAction::SetParallel(limit) => {
                if let Some(team) = team {
                    self.act(
                        "team_configure",
                        json!({"team": team, "max_parallel": limit}),
                        ctx,
                    );
                }
            }
            TeamsAction::SetAutoStart(on) => {
                if let Some(team) = team {
                    self.act(
                        "team_configure",
                        json!({"team": team, "auto_start": on}),
                        ctx,
                    );
                }
            }
            TeamsAction::SetLeadAnswers(on) => {
                if let Some(team) = team {
                    self.act(
                        "team_configure",
                        json!({"team": team, "lead_answers_prompts": on}),
                        ctx,
                    );
                }
            }
        }
        ctx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &std::path::Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.email=t@t", "-c", "user.name=t"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            status.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&status.stderr)
        );
    }

    #[test]
    fn cleanup_keeps_the_result_unsaved_work_and_the_project_itself() {
        let root = std::env::temp_dir().join(format!(
            "dragent-team-cleanup-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let project = root.join("project");
        std::fs::create_dir_all(&project).unwrap();
        git(&project, &["init", "-q", "-b", "main"]);
        git(&project, &["commit", "-q", "--allow-empty", "-m", "init"]);
        let tree = |name: &str| {
            let path = root.join(name);
            git(
                &project,
                &["worktree", "add", "-q", "-b", name, path.to_str().unwrap()],
            );
            path
        };
        let (api, docs, result) = (tree("api"), tree("docs"), tree("result"));
        std::fs::write(docs.join("draft.md"), "not committed").unwrap();
        let task = |id: &str, path: &std::path::Path, after: &[&str]| {
            serde_json::json!({
                "id": id, "title": id, "prompt": "", "kind": "work", "status": "done",
                "workspace": path, "depends_on": after, "created_at_ms": 0, "updated_at_ms": 0,
            })
        };
        let mut team: Team = serde_json::from_value(serde_json::json!({
            "id": "team-1", "title": "T", "project_root": project, "status": "running",
            "created_at_ms": 0, "updated_at_ms": 0,
            "tasks": [
                // The page followed on in the API's checkout, and t7 in the result's.
                task("t1", &api, &[]),
                task("t2", &api, &["t1"]),
                task("t3", &docs, &[]),
                task("t4", &result, &["t2", "t3"]),
                task("t5", &project, &[]),
                {"id": "t6", "title": "Review", "prompt": "", "kind": "review", "status": "done",
                 "review_of": "t1", "depends_on": ["t1"], "workspace": api, "created_at_ms": 0, "updated_at_ms": 0},
                task("t7", &result, &["t4"]),
            ],
        }))
        .unwrap();
        assert_eq!(
            cleanup(&team),
            None,
            "nothing goes while the team is at work"
        );
        team.status = dragent_host::team::TeamStatus::Done;
        let plan = cleanup(&team).unwrap();
        let ids =
            |list: &[(String, PathBuf)]| list.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>();
        assert_eq!(
            ids(&plan.remove),
            ["t2"],
            "one checkout, named after its last task"
        );
        assert_eq!(ids(&plan.dirty), ["t3"]);
        assert_eq!(
            ids(&plan.keep),
            ["t7"],
            "the result's checkout stays though t4 in it was built on; the project itself is never touched"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn deleting_takes_every_worker_checkout_and_session_but_keeps_project_and_lead() {
        let root = std::env::temp_dir().join(format!(
            "dragent-team-delete-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let project = root.join("project");
        std::fs::create_dir_all(&project).unwrap();
        git(&project, &["init", "-q", "-b", "main"]);
        git(&project, &["commit", "-q", "--allow-empty", "-m", "init"]);
        let tree = |name: &str| {
            let path = root.join(name);
            git(
                &project,
                &["worktree", "add", "-q", "-b", name, path.to_str().unwrap()],
            );
            path
        };
        let (api, docs) = (tree("api"), tree("docs"));
        std::fs::write(docs.join("draft.md"), "not committed").unwrap();
        let gone = root.join("gone");
        let task = |id: &str, path: &std::path::Path, pane: &str| {
            serde_json::json!({
                "id": id, "title": id, "prompt": "", "kind": "work", "status": "done",
                "workspace": path, "worker": {"pane": pane}, "created_at_ms": 0, "updated_at_ms": 0,
            })
        };
        let team: Team = serde_json::from_value(serde_json::json!({
            "id": "team-1", "title": "T", "project_root": project, "status": "done",
            "lead": {"pane": "lead-pane"}, "created_at_ms": 0, "updated_at_ms": 0,
            "tasks": [
                task("t1", &api, "w1"),
                task("t2", &api, "w2"),
                task("t3", &docs, "w3"),
                task("t4", &project, "w4"),
                task("t5", &gone, "lead-pane"),
            ],
        }))
        .unwrap();
        let plan = delete_plan(&team);
        let ids: Vec<_> = plan.remove.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(
            ids,
            ["t2", "t3"],
            "each checkout once, by its last task; the project and missing folders never"
        );
        assert_eq!(plan.dirty, ["t3"], "uncommitted work is named, not spared");
        assert_eq!(
            plan.workers,
            ["w1", "w2", "w3", "w4"],
            "the lead's session stays"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
