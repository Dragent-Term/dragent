//! The centered card shown over a host tab's terminal while its stream waits
//! for a remote machine to come back. It repeats the workspace banner's state
//! in the pane and offers Try again, which asks the machine store to reconnect.

use super::terminal_view::TerminalView;
use crate::workspace::{remote_project::RemoteAction, WorkspaceAction};
use warpui::elements::{
    Align, ConstrainedBox, Container, CrossAxisAlignment, DispatchEventResult, Element,
    EventHandler, Flex, MainAxisSize, ParentElement, Stack, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::ViewContext;
use warpui_core::elements::Hoverable;
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};

/// The machine wait a terminal is showing, if any. Cleared when the host
/// notice clears or changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostWait {
    pub machine_id: String,
    pub title: String,
    pub detail: Option<String>,
}

impl TerminalView {
    /// Show (or clear) the centered machine-wait card.
    pub fn set_host_wait(&mut self, wait: Option<HostWait>, ctx: &mut ViewContext<Self>) {
        if self.host_wait == wait {
            return;
        }
        self.host_wait = wait;
        ctx.notify();
    }

    /// Center the machine-wait card over the terminal, when one is set.
    pub(crate) fn overlay_host_wait(&self, root: Box<dyn Element>) -> Box<dyn Element> {
        let Some(wait) = self.host_wait.clone() else {
            return root;
        };
        let theme = self.theme;
        let ui = crate::fonts::ui_role(self.mono_family);
        let mut labels = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(
                Text::new(wait.title.clone(), ui, crate::theme::type_scale::body())
                    .with_color(theme.main_text())
                    .with_style(Properties::default().weight(Weight::Medium))
                    .finish(),
            );
        if let Some(detail) = wait
            .detail
            .clone()
            .filter(|detail| !detail.trim().is_empty())
        {
            labels = labels.with_child(
                Text::new(detail, ui, crate::theme::type_scale::small())
                    .with_color(theme.sub_text())
                    .finish(),
            );
        }
        let hover = self
            .entry_mouse_states
            .borrow_mut()
            .entry("host_wait:try_again".to_string())
            .or_default()
            .clone();
        let machine_id = wait.machine_id.clone();
        let button = Hoverable::new(hover, move |state| {
            let hovered = state.is_hovered();
            Container::new(
                Align::new(
                    Text::new(crate::i18n::translate_static("terminal.host-wait.try-again", "Try again"), ui, crate::theme::type_scale::body())
                        .with_color(if hovered {
                            theme.accent_text()
                        } else {
                            theme.accent
                        })
                        .with_style(Properties::default().weight(Weight::Medium))
                        .finish(),
                )
                .finish(),
            )
            .with_padding_left(14.0)
            .with_padding_right(14.0)
            .with_padding_top(6.0)
            .with_padding_bottom(6.0)
            .with_background_color(if hovered {
                theme.accent
            } else {
                warpui::color::ColorU::transparent_black()
            })
            .with_border(Border::all(1.0).with_border_color(theme.accent))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action(WorkspaceAction::Remote(RemoteAction::Connect(
                machine_id.clone(),
            )));
        })
        .finish();
        let card = Container::new(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_main_axis_size(MainAxisSize::Min)
                .with_spacing(12.0)
                .with_child(labels.finish())
                .with_child(button)
                .finish(),
        )
        .with_uniform_padding(20.0)
        .with_background_color(theme.surface_1())
        .with_border(Border::all(1.0).with_border_color(theme.border()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(14.0)))
        .finish();
        let card = ConstrainedBox::new(card).with_width(320.0).finish();
        // Clicks in the card stay in it; the veil takes the rest.
        let card = EventHandler::new(card)
            .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
            .finish();
        let mut veil_color = theme.content_background();
        veil_color.a = 190;
        let veil = EventHandler::new(
            Container::new(Align::new(card).finish())
                .with_background_color(veil_color)
                .finish(),
        )
        .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
        .finish();
        Stack::new().with_child(root).with_child(veil).finish()
    }
}
