use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use dragent_host::conversations::{Conversation, ConversationKey, Mark};
use uuid::Uuid;
use warpui::App;

use super::read::{Places, Root};
use super::show::{laid_over, Change, Live, Open, Pending};
use super::test_service::{chat, run_alone, Service, Services, Window};
use super::ChatRow;

fn row(key: ConversationKey, title: &str) -> ChatRow {
    ChatRow {
        conversation: Conversation {
            key,
            agent: "claude".into(),
            account: "system".into(),
            session: None,
            title: title.into(),
            folder: "/work/app".into(),
            updated_at_ms: 0,
            mark: Mark::Unread,
            done: false,
            snoozed_until_ms: None,
            now: Default::default(),
        },
        place: "app".into(),
        machine: None,
        offline: false,
        active: false,
    }
}

#[test]
fn what_the_window_knows_comes_before_what_was_read() {
    let (chat, old, new) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
    let rows = [
        row(ConversationKey::Chat(chat), "chat"),
        row(ConversationKey::Terminal(old), "terminal"),
        row(ConversationKey::Terminal(Uuid::from_u128(9)), "closed"),
    ];
    // Pane `new` resumed the conversation of `old`.
    let key_of = |pane| ConversationKey::Terminal(if pane == new { old } else { pane });
    let live = Live {
        open: vec![
            Open::a_chat(chat, Uuid::from_u128(4), Mark::Quiet),
            Open::terminal(new, Some(Mark::NeedsYou)),
            Open::terminal(old, Some(Mark::Working)),
        ],
        front: Some(new),
        ..Default::default()
    };
    let shown = laid_over(&rows, &[], &live, key_of);
    let marks: Vec<(Mark, bool)> = shown
        .rows
        .iter()
        .map(|row| (row.conversation.mark, row.active))
        .collect();
    assert_eq!(
        marks,
        [
            (Mark::Quiet, false),
            (Mark::NeedsYou, true),
            (Mark::Unread, false)
        ]
    );

    // A pane the window knows nothing of keeps what was read.
    let live = Live {
        open: vec![Open::terminal(old, None)],
        front: None,
        ..Default::default()
    };
    assert_eq!(
        laid_over(&rows, &[], &live, key_of).rows[1]
            .conversation
            .mark,
        Mark::Unread
    );

    let act = |key, change| Pending {
        id: 0,
        key,
        computer: None,
        change,
        done_at: None,
    };
    let acts = [
        act(rows[0].conversation.key, Change::Done(true)),
        act(rows[1].conversation.key, Change::Gone),
        act(rows[2].conversation.key, Change::Title("Renamed".into())),
    ];
    let shown = laid_over(&rows, &acts, &Live::default(), key_of);
    let titles = |rows: &[ChatRow]| -> Vec<String> {
        rows.iter()
            .map(|row| row.conversation.title.clone())
            .collect()
    };
    assert_eq!(
        (titles(&shown.rows), titles(&shown.done)),
        (vec!["Renamed".into()], vec!["chat".into()])
    );
}

#[test]
fn a_teams_workers_are_left_to_their_lead() {
    let id = Uuid::from_u128;
    let rows = [
        row(ConversationKey::Chat(id(1)), "lead"),
        row(ConversationKey::Chat(id(2)), "chat worker"),
        row(ConversationKey::Terminal(id(3)), "terminal worker"),
        row(ConversationKey::Terminal(id(4)), "resumed worker"),
    ];
    let task = |id: Uuid, earlier: Uuid| {
        serde_json::json!({"id": "t", "title": "T", "status": "done", "review": false, "workspace": null,
            "worker_pane": id, "earlier_panes": [earlier]})
    };
    let groups: Vec<crate::teams::sidebar::CoordinationGroup> = serde_json::from_value(serde_json::json!([{
        "id": "team-1", "title": "T", "status": "done", "needs_you": 0, "lead_pane": id(1),
        "tasks": [task(id(2), id(3)), task(id(5), id(1))],
    }]))
    .unwrap();
    let live = Live {
        workers: crate::teams::sidebar::worker_sessions(&groups, &Default::default()),
        ..Default::default()
    };
    // Pane 5 went on with the conversation of pane 4.
    let key_of = |pane| ConversationKey::Terminal(if pane == id(5) { id(4) } else { pane });
    let shown = laid_over(&rows, &[], &live, key_of);
    let titles: Vec<_> = shown.rows.iter().map(|row| row.conversation.title.as_str()).collect();
    assert_eq!(titles, ["lead"]);
}

#[test]
fn a_window_reads_the_list() {
    run_alone("read_tests::isolated_reading");
}

