//! A comment on lines of a file open in the editor, with its card; and the
//! editor beside the list of files, where the two bars make one line.

use warpui::elements::{
    Align, ChildView, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded,
    Flex, ParentElement,
};
use warpui::{AppContext, UpdateModel, UpdateView, ViewContext, ViewHandle};

use super::Preview;
use crate::theme::Theme;
use crate::workspace::project_documents::ReadOnlyDocument;
use crate::workspace::project_sidebar::sidebar_diff_comments::{
    ComposerMenu, DiffCommentAgent,
};
use crate::workspace::project_sidebar::{ProjectSidebarModel, ProjectSidebarView, SidebarTab};

const FILE: &str = "use std::collections::HashMap;\n\n/// The sessions that are open, by person.\npub struct Sessions {\n    open: HashMap<String, Session>,\n    longest: Duration,\n}\n\nimpl Sessions {\n    pub fn renew(&mut self, person: &str) -> Option<&Session> {\n        let session = self.open.get_mut(person)?;\n        session.ends = Instant::now() + self.longest;\n        Some(session)\n    }\n\n    pub fn close(&mut self, person: &str) {\n        self.open.remove(person);\n    }\n\n    pub fn sweep(&mut self) {\n        let now = Instant::now();\n        self.open.retain(|_, session| session.ends > now);\n    }\n}\n";

fn agents() -> Vec<DiffCommentAgent> {
    let one = |key: &str, title: &str, detail: &str, agent: &str, existing| DiffCommentAgent {
        key: key.into(),
        name: detail.split(" · ").next().unwrap_or(detail).into(),
        title: title.into(),
        detail: detail.into(),
        agent: agent.into(),
        existing,
        image: crate::workspace::builtin_image_for_cli(agent, true),
    };
    vec![
        one("chat:00000000-0000-0000-0000-000000000007", "Shorten the session length", "Claude Code · chat", "claude", true),
        one("existing:2", "fix-login", "Codex", "codex", true),
        one("new-chat:claude", "Claude Code", "Claude Code · Start a new chat", "claude", false),
        one("new-chat:codex", "Codex", "Codex · Start a new chat", "codex", false),
        one("new:claude", "Claude Code", "Start a new session", "claude", false),
    ]
}

fn width_of(state: &str) -> f32 {
    if state == "narrow" { 380.0 } else { 900.0 }
}

impl Preview {
    pub(super) fn prepare_line_comment(
        &mut self,
        state: &'static str,
        dark: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        let theme = if dark { Theme::dark() } else { Theme::light() };
        let (ui, mono, id) = (self.ui, self.code, self.view_id);
        let model = ctx.add_model(|_| ProjectSidebarModel::new());
        let sidebar_model = model.clone();
        let view = ctx.add_typed_action_view(|ctx| {
            ProjectSidebarView::new(sidebar_model, id, theme, ui, mono, Default::default(), ctx)
        });
        ctx.update_model(&model, |model, ctx| {
            model.begin_document_load("/no-such-folder/shop".into(), ctx);
            let document = ReadOnlyDocument {
                relative_path: "src/auth/sessions.rs".into(),
                text: FILE.into(),
                visual_path: None,
                error: None,
                fingerprint: None,
            };
            model.set_preview(document, ctx);
        });
        ctx.update_view(&view, |view, ctx| view.set_document_editor_text(FILE, ctx));
        if state == "files" {
            ctx.update_view(&view, |view, _| {
                view.sidebar_tab = SidebarTab::Files;
                view.open_sidebar_tabs = vec![SidebarTab::Files];
            });
            self.changes_repositories = Some(view);
            return;
        }
        // The editor hears of its file first, and is drawn once.
        let commented = view.clone();
        let soon = warpui::r#async::Timer::after(std::time::Duration::from_millis(60));
        ctx.spawn(soon, move |_, _, ctx| {
            if state == "caret" {
                let editor = commented.as_ref(ctx).document_editor.clone();
                ctx.update_view(&editor, |editor, ctx| {
                    let at = FILE.find("ends = Instant").unwrap_or_default();
                    editor.set_cursor_char_index(at, ctx);
                });
                ctx.focus(&editor);
                return ctx.notify();
            }
            ctx.update_view(&commented, |view, ctx| {
                view.begin_file_comment(10, 13, ctx);
                if let Some(comment) = &mut view.diff_comment {
                    comment.agents = agents();
                    comment.selected = Some(comment.agents[if state == "new" { 2 } else { 0 }].key.clone());
                    comment.menu = (state == "menu").then_some(ComposerMenu::Agents);
                }
                let field = view.diff_comment_editor.clone();
                ctx.update_view(&field, |field, ctx| {
                    field.insert_text_at_cursor("Don’t renew a session that has already ended. Close it instead.", ctx)
                });
            });
            ctx.notify();
        });
        ctx.observe(&model, |_, _, ctx| ctx.notify());
        ctx.subscribe_to_view(&view, |_, _, _, ctx| ctx.notify());
        self.changes_repositories = Some(view);
    }

    pub(super) fn line_comment_preview(
        &self,
        state: &str,
        dark: bool,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let theme = if dark { Theme::dark() } else { Theme::light() };
        let Some(view) = &self.changes_repositories else {
            return Empty::new().finish();
        };
        let document = view.as_ref(app).render_document_workspace(app, &theme, self.ui, self.code);
        if state == "files" {
            return self.editor_with_files(view, document, &theme, app);
        }
        let document = ConstrainedBox::new(
            Container::new(document).with_background_color(theme.content_background()).finish(),
        )
        .with_width(width_of(state))
        .with_height(640.0)
        .finish();
        Align::new(document).finish()
    }

    /// The bars as `render_editor_pane` and the sidebar lay them.
    fn editor_with_files(
        &self,
        view: &ViewHandle<ProjectSidebarView>,
        document: Box<dyn Element>,
        theme: &Theme,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let tab = crate::workspace::editor_tabs::HeaderTab {
            path: "src/auth/sessions.rs".into(),
            label: None,
            active: true,
            dirty: false,
            work_item: None,
            agent: None,
        };
        let sidebar = view.as_ref(app);
        let tabs = sidebar.render_workspace_tabs(vec![tab], Default::default(), theme, self.ui);
        let mut bar = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(Expanded::new(1.0, tabs).finish());
        if let Some(button) = sidebar.explorer_button(app, theme) {
            bar = bar.with_child(button);
        }
        let bar = crate::workspace::ide_chrome::nav_header_bar(bar.finish(), theme, 0.0, 8.0, 0.0);
        let editor = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(bar)
            .with_child(Expanded::new(1.0, document).finish())
            .finish();
        let files = ConstrainedBox::new(ChildView::new(view).finish()).with_width(270.0).finish();
        let row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(files)
            .with_child(Expanded::new(1.0, editor).finish())
            .finish();
        let row = Container::new(row).with_background_color(theme.content_background()).finish();
        let row = ConstrainedBox::new(row).with_width(900.0).with_height(400.0).finish();
        Align::new(row).finish()
    }
}
