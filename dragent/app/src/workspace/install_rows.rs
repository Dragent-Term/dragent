//! The Updates popover's rows for what is installed, updated or removed in
//! the background (`installs`), and what its terminal says over the page.

use std::cell::RefCell;
use std::collections::HashMap;

use warpui::elements::{
    Container, CrossAxisAlignment, Element, Expanded, Flex, ParentElement, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::EntityId;
use warpui_core::elements::MouseStateHandle;

use super::installs::{spin, Install, InstallAct, Installs, State};
use super::status_updates::{agent_image, button, section_title};
use super::WorkspaceAction;
use crate::i18n::translate;
use crate::icons::{render_icon, AppIcon};
use crate::theme::{type_scale, Theme};

pub(super) struct Look<'a> {
    pub theme: &'a Theme,
    pub font: FamilyId,
    pub view_id: EntityId,
    pub states: &'a RefCell<HashMap<String, MouseStateHandle>>,
}

impl Look<'_> {
    fn act(&self, words: String, key: &str, act: InstallAct) -> Box<dyn Element> {
        let action = WorkspaceAction::Install(act);
        button(&words, false, action, key, self.theme, self.font, self.view_id, self.states)
    }

    fn row(&self, install: &Install) -> Box<dyn Element> {
        let theme = self.theme;
        let id = install.id;
        let icon = match install.what.agent() {
            Some(agent) => agent_image(agent, theme),
            None => render_icon(AppIcon::Terminal, theme.sub_text(), 18.0),
        };
        let failed = matches!(install.state, State::Failed(_));
        let words = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(2.0)
            .with_child(
                Text::new(install.name(), self.font, type_scale::body())
                    .with_color(theme.main_text())
                    .with_style(Properties::default().weight(Weight::Medium))
                    .finish(),
            )
            .with_child(
                Text::new(install.status(), self.font, type_scale::small())
                    .with_color(theme.sub_text())
                    .finish(),
            );
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(10.0)
            .with_child(icon)
            .with_child(Expanded::new(1.0, words.finish()).finish());
        if install.state == State::Waiting {
            row = row.with_child(self.act(
                translate("workspace.common.cancel", "Cancel"),
                &format!("install_stop_{id}"),
                InstallAct::Stop(id),
            ));
        } else if failed {
            row = row.with_child(self.act(
                translate("reviews.empty.retry", "Try again"),
                &format!("install_again_{id}"),
                InstallAct::Again(id),
            ));
        } else {
            row = row
                .with_child(crate::icons::render_spinner(spin(), theme.accent, 13.0))
                .with_child(self.act(
                    translate("workspace.installs.show", "Show"),
                    &format!("install_show_{id}"),
                    InstallAct::Show(id),
                ));
        }
        let row = Container::new(row.finish())
            .with_padding_left(14.0)
            .with_padding_right(12.0)
            .with_padding_top(5.0)
            .with_padding_bottom(5.0)
            .finish();
        let State::Failed(why) = &install.state else { return row };
        let mut below = Flex::row().with_spacing(8.0);
        if install.can_show() {
            below = below.with_child(self.act(
                translate("workspace.status_updates.open-in-terminal", "Open in terminal"),
                &format!("install_show_{id}"),
                InstallAct::Show(id),
            ));
        }
        below = below.with_child(self.act(
            translate("workspace.installs.dismiss", "Dismiss"),
            &format!("install_stop_{id}"),
            InstallAct::Stop(id),
        ));
        let why = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(7.0)
            .with_child(
                Text::new(why.clone(), self.font, type_scale::small())
                    .with_color(theme.ui_red())
                    .soft_wrap(true)
                    .finish(),
            )
            .with_child(below.finish());
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(row)
            .with_child(
                Container::new(why.finish())
                    .with_padding_left(42.0)
                    .with_padding_right(14.0)
                    .with_padding_bottom(8.0)
                    .finish(),
            )
            .finish()
    }
}

pub(super) fn render(look: &Look<'_>, installs: &Installs) -> Option<Box<dyn Element>> {
    if installs.list.is_empty() {
        return None;
    }
    let title = translate("workspace.installs.title", "Installs");
    let rows = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(section_title(&title, look.theme, look.font))
        .with_children(installs.list.iter().map(|install| look.row(install)));
    Some(rows.finish())
}
