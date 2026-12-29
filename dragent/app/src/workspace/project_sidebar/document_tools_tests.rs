use std::path::Path;
use std::time::Duration;

use warpui::elements::{Element, Empty};
use warpui::fonts::FamilyId;
use warpui::platform::WindowStyle;
use warpui::r#async::Timer;
use warpui::{App, AppContext, Entity, TypedActionView, UpdateModel, View, ViewHandle};

use super::super::{ProjectSidebarModel, ProjectSidebarView};
use crate::browser::file_server;
use crate::theme::Theme;
use crate::workspace::project_documents::read_preview;

struct Host(ViewHandle<ProjectSidebarView>);

impl Entity for Host {
    type Event = ();
}

impl View for Host {
    fn ui_name() -> &'static str {
        "ToolsHost"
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
        let (id, font) = (ctx.view_id(), FamilyId(0));
        Host(ctx.add_typed_action_view(|ctx| {
            ProjectSidebarView::new(
                model,
                id,
                Theme::dark(),
                font,
                font,
                Default::default(),
                ctx,
            )
        }))
    });
    host.read(app, |host, _| host.0.clone())
}

async fn open(
    app: &mut App,
    view: &ViewHandle<ProjectSidebarView>,
    root: &Path,
    file: &str,
    line: bool,
) {
    let model = view.read(app, |view, _| view.model.clone());
    app.update(|ctx| {
        ctx.update_model(&model, |model, ctx| {
            model.begin_document_load(root.to_path_buf(), ctx)
        });
    });
    let preview = read_preview(root, Path::new(file));
    view.update(app, |view, ctx| {
        ctx.update_model(&model, |model, ctx| model.set_preview(preview, ctx));
        if line {
            let start = dragent_editor::TextPosition {
                line: 1,
                character: 0,
            };
            let place = dragent_editor::TextRange { start, end: start };
            view.navigate_active_document_to_range(Path::new(file), place, ctx);
        }
    });
    Timer::after(Duration::from_millis(20)).await;
}

fn shown(app: &App, view: &ViewHandle<ProjectSidebarView>) -> bool {
    view.read(app, |view, ctx| view.page_shown(ctx))
}

#[test]
fn a_web_page_opens_as_it_looks_and_as_source_when_asked() {
    let folder = tempfile::tempdir().unwrap();
    for name in ["a.html", "b.html", "c.ts"] {
        std::fs::write(folder.path().join(name), "<p>one</p>\n<p>two</p>\n").unwrap();
    }
    App::test((), |mut app| async move {
        let view = sidebar(&mut app);
        let root = folder.path();
        open(&mut app, &view, root, "a.html", false).await;
        assert!(shown(&app, &view));
        open(&mut app, &view, root, "c.ts", false).await;
        assert!(!shown(&app, &view), "code is code");
        open(&mut app, &view, root, "a.html", true).await;
        assert!(!shown(&app, &view), "a line is a place in the source");
        view.update(&mut app, |view, ctx| view.toggle_page(ctx));
        assert!(shown(&app, &view), "the button still shows the page");
        open(&mut app, &view, root, "a.html", false).await;
        assert!(shown(&app, &view));
        view.update(&mut app, |view, ctx| view.toggle_page(ctx));
        assert!(!shown(&app, &view));
        open(&mut app, &view, root, "b.html", false).await;
        assert!(!shown(&app, &view), "the choice is kept for the next page");
    });
}

#[test]
fn clicking_the_open_page_again_comes_back_to_it() {
    let folder = tempfile::tempdir().unwrap();
    for name in ["a.html", "b.html"] {
        std::fs::write(folder.path().join(name), "<p>one</p>\n<p>two</p>\n").unwrap();
    }
    App::test((), |mut app| async move {
        let view = sidebar(&mut app);
        let root = folder.path();
        let whole = root.join("a.html");
        open(&mut app, &view, root, "a.html", false).await;
        let page = view.read(&app, |view, _| view.tools.page.clone().unwrap().1);
        let at = |app: &App| page.read(app, |page, _| page.session().url.clone());
        let start = at(&app);
        let other = file_server::address(root, Path::new("b.html")).unwrap();
        page.update(&mut app, |page, ctx| page.navigate(other.clone(), ctx));
        assert_eq!(at(&app), other);
        view.update(&mut app, |view, ctx| {
            view.document_asked_for(&whole, false, ctx)
        });
        assert_eq!(at(&app), start);

        view.update(&mut app, |view, ctx| {
            view.document_asked_for(&whole, true, ctx)
        });
        assert!(!shown(&app, &view), "a line is a place in the source");
        view.update(&mut app, |view, ctx| {
            view.document_asked_for(&whole, false, ctx)
        });
        assert!(shown(&app, &view));
    });
}

#[test]
fn the_choices_are_kept_for_the_next_start() {
    App::test((), |mut app| async move {
        let (one, two) = (sidebar(&mut app), sidebar(&mut app));
        one.update(&mut app, |view, ctx| view.set_explorer_hidden(true, ctx));
        let saved = one.read(&app, |view, ctx| view.persist_editor_ui(ctx));
        two.update(&mut app, |view, _| view.restore_editor_ui(&saved));
        assert!(two.read(&app, |view, _| view.explorer_hidden()));
        two.update(&mut app, |view, _| view.restore_editor_ui("{}"));
        assert!(
            !two.read(&app, |view, _| view.explorer_hidden()),
            "an older save shows it"
        );
    });
}

#[test]
fn the_whole_text_is_copied_with_edits_that_are_not_saved() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("c.ts"), "saved\n").unwrap();
    App::test((), |mut app| async move {
        let view = sidebar(&mut app);
        open(&mut app, &view, folder.path(), "c.ts", false).await;
        let copied = |app: &mut App| {
            view.update(app, |view, ctx| {
                view.copy_contents(ctx);
                ctx.clipboard().read().plain_text
            })
        };
        assert_eq!(copied(&mut app), "saved\n");
        let model = view.read(&app, |view, _| view.model.clone());
        app.update(|ctx| {
            ctx.update_model(&model, |model, _| {
                model.buffer.as_mut().unwrap().replace_text("edited\n");
            })
        });
        assert_eq!(copied(&mut app), "edited\n");
        assert!(view.read(&app, |view, _| view.tools.copied));
    });
}
