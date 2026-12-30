//! A running server's row, clicked with the mouse as drawn.

use std::cell::RefCell;
use std::collections::HashMap;

use warpui::elements::{ConstrainedBox, Element};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::{vec2f, Vector2F};
use warpui::platform::WindowStyle;
use warpui::presenter::DispatchedActionKind;
use warpui::{
    App, AppContext, Entity, EntityId, TypedActionView, View, ViewContext, ViewHandle, WindowId,
};
use warpui_core::elements::MouseStateHandle;
use warpui_core::Event;

use super::*;
use crate::theme::Theme;

struct Host {
    id: EntityId,
    row: ServerRow,
    mouse: RefCell<HashMap<String, MouseStateHandle>>,
    asked: Vec<String>,
}

impl Entity for Host {
    type Event = ();
}

impl View for Host {
    fn ui_name() -> &'static str {
        "LocalServersHost"
    }

    fn render(&self, _: &AppContext) -> Box<dyn Element> {
        let theme = Theme::dark();
        let cx = EnvRowCtx {
            theme: &theme,
            ui_font: FamilyId(0),
            workspace_view_id: self.id,
            mouse_states: &self.mouse,
        };
        ConstrainedBox::new(server_row(&cx, "test", &self.row))
            .with_width(300.0)
            .finish()
    }
}

impl TypedActionView for Host {
    type Action = WorkspaceAction;

    fn handle_action(&mut self, action: &WorkspaceAction, _: &mut ViewContext<Self>) {
        self.asked.push(match action {
            WorkspaceAction::LocalServers(ServersAction::Open { port }) => format!("open {port}"),
            WorkspaceAction::LocalServers(ServersAction::Stop { pid }) => format!("stop {pid}"),
            WorkspaceAction::OpenRemoteServer { port, .. } => format!("open {port} there"),
            WorkspaceAction::StopRemoteServerForward { port, .. } => format!("stop {port} there"),
            _ => "something else".into(),
        });
    }
}

fn send(app: &mut App, window: WindowId, host: &ViewHandle<Host>, event: Event) {
    let presenter = app.presenter(window).unwrap();
    app.update(|ctx| {
        let result = presenter.borrow_mut().dispatch_event(event, ctx);
        for action in result.actions {
            let chain = presenter.borrow().ancestors(action.view_id);
            if let DispatchedActionKind::Typed(typed) = action.kind {
                ctx.dispatch_typed_action(window, &chain, typed.as_ref(), log::Level::Debug);
            }
        }
        let mut presenter = presenter.borrow_mut();
        let updated = [host.id()].into_iter().collect();
        presenter.invalidate(
            warpui::WindowInvalidation {
                updated,
                ..Default::default()
            },
            ctx,
        );
        presenter.build_scene(vec2f(300.0, 200.0), 1.0, None, ctx);
    });
}

/// What a click `at` a row's place asks for.
fn clicked(app: &mut App, place: Place, at: Vector2F) -> Vec<String> {
    let (window, host) = app.add_window(WindowStyle::NotStealFocus, |ctx| Host {
        id: ctx.view_id(),
        row: ServerRow {
            pid: 7,
            ports: vec![3000],
            label: "Shop".into(),
            folder: None,
            place,
        },
        mouse: Default::default(),
        asked: Vec::new(),
    });
    let moved = || Event::MouseMoved {
        position: at,
        cmd: false,
        shift: false,
        is_synthetic: false,
    };
    // Drawn, then hovered: the stop control shows under the pointer.
    for _ in 0..3 {
        send(app, window, &host, moved());
    }
    let modifiers = Default::default();
    send(
        app,
        window,
        &host,
        Event::LeftMouseDown {
            position: at,
            modifiers,
            click_count: 1,
            is_first_mouse: false,
        },
    );
    send(
        app,
        window,
        &host,
        Event::LeftMouseUp {
            position: at,
            modifiers: Default::default(),
        },
    );
    host.read(app, |host, _| host.asked.clone())
}

#[test]
fn stopping_a_server_does_not_open_it() {
    App::test((), |mut app| async move {
        let there = || Place::Machine {
            id: "m".into(),
            forwarded: Some(41001),
        };
        // The row's right end is the stop control, the rest opens the server.
        let (stop, row) = (vec2f(283.0, 24.0), vec2f(80.0, 24.0));
        assert_eq!(clicked(&mut app, Place::Here, stop), ["stop 7"]);
        assert_eq!(clicked(&mut app, Place::Here, row), ["open 3000"]);
        assert_eq!(clicked(&mut app, there(), stop), ["stop 3000 there"]);
        assert_eq!(clicked(&mut app, there(), row), ["open 3000 there"]);
    });
}
