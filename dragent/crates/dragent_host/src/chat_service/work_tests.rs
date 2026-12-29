//! Background work, turns the agent begins itself, and forms.

use super::*;
use crate::chat::{Answers, ChatEvent, ChatState};

fn jobs(rig: &Rig, chat: Uuid) -> Vec<JobState> {
    let entries = rig.entries(chat);
    let states = entries.iter().filter_map(|entry| match &entry.event {
        ChatEvent::Job(job) => Some(job.state),
        _ => None,
    });
    states.collect()
}

#[test]
fn chat_agent_goes_on_by_itself_when_background_work_ends() {
    let rig = Rig::with(&[(live::IDLE_STOP_ENV, "300")]);
    let chat = rig.new_chat();
    rig.send(chat, "job build");
    rig.wait_ends(chat, 1);
    std::thread::sleep(Duration::from_millis(900));
    assert!(rig.agent_heard("shutdown").is_empty(), "it still has work running");
    rig.touch("build");
    rig.wait_ends(chat, 2);
    let entries = rig.entries(chat);
    assert!(said(&entries).contains("went on"));
    let turns: Vec<u64> = entries
        .iter()
        .filter(|entry| entry.event == ChatEvent::TurnStarted)
        .map(|entry| entry.turn)
        .collect();
    assert_eq!(turns, [1, 2]);
    assert_eq!(jobs(&rig, chat), [JobState::Running, JobState::Done]);
    wait_for("the idle agent to be stopped", || rig.agent_heard("shutdown").len() == 1);
}

#[test]
fn chat_stops_one_job_and_says_so_when_the_agent_takes_them_with_it() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "job one\njob two");
    rig.wait_ends(chat, 1);
    let stop = |job: &str| rig.ask(ChatRequest::StopJob { chat, job: job.into() });
    stop("one").unwrap();
    rig.wait_ends(chat, 2);
    assert_eq!(stop("one"), Err("It has already finished.".into()));
    rig.done(ChatRequest::Close { chat });
    assert_eq!(jobs(&rig, chat).last(), Some(&JobState::Stopped));
}

#[test]
fn chat_form_is_answered_whole_and_keeps_secrets_out_of_the_log() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "form setup");
    rig.wait_state(chat, ChatState::NeedsYou);
    let question = rig
        .entries(chat)
        .iter()
        .find_map(|entry| match &entry.event {
            ChatEvent::Asked(question) => Some(question.clone()),
            _ => None,
        })
        .expect("a form");
    assert_eq!(question.form.as_ref().unwrap().fields.len(), 2);
    let reply = |list: &[(&str, &str)]| {
        let answers: Answers = list.iter().map(|(id, given)| (id.to_string(), vec![given.to_string()])).collect();
        rig.ask(ChatRequest::Reply { chat, question: question.id.clone(), answers: Some(answers) })
    };
    assert!(reply(&[("name", "web")]).is_err(), "the key is missing");
    reply(&[("name", "web"), ("key", "hunter2")]).unwrap();
    rig.wait_ends(chat, 1);
    assert_eq!(reply(&[("name", "web"), ("key", "x")]), Err("This question was already answered.".into()));
    assert!(rig.agent_heard("form")[0].contains("hunter2"), "the agent gets it");
    let log = std::fs::read_to_string(rig.folder(chat).join("events.jsonl")).unwrap();
    assert!(log.contains("web") && !log.contains("hunter2"));
}

#[test]
fn chat_says_which_services_wait_for_a_sign_in_while_its_agent_runs() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "locked linear");
    rig.wait_ends(chat, 1);
    assert_eq!(rig.chat(chat).sign_ins, ["linear"]);
    let begin = |service: &str| rig.ask(ChatRequest::SignIn { chat, service: service.into() });
    assert_eq!(begin("linear"), Ok(ChatAnswer::Link { url: "https://linear.example/sign-in".into() }));
    assert!(begin("another").is_err(), "nobody asked for that one");
    rig.done(ChatRequest::Close { chat });
    assert!(rig.chat(chat).sign_ins.is_empty());
    assert!(begin("linear").is_err());
}
