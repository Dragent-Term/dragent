use std::collections::HashSet;

use warpui::elements::{
    ConstrainedBox, Empty, Expanded, Flex, MainAxisSize, ParentElement, SavePosition, Shrinkable,
};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::Vector2F;
use warpui::{AppContext, Element, Entity, View};
use warpui_core::platform::WindowStyle;
use warpui_core::{App, Presenter, WindowInvalidation};

/// The tab row placed the way the sidebar's top bar places it: in a row,
/// at least as wide as the explorer, offered unbounded width.
struct Harness {
    states:
        std::cell::RefCell<std::collections::HashMap<String, warpui::elements::MouseStateHandle>>,
    scroll: warpui::elements::ClippedScrollStateHandle,
}

impl Entity for Harness {
    type Event = ();
}

impl View for Harness {
    fn ui_name() -> &'static str {
        "SidebarTabRowHarness"
    }

    fn render(&self, _app: &AppContext) -> Box<dyn Element> {
        let tabs = super::render_sidebar_tab_row(
            &super::super::SidebarTab::ALL,
            Some(super::super::SidebarTab::SourceControl),
            12,
            warpui::EntityId::new(),
            FamilyId(0),
            &crate::theme::Theme::dark(),
            &self.states,
            &std::cell::RefCell::new(std::collections::HashMap::new()),
            40.0,
        );
        let clear = warpui::color::ColorU::new(0, 0, 0, 0);
        let tabs = warpui::elements::ClippedScrollable::horizontal(
            self.scroll.clone(),
            tabs,
            warpui::elements::ScrollbarWidth::None,
            clear.into(),
            clear.into(),
            clear.into(),
        )
        .with_overlayed_scrollbar()
        .finish();
        // Narrower than the four tabs: they scroll, the buttons stay.
        ConstrainedBox::new(
            Flex::row()
                .with_main_axis_size(MainAxisSize::Max)
                .with_child(
                    Expanded::new(
                        1.0,
                        Flex::row()
                            .with_main_axis_size(MainAxisSize::Max)
                            .with_child(Shrinkable::new(1.0, tabs).finish())
                            .finish(),
                    )
                    .finish(),
                )
                .with_child(
                    SavePosition::new(
                        ConstrainedBox::new(Empty::new().finish())
                            .with_width(60.0)
                            .with_height(20.0)
                            .finish(),
                        "dock_buttons",
                    )
                    .finish(),
                )
                .finish(),
        )
        .with_width(300.0)
        .finish()
    }
}

impl warpui_core::TypedActionView for Harness {
    type Action = ();
}

#[test]
fn all_four_tabs_paint_in_the_top_bar() {
    App::test((), |mut app| async move {
        let app = &mut app;
        let (window_id, _harness) = app.add_window(WindowStyle::NotStealFocus, |_| Harness {
            states: Default::default(),
            scroll: Default::default(),
        });
        let mut presenter = Presenter::new(window_id);
        let invalidation = WindowInvalidation {
            updated: HashSet::from([app.root_view_id(window_id).unwrap()]),
            ..Default::default()
        };
        app.update(move |ctx| {
            presenter.invalidate(invalidation, ctx);
            presenter.build_scene(Vector2F::new(800.0, 600.0), 1.0, None, ctx);
        });
        let buttons = app
            .read(|ctx| ctx.element_position_by_id_at_last_frame(window_id, "dock_buttons"))
            .expect("buttons painted");
        assert!(
            buttons.max_x() <= 300.5,
            "buttons pushed out of view: {buttons:?}"
        );
    });
}