#[test]
#[ignore = "run by a_window_reads_the_list in a private DRAGENT_HOME"]
fn isolated_reading() {
    App::test(dragent_assets::DragentAssets, |app| async move {
        let home = dragent_paths::home();
        let root = home.join("projects").join("shop");
        let near = crate::remote_fs::alias("box-1", "/home/me/api");
        let far = crate::remote_fs::alias("box-2", "/home/me/web");
        let mut window = Window::open(app, &root).await;
        let one = |id, folder: &PathBuf, title: &str, at| {
            Service::with(vec![chat(id, folder, title, at)])
        };
        let (here, box_1, box_2) = (
            one(1, &root, "here", 10),
            one(2, &near, "near", 30),
            one(3, &far, "far", 20),
        );
        let services = Arc::new(Services {
            here: here.clone(),
            there: [
                ("box-1".to_string(), box_1.clone()),
                ("box-2".to_string(), box_2.clone()),
            ]
            .into(),
            ..Default::default()
        });
        window.use_services(&services, Duration::from_millis(100));
        window.with(|view, _| {
            view.open_project_roots.push(root.clone());
            view.open_project_roots.push(near.clone());
            view.open_project_roots.push(far.clone());
        });

        // Ten requests at once: one read, and one after it.
        window.with(|view, ctx| (0..10).for_each(|_| view.refresh_chat_list(ctx)));
        window.settled().await;
        window
            .until("everyone answered", |view| {
                view.chat_list.shown.borrow().rows.len() == 3
            })
            .await;
        assert_eq!(here.lists(), 2);
        assert_eq!(window.titles(), ["near", "far", "here"]);
        let shown = window.shown();
        assert_eq!(shown.rows[0].machine.as_deref(), Some("box-1"));
        assert_eq!(
            (shown.rows[2].machine.clone(), shown.rows[2].place.as_str()),
            (None, "shop")
        );
        assert!(shown.rows.iter().all(|row| !row.offline));

        // One is away and one never answers: the others go on, and both keep
        // what they had.
        box_1.away.store(true, Ordering::Relaxed);
        box_2.hold(true);
        here.chats.lock().unwrap().push(chat(4, &root, "new", 40));
        window.read_again().await;
        assert_eq!(window.titles(), ["new", "near", "far", "here"]);
        let offline = |view: &super::super::view::WorkspaceView| {
            view.chat_list
                .shown
                .borrow()
                .rows
                .iter()
                .map(|row| row.offline)
                .collect::<Vec<_>>()
        };
        window
            .until("both count as away", |view| {
                offline(view) == [false, true, true, false]
            })
            .await;
        // It isn't asked again before it has answered.
        let asked = box_2.lists();
        window.read_again().await;
        assert_eq!(box_2.lists(), asked);
        box_1.away.store(false, Ordering::Relaxed);
        box_2.hold(false);
        window.read_again().await;
        window
            .until("all are back", |view| offline(view) == [false; 4])
            .await;

        // Nothing changed: the same list stays, so nothing is drawn again.
        let held = window.with(|view, _| view.chat_list.shown.borrow().clone());
        window.read_again().await;
        window.with(|view, _| assert!(std::rc::Rc::ptr_eq(&held, &view.chat_list.shown.borrow())));

        // Folded, nobody is asked; unfolding asks.
        let lists = here.lists();
        let fold = |window: &mut Window, folded| {
            window.with(|view, ctx| {
                let panel = view.left_panel_view.clone();
                panel.update(ctx, |panel, _| panel.chats_folded = folded);
                view.sync_chat_list(ctx);
            })
        };
        fold(&mut window, true);
        window.with(|view, ctx| view.refresh_chat_list(ctx));
        window.settled().await;
        assert_eq!(here.lists(), lists);
        fold(&mut window, false);
        window.until("it asked", |_| here.lists() > lists).await;
        window.settled().await;

        // Its computer has no project any more.
        window.with(|view, _| {
            view.open_project_roots
                .retain(|root| !crate::remote_fs::is_remote(root))
        });
        window.read_again().await;
        assert_eq!(window.titles(), ["new", "here"]);

        places();
    });
}

fn places() {
    let work = dragent_paths::home().join("work");
    let folder = |path: &str| {
        let folder = work.join(path);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    };
    let root = |path: &str, project: &str| Root {
        folder: folder(path),
        project: folder(project),
    };
    let named = Places::of(
        &[
            root("shop", "shop"),
            root("shop/tools", "shop/tools"),
            root("trees/fix-login", "shop"),
        ],
        true,
    );
    assert_eq!(named.name(&folder("shop/src")), "shop");
    // The deepest one holds it.
    assert_eq!(named.name(&folder("shop/tools/src")), "tools");
    // A workspace goes by its project's name.
    assert_eq!(named.name(&folder("trees/fix-login")), "shop");
    // Not by names that only begin alike.
    assert_eq!(named.name(&folder("shopping")), "shopping");
    assert_eq!(named.name(&super::super::home::folder()), "No project");
}
