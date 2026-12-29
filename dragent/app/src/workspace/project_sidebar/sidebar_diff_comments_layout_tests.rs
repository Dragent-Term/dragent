use std::collections::HashSet;

use warpui::geometry::vector::Vector2F;
use warpui::{AppContext, View, ViewHandle};
use warpui_core::platform::WindowStyle;
use warpui_core::{App, Presenter, TypedActionView, WindowInvalidation};

use super::*;
use crate::workspace::project_sidebar::model::ProjectSidebarModel;

/// Draws the real sidebar view's composer card at a given width.
struct Harness {
    sidebar: ViewHandle<ProjectSidebarView>,
    width: f32,
}

impl Entity for Harness {
    type Event = ();
}

impl View for Harness {
    fn ui_name() -> &'static str {
        "DiffCommentHarness"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        let sidebar = self.sidebar.as_ref(app);
        let Some(comment) = sidebar.diff_comment.as_ref() else {
            return Empty::new().finish();
        };
        ConstrainedBox::new(sidebar.render_composer(comment))
            .with_width(self.width)
            .finish()
    }
}

impl TypedActionView for Harness {
    type Action = ();
}

fn agent(key: &str, existing: bool) -> DiffCommentAgent {
    DiffCommentAgent {
        key: key.into(),
        name: "Claude Code".into(),
        title: if existing {
            "fix-login-flow-for-sso-users".into()
        } else {
            "Claude Code".into()
        },
        detail: if existing {
            "Claude Code · running here".into()
        } else {
            "Start a new session".into()
        },
        agent: "claude".into(),
        existing,
        image: None,
    }
}

fn comment(selected: Option<&str>, menu: Option<ComposerMenu>, error: bool) -> DiffComment {
    DiffComment {
        anchor: DiffCommentAnchor {
            path: "src/very/long/path/to/a/module_with_a_long_name.rs".into(),
            target: Some(GitDiffTarget::Unstaged),
            start: 12,
            end: 18,
            start_deleted: false,
            end_deleted: false,
        },
        workspace: None,
        context_hunk: None,
        code: String::new(),
        root: "/repo".into(),
        text: "Please rename this and add a test".into(),
        agents: vec![agent("existing:1", true), agent("new:claude", false)],
        selected: selected.map(str::to_string),
        selection_override: false,
        menu,
        menu_active: 0,
        search: String::new(),
        placement: Placement::Split,
        sending: false,
        error: error.then(|| "That session has ended; pick another".into()),
        lines: 1,
        generation: uuid::Uuid::new_v4(),
        scroll: ClippedScrollStateHandle::default(),
    }
}

/// Lay the card out in every state; a layout mistake (such as an
/// unbounded flexible child) panics here instead of in the app.
#[test]
fn the_card_lays_out_in_every_state_and_width() {
    let states = [
        comment(None, None, false),
        comment(Some("new:claude"), None, false),
        comment(Some("new:claude"), Some(ComposerMenu::Placement), false),
        comment(Some("existing:1"), Some(ComposerMenu::Agents), true),
    ];
    for width in [420.0_f32, 240.0] {
        for state in states.clone() {
            App::test((), move |mut app| async move {
                let app = &mut app;
                let (window_id, harness) =
                    app.add_window(WindowStyle::NotStealFocus, move |ctx| {
                        let model = ctx.add_model(|_| ProjectSidebarModel::new());
                        let view_id = ctx.view_id();
                        let sidebar = ctx.add_typed_action_view(|c| {
                            ProjectSidebarView::new(
                                model,
                                view_id,
                                Theme::dark(),
                                FamilyId(0),
                                FamilyId(0),
                                Default::default(),
                                c,
                            )
                        });
                        Harness { sidebar, width }
                    });
                let sidebar = harness.read(app, |h, _| h.sidebar.clone());
                sidebar.update(app, |view, _| view.diff_comment = Some(state));
                let mut presenter = Presenter::new(window_id);
                let invalidation = WindowInvalidation {
                    updated: HashSet::from([app.root_view_id(window_id).unwrap()]),
                    ..Default::default()
                };
                app.update(move |ctx| {
                    presenter.invalidate(invalidation, ctx);
                    presenter.build_scene(Vector2F::new(800.0, 600.0), 1.0, None, ctx);
                });
            });
        }
    }
}

/// The workspace draws the code editor's diff (and the card in it) from
/// this view's state, so opening a comment must tell it to repaint.
#[test]
fn opening_a_comment_signals_views_that_draw_it() {
    App::test((), |mut app| async move {
        let app = &mut app;
        let (_, harness) = app.add_window(WindowStyle::NotStealFocus, |ctx| {
            let model = ctx.add_model(|_| ProjectSidebarModel::new());
            let view_id = ctx.view_id();
            let sidebar = ctx.add_typed_action_view(|c| {
                ProjectSidebarView::new(
                    model,
                    view_id,
                    Theme::dark(),
                    FamilyId(0),
                    FamilyId(0),
                    Default::default(),
                    c,
                )
            });
            Harness {
                sidebar,
                width: 420.0,
            }
        });
        let signals = std::rc::Rc::new(std::cell::Cell::new(0));
        let sidebar = harness.read(app, |h, _| h.sidebar.clone());
        harness.update(app, |_, ctx| {
            let signals = signals.clone();
            ctx.subscribe_to_view(&sidebar, move |_, _, _, _| signals.set(signals.get() + 1));
        });
        sidebar.update(app, |view, ctx| {
            view.begin_diff_comment(
                "src/lib.rs".into(),
                Some(GitDiffTarget::Unstaged),
                3,
                5,
                false,
                false,
                ctx,
            )
        });
        assert!(signals.get() > 0, "opening the card didn't signal");
        let before = signals.get();
        sidebar.update(app, |view, ctx| {
            view.handle_diff_comment_sidebar_action(
                &SidebarAction::DiffCommentMenu(ComposerMenu::Placement),
                ctx,
            );
        });
        assert!(signals.get() > before, "opening a menu didn't signal");
    });
}

#[test]
fn the_card_starts_small_and_grows_with_the_words() {
    let wide = 10_000.0;
    assert_eq!(text_lines("", wide), 1);
    assert_eq!(text_lines("Rename this", wide), 1);
    assert_eq!(text_lines("One\nTwo", wide), 2);
    let long = "word ".repeat(16);
    assert_eq!(text_lines(&long, wide), 2, "a long line wraps");
    assert!(text_lines(&long, 200.0) > 2, "sooner in a narrow card");
    assert_eq!(text_lines(&"line\n".repeat(40), wide), TEXT_LINES, "past that it scrolls");

    let mut card = comment(None, None, false);
    let small = card.height();
    card.lines = 3;
    assert_eq!(card.height(), small + crate::theme::scaled(TEXT_LINE * 2.0));
}
