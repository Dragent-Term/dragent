//! Stay awake, in the bottom status bar: a sun while the computer is held
//! awake (warm, with its reason beside it: "2 working", "1h 52m"), a moon
//! while it may sleep. Its popover offers the ways to stay awake, the one in
//! use ticked.

use std::cell::RefCell;
use std::collections::HashMap;

use warpui::color::ColorU;
use warpui::elements::{
    ChildAnchor, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded, Flex,
    OffsetPositioning, ParentElement, PositionedElementAnchor, PositionedElementOffsetBounds,
    SavePosition, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::geometry::vector::vec2f;
use warpui::EntityId;
use warpui_core::elements::{DispatchEventResult, EventHandler, Hoverable, MouseStateHandle};
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, DropShadow, Radius};

use super::WorkspaceAction;
use crate::icons::{render_icon, AppIcon};
use crate::settings::shortcut_settings::{AwakeChoice, AwakeStatus};
use crate::theme::{text_size, Theme};

type States = RefCell<HashMap<String, MouseStateHandle>>;

const BUTTON_TAG: &str = "status_awake_button";
const POPOVER_WIDTH: f32 = 310.0;

fn state(states: &States, key: &str) -> MouseStateHandle {
    states
        .borrow_mut()
        .entry(key.to_string())
        .or_default()
        .clone()
}

/// The sun's warm colour, and the same at `alpha` for its glow.
fn warm(theme: &Theme, alpha: u8) -> ColorU {
    let c = theme.ui_yellow();
    ColorU::new(c.r, c.g, c.b, alpha)
}

/// "1h 52m", "38m", "<1m".
pub(crate) fn remaining(seconds: u64) -> String {
    let minutes = seconds.div_ceil(60);
    match (minutes / 60, minutes % 60) {
        (0, 0) => crate::i18n::translate("workspace.status_awake.less-than-minute", "<1m"),
        (0, m) => crate::i18n::translate_fmt("workspace.status_awake.minutes-short", "{minutes}m", &[("minutes", &m.to_string())]),
        (h, 0) => crate::i18n::translate_fmt("workspace.status_awake.hours-short", "{hours}h", &[("hours", &h.to_string())]),
        (h, m) => crate::i18n::translate_fmt("workspace.status_awake.hours-minutes-short", "{hours}h {minutes}m", &[("hours", &h.to_string()), ("minutes", &m.to_string())]),
    }
}

/// The words beside the icon in the bar: only when there's a reason to say.
fn badge(status: AwakeStatus) -> Option<String> {
    match status {
        AwakeStatus::ForAgents(1) => Some(crate::i18n::translate("workspace.status_awake.working-one", "1 working").into()),
        AwakeStatus::ForAgents(n) => Some(crate::i18n::translate_fmt("workspace.status_awake.working-other", "{count} working", &[("count", &n.to_string())])),
        AwakeStatus::ForTime(left) => Some(remaining(left)),
        _ => None,
    }
}

/// The popover's one-line status under its title.
fn headline(status: AwakeStatus, supported: bool) -> String {
    if !supported {
        return crate::i18n::translate("workspace.status_awake.this-computer-gives-dragent-no-way-to-stay-awake", "This computer gives Dragent no way to stay awake.").into();
    }
    match status {
        AwakeStatus::MaySleep => crate::i18n::translate("workspace.status_awake.your-computer-sleeps-as-usual", "Your computer sleeps as usual.").into(),
        AwakeStatus::Watching => crate::i18n::translate("workspace.status_awake.stays-awake-as-soon-as-an-agent-starts-working", "Stays awake as soon as an agent starts working.").into(),
        AwakeStatus::ForAgents(1) => crate::i18n::translate("workspace.status_awake.awake-while-one", "Awake while 1 agent works.").into(),
        AwakeStatus::ForAgents(n) => crate::i18n::translate_fmt("workspace.status_awake.awake-while-other", "Awake while {count} agents work.", &[("count", &n.to_string())]),
        AwakeStatus::ForTime(left) => crate::i18n::translate_fmt("workspace.status_awake.awake-for-another", "Awake for another {remaining}.", &[("remaining", &remaining(left))]),
        AwakeStatus::Always => crate::i18n::translate("workspace.status_awake.awake-until-you-change-it", "Awake until you change it.").into(),
    }
}

