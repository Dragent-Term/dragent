//! The switches of a chat's agent menu that make the agent use more of the
//! person's plan: Fast and Ultracode.

use super::*;

pub(super) fn fast(
    theme: &Theme,
    ui: FamilyId,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    act: AgentMenuTell,
    on: bool,
) -> Box<dyn Element> {
    let title = crate::i18n::translate("chat.fast.title", "Fast");
    let about = crate::i18n::translate("chat.fast.about", "Answers faster. Uses more of your plan.");
    let mouse = mouse_state(states, "prompt_fast_switch");
    section(theme, ui, mouse, AppIcon::Bolt, title, about, on, move |ctx| act(ctx, AgentMenuAct::Fast))
}

pub(super) fn ultracode(
    theme: &Theme,
    ui: FamilyId,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    act: AgentMenuTell,
    on: bool,
) -> Box<dyn Element> {
    let about = crate::i18n::translate(
        "chat.ultracode.about",
        "Splits big jobs between many helpers. Uses much more of your plan.",
    );
    let mouse = mouse_state(states, "prompt_ultracode_switch");
    let icon = AppIcon::Asset("icons/layers.svg");
    section(theme, ui, mouse, icon, "Ultracode".into(), about, on, move |ctx| act(ctx, AgentMenuAct::Ultracode))
}

/// An icon, the switch, and what it costs.
#[allow(clippy::too_many_arguments)]
fn section(
    theme: &Theme,
    ui: FamilyId,
    mouse: MouseStateHandle,
    icon: AppIcon,
    title: String,
    about: String,
    on: bool,
    flip: impl Fn(&mut EventContext) + 'static,
) -> Box<dyn Element> {
    let theme_owned = *theme;
    let switch = Hoverable::new(mouse, move |_| {
        let theme = theme_owned;
        let knob = Container::new(
            ConstrainedBox::new(Empty::new().finish())
                .with_width(14.0)
                .with_height(14.0)
                .finish(),
        )
        .with_background_color(theme.control_knob())
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
        .finish();
        let track = if on {
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
                .with_child(knob)
        } else {
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(knob)
        };
        ConstrainedBox::new(
            Container::new(track.finish())
                .with_background_color(if on { theme.switch_track_on() } else { theme.switch_track_off() })
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
                .with_uniform_padding(3.0)
                .finish(),
        )
        .with_width(36.0)
        .with_height(20.0)
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| {
        flip(event_ctx);
    })
    .finish();
    let rows = Flex::column()
        .with_spacing(4.0)
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_main_axis_size(MainAxisSize::Max)
                .with_spacing(8.0)
                .with_child(render_icon(
                    icon,
                    if on { theme.accent } else { theme.sub_text() },
                    15.0,
                ))
                .with_child(
                    Text::new(
                        title,
                        ui,
                        crate::theme::type_scale::body(),
                    )
                    .with_color(theme.main_text())
                    .with_style(Properties::default().weight(Weight::Medium))
                    .finish(),
                )
                .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
                .with_child(switch)
                .finish(),
        )
        .with_child(
            Text::new(
                about,
                ui,
                crate::theme::type_scale::small(),
            )
            .with_color(theme.sub_text())
            .soft_wrap(true)
            .finish(),
        )
        .finish();
    // In line with the caption of the effort above it.
    Container::new(rows)
        .with_padding_left(10.0)
        .with_padding_right(10.0)
        .with_padding_top(10.0)
        .with_padding_bottom(8.0)
        .finish()
}
