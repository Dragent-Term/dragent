//! The project a new chat will work in: picked over the message box until the
//! first message.

use std::path::PathBuf;

use warpui::elements::{CrossAxisAlignment, Element, Flex, Hoverable, ParentElement};
use warpui::AppContext;
use warpui_core::platform::Cursor;

use super::menu::{self, Menu, Pick};
use super::render::{ringed, shorten};
use super::{ChatComposer, ComposerAction, ComposerState};
use crate::icons::{render_icon, AppIcon};
use crate::workspace::project_badge;
use crate::workspace::project_prompt::{entry_row, menu_card, prompt_context_label};

const WIDTH: f32 = 280.0;
const MAX_HEIGHT: f32 = 320.0;
/// A row's height, to keep the highlighted one in sight.
const ROW: f32 = 32.0;

/// A project a new chat can work in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectChoice {
    pub root: PathBuf,
    pub name: String,
}

pub fn no_project() -> String {
    crate::i18n::translate("workspace.task_detail.no-project", "No project")
}

/// What the menu offers: no project, then each project.
pub(super) fn picks(state: &ComposerState) -> Vec<Option<PathBuf>> {
    let projects = state
        .projects
        .iter()
        .map(|project| Some(project.root.clone()));
    std::iter::once(None).chain(projects).collect()
}

impl ChatComposer {
    /// The project's name; it opens the menu while it can still be changed.
    pub(super) fn render_project_chip(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        let place = self.state.place.as_ref()?;
        let (theme, font) = (self.theme, self.ui_font());
        let label = shorten(&place.project, 28);
        if self.guest || !menu::available(&self.state, Menu::Project) {
            let label =
                prompt_context_label(&theme, font, AppIcon::FolderOpen, &label, false, false);
            return Some(label);
        }
        let view_id = self.view_id();
        let chip = Hoverable::new(self.hover("pick-project"), move |state| {
            prompt_context_label(
                &theme,
                font,
                AppIcon::FolderOpen,
                &label,
                true,
                state.is_hovered(),
            )
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action_for(view_id, ComposerAction::ToggleMenu(Menu::Project))
        })
        .finish();
        Some(self.with_popover(app, Menu::Project, chip))
    }

    pub(super) fn render_project_menu(&self) -> Box<dyn Element> {
        let theme = self.theme;
        let highlight = self.menu.map(|open| open.highlight);
        let now = self
            .state
            .place
            .as_ref()
            .and_then(|place| place.root.as_ref());
        let mut list = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
        for (index, root) in picks(&self.state).into_iter().enumerate() {
            let project = index
                .checked_sub(1)
                .and_then(|at| self.state.projects.get(at));
            let (icon, name) = match project {
                Some(project) => (
                    project_badge(&project.root, &project.name, self.ui_font(), &theme),
                    project.name.clone(),
                ),
                None => (
                    render_icon(AppIcon::Folder, theme.sub_text(), 14.0),
                    no_project(),
                ),
            };
            let checked = root.as_ref() == now;
            let row = entry_row(
                self.view_id(),
                &theme,
                self.ui_font(),
                &self.hovers,
                &format!("project-{index}"),
                icon,
                &name,
                None,
                checked,
                ComposerAction::Pick(Pick::Project(root)),
            );
            list = list.with_child(ringed(
                row,
                highlight == Some(index) && !checked,
                7.0,
                &theme,
            ));
        }
        let list =
            crate::workspace::picker_list(&theme, &self.menu_scroll, list.finish(), MAX_HEIGHT);
        menu_card(&theme, list, WIDTH)
    }

    pub(super) fn show_project(&self, at: usize) {
        use warpui::units::IntoPixels;
        let top = (at as f32 * ROW - MAX_HEIGHT / 2.0).max(0.0);
        self.menu_scroll.scroll_to(top.into_pixels());
    }
}
