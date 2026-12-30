//! Goals: going on turn after turn, and every way one pauses or ends.
//!
//! Turns here take milliseconds, and three that change nothing pause a goal.
//! A test about a goal that is still active has its turn wait for a file, or
//! on a slow computer it would find it paused.

use super::*;
use crate::chat::{Goal, GoalState};

const SPACING: &str = "DRAGENT_CHAT_GOAL_SPACING_MS";
const MAX_WORK: &str = "DRAGENT_CHAT_GOAL_WORK_MS";
const MAX_TURNS: &str = "DRAGENT_CHAT_GOAL_TURNS";

fn set(rig: &Rig, chat: Uuid, text: &str) {
    rig.done(ChatRequest::SetGoal {
        chat,
        text: Some(text.into()),
    });
}

fn goal(rig: &Rig, chat: Uuid) -> Option<Goal> {
    rig.chat(chat).more.goal
}

#[track_caller]
fn wait_goal(rig: &Rig, chat: Uuid, done: impl Fn(&Goal) -> bool) -> Goal {
    let mut now = None;
    wait_for("the goal", || {
        now = goal(rig, chat).filter(|goal| done(goal));
        now.is_some()
    });
    now.unwrap()
}

fn starts(entries: &[Entry]) -> Vec<u64> {
    entries
        .iter()
        .filter(|entry| matches!(entry.event, ChatEvent::TurnStarted))
        .map(|entry| entry.turn)
        .collect()
}

/// The turns the goal started: no message of the person began them.
fn goal_turns(entries: &[Entry]) -> usize {
    let mut goal = 0;
    let mut person = false;
    for entry in entries {
        match &entry.event {
            ChatEvent::You { steered: false, .. } => person = true,
            ChatEvent::TurnStarted => {
                if !person {
                    goal += 1;
                }
                person = false;
            }
            _ => {}
        }
    }
    goal
}

fn goal_sends(rig: &Rig) -> Vec<String> {
    rig.agent_heard("send")
        .into_iter()
        .filter(|line| line.contains("working towards a goal"))
        .collect()
}

#[test]
fn a_goal_goes_on_by_itself_with_no_message_of_the_person() {
    let rig = Rig::with(&[(SPACING, "5")]);
    let chat = rig.new_chat();
    set(&rig, chat, "Ship the tour\nrun check\nwait go{turn}");
    rig.touch("go1");
    wait_for("a second goal turn", || goal_sends(&rig).len() >= 2);
    let entries = rig.entries(chat);
    assert!(yours(&entries).is_empty(), "{:?}", yours(&entries));
    assert!(goal_turns(&entries) >= 2);
    assert_eq!(goal(&rig, chat).unwrap().state, GoalState::Active);
    // The prompt says what is asked of it.
    let sent = goal_sends(&rig)[0].clone();
    assert!(sent.contains("Ship the tour"), "{sent}");
    assert!(sent.contains("goal reached"), "{sent}");

    rig.done(ChatRequest::EndGoal {
        chat,
        reached: true,
        note: "The tests pass".into(),
    });
    let reached = goal(&rig, chat).unwrap();
    assert_eq!(reached.state, GoalState::Reached);
    assert_eq!(reached.note.as_deref(), Some("The tests pass"));
    rig.touch("go2");
    rig.wait_state(chat, ChatState::Idle);
    let after = starts(&rig.entries(chat)).len();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(starts(&rig.entries(chat)).len(), after, "no further turns");
}

#[test]
fn the_persons_message_goes_before_the_goal() {
    let rig = Rig::with(&[(SPACING, "5")]);
    let chat = rig.new_chat();
    rig.send(chat, "wait go");
    rig.wait_state(chat, ChatState::Working);
    set(&rig, chat, "Ship the tour");
    std::thread::sleep(Duration::from_millis(150));
    assert!(goal_sends(&rig).is_empty(), "it doesn't cut in");
    rig.touch("go");
    wait_for("the goal turn", || !goal_sends(&rig).is_empty());
    let log = rig.agent_log();
    let person = log
        .iter()
        .position(|line| line.contains("wait go"))
        .unwrap();
    let goal = log
        .iter()
        .position(|line| line.contains("working towards a goal"))
        .unwrap();
    assert!(person < goal, "{log:?}");
}

