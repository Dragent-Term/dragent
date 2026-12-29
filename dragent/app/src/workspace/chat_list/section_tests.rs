use std::path::PathBuf;
use std::time::{Duration, Instant};

use chrono::{Local, TimeZone};
use dragent_host::conversations::{Conversation, ConversationKey, Mark};
use uuid::Uuid;
use warpui::platform::WindowStyle;
use warpui::{App, SingletonEntity, TypedActionView, UpdateView, View, ViewHandle};

use super::super::left_panel::{LeftPanelAction, LeftPanelView};
use super::super::machine_sidebar::MachineFilter;
use super::super::{CustomAgentDefinition, SidebarFocus};
use super::menu::{entries, Entry};
use super::row::{agent_name, short_age, title};
use super::section::listed;
use super::state::FIRST;
use super::{ChatListAction, ChatRow, OpenMenu, Part, SectionAction, SectionState, Shown};
use crate::theme::Theme;

fn row(title: &str, agent: &str, place: &str) -> ChatRow {
    ChatRow {
        conversation: Conversation {
            key: ConversationKey::Chat(Uuid::new_v4()),
            agent: agent.into(),
            account: "system".into(),
            session: None,
            title: title.into(),
            folder: PathBuf::from("/work").join(place),
            updated_at_ms: 0,
            mark: Mark::Quiet,
            done: false,
            snoozed_until_ms: None,
            now: Default::default(),
        },
        place: place.into(),
        machine: None,
        offline: false,
        active: false,
    }
}

fn rows(count: usize) -> Vec<ChatRow> {
    (0..count)
        .map(|index| row(&format!("Chat {index}"), "claude", "shop"))
        .collect()
}

fn reviewer() -> CustomAgentDefinition {
    serde_json::from_value(serde_json::json!({
        "id": "reviewer",
        "name": "Careful Reviewer"
    }))
    .unwrap()
}

#[test]
fn a_search_looks_at_title_place_and_agent() {
    let list = [
        row("Fix the login", "claude", "shop"),
        row("Écrire la doc", "codex", "site"),
        row("", "custom:reviewer", "No project"),
    ];
    let customs = [reviewer()];
    let found = |search: &str| -> Vec<usize> {
        let listed = listed(&list, 100, search, &MachineFilter::All, &customs);
        assert_eq!(listed.total, listed.rows.len());
        listed
            .rows
            .iter()
            .map(|found| list.iter().position(|row| row == *found).unwrap())
            .collect()
    };
    assert_eq!(found(""), [0, 1, 2]);
    assert_eq!(found("login"), [0]);
    assert_eq!(found("écrire"), [1]);
    assert_eq!(found("site"), [1]);
    assert_eq!(found("no project"), [2]);
    assert_eq!(found("claude"), [0]);
    assert_eq!(found("careful"), [2]);
    assert!(found("billing").is_empty());
}

#[test]
fn the_computer_filter_applies() {
    let mut there = row("There", "claude", "shop");
    there.machine = Some("Build server".into());
    let list = [row("Here", "claude", "shop"), there];
    let titles = |filter: MachineFilter| -> Vec<String> {
        listed(&list, 100, "", &filter, &[])
            .rows
            .iter()
            .map(|row| row.conversation.title.clone())
            .collect()
    };
    assert_eq!(titles(MachineFilter::All), ["Here", "There"]);
    assert_eq!(titles(MachineFilter::Local), ["Here"]);
    assert!(titles(MachineFilter::Machine("another".into())).is_empty());
}

#[test]
fn a_search_looks_past_the_rows_shown() {
    let mut list = rows(1000);
    list[900].conversation.title = "Needle".into();
    let all = listed(&list, FIRST, "", &MachineFilter::All, &[]);
    assert_eq!((all.rows.len(), all.total), (FIRST, 1000));
    let needle = listed(&list, FIRST, "needle", &MachineFilter::All, &[]);
    assert_eq!((needle.rows.len(), needle.total), (1, 1));
    let many = listed(&list, FIRST, "chat", &MachineFilter::All, &[]);
    assert_eq!((many.rows.len(), many.total), (FIRST, 999));
}

