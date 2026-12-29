//! The way in to Dragent, when the agent needs its account.

use warpui::elements::{
    Border, Container, CrossAxisAlignment, Element, Expanded, Flex, Hoverable, MainAxisSize,
    ParentElement, Text,
};
use warpui_core::fonts::{Properties, Weight};
use warpui_core::platform::Cursor;

use super::card::{button, EDGE};
use crate::i18n::translate;
use crate::terminal::render::BlockRenderContext;
use crate::terminal::view::actions::TerminalAction;
use crate::theme::text_size;
use crate::workspace::{PromptAgent, WorkspaceAction};

pub(crate) fn card(ctx: &BlockRenderContext<'_>) -> Box<dyn Element> {
    let (theme, ui) = (ctx.theme, crate::fonts::ui_role(ctx.mono));
    let (title, about) = crate::chat::tab::account::words();
    let words = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(2.0)
        .with_child(
            Text::new(title, ui, text_size(14.0))
                .with_color(theme.main_text())
                .with_style(Properties {
                    weight: Weight::Medium,
                    ..Default::default()
                })
                .finish(),
        )
        .with_child(
            Text::new(about, ui, text_size(13.0))
                .with_color(theme.sub_text())
                .soft_wrap(true)
                .finish(),
        );
    let later = translate("chat.account.later", "Not now");
    let later = Hoverable::new(ctx.mouse_state("account-later"), move |state| {
        let (ink, ground) = match state.is_hovered() {
            true => (theme.main_text(), theme.surface_3()),
            false => (theme.sub_text(), theme.scrim(0)),
        };
        button(&later, "", ui, ink, ink, ground, ground)
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(|event, _, _| event.dispatch_typed_action(TerminalAction::SignInLater));
    let sign_in = translate("chat.missing.sign-in", "Sign in");
    let sign_in = Hoverable::new(ctx.mouse_state("account-sign-in"), move |state| {
        let ground = if state.is_hovered() {
            theme.solid_button_hover()
        } else {
            theme.solid_button_background()
        };
        let ink = theme.solid_button_text();
        button(&sign_in, "", ui, ink, ink, ground, ground)
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(|event, _, _| event.dispatch_typed_action(WorkspaceAction::SignInFromHeader));
    let row = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(10.0)
        .with_child(crate::workspace::prompt_agent_image(
            PromptAgent::Dragent,
            &theme,
            18.0,
            1.0,
        ))
        .with_child(Expanded::new(1.0, words.finish()).finish())
        .with_child(later.finish())
        .with_child(sign_in.finish());
    Container::new(row.finish())
        .with_background_color(theme.surface_1())
        .with_border(Border::top(1.0).with_border_color(theme.outline()))
        .with_horizontal_padding(EDGE)
        .with_vertical_padding(10.0)
        .finish()
}
