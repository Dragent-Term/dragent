//! The app update control's behaviour in the window: what a click does in
//! each state, the notice a check started by hand shows beside the rail,
//! and redrawing while the control moves on its own.
//!
//! When checks run and what they find live in `crate::autoupdate`; the
//! control itself is drawn by the rail (`app_rail::update_button`).

use std::cell::RefCell;
use std::collections::HashMap;

use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Expanded, Flex, OffsetPositioning,
    ParentElement, Stack, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::{EntityId, ViewContext};
use warpui_core::elements::{Hoverable, MouseStateHandle};
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, DropShadow, Radius};

use super::view::WorkspaceView;
use super::WorkspaceAction;
use crate::autoupdate::{CheckOutcome, NoticeTone};
use crate::icons::{render_icon, AppIcon};
use crate::theme::{text_size, Theme};

type States = RefCell<HashMap<String, MouseStateHandle>>;

/// A notice stays this long unless closed sooner.
const NOTICE_SHOWN: std::time::Duration = std::time::Duration::from_secs(6);
const NOTICE_WIDTH: f32 = 280.0;
/// Redraw cadence while the control animates, and while it doesn't.
const ANIMATING_TICK_MS: u64 = 80;
const RESTING_TICK_MS: u64 = 1_000;

/// What a check started by hand found, shown beside the rail.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct UpdateNotice {
    pub title: String,
    pub detail: String,
    pub tone: NoticeTone,
    /// Tells this notice from a later one, for its timeout.
    pub id: u64,
    /// A button under it. A notice with one stays until it is answered.
    pub button: Option<NoticeButton>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NoticeButton {
    pub label: String,
    pub act: super::installs::InstallAct,
}

impl UpdateNotice {
    pub(crate) fn from_outcome(outcome: &CheckOutcome, id: u64) -> Option<Self> {
        let (title, detail) = outcome.words()?;
        Some(Self {
            title,
            detail,
            tone: outcome.tone(),
            id,
            button: None,
        })
    }
}

impl WorkspaceView {
    /// Keep the window's update control current: redraw when the updater's
    /// state changes, and every frame of its animation while it moves.
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    pub(crate) fn watch_app_updates(&mut self, ctx: &mut ViewContext<Self>) {
        let state = crate::autoupdate::update_state();
        let generation = crate::autoupdate::generation();
        let moving = state.visible() && state.animated();
        if moving || generation != self.app_update_generation {
            self.app_update_generation = generation;
            ctx.notify();
        }
        #[cfg(not(target_family = "wasm"))]
        self.auto_update_agents(ctx);
        self.open_incoming_links(ctx);
        let tick = if moving {
            ANIMATING_TICK_MS
        } else {
            RESTING_TICK_MS
        };
        ctx.spawn(
            warpui::r#async::Timer::after(std::time::Duration::from_millis(tick)),
            |view, _, ctx| view.watch_app_updates(ctx),
        );
    }

    /// The update control, or the Help menu's update row, was clicked:
    /// restart into a ready update, retry after an error, otherwise check
    /// now and say what was found. Busy states ignore the click.
    pub(crate) fn update_app_clicked(&mut self, ctx: &mut ViewContext<Self>) {
        use crate::autoupdate::UpdateState;
        match crate::autoupdate::update_state() {
            UpdateState::Ready(version) => {
                log::info!("[autoupdate] restart to update requested for {version}");
                #[cfg(not(target_family = "wasm"))]
                if let Some(answer) = crate::autoupdate::install() {
                    ctx.spawn(answer, |_, restart, ctx| {
                        if restart == Ok(true) {
                            // Exits this process once its relaunch helper runs.
                            crate::autoupdate::restart_to_update();
                            crate::autoupdate::install_failed();
                        }
                        ctx.notify();
                    });
                }
            }
            UpdateState::Error(_) => crate::autoupdate::request_check(),
            UpdateState::Checking
            | UpdateState::Downloading { .. }
            | UpdateState::Installing(_) => {}
            UpdateState::Idle | UpdateState::Updated(_) => {
                #[cfg(not(target_family = "wasm"))]
                ctx.spawn(
                    crate::autoupdate::check_interactive(),
                    |view, outcome, ctx| {
                        if let Ok(outcome) = outcome {
                            view.show_update_notice(&outcome, ctx);
                        }
                        ctx.notify();
                    },
                );
            }
        }
        ctx.notify();
    }

    fn show_update_notice(&mut self, outcome: &CheckOutcome, ctx: &mut ViewContext<Self>) {
        let id = self
            .update_notice
            .as_ref()
            .map_or(1, |notice| notice.id + 1);
        if let Some(notice) = UpdateNotice::from_outcome(outcome, id) {
            self.show_notice(notice, ctx);
        }
    }

    /// Show `notice` for a while.
    pub(crate) fn show_notice(&mut self, notice: UpdateNotice, ctx: &mut ViewContext<Self>) {
        let id = notice.id;
        let stays = notice.button.is_some();
        self.update_notice = Some(notice);
        ctx.notify();
        if stays {
            return;
        }
        ctx.spawn(
            warpui::r#async::Timer::after(NOTICE_SHOWN),
            move |view, _, ctx| {
                if view
                    .update_notice
                    .as_ref()
                    .is_some_and(|notice| notice.id == id)
                {
                    view.update_notice = None;
                    ctx.notify();
                }
            },
        );
    }