#[test]
fn a_row_is_named_by_its_title_or_its_agent() {
    let customs = [reviewer()];
    let name = |text: &str, agent: &str| {
        title(&row(text, agent, "shop").conversation, &customs).into_owned()
    };
    assert_eq!(name(" Fix it ", "claude"), "Fix it");
    assert_eq!(name("Two\nlines", "claude"), "Two lines");
    assert_eq!(name("  ", "codex"), agent_name("codex", &[]));
    assert_ne!(name("", "codex"), "codex");
    assert_eq!(name("", "custom:reviewer"), "Careful Reviewer");
    assert_eq!(name("", "custom:gone"), "gone");
}

#[test]
fn ages_are_short() {
    let minute = 60_000;
    let age = |minutes: i64| short_age(0, minutes * minute);
    assert_eq!(age(0), "now");
    assert_eq!(age(59), "59m");
    assert_eq!(age(150), "2h");
    assert_eq!(age(3 * 1440), "3d");
    assert_eq!(age(15 * 1440), "2w");
    assert_eq!(short_age(minute, 0), "now");
}

#[test]
fn a_rows_menu_offers_what_it_can_do() {
    let now = Local.with_ymd_and_hms(2026, 3, 4, 10, 0, 0).unwrap();
    let mut chat = row("Chat", "claude", "shop").conversation;
    let menu = entries(&chat, now);
    assert_eq!(menu[..3], [Entry::Rename, Entry::NameAgain, Entry::MoveToDone]);
    assert!(menu[3..menu.len() - 1]
        .iter()
        .all(|entry| matches!(entry, Entry::Snooze(..))));
    assert_eq!(menu.len(), 8);
    assert_eq!(menu.last(), Some(&Entry::Delete));

    chat.done = true;
    chat.snoozed_until_ms = Some(now.timestamp_millis() + 1);
    let asleep = [
        Entry::Rename,
        Entry::NameAgain,
        Entry::MoveOutOfDone,
        Entry::BringBack,
        Entry::Delete,
    ];
    assert_eq!(entries(&chat, now), asleep);
    // Its time has come: it can be snoozed again.
    chat.snoozed_until_ms = Some(now.timestamp_millis());
    assert_eq!(entries(&chat, now).len(), 8);

    chat.key = ConversationKey::Terminal(Uuid::new_v4());
    let terminal = [Entry::Rename, Entry::NameAgain, Entry::MoveOutOfDone, Entry::Delete];
    assert_eq!(entries(&chat, now), terminal);
}

