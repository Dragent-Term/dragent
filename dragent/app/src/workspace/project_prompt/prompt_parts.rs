//! The pieces the creation screen's prompt box is made of. An agent chat's
//! message box is built from the same ones, so the two look alike.

use super::*;

/// The card both boxes sit in.
pub(crate) fn prompt_card(theme: &Theme, content: Box<dyn Element>) -> Box<dyn Element> {
    Container::new(content)
        .with_background_color(theme.composer_background())
        .with_border(Border::all(1.0).with_border_color(theme.composer_edge()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(24.0)))
        .with_drop_shadow(warpui_core::scene::DropShadow {
            color: theme.shadow(56),
            offset: warpui::geometry::vector::vec2f(0.0, 4.0),
            blur_radius: 7.0,
            // The shadow is drawn no further out than this.
            spread_radius: 18.0,
        })
        .with_padding_left(14.0)
        .with_padding_right(14.0)
        .with_padding_top(12.0)
        .with_padding_bottom(10.0)
        .finish()
}

/// The text field after its green prompt sign.
pub(crate) fn prompt_field(
    theme: &Theme,
    editor: &warpui::ViewHandle<crate::workspace::InputEditor>,
) -> Box<dyn Element> {
    let size = crate::theme::scaled(crate::theme::INPUT_FONT_SIZE);
    let sign = ConstrainedBox::new(
        Align::new(render_icon(AppIcon::ChevronRight, theme.ansi_green(), size)).finish(),
    )
    .with_width(size)
    .with_height(crate::console::input_layout::line_height_with_spacing(size))
    .finish();
    let row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_child(Container::new(sign).with_padding_right(4.0).finish())
        .with_child(Expanded::new(1.0, ChildView::new(editor).finish()).finish())
        .finish();
    Container::new(row).with_padding_bottom(20.0).finish()
}

/// What the work is about, in a row over the field.
pub(crate) fn prompt_context_row(
    theme: &Theme,
    left: Vec<Box<dyn Element>>,
    right: Vec<Box<dyn Element>>,
) -> Box<dyn Element> {
    let mut row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_size(MainAxisSize::Max)
        .with_spacing(4.0);
    for chip in left {
        row = row.with_child(chip);
    }
    row = row.with_child(Expanded::new(1.0, Empty::new().finish()).finish());
    for chip in right {
        row = row.with_child(chip);
    }
    Container::new(row.finish())
        .with_border(Border::bottom(1.0).with_border_color(theme.outline()))
        .with_padding_bottom(8.0)
        .with_margin_bottom(2.0)
        .finish()
}

/// One thing in the context row, lit while the pointer is over a chip that
/// opens a menu (`menu`).
pub(crate) fn prompt_context_label(
    theme: &Theme,
    ui: FamilyId,
    icon: AppIcon,
    label: &str,
    menu: bool,
    hovered: bool,
) -> Box<dyn Element> {
    let lit = menu && hovered;
    let mut row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(5.0)
        .with_child(render_icon(icon, theme.sub_text(), 12.0))
        .with_child(
            Text::new(label.to_string(), ui, crate::theme::type_scale::small())
                .with_color(if lit {
                    theme.main_text()
                } else {
                    theme.sub_text()
                })
                .finish(),
        );
    if menu {
        row = row.with_child(render_icon(
            AppIcon::ChevronDown,
            theme.disabled_text(),
            11.0,
        ));
    }
    Container::new(row.finish())
        .with_padding_left(8.0)
        .with_padding_right(8.0)
        .with_padding_top(6.0)
        .with_padding_bottom(6.0)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
        .with_background_color(if lit {
            theme.surface_2()
        } else {
            ColorU::transparent_black()
        })
        .finish()
}

