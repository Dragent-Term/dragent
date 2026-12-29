//! What an agent sees of the editor and the terminals below it, and what it
//! can do there, in the real workspace.

use std::path::Path;
use std::time::{Duration, Instant};

use dragent_host::open_now::{self, DOCK_IDS};
use dragent_host::outcome::Status;
use serde_json::{json, Value};
use warpui::r#async::Timer;
use warpui::App;

use super::editor_tools::{place_in, Asker};
use crate::cli::requests;

#[test]
fn a_name_can_say_the_line() {
    assert_eq!(place_in("src/pay.rs"), ("src/pay.rs", None, None));
    assert_eq!(place_in("pay.rs:40"), ("pay.rs", Some(40), None));
    assert_eq!(place_in("pay.rs:40:7"), ("pay.rs", Some(40), Some(7)));
    assert_eq!(place_in("a:b.rs"), ("a:b.rs", None, None));
    assert_eq!(place_in(":4"), (":4", None, None));
}

#[test]
fn agents_see_and_open_what_is_in_the_editor() {
    super::pane_focus_tests::run_isolated(
        "workspace::editor_tools_tests::isolated_editor",
        "the editor was never opened for the agent",
    );
}

#[test]
#[ignore = "launched by agents_see_and_open_what_is_in_the_editor in a private DRAGENT_HOME"]
fn isolated_editor() {
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        let app = &mut app;
        let (_, workspace, _) = super::dock_fit_tests::open_workspace(app);
        let root = dragent_paths::home().join("narrow-project");
        for (file, words) in [("src/pay.rs", "one\ntwo\nthree\nfour\n"), ("web/pay.rs", "web\n"), ("notes.md", "# Notes\n")] {
            std::fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            std::fs::write(root.join(file), words).unwrap();
        }
        std::process::Command::new("git").args(["init", "-q"]).current_dir(&root).status().unwrap();
        std::fs::create_dir_all(requests::folder()).unwrap();

        let ask = |file: &str| json!({ "file": file });
        let opened = open(app, &workspace, &root, ask("src/pay.rs:3")).await.unwrap();
        assert!(opened["opened"].as_str().unwrap().ends_with("narrow-project/src/pay.rs"));
        assert_eq!(opened["also_named"], json!([]));
        until(app, &workspace, |place| place.files.iter().any(|file| file.in_front && file.line == Some(3))).await;

        // Its name is enough, and the other one is mentioned.
        let opened = open(app, &workspace, &root, ask("notes.md")).await.unwrap();
        assert!(opened["opened"].as_str().unwrap().ends_with("notes.md"));
        let opened = open(app, &workspace, &root.join("web"), ask("src/pay.rs")).await.unwrap();
        assert!(opened["opened"].as_str().unwrap().ends_with("src/pay.rs"), "from another folder of the project: {opened}");
        let either = open(app, &workspace, &root, ask("pay.rs")).await.unwrap();
        assert_eq!(either["also_named"].as_array().unwrap().len(), 1);
        let place = until(app, &workspace, |place| place.files.len() >= 2).await;
        assert!(place.shown);
        assert_eq!(place.files.iter().filter(|file| file.in_front).count(), 1);

        let refused = open(app, &workspace, &root, ask("nowhere.rs")).await.unwrap_err();
        assert_eq!((refused.status, refused.code.as_str()), (Status::InvalidTarget, "no_such_file"));
        assert_eq!(open(app, &workspace, &root, ask("web")).await.unwrap_err().code, "a_folder");

        // The note agents are told from.
        workspace.update(app, |view, ctx| view.note_open_now(ctx));
        let started = Instant::now();
        while open_now::all().is_empty() {
            assert!(started.elapsed() < Duration::from_secs(5), "nothing was noted");
            Timer::after(Duration::from_millis(20)).await;
        }

        // Terminals below the editor are panes like the others.
        let ask = |tool: &'static str, arguments: Value| {
            workspace.update(app, |view, ctx| view.pane_tool_for_cli(None, None, tool, &arguments, ctx))
        };
        let mut ask = ask;
        let below = |answer: dragent_host::cli_requests::Response| -> Value {
            assert!(answer.ok, "{answer:?}");
            serde_json::from_str(answer.data.unwrap()["output"].as_str().unwrap()).unwrap()
        };
        let new = below(ask("open", json!({ "place": "dock", "label": "tests" })));
        let id = new["pane"].as_u64().unwrap();
        assert!(id >= DOCK_IDS as u64);
        let panes = below(ask("list", json!({})))["workspace_tabs"][0]["panes"].clone();
        let dock = panes.as_array().unwrap().iter().find(|pane| pane["id"] == id).unwrap().clone();
        assert_eq!((&dock["place"], &dock["title"], &dock["visible"]), (&json!("dock"), &json!("tests"), &json!(true)));
        // Beside one that is there.
        let next = below(ask("open", json!({ "target": id, "place": "right" })));
        assert_eq!((&next["place"], &next["beside"]), (&json!("dock"), &json!(id)));
        assert_eq!(ask("move", json!({ "id": id })).failure.unwrap().code, "in_dock");
        below(ask("focus", json!({ "id": id })));
        below(ask("close", json!({ "id": id })));
        assert_eq!(ask("focus", json!({ "id": id })).failure.unwrap().code, "no_such_pane");
    });
}

type Workspace = warpui::ViewHandle<super::view::WorkspaceView>;

async fn open(app: &mut App, workspace: &Workspace, folder: &Path, arguments: Value) -> Result<Value, dragent_host::outcome::Failure> {
    let id = uuid::Uuid::new_v4().to_string();
    let asker = Asker { pane: None, terminal: None, folder: folder.to_path_buf() };
    workspace.update(app, |view, ctx| view.open_in_editor_for_cli(&id, asker, &arguments, ctx));
    let started = Instant::now();
    loop {
        if let Some(answer) = requests::take_response(&requests::folder(), &id) {
            return match answer.failure {
                Some(failure) => Err(failure),
                None => Ok(serde_json::from_str(answer.data.unwrap()["output"].as_str().unwrap()).unwrap()),
            };
        }
        assert!(started.elapsed() < Duration::from_secs(5), "never answered");
        Timer::after(Duration::from_millis(20)).await;
    }
}

/// The one workspace's place, once it is as `wanted`.
async fn until(app: &mut App, workspace: &Workspace, wanted: impl Fn(&open_now::Place) -> bool) -> open_now::Place {
    let started = Instant::now();
    loop {
        let places = workspace.update(app, |view, ctx| view.open_places(ctx));
        if let Some(place) = places.iter().find(|place| wanted(place)) {
            return place.clone();
        }
        assert!(started.elapsed() < Duration::from_secs(5), "{places:?}");
        Timer::after(Duration::from_millis(20)).await;
    }
}
