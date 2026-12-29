use std::time::Duration;

use warpui::elements::{Element, Empty};
use warpui::fonts::FamilyId;
use warpui::platform::WindowStyle;
use warpui::r#async::Timer;
use warpui::{App, AppContext, Entity, ReadView, TypedActionView, UpdateView, View, ViewHandle};

use super::SEARCHED_AT_ONCE_BYTES;
use crate::theme::Theme;
use crate::workspace::project_sidebar::{ProjectSidebarModel, ProjectSidebarView};

struct Host(ViewHandle<ProjectSidebarView>);

impl Entity for Host {
    type Event = ();
}

impl View for Host {
    fn ui_name() -> &'static str {
        "FindHost"
    }
    fn render(&self, _: &AppContext) -> Box<dyn Element> {
        Empty::new().finish()
    }
}

impl TypedActionView for Host {
    type Action = ();
}

fn sidebar(app: &mut App) -> ViewHandle<ProjectSidebarView> {
    let (_, host) = app.add_window(WindowStyle::NotStealFocus, |ctx| {
        let model = ctx.add_model(|_| ProjectSidebarModel::new());
        let id = ctx.view_id();
        let font = FamilyId(0);
        Host(ctx.add_typed_action_view(|ctx| {
            ProjectSidebarView::new(model, id, Theme::dark(), font, font, Default::default(), ctx)
        }))
    });
    host.read(app, |host, _| host.0.clone())
}

fn ask(app: &mut App, view: &ViewHandle<ProjectSidebarView>, text: &str, query: &str) {
    view.update(app, |view, ctx| {
        view.buffer_search_open = true;
        ctx.update_view(&view.document_editor, |editor, ctx| editor.set_text(text, ctx));
        ctx.update_view(&view.buffer_search_editor, |editor, ctx| editor.set_text(query, ctx));
        view.refresh_buffer_search_at_caret(ctx);
    });
}

async fn answered(app: &App, view: &ViewHandle<ProjectSidebarView>) {
    for _ in 0..500 {
        if view.read(app, |view, _| !view.buffer_search_pending) {
            return;
        }
        Timer::after(Duration::from_millis(10)).await;
    }
    panic!("the search never answered");
}

#[test]
fn a_small_file_is_searched_at_once() {
    App::test((), |mut app| async move {
        let view = sidebar(&mut app);
        ask(&mut app, &view, "one two one", "one");
        view.read(&app, |view, _| {
            assert!(!view.buffer_search_pending);
            assert_eq!(view.buffer_search_matches, vec![0..3, 8..11]);
        });
    });
}

#[test]
fn a_large_file_is_searched_in_the_background_and_only_the_last_question_answers() {
    App::test((), |mut app| async move {
        let view = sidebar(&mut app);
        let text = "one two\n".repeat(SEARCHED_AT_ONCE_BYTES / 4);
        ask(&mut app, &view, &text, "one");
        ask(&mut app, &view, &text, "two");
        // Nothing can be replaced by places that are not known yet.
        view.update(&mut app, |view, ctx| {
            assert!(view.buffer_search_pending);
            view.replace_buffer_search_match(true, ctx);
        });
        answered(&app, &view).await;
        view.read(&app, |view, app| {
            assert_eq!(view.buffer_search_matches.len(), SEARCHED_AT_ONCE_BYTES / 4);
            assert_eq!(view.buffer_search_matches[1], 12..15);
            assert_eq!(view.document_editor.as_ref(app).get_text(), text);
        });
    });
}

#[test]
fn closing_find_drops_a_search_that_is_still_running() {
    App::test((), |mut app| async move {
        let view = sidebar(&mut app);
        ask(&mut app, &view, &"one\n".repeat(SEARCHED_AT_ONCE_BYTES), "one");
        view.update(&mut app, |view, ctx| view.close_buffer_search(ctx));
        Timer::after(Duration::from_millis(400)).await;
        assert!(view.read(&app, |view, _| view.buffer_search_matches.is_empty()));
    });
}