    pub(crate) fn dismiss_update_notice(&mut self, ctx: &mut ViewContext<Self>) {
        if self.update_notice.take().is_some() {
            ctx.notify();
        }
    }

    /// The notice, beside the rail's foot, over everything else.
    pub(crate) fn overlay_update_notice(&self, root: Box<dyn Element>) -> Box<dyn Element> {
        let Some(notice) = &self.update_notice else {
            return root;
        };
        let (card, offset) = render_update_notice(
            notice,
            &self.theme,
            self.ui_font,
            self.workspace_view_id,
            &self.new_tab_picker_mouse_states,
        );
        Stack::new()
            .with_child(root)
            .with_positioned_overlay_child(card, offset)
            .finish()
    }
}

/// The notice card and where it goes: to the right of the rail's Help
/// button, bottom edges aligned.
pub(crate) fn render_update_notice(
    notice: &UpdateNotice,
    theme: &Theme,
    ui: FamilyId,
    view_id: EntityId,
    states: &States,
) -> (Box<dyn Element>, OffsetPositioning) {
    let (icon, tint) = match notice.tone {
        NoticeTone::Good => ("icons/circle-check.svg", theme.ui_green()),
        NoticeTone::Bad => ("icons/circle-x.svg", theme.ui_red()),
        NoticeTone::Neutral => ("icons/circle-help.svg", theme.sub_text()),
    };
    let mut text = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(3.0)
        .with_child(
            Text::new(notice.title.clone(), ui, crate::theme::type_scale::body())
                .with_color(theme.main_text())
                .with_style(Properties::default().weight(Weight::Semibold))
                .finish(),
        );
    if !notice.detail.is_empty() {
        text = text.with_child(
            Text::new(notice.detail.clone(), ui, crate::theme::type_scale::small())
                .with_color(theme.sub_text())
                .finish(),
        );
    }
    if let Some(button) = &notice.button {
        let hover = states.borrow_mut().entry("update-notice-button".into()).or_default().clone();
        let button = crate::machine_ui::button(
            theme,
            ui,
            view_id,
            hover,
            None,
            &button.label,
            crate::machine_ui::Variant::Primary,
            crate::machine_ui::Size::Xs,
            true,
            WorkspaceAction::Install(button.act.clone()),
        );
        text = text.with_child(Container::new(button).with_margin_top(7.0).finish());
    }
    let close_theme = *theme;
    let close = Hoverable::new(
        states
            .borrow_mut()
            .entry("update-notice-close".into())
            .or_default()
            .clone(),
        move |hover| {
            let ink = if hover.is_hovered() {
                close_theme.main_text()
            } else {
                close_theme.disabled_text()
            };
            Container::new(render_icon(AppIcon::XClose, ink, 12.0))
                .with_uniform_padding(3.0)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
                .with_background_color(if hover.is_hovered() {
                    close_theme.app_rail_button_fill(false)
                } else {
                    warpui::color::ColorU::transparent_black()
                })
                .finish()
        },
    )
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| {
        ctx.dispatch_typed_action_for(view_id, WorkspaceAction::DismissUpdateNotice)
    })
    .finish();
    let card = ConstrainedBox::new(
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Start)
                .with_spacing(10.0)
                .with_child(
                    Container::new(render_icon(AppIcon::Asset(icon), tint, 16.0))
                        .with_padding_top(1.0)
                        .finish(),
                )
                .with_child(Expanded::new(1.0, text.finish()).finish())
                .with_child(close)
                .finish(),
        )
        .with_padding_left(12.0)
        .with_padding_right(8.0)
        .with_padding_top(10.0)
        .with_padding_bottom(11.0)
        .with_background_color(theme.sidebar_menu_background())
        .with_border(Border::all(1.0).with_border_color(theme.border()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
        .with_drop_shadow(DropShadow::default())
        .finish(),
    )
    .with_width(NOTICE_WIDTH)
    .finish();
    (
        card,
        super::app_rail::beside_rail_button(super::org_menu::HELP_MENU_TAG),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_found_update_needs_no_notice_the_rail_shows_it() {
        assert_eq!(
            UpdateNotice::from_outcome(&CheckOutcome::Found("1.2.0".into()), 1),
            None
        );
    }

    #[test]
    fn up_to_date_says_so_with_the_version() {
        let notice =
            UpdateNotice::from_outcome(&CheckOutcome::UpToDate("0.4.0".into()), 3).unwrap();
        assert_eq!(notice.title, "You're up to date!");
        assert_eq!(notice.detail, "Version 0.4.0 is the latest version.");
        assert_eq!(notice.tone, NoticeTone::Good);
        assert_eq!(notice.id, 3);
    }

    #[test]
    fn offline_and_failures_are_bad_news() {
        let offline = UpdateNotice::from_outcome(&CheckOutcome::Offline, 1).unwrap();
        assert_eq!(offline.title, "No internet connection");
        assert_eq!(offline.tone, NoticeTone::Bad);
        let failed = UpdateNotice::from_outcome(&CheckOutcome::Failed("x".into()), 1).unwrap();
        assert_eq!(failed.title, "Failed to check for updates");
        assert_eq!(failed.tone, NoticeTone::Bad);
    }
}