#[test]
fn the_panel_draws_and_remembers_the_section() {
    let sandbox = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "workspace::chat_list::section_tests::isolated_the_panel_draws_and_remembers_the_section",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("DRAGENT_HOME", sandbox.path())
        .output()
        .unwrap();
    print!("{}", String::from_utf8_lossy(&output.stdout));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn act(app: &mut App, panel: &ViewHandle<LeftPanelView>, action: SectionAction) {
    panel.update(app, |panel, ctx| {
        panel.handle_action(&LeftPanelAction::Chats(action), ctx)
    });
}

/// The fastest of many builds of the whole panel.
fn build_time(app: &mut App, panel: &ViewHandle<LeftPanelView>) -> Duration {
    panel.read(app, |panel, ctx| {
        (0..30)
            .map(|_| {
                let started = Instant::now();
                drop(panel.render(ctx));
                started.elapsed()
            })
            .min()
            .unwrap()
    })
}

#[test]
#[ignore = "launched by the_panel_draws_and_remembers_the_section in a private DRAGENT_HOME"]
fn isolated_the_panel_draws_and_remembers_the_section() {
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        app.update(|ctx| {
            ctx.add_singleton_model(crate::auth::AuthManager::preview);
            ctx.add_singleton_model(crate::settings::AccountStore::new);
            ctx.add_singleton_model(crate::settings::OrgStore::new);
            ctx.add_singleton_model(crate::organisation_context::OrganisationContext::preview);
            ctx.add_singleton_model(crate::settings::machines_store::MachinesStore::preview);
        });
        let (_, panel) = app.add_window(WindowStyle::NotStealFocus, |ctx| {
            let font = warpui::fonts::Cache::handle(ctx)
                .update(ctx, |cache, _| crate::fonts::ui_family(cache));
            let width = warpui::elements::resizable_state_handle(260.0);
            LeftPanelView::new(ctx, ctx.view_id(), font, Theme::dark(), width)
        });
        let show = |app: &mut App, rows: Vec<ChatRow>, done: Vec<ChatRow>| {
            panel.update(app, |panel, _| {
                panel.chats = std::rc::Rc::new(Shown { rows, done });
            });
        };

        // Only the rows shown are built, however many there are.
        show(&mut app, rows(FIRST), Vec::new());
        let few = build_time(&mut app, &panel);
        show(&mut app, rows(1000), rows(1000));
        let many = build_time(&mut app, &panel);
        println!("{FIRST} rows {few:?}, 1000 rows {many:?}");
        assert!(
            many < few * 3 + Duration::from_millis(1),
            "{few:?} {many:?}"
        );
        panel.update(&mut app, |panel, ctx| {
            panel.sidebar_mouse_states.borrow_mut().clear();
            drop(panel.render(ctx));
            let rows = panel.sidebar_mouse_states.borrow();
            let drawn = rows
                .keys()
                .filter(|key| key.starts_with("chat-row-") && !key.ends_with("-menu"))
                .count();
            assert_eq!(drawn, FIRST, "Done is folded");
        });
        panel.update(&mut app, |panel, ctx| {
            let editor = panel.sidebar_search_editor.clone();
            ctx.update_view(&editor, |editor, ctx| editor.set_text("chat 99", ctx));
        });
        let searched = build_time(&mut app, &panel);
        println!("searching 2000 rows {searched:?}");
        assert!(searched < Duration::from_millis(16), "{searched:?}");
        panel.update(&mut app, |panel, ctx| {
            let editor = panel.sidebar_search_editor.clone();
            ctx.update_view(&editor, |editor, ctx| editor.set_text("", ctx));
        });

        // More, and back.
        let limit = |app: &App| panel.read(app, |panel, _| panel.chats_state.limit(Part::Rows));
        act(&mut app, &panel, SectionAction::ShowMore(Part::Rows));
        act(&mut app, &panel, SectionAction::ShowMore(Part::Rows));
        assert_eq!(limit(&app), FIRST + 40);
        act(&mut app, &panel, SectionAction::ShowFewer(Part::Rows));
        assert_eq!(limit(&app), FIRST);

        // Folded: no row is built, and it is still folded next time.
        act(&mut app, &panel, SectionAction::ToggleFold);
        panel.update(&mut app, |panel, ctx| {
            panel.sidebar_mouse_states.borrow_mut().clear();
            drop(panel.render(ctx));
            let states = panel.sidebar_mouse_states.borrow();
            assert!(states.contains_key("chats-header"));
            assert!(!states.keys().any(|key| key.starts_with("chat-row-")));
            drop(states);
            let saved = panel.persist_ui();
            panel.chats_folded = false;
            panel.restore_ui(&saved);
            assert!(panel.chats_folded);
            panel.restore_ui("{}");
            assert!(!panel.chats_folded, "an older save opens it");
        });

        // Renaming in place, and what closes the menu.
        let row = rows(1).remove(0);
        let key = row.conversation.key;
        show(&mut app, vec![row], Vec::new());
        act(
            &mut app,
            &panel,
            SectionAction::ToggleMenu(OpenMenu::Row(key)),
        );
        let menu = |app: &App| {
            panel.read(app, |panel, _| {
                super::menu_overlay(panel, panel.workspace_view_id).is_some()
            })
        };
        assert!(menu(&app));
        act(&mut app, &panel, SectionAction::StartRename(key));
        assert!(!menu(&app));
        panel.read(&app, |panel, ctx| {
            assert_eq!(panel.sidebar_focus, SidebarFocus::RenameChat(key));
            let text = panel
                .sidebar_rename_editor
                .read(ctx, |editor, _| editor.get_text().to_string());
            assert_eq!(text, "Chat 0");
        });
        act(&mut app, &panel, SectionAction::CommitRename);
        panel.read(&app, |panel, _| {
            assert_eq!(panel.sidebar_focus, SidebarFocus::None);
        });
        // The row it belonged to is gone.
        act(
            &mut app,
            &panel,
            SectionAction::ToggleMenu(OpenMenu::Row(key)),
        );
        show(&mut app, Vec::new(), Vec::new());
        assert!(!menu(&app));
        panel.read(&app, |panel, ctx| drop(panel.render(ctx)));
    });
}
