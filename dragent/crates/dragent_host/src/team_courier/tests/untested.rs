use super::super::untested::UNTESTED_AFTER_MS;
use super::*;

/// The running team with all its work done; `files` are what t1 changed.
fn finished_team(files: &[&str]) -> (Scratch, TeamStore, String) {
    let (scratch, mut store, team) = running_team();
    store
        .execute(TeamRequest::CancelTask {
            team: team.clone(),
            task: "t2".into(),
        })
        .unwrap();
    store
        .execute(TeamRequest::FinishTask {
            team: team.clone(),
            task: "t1".into(),
            result: TaskResult {
                summary: "API looked at".into(),
                files: files.iter().map(|file| file.to_string()).collect(),
                ..Default::default()
            },
        })
        .unwrap();
    (scratch, store, team)
}

fn status(store: &TeamStore, team: &str) -> TeamStatus {
    store.team(team).unwrap().status
}

fn set_lead(fake: &Fake, activity: Option<(&str, i64)>) {
    fake.sessions
        .borrow_mut()
        .insert("lead".into(), view("lead-term", activity));
}

#[test]
fn a_team_that_changed_no_files_is_done_without_a_qa_pass() {
    let (_scratch, store, team) = finished_team(&[]);
    assert_eq!(status(&store, &team), TeamStatus::Done);
}

#[test]
fn a_quiet_lead_that_adds_no_qa_pass_ends_the_team() {
    let (_scratch, mut store, team) = finished_team(&["src/api.rs"]);
    assert_eq!(status(&store, &team), TeamStatus::Running);
    let start = super::now_ms() + 60_000;
    let fake = fake_with(&[("lead", view("lead-term", Some(("Stop", start - 30_000))))]);
    act(&mut store, &team, start, &fake);
    assert_eq!(fake.typed.borrow().len(), 1);
    assert!(fake.typed.borrow()[0].1.contains("Add the QA pass"));

    // It works on it: however long that takes, the team is at work.
    set_lead(&fake, Some(("Start", start + 1_000)));
    act(&mut store, &team, start + 10 * UNTESTED_AFTER_MS, &fake);
    assert_eq!(status(&store, &team), TeamStatus::Running);

    // It stopped without adding one: a while later the team is done.
    let stopped = start + 10 * UNTESTED_AFTER_MS + 1_000;
    set_lead(&fake, Some(("Stop", stopped)));
    act(&mut store, &team, stopped + UNTESTED_AFTER_MS - 1, &fake);
    assert_eq!(status(&store, &team), TeamStatus::Running);
    let typed_at = store.team(&team).unwrap().courier["lead"].last_typed_ms;
    let later = stopped.max(typed_at) + UNTESTED_AFTER_MS;
    act(&mut store, &team, later, &fake);
    assert_eq!(status(&store, &team), TeamStatus::Done);
    // That's no news to type into it, and it stays done.
    let current = store.team(&team).unwrap();
    assert!(lead_news_events(current).is_empty());
    act(&mut store, &team, later + 1_000, &fake);
    assert_eq!(status(&store, &team), TeamStatus::Done);

    // A QA pass added after all puts it back to work.
    store
        .execute(TeamRequest::AddTask {
            owns: Vec::new(),
            team: team.clone(),
            title: "QA".into(),
            prompt: "Test it".into(),
            depends_on: Vec::new(),
            agent: Some("claude".into()),
            model: None,
            review_of: Some("t1".into()),
            qa: true,
        })
        .unwrap();
    assert_eq!(status(&store, &team), TeamStatus::Running);
}

#[test]
fn a_team_whose_lead_is_gone_ends_too() {
    let (_scratch, mut store, team) = finished_team(&["src/api.rs"]);
    let asked = store.team(&team).unwrap().updated_at_ms;
    let fake = fake_with(&[]);
    act(&mut store, &team, asked + UNTESTED_AFTER_MS - 1_000, &fake);
    assert_eq!(status(&store, &team), TeamStatus::Running);
    act(&mut store, &team, asked + UNTESTED_AFTER_MS, &fake);
    assert_eq!(status(&store, &team), TeamStatus::Done);
}

#[test]
fn a_saved_team_left_at_work_with_nothing_to_test_opens_as_done() {
    let (scratch, store, team) = finished_team(&[]);
    let mut stuck = store.team(&team).unwrap().clone();
    stuck.status = TeamStatus::Running;
    let revision = stuck.revision;
    std::fs::write(
        scratch.0.join(format!("{team}.json")),
        serde_json::to_vec(&stuck).unwrap(),
    )
    .unwrap();
    let opened = TeamStore::open(scratch.0.clone());
    assert_eq!(status(&opened, &team), TeamStatus::Done);
    // Its lead isn't told again.
    assert_eq!(opened.team(&team).unwrap().revision, revision);
}
