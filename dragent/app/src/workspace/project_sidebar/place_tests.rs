use std::path::Path;
use std::time::Duration;

use dragent_editor::{TextPosition, TextRange};
use warpui::elements::{Element, Empty};
use warpui::fonts::FamilyId;
use warpui::platform::WindowStyle;
use warpui::r#async::Timer;
use warpui::{App, AppContext, Entity, TypedActionView, UpdateModel, View, ViewHandle};

use super::ProjectSidebarView;
use crate::theme::Theme;
use crate::workspace::project_documents::read_preview;
use crate::workspace::project_sidebar::ProjectSidebarModel;

struct Host(ViewHandle<ProjectSidebarView>);

impl Entity for Host {
    type Event = ();
}

impl View for Host {
    fn ui_name() -> &'static str {
        "PlaceHost"
    }
    fn render(&self, _: &AppContext) -> Box<dyn Element> {
        Empty::new().finish()
    }
}

impl TypedActionView for Host {
    type Action = ();
}

/// Opens `file` the way a click on `file:line` does.
fn open_at(
    app: &mut App,
    view: &ViewHandle<ProjectSidebarView>,
    root: &Path,
    file: &str,
    line: u32,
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
        let at = TextPosition {
            line: line - 1,
            character: 0,
        };
        assert!(view.navigate_active_document_to_range(
            Path::new(file),
            TextRange { start: at, end: at },
            ctx
        ));
    });
}

fn line_of_cursor(app: &App, view: &ViewHandle<ProjectSidebarView>) -> usize {
    view.read(app, |view, ctx| {
        view.document_editor.read(ctx, |editor, _| {
            editor
                .text()
                .chars()
                .take(editor.cursor_char_index())
                .filter(|c| *c == '\n')
                .count()
                + 1
        })
    })
}

#[test]
fn a_file_opens_at_the_line_asked_for() {
    let folder = tempfile::tempdir().unwrap();
    let text: String = (1..=30).map(|line| format!("line {line}\n")).collect();
    std::fs::write(folder.path().join("a.ts"), &text).unwrap();
    std::fs::write(folder.path().join("b.ts"), &text).unwrap();
    App::test((), |mut app| async move {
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
        let view = host.read(&app, |host, _| host.0.clone());
        // The first time, again while it is open, another file, and back.
        for (file, line) in [("a.ts", 12), ("a.ts", 20), ("b.ts", 5), ("a.ts", 7)] {
            open_at(&mut app, &view, folder.path(), file, line);
            Timer::after(Duration::from_millis(20)).await;
            assert_eq!(line_of_cursor(&app, &view), line as usize, "{file}");
        }
    });
}
