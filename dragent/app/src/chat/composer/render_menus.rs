//! The pickers with their popovers, and the `@` list above the box.

use std::rc::Rc;

use warpui::elements::{
    ChildAnchor, CrossAxisAlignment, Dismiss, DispatchEventResult, Element, EventHandler, Flex,
    OffsetPositioning, ParentAnchor, ParentElement, ParentOffsetBounds, SavePosition, Stack,
};
use warpui::geometry::vector::vec2f;
use warpui::AppContext;

use super::menu::{self, Menu, Pick};
use super::render::{ringed, shorten, Fit};
use super::view::Stop;
use super::{ChatComposer, ComposerAction};
use crate::icons::{render_icon, AppIcon};
use crate::terminal::view::chat_mentions::MENU_VISIBLE_ROWS;
use crate::terminal::view::chat_menu::{self, ChatMenu, ChatMenuAct};
use crate::workspace::project_prompt::{entry_row, menu_card, prompt_access_chip};

const ACCESS_WIDTH: f32 = 330.0;

pub(super) fn agent_icon(key: &str, theme: &crate::theme::Theme, size: f32) -> Box<dyn Element> {
    match crate::automations::executor::prompt_agent(key) {
        Some(agent) => crate::workspace::agent_image(agent, theme, size, 1.0),
        None => render_icon(AppIcon::Agent, theme.sub_text(), size),
    }
}

impl ChatComposer {
    /// `trigger` with its popover above it while `menu` is open.
    pub(super) fn with_popover(
        &self,
        app: &AppContext,
        menu: Menu,
        trigger: Box<dyn Element>,
    ) -> Box<dyn Element> {
        let trigger = ringed(trigger, self.at(&Stop::Menu(menu)), 7.0, &self.theme);
        // The list of other models opens where the agent menu was.
        let menu = match self.menu.map(|open| open.menu) {
            Some(Menu::Others) if menu == Menu::Agent => Menu::Others,
            Some(open) if open == menu => menu,
            _ => return trigger,
        };
        let (body, parent, child) = match menu {
            Menu::Access => (
                self.render_access_menu(),
                ParentAnchor::TopLeft,
                ChildAnchor::BottomLeft,
            ),
            Menu::Agent => (
                self.render_agent_menu(app),
                ParentAnchor::TopRight,
                ChildAnchor::BottomRight,
            ),
            Menu::Project => (
                self.render_project_menu(),
                ParentAnchor::TopLeft,
                ChildAnchor::BottomLeft,
            ),
            Menu::Aside => (
                self.render_aside_menu(),
                ParentAnchor::TopLeft,
                ChildAnchor::BottomLeft,
            ),
            Menu::Others => (
                self.render_others_menu(app),
                ParentAnchor::TopRight,
                ChildAnchor::BottomRight,
            ),
            Menu::Snooze => (
                self.render_snooze_menu(),
                ParentAnchor::TopRight,
                ChildAnchor::BottomRight,
            ),
        };
        let body = EventHandler::new(body)
            .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
            .finish();
        let popover = Dismiss::new(body)
            .on_dismiss(|ctx, _| ctx.dispatch_typed_action(ComposerAction::CloseMenu))
            .prevent_interaction_with_other_elements()
            .finish();
        Stack::new()
            .with_child(trigger)
            .with_positioned_overlay_child(
                popover,
                OffsetPositioning::offset_from_parent(
                    vec2f(0.0, -6.0),
                    ParentOffsetBounds::WindowByPosition,
                    parent,
                    child,
                ),
            )
            .finish()
    }

    /// The agent's icon, the model and the effort, as the creation screen
    /// shows them.
    pub(super) fn render_agent_chip(&self, app: &AppContext, fit: Fit) -> Box<dyn Element> {
        let theme = self.theme;
        let view_id = self.view_id();
        let label = menu::model_label(&self.state);
        let icon = agent_icon(&self.state.agent, &theme, 16.0);
        // A bolt by the model name while fast mode is on.
        let icon = if self.state.fast && fit != Fit::Icons {
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(3.0)
                .with_child(icon)
                .with_child(render_icon(AppIcon::Bolt, theme.accent, 11.0))
                .finish()
        } else {
            icon
        };
        let chip = crate::workspace::labelled_agent_chip(
            &theme,
            self.fonts.ui,
            icon,
            match fit {
                Fit::Roomy => shorten(&label, 28),
                Fit::Compact => shorten(&label, 14),
                Fit::Icons => String::new(),
            },
            menu::effort_label(&self.state).filter(|_| fit == Fit::Roomy),
            Some(theme.main_text()),
            self.hover("pick-agent"),
            move |ctx| {
                ctx.dispatch_typed_action_for(view_id, ComposerAction::ToggleMenu(Menu::Agent))
            },
        );
        self.with_popover(app, Menu::Agent, chip)
    }