fn tooltip(status: AwakeStatus) -> String {
    match status {
        AwakeStatus::MaySleep => crate::i18n::translate("workspace.status_awake.stay-awake-off", "Stay awake: off").into(),
        AwakeStatus::Watching => crate::i18n::translate("workspace.status_awake.stay-awake-while-agents-work-none-working", "Stay awake: while agents work (none working)").into(),
        AwakeStatus::ForAgents(_) => crate::i18n::translate("workspace.status_awake.staying-awake-while-agents-work", "Staying awake while agents work").into(),
        AwakeStatus::ForTime(left) => crate::i18n::translate_fmt("workspace.status_awake.staying-awake-for", "Staying awake for {remaining}", &[("remaining", &remaining(left))]),
        AwakeStatus::Always => crate::i18n::translate("workspace.status_awake.staying-awake", "Staying awake").into(),
    }
}

/// The bar's button.
pub(crate) fn render_awake_button(
    status: AwakeStatus,
    open: bool,
    theme: &Theme,
    font: FamilyId,
    mono: FamilyId,
    view_id: EntityId,
    states: &States,
) -> Box<dyn Element> {
    let theme = *theme;
    let held = status.held();
    let label = badge(status);
    let tip = tooltip(status);
    let button = Hoverable::new(state(states, "status_awake"), move |hover| {
        let hot = open || hover.is_hovered();
        let (icon, color) = match status {
            AwakeStatus::MaySleep => (AppIcon::SleepMoon, theme.sub_text()),
            // Following agents, none at work: the sun, resting.
            AwakeStatus::Watching => (AppIcon::AwakeSun, theme.sub_text()),
            _ => (AppIcon::AwakeSun, theme.ui_yellow()),
        };
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(5.0)
            .with_child(render_icon(icon, color, 13.0));
        if let Some(label) = label.clone() {
            row = row.with_child(
                Text::new(
                    label,
                    crate::fonts::ui_role(mono),
                    crate::theme::type_scale::caption(),
                )
                .with_color(if held {
                    theme.main_text()
                } else {
                    theme.sub_text()
                })
                .finish(),
            );
        }
        let background = if held {
            warm(&theme, if hot { 46 } else { 28 })
        } else if hot {
            theme.surface_2()
        } else {
            ColorU::transparent_black()
        };
        let chip = Container::new(row.finish())
            .with_padding_left(7.0)
            .with_padding_right(if label.is_some() { 8.0 } else { 7.0 })
            .with_padding_top(4.0)
            .with_padding_bottom(4.0)
            .with_background_color(background)
            .with_border(Border::all(1.0).with_border_color(if held {
                warm(&theme, 90)
            } else if open {
                theme.outline()
            } else {
                ColorU::transparent_black()
            }))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(999.0)))
            .finish();
        if open {
            chip
        } else {
            super::ide_chrome::tooltip_above(chip, hover.is_hovered(), tip.clone(), &theme, font)
        }
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| {
        ctx.dispatch_typed_action_for(view_id, WorkspaceAction::ToggleAwakeMenu)
    })
    .finish();
    SavePosition::new(button, BUTTON_TAG).finish()
}

/// One way to stay awake, as a row.
struct Option_ {
    choice: AwakeChoice,
    icon: AppIcon,
    title: &'static str,
    about: &'static str,
    tag: Option<&'static str>,
}

fn options() -> [Option_; 5] {
    [
    Option_ {
        choice: AwakeChoice::WhileAgentsWork,
        icon: AppIcon::AwakeSun,
        title: crate::i18n::intern_label(crate::i18n::translate("workspace.status_awake.while-agents-work", "While agents work")),
        about: crate::i18n::intern_label(crate::i18n::translate("workspace.status_awake.while-busy", "Awake only while an agent or automation is busy")),
        tag: Some(crate::i18n::intern_label(crate::i18n::translate("workspace.status_awake.best", "Best"))),
    },
    Option_ {
        choice: AwakeChoice::ForHours(1),
        icon: AppIcon::Clock,
        title: crate::i18n::intern_label(crate::i18n::translate("workspace.status_awake.for-1-hour", "For 1 hour")),
        about: crate::i18n::intern_label(crate::i18n::translate("workspace.status_awake.then-sleeps", "Then it sleeps as usual")),
        tag: None,
    },
    Option_ {
        choice: AwakeChoice::ForHours(4),
        icon: AppIcon::Clock,
        title: crate::i18n::intern_label(crate::i18n::translate("workspace.status_awake.for-4-hours", "For 4 hours")),
        about: crate::i18n::intern_label(crate::i18n::translate("workspace.status_awake.then-sleeps", "Then it sleeps as usual")),
        tag: None,
    },
    Option_ {
        choice: AwakeChoice::Always,
        icon: AppIcon::AwakeSun,
        title: crate::i18n::intern_label(crate::i18n::translate("workspace.status_awake.always", "Always")),
        about: crate::i18n::intern_label(crate::i18n::translate("workspace.status_awake.until-changed", "Until you change it")),
        tag: None,
    },
    Option_ {
        choice: AwakeChoice::Sleep,
        icon: AppIcon::SleepMoon,
        title: crate::i18n::intern_label(crate::i18n::translate("workspace.status_awake.sleep-as-usual", "Sleep as usual")),
        about: crate::i18n::intern_label(crate::i18n::translate("workspace.status_awake.system-settings", "Your computer's own settings")),
        tag: None,
    },
    ]
}