/// A bare icon in the row under the field; `icon` is told whether the
/// pointer is over it.
pub(crate) fn prompt_icon_button(
    theme: &Theme,
    icon: impl FnOnce(bool) -> Box<dyn Element>,
    mouse: MouseStateHandle,
    on_click: impl Fn(&mut EventContext) + 'static,
) -> Box<dyn Element> {
    let theme = *theme;
    Hoverable::new(mouse, move |state| {
        Container::new(icon(state.is_hovered()))
            .with_padding_left(5.0)
            .with_padding_right(5.0)
            .with_padding_top(4.0)
            .with_padding_bottom(4.0)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
            .with_background_color(if state.is_hovered() {
                theme.surface_2()
            } else {
                ColorU::transparent_black()
            })
            .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| on_click(event_ctx))
    .finish()
}

/// The `+`.
pub(crate) fn prompt_plus(
    theme: &Theme,
    mouse: MouseStateHandle,
    on_click: impl Fn(&mut EventContext) + 'static,
) -> Box<dyn Element> {
    let (quiet, lit) = (theme.sub_text(), theme.main_text());
    prompt_icon_button(
        theme,
        move |hovered| render_icon(AppIcon::Plus, if hovered { lit } else { quiet }, 15.0),
        mouse,
        on_click,
    )
}

/// The microphone, in the colour of what it is doing.
pub(crate) fn prompt_microphone(
    theme: &Theme,
    voice: crate::voice::VoiceUiState,
    spin: usize,
    mouse: MouseStateHandle,
    on_click: impl Fn(&mut EventContext) + 'static,
) -> Box<dyn Element> {
    use crate::voice::VoiceUiState;
    let look = *theme;
    crate::voice::mic(prompt_icon_button(
        theme,
        move |hovered| match voice {
            VoiceUiState::Connecting | VoiceUiState::Finishing => crate::icons::render_spinner(spin, look.accent, 15.0),
            VoiceUiState::Recording => render_icon(AppIcon::Microphone, look.ui_red(), 15.0),
            VoiceUiState::Idle => render_icon(
                AppIcon::Microphone,
                if hovered {
                    look.main_text()
                } else {
                    look.sub_text()
                },
                15.0,
            ),
        },
        mouse,
        on_click,
    ))
}

/// How freely the agent may work; `full` access stands out.
pub(crate) fn prompt_access_chip(
    theme: &Theme,
    mono: FamilyId,
    label: String,
    full: bool,
    mouse: MouseStateHandle,
    on_click: impl Fn(&mut EventContext) + 'static,
) -> Box<dyn Element> {
    let theme = *theme;
    Hoverable::new(mouse, move |state| {
        let fg = if full {
            theme.accent
        } else if state.is_hovered() {
            theme.main_text()
        } else {
            theme.sub_text()
        };
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(5.0)
                .with_child(render_icon(AppIcon::Lock, fg, 12.0))
                // Without words (a narrow box) the lock stands alone.
                .with_children((!label.is_empty()).then(|| {
                    Text::new(
                        label,
                        crate::fonts::ui_role(mono),
                        crate::theme::type_scale::small(),
                    )
                    .with_color(fg)
                    .with_style(Properties::default().weight(Weight::Medium))
                    .finish()
                }))
                .with_child(render_icon(
                    AppIcon::ChevronDown,
                    theme.disabled_text(),
                    11.0,
                ))
                .finish(),
        )
        .with_padding_left(8.0)
        .with_padding_right(8.0)
        .with_padding_top(6.0)
        .with_padding_bottom(6.0)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
        .with_background_color(if state.is_hovered() {
            theme.surface_2()
        } else {
            ColorU::transparent_black()
        })
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| on_click(event_ctx))
    .finish()
}

/// The filled square that stands for work going on, or for stopping it.
pub(crate) fn prompt_stop_square(size: f32, color: ColorU) -> Box<dyn Element> {
    ConstrainedBox::new(
        Container::new(Empty::new().finish())
            .with_background_color(color)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(2.0)))
            .finish(),
    )
    .with_width(size)
    .with_height(size)
    .finish()
}

/// What the round button at the end of the row says.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Submit {
    /// Nothing to send.
    Empty,
    Ready,
    /// A square: work is going on.
    Busy,
}

/// The round button that sends. `team` spells out that it starts one.
/// `on_click` is `None` where pressing it would do nothing.
pub(crate) fn prompt_submit(
    theme: &Theme,
    mono: FamilyId,
    state: Submit,
    team: bool,
    mouse: MouseStateHandle,
    on_click: Option<Box<dyn Fn(&mut EventContext)>>,
) -> Box<dyn Element> {
    let theme = *theme;
    let busy = state == Submit::Busy;
    let button = Hoverable::new(mouse, move |hover| {
        let ink = theme.solid_button_background();
        let ink_text = theme.solid_button_text();
        let bg = match state {
            Submit::Busy => ink,
            Submit::Empty => theme.surface_2(),
            Submit::Ready if hover.is_hovered() => theme.solid_button_hover(),
            Submit::Ready => ink,
        };
        let glyph = if busy {
            // Match the terminal agent's filled square, keeping the idle
            // button's dimensions so the controls don't move on submission.
            ConstrainedBox::new(Align::new(prompt_stop_square(12.0, ink_text)).finish())
                .with_width(16.0)
                .with_height(16.0)
                .finish()
        } else if team {
            // A team starts rather than sends: say so on the button.
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(5.0)
                .with_child(
                    Text::new(
                        crate::i18n::translate("workspace.project_prompt.start-team", "Start team"),
                        crate::fonts::ui_role(mono),
                        crate::theme::type_scale::body(),
                    )
                    .with_color(ink_text)
                    .with_style(Properties::default().weight(Weight::Semibold))
                    .finish(),
                )
                .with_child(render_icon(AppIcon::ArrowUp, ink_text, 13.0))
                .finish()
        } else {
            render_icon(
                AppIcon::ArrowUp,
                if state == Submit::Empty {
                    theme.sub_text()
                } else {
                    ink_text
                },
                15.0,
            )
        };
        if team && !busy {
            Container::new(glyph)
                .with_background_color(bg)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(16.0)))
                .with_padding_left(10.0)
                .with_padding_right(10.0)
                .with_padding_top(7.0)
                .with_padding_bottom(7.0)
                .finish()
        } else {
            ConstrainedBox::new(
                Container::new(Align::new(glyph).finish())
                    .with_background_color(bg)
                    .with_corner_radius(CornerRadius::with_all(Radius::Percentage(50.0)))
                    .finish(),
            )
            .with_width(32.0)
            .with_height(32.0)
            .finish()
        }
    })
    .with_cursor(if on_click.is_some() {
        Cursor::PointingHand
    } else {
        Cursor::Arrow
    });
    button
        .on_click(move |event_ctx, _app, _pos| {
            if let Some(act) = &on_click {
                act(event_ctx);
            }
        })
        .finish()
}