#[test]
fn a_stuck_goal_says_why() {
    let rig = Rig::with(&[(SPACING, "5")]);
    let chat = rig.new_chat();
    set(&rig, chat, "Ship the tour\nwait go");
    wait_for("the goal turn", || !goal_sends(&rig).is_empty());
    rig.done(ChatRequest::EndGoal {
        chat,
        reached: false,
        note: "Needs the API key".into(),
    });
    let stuck = goal(&rig, chat).unwrap();
    assert_eq!(stuck.state, GoalState::Stuck);
    assert_eq!(stuck.note.as_deref(), Some("Needs the API key"));
    rig.touch("go");
    rig.wait_state(chat, ChatState::Idle);
    let after = starts(&rig.entries(chat)).len();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(starts(&rig.entries(chat)).len(), after);
}

#[test]
fn stopping_the_agent_pauses_the_goal() {
    let rig = Rig::with(&[(SPACING, "200")]);
    let chat = rig.new_chat();
    set(&rig, chat, "Ship the tour\nwait go");
    rig.done(ChatRequest::Stop { chat });
    let paused = wait_goal(&rig, chat, |goal| goal.state == GoalState::Paused);
    assert!(
        paused
            .note
            .as_deref()
            .unwrap_or_default()
            .contains("stopped"),
        "{paused:?}"
    );
}

/// Asked in the moment between a turn being wanted and its beginning, which
/// is made longer here, a stop still counts.
#[test]
fn a_stop_is_never_too_early() {
    let rig = Rig::with(&[(live::SLOW_START_ENV, "400")]);
    let chat = rig.new_chat();
    set(&rig, chat, "Ship the tour\nwait go");
    rig.done(ChatRequest::Stop { chat });
    let paused = goal(&rig, chat).unwrap();
    assert_eq!(paused.state, GoalState::Paused, "{paused:?}");
    let id = rig.send(chat, "wait go");
    rig.done(ChatRequest::Stop { chat });
    assert_eq!(ends(&rig.entries(chat)), [TurnEnd::Stopped, TurnEnd::Stopped]);
    assert!(rig.chat(chat).waiting.iter().all(|message| message.id != id));
    std::thread::sleep(Duration::from_millis(600));
    assert!(rig.agent_heard("send").is_empty(), "{:?}", rig.agent_log());
}

#[test]
fn a_failed_turn_pauses_the_goal() {
    let rig = Rig::with(&[(SPACING, "5")]);
    let chat = rig.new_chat();
    rig.send(chat, "wait go");
    rig.wait_state(chat, ChatState::Working);
    set(&rig, chat, "Ship the tour");
    rig.send(chat, "fail it broke");
    rig.touch("go");
    let paused = wait_goal(&rig, chat, |goal| goal.state == GoalState::Paused);
    assert!(
        paused.note.as_deref().unwrap_or_default().contains("broke"),
        "{paused:?}"
    );
}

#[test]
fn three_turns_that_change_nothing_pause_the_goal() {
    let rig = Rig::with(&[(SPACING, "5")]);
    let chat = rig.new_chat();
    set(&rig, chat, "Ship the tour");
    let paused = wait_goal(&rig, chat, |goal| goal.state == GoalState::Paused);
    assert!(
        paused
            .note
            .as_deref()
            .unwrap_or_default()
            .contains("Three turns"),
        "{paused:?}"
    );
    assert_eq!(paused.turns, 3, "{paused:?}");
}

#[test]
fn too_much_work_or_too_many_turns_pause_the_goal() {
    let rig = Rig::with(&[(SPACING, "5"), (MAX_WORK, "0")]);
    let chat = rig.new_chat();
    set(&rig, chat, "Ship the tour");
    let paused = wait_goal(&rig, chat, |goal| goal.state == GoalState::Paused);
    assert!(
        paused
            .note
            .as_deref()
            .unwrap_or_default()
            .contains("8 hours"),
        "{paused:?}"
    );

    let rig = Rig::with(&[(SPACING, "5"), (MAX_TURNS, "2")]);
    let chat = rig.new_chat();
    set(&rig, chat, "Ship the tour");
    let paused = wait_goal(&rig, chat, |goal| goal.state == GoalState::Paused);
    assert!(
        paused
            .note
            .as_deref()
            .unwrap_or_default()
            .contains("2 turns"),
        "{paused:?}"
    );
}

#[test]
fn a_usage_limit_pauses_the_goal_until_it_resets() {
    let rig = Rig::with(&[(SPACING, "5")]);
    let chat = rig.new_chat();
    rig.send(chat, "wait go");
    rig.wait_state(chat, ChatState::Working);
    set(&rig, chat, "Ship the tour\nwait done");
    let reset = live::now_ms() + 800;
    rig.send(chat, &format!("fail Usage limit reached|{reset}"));
    rig.touch("go");
    let paused = wait_goal(&rig, chat, |goal| goal.state == GoalState::Paused);
    assert_eq!(paused.resets_at_ms, Some(reset), "{paused:?}");
    // It goes on by itself once the time has passed.
    wait_for("the goal again", || !goal_sends(&rig).is_empty());
    assert_eq!(goal(&rig, chat).unwrap().state, GoalState::Active);
}