/// Which row is in use: a timed hold ticks the row nearest what's left.
fn in_use(current: AwakeChoice, status: AwakeStatus, option: AwakeChoice) -> bool {
    match (current, option) {
        (AwakeChoice::ForHours(_), AwakeChoice::ForHours(hours)) => match status {
            AwakeStatus::ForTime(left) => (left <= 3600) == (hours == 1),
            _ => false,
        },
        (a, b) => a == b,
    }
}

/// The popover above the button, the full-window click catcher that closes
/// it, and where it goes.
#[allow(clippy::too_many_arguments)]
pub(crate) fn awake_menu_overlay(
    status: AwakeStatus,
    current: AwakeChoice,
    supported: bool,
    theme: &Theme,
    font: FamilyId,
    view_id: EntityId,
    states: &States,
) -> (Box<dyn Element>, Box<dyn Element>, OffsetPositioning) {
    let theme = *theme;
    let held = status.held();
    let semibold = Properties::default().weight(Weight::Semibold);
    let medium = Properties::default().weight(Weight::Medium);

    // Header: the sun (or moon) in a soft disc, the title and what's
    // happening now.
    let disc_color = if held {
        warm(&theme, 40)
    } else {
        theme.surface_2()
    };
    let disc = ConstrainedBox::new(
        Container::new(
            warpui::elements::Align::new(render_icon(
                if held || matches!(status, AwakeStatus::Watching) {
                    AppIcon::AwakeSun
                } else {
                    AppIcon::SleepMoon
                },
                if held {
                    theme.ui_yellow()
                } else {
                    theme.sub_text()
                },
                18.0,
            ))
            .finish(),
        )
        .with_background_color(disc_color)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(999.0)))
        .finish(),
    )
    .with_width(36.0)
    .with_height(36.0)
    .finish();
    let header = Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(11.0)
            .with_child(disc)
            .with_child(Box::new(Expanded::new(
                1.0,
                Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Start)
                    .with_spacing(2.0)
                    .with_child(
                        Text::new(
                            crate::i18n::translate("workspace.status_awake.stay-awake", "Stay awake").to_string(),
                            font,
                            crate::theme::type_scale::large(),
                        )
                        .with_color(theme.main_text())
                        .with_style(semibold)
                        .finish(),
                    )
                    .with_child(
                        Text::new(
                            headline(status, supported),
                            font,
                            crate::theme::type_scale::small(),
                        )
                        .with_color(if supported {
                            theme.sub_text()
                        } else {
                            theme.ui_red()
                        })
                        .soft_wrap(true)
                        .finish(),
                    )
                    .finish(),
            )))
            .finish(),
    )
    .with_padding_left(12.0)
    .with_padding_right(12.0)
    .with_padding_top(12.0)
    .with_padding_bottom(10.0)
    .finish();

    let mut list = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(2.0);
    for option in options() {
        let selected = in_use(current, status, option.choice);
        let choice = option.choice;
        let key = format!("status_awake_option_{:?}", option.choice);
        let row = Hoverable::new(state(states, &key), move |hover| {
            let icon_color = if selected {
                if matches!(option.choice, AwakeChoice::Sleep) {
                    theme.main_text()
                } else {
                    theme.ui_yellow()
                }
            } else {
                theme.sub_text()
            };
            let mut title = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.0)
                .with_child(
                    Text::new(
                        option.title.to_string(),
                        font,
                        crate::theme::type_scale::body(),
                    )
                    .with_color(theme.main_text())
                    .with_style(medium)
                    .finish(),
                );
            if let Some(tag) = option.tag {
                title = title.with_child(
                    Container::new(
                        Text::new(tag.to_string(), font, crate::theme::type_scale::tiny())
                            .with_color(theme.ui_yellow())
                            .finish(),
                    )
                    .with_background_color(warm(&theme, 30))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
                    .with_padding_left(5.0)
                    .with_padding_right(5.0)
                    .with_padding_top(1.0)
                    .with_padding_bottom(1.0)
                    .finish(),
                );
            }
            let mut line = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(10.0)
                .with_child(
                    ConstrainedBox::new(render_icon(option.icon, icon_color, 14.0))
                        .with_width(16.0)
                        .finish(),
                )
                .with_child(Box::new(Expanded::new(
                    1.0,
                    Flex::column()
                        .with_cross_axis_alignment(CrossAxisAlignment::Start)
                        .with_spacing(1.0)
                        .with_child(title.finish())
                        .with_child(
                            Text::new(
                                option.about.to_string(),
                                font,
                                crate::theme::type_scale::small(),
                            )
                            .with_color(theme.sub_text())
                            .finish(),
                        )
                        .finish(),
                )));
            if selected {
                line = line.with_child(render_icon(AppIcon::Check, theme.accent, 13.0));
            }
            let mut cell = Container::new(line.finish())
                .with_padding_left(10.0)
                .with_padding_right(10.0)
                .with_padding_top(7.0)
                .with_padding_bottom(7.0)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)));
            if selected {
                cell = cell.with_background_color(theme.accent_overlay());
            } else if hover.is_hovered() {
                cell = cell.with_background_color(theme.surface_2());
            }
            cell.finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action_for(view_id, WorkspaceAction::ChooseAwake(choice))
        })
        .finish();
        list = list.with_child(row);
    }

    let footer = Container::new(
        Text::new(
            crate::i18n::translate("workspace.status_awake.the-screen-can-still-dim-and-sleep-quitting-drag", "The screen can still dim and sleep. Quitting Dragent lets the computer sleep again.")
                .to_string(),
            font,
            crate::theme::type_scale::caption(),
        )
        .with_color(theme.disabled_text())
        .soft_wrap(true)
        .finish(),
    )
    .with_padding_left(12.0)
    .with_padding_right(12.0)
    .with_padding_top(8.0)
    .with_padding_bottom(10.0)
    .with_border(Border::top(1.0).with_border_color(theme.outline()))
    .finish();

    let body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(header)
        .with_child(
            Container::new(list.finish())
                .with_padding_left(5.0)
                .with_padding_right(5.0)
                .with_padding_bottom(6.0)
                .finish(),
        )
        .with_child(footer)
        .finish();
    let menu = ConstrainedBox::new(
        Container::new(body)
            .with_background_color(theme.float_surface())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(14.0)))
            .with_drop_shadow(DropShadow {
                color: theme.shadow(45),
                offset: vec2f(0.0, 6.0),
                blur_radius: 22.0,
                spread_radius: 0.0,
            })
            .finish(),
    )
    .with_width(POPOVER_WIDTH)
    .finish();

    let catcher = EventHandler::new(
        Container::new(Empty::new().finish())
            .with_background_color(ColorU::new(0, 0, 0, 0))
            .finish(),
    )
    .on_left_mouse_down(move |ectx, _, _| {
        ectx.dispatch_typed_action_for(view_id, WorkspaceAction::CloseAwakeMenu);
        DispatchEventResult::StopPropagation
    })
    .on_scroll_wheel(|_, _, _, _, _, _| DispatchEventResult::PropagateToParent)
    .finish();
    let offset = OffsetPositioning::offset_from_save_position_element(
        BUTTON_TAG,
        vec2f(0.0, -8.0),
        PositionedElementOffsetBounds::WindowByPosition,
        PositionedElementAnchor::TopRight,
        ChildAnchor::BottomRight,
    );
    (menu, catcher, offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_left_reads_short() {
        assert_eq!(remaining(30), "1m");
        assert_eq!(remaining(0), "<1m");
        assert_eq!(remaining(38 * 60), "38m");
        assert_eq!(remaining(3600), "1h");
        assert_eq!(remaining(3600 + 52 * 60), "1h 52m");
    }

    #[test]
    fn the_bar_only_speaks_when_held_for_a_reason() {
        assert_eq!(
            badge(AwakeStatus::ForAgents(2)).as_deref(),
            Some("2 working")
        );
        assert_eq!(
            badge(AwakeStatus::ForTime(90 * 60)).as_deref(),
            Some("1h 30m")
        );
        assert_eq!(badge(AwakeStatus::Always), None);
        assert_eq!(badge(AwakeStatus::MaySleep), None);
    }

    #[test]
    fn a_timed_hold_ticks_the_nearest_row() {
        let short = AwakeStatus::ForTime(1800);
        assert!(in_use(
            AwakeChoice::ForHours(0),
            short,
            AwakeChoice::ForHours(1)
        ));
        assert!(!in_use(
            AwakeChoice::ForHours(0),
            short,
            AwakeChoice::ForHours(4)
        ));
        let long = AwakeStatus::ForTime(3 * 3600);
        assert!(in_use(
            AwakeChoice::ForHours(0),
            long,
            AwakeChoice::ForHours(4)
        ));
        assert!(in_use(
            AwakeChoice::Always,
            AwakeStatus::Always,
            AwakeChoice::Always
        ));
    }
}