    pub(super) fn render_access_chip(&self, app: &AppContext, fit: Fit) -> Box<dyn Element> {
        let view_id = self.view_id();
        let chip = prompt_access_chip(
            &self.theme,
            self.fonts.ui,
            if fit == Fit::Icons {
                String::new()
            } else {
                menu::access_label(self.state.access)
            },
            self.state.access == dragent_host::chat::Access::Full,
            self.hover("pick-access"),
            move |ctx| {
                ctx.dispatch_typed_action_for(view_id, ComposerAction::ToggleMenu(Menu::Access))
            },
        );
        self.with_popover(app, Menu::Access, chip)
    }

    fn render_access_menu(&self) -> Box<dyn Element> {
        let theme = self.theme;
        let highlight = self.menu.map(|open| open.highlight);
        let mut list = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for (index, level) in menu::levels(&self.state.agent).into_iter().enumerate() {
            let row = entry_row(
                self.view_id(),
                &theme,
                self.ui_font(),
                &self.hovers,
                &format!("access-{:?}", level.access),
                render_icon(AppIcon::Lock, theme.sub_text(), 14.0),
                &level.name,
                Some(level.about),
                level.access == self.state.access,
                ComposerAction::Pick(Pick::Access(level.access)),
            );
            list = list.with_child(ringed(
                row,
                highlight == Some(index) && level.access != self.state.access,
                7.0,
                &theme,
            ));
        }
        menu_card(&theme, list.finish(), ACCESS_WIDTH)
    }

    /// When to bring this chat back, above the box.
    pub(super) fn render_snooze_menu(&self) -> Box<dyn Element> {
        let theme = self.theme;
        let highlight = self.menu.filter(|open| open.menu == Menu::Snooze).map(|open| open.highlight);
        let now = crate::chat::snooze::now();
        let mut list = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for (index, (when, at)) in crate::chat::snooze::choices(now).iter().enumerate() {
            let row = entry_row(
                self.view_id(),
                &theme,
                self.ui_font(),
                &self.hovers,
                &format!("snooze-{index}"),
                render_icon(AppIcon::SleepMoon, theme.sub_text(), 14.0),
                &format!("{} · {}", when.label(), when.time_label(*at)),
                None,
                false,
                ComposerAction::Pick(Pick::Snooze(at.timestamp_millis())),
            );
            list = list.with_child(ringed(row, highlight == Some(index), 7.0, &theme));
        }
        menu_card(&theme, list.finish(), 300.0)
    }

    /// What `@` and `+` offer, full width above the box.
    pub(super) fn render_mention_menu(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        let (trigger, query, rows, selected) = self.editor.read(app, |editor, _| {
            editor
                .chat_mention_menu()
                .map(|(trigger, query, rows, selected, _)| {
                    (trigger, query, rows.to_vec(), selected)
                })
        })?;
        if rows.is_empty() && query.is_empty() && self.link_kind.is_none() {
            return None;
        }
        let offset = selected
            .saturating_sub(MENU_VISIBLE_ROWS - 1)
            .min(rows.len().saturating_sub(MENU_VISIBLE_ROWS));
        let view_id = self.view_id();
        let menu = chat_menu::render(ChatMenu {
            theme: self.theme,
            font: self.ui_font(),
            trigger,
            query: &query,
            rows: &rows,
            selected,
            searching: self.link_kind,
            offset,
            tell: Rc::new(move |ctx, act| {
                ctx.dispatch_typed_action_for(
                    view_id,
                    match act {
                        ChatMenuAct::Hover { index, .. } => ComposerAction::MentionHover(index),
                        ChatMenuAct::Pick(index) => ComposerAction::MentionPick(index),
                        ChatMenuAct::Scroll { down } => ComposerAction::Scroll { down },
                    },
                )
            }),
        });
        Some(SavePosition::new(menu, "chat-composer-add-menu").finish())
    }
}
