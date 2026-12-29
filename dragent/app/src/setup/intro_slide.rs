use warpui::elements::{
    Align, ConstrainedBox, Container, CrossAxisAlignment, Element, Flex, MainAxisSize,
    ParentElement, Stack, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::EntityId;
use warpui_core::elements::MouseStateHandle;

use crate::theme::Theme;

use super::backdrop::{Backdrop, INTRO_LEFT, INTRO_MARGIN, INTRO_WORDS_WIDTH};
use super::chrome::{render_start_button, INTRO_TITLE_SIZE, SUBTITLE_SIZE};
use super::onboarding_flow::OnboardingAction;

pub fn render_intro_slide(
    theme: &Theme,
    ui_font: FamilyId,
    flow_id: EntityId,
    next_hover: MouseStateHandle,
) -> Box<dyn Element> {
    let title = Text::new(
        crate::i18n::translate("setup.intro-slide.welcome", "Welcome to Dragent"),
        ui_font,
        crate::theme::text_size(INTRO_TITLE_SIZE),
    )
    .with_color(theme.foreground)
    .with_line_height_ratio(1.06)
    .with_style(Properties::default().weight(Weight::Semibold));
    let about = Text::new(
        crate::i18n::translate(
            "setup.intro-slide.about",
            "Your coding agents, terminals and projects in one window.",
        ),
        ui_font,
        crate::theme::text_size(SUBTITLE_SIZE),
    )
    .with_color(theme.sub_text())
    .with_line_height_ratio(1.45);
    let start = render_start_button(
        theme,
        ui_font,
        flow_id,
        next_hover,
        &crate::i18n::translate("setup.intro-slide.get-started", "Get started"),
        OnboardingAction::Next,
    );
    let words = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_main_axis_size(MainAxisSize::Min)
        .with_child(Box::new(title))
        .with_child(
            Container::new(Box::new(about))
                .with_padding_top(18.0)
                .finish(),
        )
        .with_child(Container::new(start).with_padding_top(34.0).finish())
        .finish();
    let words = Container::new(
        ConstrainedBox::new(words)
            .with_max_width(INTRO_WORDS_WIDTH)
            .finish(),
    )
    .with_padding_left(INTRO_LEFT)
    .with_padding_right(INTRO_MARGIN)
    .with_padding_bottom(INTRO_MARGIN)
    .finish();

    Stack::new()
        .with_child(Backdrop::whole(theme).finish())
        .with_child(Align::new(words).bottom_left().finish())
        .finish()
}