#[test]
fn a_restart_pauses_a_goal_that_was_mid_turn() {
    let rig = Rig::with(&[(SPACING, "5")]);
    let chat = rig.new_chat();
    set(&rig, chat, "Ship it\nwait go");
    rig.wait_state(chat, ChatState::Working);
    let killed = rig.service_pid();
    kill(killed);
    wait_for("a new service", || {
        rig.service().is_some_and(|service| service.pid != killed)
    });
    let paused = wait_goal(&rig, chat, |goal| goal.state == GoalState::Paused);
    assert!(
        paused
            .note
            .as_deref()
            .unwrap_or_default()
            .contains("stopped"),
        "{paused:?}"
    );
}

#[test]
fn changing_the_text_keeps_its_time_and_turns() {
    let rig = Rig::with(&[(SPACING, "5")]);
    let chat = rig.new_chat();
    set(&rig, chat, "First thing\nwait go");
    let before = wait_goal(&rig, chat, |goal| goal.turns >= 1);
    set(&rig, chat, "Second thing");
    let after = goal(&rig, chat).unwrap();
    assert_eq!(after.text, "Second thing");
    assert_eq!(after.started_ms, before.started_ms);
    assert!(after.turns >= before.turns);
    rig.touch("go");
    wait_for("the new text", || {
        goal_sends(&rig)
            .last()
            .is_some_and(|sent| sent.contains("Second thing"))
    });
}

#[test]
fn taking_the_goal_away_lets_the_running_turn_finish() {
    let rig = Rig::with(&[(SPACING, "5")]);
    let chat = rig.new_chat();
    set(&rig, chat, "Ship it\nwait go");
    rig.wait_state(chat, ChatState::Working);
    rig.done(ChatRequest::SetGoal { chat, text: None });
    assert_eq!(goal(&rig, chat), None);
    let sends = goal_sends(&rig).len();
    rig.touch("go");
    rig.wait_state(chat, ChatState::Idle);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(goal_sends(&rig).len(), sends, "no turn after it");
}

#[test]
fn handing_over_keeps_the_goal_but_pauses_it() {
    let rig = Rig::with(&[(SPACING, "5")]);
    let chat = rig.new_chat();
    rig.send(chat, "one");
    rig.wait_ends(chat, 1);
    set(&rig, chat, "Ship the tour");
    wait_for("the goal turn", || !goal_sends(&rig).is_empty());
    rig.done(ChatRequest::PauseGoal { chat, paused: true });
    rig.wait_state(chat, ChatState::Idle);
    rig.done(ChatRequest::HandOver {
        chat,
        to: crate::chat::Successor {
            agent: "codex".into(),
            account: "system".into(),
            model: None,
            effort: None,
        },
    });
    let kept = goal(&rig, chat).expect("kept");
    assert_eq!(kept.state, GoalState::Paused);
}

#[test]
fn a_branch_does_not_take_the_goal_along() {
    let rig = Rig::with(&[(SPACING, "5")]);
    let chat = rig.new_chat();
    rig.send(chat, "one");
    rig.wait_ends(chat, 1);
    set(&rig, chat, "Ship the tour");
    wait_for("the goal turn", || !goal_sends(&rig).is_empty());
    rig.done(ChatRequest::PauseGoal { chat, paused: true });
    rig.wait_state(chat, ChatState::Idle);
    let branch = match rig.ask(ChatRequest::Branch { chat, turn: 1 }) {
        Ok(ChatAnswer::Chat(chat)) => chat,
        other => panic!("{other:?}"),
    };
    assert_eq!(branch.more.goal, None);
}

#[test]
fn turns_come_no_faster_than_one_each_two_seconds() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    set(&rig, chat, "Ship the tour\nrun check");
    wait_for("a second goal turn", || goal_turns(&rig.entries(chat)) >= 2);
    let entries = rig.entries(chat);
    let at: Vec<i64> = entries
        .iter()
        .filter(|entry| matches!(entry.event, ChatEvent::TurnStarted))
        .map(|entry| entry.at_ms)
        .collect();
    assert!(at.len() >= 2);
    assert!(at[1] - at[0] >= 1_900, "{at:?}");
}
