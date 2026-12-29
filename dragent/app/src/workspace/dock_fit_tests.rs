//! Draws the real workspace in a narrow window: whatever the right sidebar
//! shows, its buttons stay in the window and the panes keep room to work in.

use std::sync::Arc;

use warpui::geometry::vector::Vector2F;
use warpui::platform::WindowStyle;
use warpui::{App, UpdateView};
use warpui_core::WindowInvalidation;

use super::environment_panel::EnvironmentPage;
use super::header::DOCK_TOGGLE_POSITION;
use super::pane::WorkspacePane;
use super::pane_layout::PaneLayout;
use super::project_sidebar::{SidebarOpenTabs, SidebarTab};
use super::view::{PaneTab, WorkspaceView};
use crate::realtime::manager::SessionManager;
use crate::terminal::TerminalView;

/// The test platform's window.
const WINDOW: (f32, f32) = (1024.0, 768.0);

/// The real workspace with one terminal open and both sidebars shown, every
/// column as wide as it was ever dragged.
pub(super) fn open_workspace(
    app: &mut App,
) -> (
    warpui::WindowId,
    warpui::ViewHandle<WorkspaceView>,
    warpui::ViewHandle<TerminalView>,
) {
    let root = dragent_paths::home().join("narrow-project");
    std::fs::create_dir_all(&root).unwrap();
    app.update(|ctx| {
        ctx.add_singleton_model(crate::auth::AuthManager::preview);
        ctx.add_singleton_model(crate::settings::AccountStore::new);
        ctx.add_singleton_model(crate::settings::OrgStore::new);
        ctx.add_singleton_model(crate::organisation_context::OrganisationContext::preview);
        ctx.add_singleton_model(crate::settings::machines_store::MachinesStore::preview);
        ctx.add_singleton_model(crate::automations::AutomationRuntime::preview);
        ctx.add_singleton_model(crate::cli::inbox::CliInbox::preview);
        ctx.add_singleton_model(|_| SessionManager {
            session: None,
            forwards: Vec::new(),
            forward_error: None,
            forward_busy: false,
            #[cfg(not(target_family = "wasm"))]
            _forward_tunnel: None,
            idle_epoch: 0,
            share_busy: None,
            viewer_theme_id: None,
        });
    });
    let fixture = dragent_persistence::PersistedSession {
        session: dragent_persistence::SerializedSession {
            tabs: Vec::new(),
            active_tab_id: 0,
            active_pane_uuid: None,
            chrome: Default::default(),
            layouts: Default::default(),
            document: dragent_persistence::SerializedDocumentSession {
                root: root.clone(),
                ..Default::default()
            },
        },
        blocks: Default::default(),
        agent_blocks: Default::default(),
        working_copies: Vec::new(),
        workspace_work_items: Vec::new(),
        workspace_events: Vec::new(),
        canonical_workspace_events: Vec::new(),
    };
    let (window, workspace) = app.add_window(WindowStyle::NotStealFocus, |ctx| {
        WorkspaceView::build_prepared(
            ctx,
            true,
            (Some(fixture), dragent_persistence::WriterHandles::noop()),
        )
    });
    let terminal = workspace.update(app, |view, ctx| {
        view.persists_session_snapshot = false;
        view.project_start_visible = false;
        view.work_item_tab_open = false;
        let terminal = ctx.add_typed_action_view(|ctx| {
            TerminalView::new_remote(root.clone(), Arc::new(|_| {}), ctx)
        });
        let id = view.next_tab_id;
        view.next_tab_id += 1;
        let pane = WorkspacePane::Terminal(terminal.clone());
        let surface_id = view.register_surface(&pane, ctx);
        view.tabs.push(PaneTab {
            id,
            surface_id,
            title: "terminal".into(),
            custom_label: None,
            color: None,
            work_item_id: None,
            project_root: Some(root.clone()),
            hidden_from_sidebar: false,
            pane,
        });
        view.active_tab_id = id;
        view.active_pane_id = Some(terminal.id());
        view.split_tree = Some(PaneLayout::new(id));
        // Every column as wide as it was ever dragged.
        view.left_panel_visible = true;
        view.right_panel_visible = true;
        view.left_panel_state.lock().unwrap().set_size(300.0);
        view.right_panel_state.lock().unwrap().set_size(700.0);
        view.docked_editor_state.lock().unwrap().set_size(900.0);
        terminal
    });
    (window, workspace, terminal)
}

#[test]
fn the_sidebars_buttons_stay_in_a_narrow_window() {
    super::pane_focus_tests::run_isolated(
        "workspace::dock_fit_tests::isolated_narrow_window",
        "the narrow window was never drawn",
    );
}

#[test]
#[ignore = "launched by the_sidebars_buttons_stay_in_a_narrow_window in a private DRAGENT_HOME"]
fn isolated_narrow_window() {
    App::test(dragent_assets::DragentAssets, |mut app| async move {
        let (window, workspace, terminal) = open_workspace(&mut app);
        let presenter = app.presenter(window).unwrap();
        for (page, tab, file_open) in [
            (EnvironmentPage::Files, Some(SidebarTab::Files), false),
            (EnvironmentPage::Files, Some(SidebarTab::Files), true),
            (EnvironmentPage::Changes, Some(SidebarTab::Review), false),
            (EnvironmentPage::Browser, Some(SidebarTab::Browser), false),
            (EnvironmentPage::Files, None, false),
        ] {
            let shown = format!("{page:?} {tab:?}, file open: {file_open}");
            let sidebar = workspace.update(&mut app, |view, _| {
                view.environment_page = page;
                view.sidebar_open_tabs = SidebarOpenTabs {
                    open: tab.into_iter().collect(),
                    active: tab,
                };
                view.document_center_open = file_open;
                view.project_sidebar_view.id()
            });
            app.update(|ctx| {
                let mut presenter = presenter.borrow_mut();
                presenter.invalidate(
                    WindowInvalidation {
                        updated: [workspace.id(), terminal.id(), sidebar].into_iter().collect(),
                        ..Default::default()
                    },
                    ctx,
                );
                presenter.build_scene(Vector2F::new(WINDOW.0, WINDOW.1), 1.0, None, ctx);
            });
            let at = |id: &str| {
                presenter
                    .borrow()
                    .position_cache()
                    .get_position(id)
                    .unwrap_or_else(|| panic!("{shown}: {id} wasn't drawn"))
            };
            let toggle = at(DOCK_TOGGLE_POSITION);
            assert!(toggle.max_x() <= WINDOW.0, "{shown}: off the window: {toggle:?}");
            assert!(toggle.min_x() > WINDOW.0 - 60.0, "{shown}: not at the edge: {toggle:?}");
            let panes = at(super::view_render::PANE_AREA_TAG);
            assert!(panes.width() >= 200.0, "{shown}: panes squeezed: {panes:?}");
        }
    });
}
