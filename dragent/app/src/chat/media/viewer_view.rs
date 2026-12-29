//! The picture viewer as drawn: the picture alone on a dimmed window, the
//! arrows beside it, its name and one row of buttons under it.

use std::sync::Arc;

use warpui::color::ColorU;
use warpui::elements::{
    Align, ChildAnchor, ChildView, Clipped, ConstrainedBox, Container, CrossAxisAlignment,
    Element, Flex, Hoverable, MainAxisAlignment, MainAxisSize, OffsetPositioning, ParentAnchor,
    ParentElement, ParentOffsetBounds, Stack, Text,
};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::vec2f;
use warpui::platform::Cursor;
use warpui::ViewHandle;
use warpui_core::elements::{DispatchEventResult, EventDispatchMode, EventHandler};
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use super::frame::{self, FrameView};
use super::markup::{screen_point, MarkColor, MarkTool, MarkupCanvas};
use super::source::ImageSource;
use super::tile::{render_web_permission, TileState, WebPermissionChoice};
use super::viewer::{
    display_size, key_action, key_pan, picture_rect, viewer_area, wheel_pan, wheel_zoom_factor, ViewerAction,
    ViewerMice, ViewerState, BAR_HEIGHT,
};
use crate::icons::{render_icon, AppIcon};
use crate::theme::{text_size, Theme};
use crate::workspace::ide_chrome::tooltip_above;
use crate::workspace::InputEditor;

/// The height of the buttons in the row.
const BUTTON: f32 = 28.0;
/// The arrows and the close button.
const ROUND: f32 = 36.0;

/// What every button is drawn with.
struct Look<'a> {
    theme: &'a Theme,
    ui: FamilyId,
    mice: &'a ViewerMice,
    on_action: &'a Arc<dyn Fn(ViewerAction) + Send + Sync>,
}

#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Plain,
    /// The tool in hand.
    On,
    /// What the row is for.
    Primary,
}

/// `inside` as a button named `key`: pressed, it asks for `action`.
fn pressable(
    look: &Look<'_>,
    key: &str,
    action: ViewerAction,
    inside: impl FnOnce(bool) -> Box<dyn Element> + 'static,
) -> Box<dyn Element> {
    let hoverable = Hoverable::new(look.mice.of(key), move |state| inside(state.is_hovered()))
        .with_cursor(Cursor::PointingHand)
        .finish();
    let on_action = look.on_action.clone();
    EventHandler::new(hoverable)
        .on_left_mouse_down(move |_ctx, _app, _pos| {
            on_action(action.clone());
            DispatchEventResult::StopPropagation
        })
        .finish()
}

fn round_button(look: &Look<'_>, icon: AppIcon, action: ViewerAction) -> Box<dyn Element> {
    let theme = *look.theme;
    pressable(look, &format!("{icon:?}"), action, move |hovered| {
        let icon = Align::new(render_icon(icon, theme.main_text(), 18.0)).finish();
        let icon = ConstrainedBox::new(icon).with_width(ROUND).with_height(ROUND).finish();
        Container::new(icon)
            .with_background_color(if hovered { theme.surface_3() } else { theme.surface_1() })
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Percentage(50.0)))
            .finish()
    })
}

fn icon_button(look: &Look<'_>, icon: AppIcon, label: &'static str, on: bool, action: ViewerAction) -> Box<dyn Element> {
    let (theme, ui) = (*look.theme, look.ui);
    pressable(look, label, action, move |hovered| {
        let ink = if hovered || on { theme.main_text() } else { theme.sub_text() };
        let icon = Align::new(render_icon(icon, ink, 15.0)).finish();
        let icon = ConstrainedBox::new(icon).with_width(BUTTON).with_height(BUTTON).finish();
        let button = Container::new(icon).with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)));
        let button = match hovered || on {
            true => button.with_background_color(theme.surface_3()).finish(),
            false => button.finish(),
        };
        tooltip_above(button, hovered, label, &theme, ui)
    })
}

fn text_button(look: &Look<'_>, label: &str, tone: Tone, action: ViewerAction) -> Box<dyn Element> {
    let (theme, ui, label) = (*look.theme, look.ui, label.to_string());
    pressable(look, &label.clone(), action, move |hovered| {
        let ink = match tone {
            Tone::Primary => theme.background,
            Tone::On => theme.main_text(),
            Tone::Plain if hovered => theme.main_text(),
            Tone::Plain => theme.sub_text(),
        };
        let text = Flex::row()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(words(label, ui, 12.5, ink))
            // Holds the row at the height of the other buttons.
            .with_child(ConstrainedBox::new(warpui::elements::Empty::new().finish()).with_width(0.0).with_height(BUTTON).finish())
            .finish();
        let button = Container::new(text)
            .with_horizontal_padding(9.0)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)));
        match tone {
            Tone::Primary => button.with_background_color(theme.main_text()).finish(),
            _ if hovered || tone == Tone::On => button.with_background_color(theme.surface_3()).finish(),
            _ => button.finish(),
        }
    })
}

/// Between groups of buttons.
fn rule(look: &Look<'_>) -> Box<dyn Element> {
    let line = ConstrainedBox::new(warpui::elements::Empty::new().finish()).with_width(1.0).with_height(16.0).finish();
    let line = Container::new(line).with_background_color(look.theme.outline()).finish();
    Container::new(line).with_horizontal_padding(5.0).finish()
}

/// The picture's name, and under it the row of buttons.
fn under_picture(
    look: &Look<'_>,
    items: &[(ImageSource, TileState)],
    current: usize,
    state: &ViewerState,
    frame: Option<&FrameView>,
) -> Box<dyn Element> {
    let (source, tile_state) = &items[current];
    let theme = look.theme;
    let mut name = source.display_name();
    if items.len() > 1 {
        name = format!("{name}  ({}/{})", current + 1, items.len());
    }
    let name = Text::new(name, look.ui, text_size(12.5))
        .with_color(theme.sub_text())
        .soft_wrap(false)
        .with_clip(ClipConfig::ellipsis())
        .finish();
    let mut caption = Flex::row()
        .with_main_axis_size(MainAxisSize::Min)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(10.0)
        .with_child(ConstrainedBox::new(name).with_max_width(520.0).finish());
    if let Some(notice) = &state.notice {
        let ink = if notice.is_error { theme.ui_red() } else { theme.ui_green() };
        caption = caption.with_child(words(notice.text.clone(), look.ui, 12.5, ink));
    }

    let mut row = Flex::row()
        .with_main_axis_size(MainAxisSize::Min)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(2.0);
    for button in buttons(look, source, tile_state, state, frame) {
        row = row.with_child(button);
    }
    let row = Container::new(row.finish())
        .with_uniform_padding(4.0)
        .with_background_color(theme.surface_1())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(11.0)))
        .finish();
    // Between two buttons is still the row: a press there does nothing.
    let row = EventHandler::new(row)
        .on_left_mouse_down(|_ctx, _app, _pos| DispatchEventResult::StopPropagation)
        .finish();
    Flex::column()
        .with_main_axis_size(MainAxisSize::Min)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(caption.finish())
        .with_child(row)
        .finish()
}

fn buttons(
    look: &Look<'_>,
    source: &ImageSource,
    tile_state: &TileState,
    state: &ViewerState,
    frame: Option<&FrameView>,
) -> Vec<Box<dyn Element>> {
    use crate::i18n::translate_static as t;
    let ready = matches!(tile_state, TileState::Ready { .. });
    let zoom = |factor: f32| ViewerAction::ZoomBy { factor, at: (0.0, 0.0) };
    let percent = format!("{}%", (state.zoom * 100.0).round() as i32);
    let mut row = vec![
        text_button(look, "\u{2212}", Tone::Plain, zoom(1.0 / 1.25)),
        // The size, and the way back to the fitted one.
        text_button(look, &percent, Tone::Plain, ViewerAction::ZoomFit),
        text_button(look, "+", Tone::Plain, zoom(1.25)),
        rule(look),
    ];
    let marking = state.markup.active;
    if (ready || marking) && !state.look_only {
        let label = t("chat.media.mark-up", "Mark up");
        row.push(icon_button(look, AppIcon::Edit, label, marking, ViewerAction::ToggleMarkup));
    }
    if marking {
        for (tool, key, english) in [
            (MarkTool::Pen, "chat.media.tool-pen", "Pen"),
            (MarkTool::Arrow, "chat.media.tool-arrow", "Arrow"),
            (MarkTool::Box, "chat.media.tool-box", "Box"),
            (MarkTool::Pin, "chat.media.tool-pin", "Pin"),
        ] {
            let tone = if state.markup.tool == tool { Tone::On } else { Tone::Plain };
            row.push(text_button(look, t(key, english), tone, ViewerAction::MarkTool(tool)));
        }
        row.push(rule(look));
        for color in MarkColor::ALL {
            row.push(color_swatch(color, state.markup.color == color, look.theme, look.on_action));
        }
        row.push(rule(look));
        row.push(icon_button(look, AppIcon::Undo2, t("chat.media.undo-mark", "Undo"), false, ViewerAction::UndoMark));
        row.push(icon_button(look, AppIcon::Trash, t("chat.media.clear-marks", "Clear"), false, ViewerAction::ClearMarks));
        if state.markup.editing_pin.is_some() {
            row.push(text_button(look, t("chat.media.done-note", "Done"), Tone::Plain, ViewerAction::FinishPinNote));
        }
    } else {
        // Saving or copying a frame would act on it, not the video file,
        // so those buttons are not offered while noting one.
        if frame.is_none() {
            row.push(icon_button(look, AppIcon::Copy, t("chat.media.copy-image", "Copy image"), false, ViewerAction::CopyImage));
            row.push(icon_button(look, AppIcon::Download, t("chat.media.save", "Save"), false, ViewerAction::Save));
        }
        if source.resolved_path().is_some() {
            row.push(icon_button(look, AppIcon::File, t("chat.media.copy-path", "Copy path"), false, ViewerAction::CopyPath));
            row.push(icon_button(look, AppIcon::ExternalLink, t("chat.media.open-file", "Open file"), false, ViewerAction::OpenFile));
        }
    }
    // A frame may be added unmarked, once it is the moment asked for.
    let adds = match frame {
        Some(frame) => (ready || marking) && !frame.loading,
        None => marking && !state.markup.marks.is_empty(),
    };
    if adds {
        row.push(rule(look));
        row.push(text_button(look, t("chat.media.add-to-message", "Add to message"), Tone::Primary, ViewerAction::AddToMessage));
    }
    row
}

/// A square of one mark colour; the chosen one is ringed.
fn color_swatch(
    color: MarkColor,
    chosen: bool,
    theme: &Theme,
    on_action: &Arc<dyn Fn(ViewerAction) + Send + Sync>,
) -> Box<dyn Element> {
    let dot = ConstrainedBox::new(warpui::elements::Empty::new().finish())
        .with_width(15.0)
        .with_height(15.0)
        .finish();
    let ring = if chosen {
        Border::all(2.0).with_border_color(theme.main_text())
    } else {
        Border::all(1.0).with_border_color(theme.outline())
    };
    let swatch = Container::new(dot)
        .with_padding_left(3.0)
        .with_padding_right(3.0)
        .with_padding_top(3.0)
        .with_padding_bottom(3.0)
        .with_background_color(color.color())
        .with_border(ring)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
        .finish();
    let on_action = on_action.clone();
    EventHandler::new(swatch)
        .on_left_mouse_down(move |_ctx, _app, _pos| {
            on_action(ViewerAction::MarkColor(color));
            DispatchEventResult::StopPropagation
        })
        .finish()
}

fn words(content: impl Into<String>, ui: FamilyId, size: f32, color: ColorU) -> Box<dyn Element> {
    Text::new(content.into(), ui, text_size(size))
        .with_color(color)
        .finish()
}

/// The viewer, filling the window; the caller applies its actions to its state.
pub fn render_image_viewer(
    items: &[(ImageSource, TileState)],
    current: usize,
    state: &ViewerState,
    viewport: (f32, f32),
    theme: &Theme,
    ui: FamilyId,
    on_action: &Arc<dyn Fn(ViewerAction) + Send + Sync>,
) -> Box<dyn Element> {
    render_image_viewer_with_frame(items, current, state, viewport, theme, ui, on_action, None, None)
}

/// The viewer with the pin-note field, drawn beside the pin being written.
#[allow(clippy::too_many_arguments)]
pub fn render_image_viewer_with_note(
    items: &[(ImageSource, TileState)],
    current: usize,
    state: &ViewerState,
    viewport: (f32, f32),
    theme: &Theme,
    ui: FamilyId,
    on_action: &Arc<dyn Fn(ViewerAction) + Send + Sync>,
    note_field: Option<&ViewHandle<InputEditor>>,
) -> Box<dyn Element> {
    render_image_viewer_with_frame(
        items,
        current,
        state,
        viewport,
        theme,
        ui,
        on_action,
        note_field,
        None,
    )
}

/// The viewer noting a video frame: the picture is a frame, and a time
/// bar sits under it. `frame` is `None` for an ordinary picture.
#[allow(clippy::too_many_arguments)]
pub fn render_image_viewer_with_frame(
    items: &[(ImageSource, TileState)],
    current: usize,
    state: &ViewerState,
    viewport: (f32, f32),
    _theme: &Theme,
    ui: FamilyId,
    on_action: &Arc<dyn Fn(ViewerAction) + Send + Sync>,
    note_field: Option<&ViewHandle<InputEditor>>,
    frame: Option<FrameView>,
) -> Box<dyn Element> {
    if items.is_empty() {
        return warpui::elements::Empty::new().finish();
    }
    let current = current.min(items.len() - 1);
    let (source, tile_state) = &items[current];
    let intrinsic = match tile_state {
        TileState::Ready { size } => Some(*size),
        TileState::Loading { size } => *size,
        _ => None,
    };
    let area = viewer_area(viewport);
    // Always the dark one: the picture stands on black, whatever the app's.
    let theme = &Theme::dark();
    let look = Look { theme, ui, mice: &state.mice, on_action };

    let picture: Box<dyn Element> = match tile_state {
        TileState::NeedsPermission => {
            let choice: Arc<dyn Fn(WebPermissionChoice) + Send + Sync> = {
                let on_action = on_action.clone();
                Arc::new(move |c| on_action(ViewerAction::WebChoice(c)))
            };
            Align::new(render_web_permission(source, theme, ui, &choice)).finish()
        }
        TileState::Failed { error } => Align::new(Flex::column()
            .with_main_axis_size(MainAxisSize::Min)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_alignment(MainAxisAlignment::Center)
            .with_spacing(10.0)
            .with_child(words(error.message(), ui, 13.5, theme.main_text()))
            .with_child(text_button(
                &look,
                crate::i18n::translate_static("chat.media.retry", "Retry"),
                Tone::Plain,
                ViewerAction::Retry,
            ))
            .finish())
            .finish(),
        TileState::Loading { .. } => {
            Align::new(words(crate::i18n::translate_static("chat.media.loading", "Loading image…"), ui, 13.5, theme.sub_text())).finish()
        }
        TileState::Ready { size } => {
            let display = display_size(state, *size, viewport);
            use warpui_core::image_cache::CacheOption;
            let img = warpui::elements::Image::new(source.asset_source(), CacheOption::Original)
                .contain()
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                .finish();
            let img = ConstrainedBox::new(img)
                .with_width(display.0)
                .with_height(display.1)
                .finish();
            let (margin_left, margin_top) = {
                let rect = picture_rect(state, *size, viewport);
                (rect.0, rect.1)
            };
            let base = Container::new(img)
                .with_margin_left(margin_left)
                .with_margin_top(margin_top)
                // What is left over: less than nothing for a picture larger
                // than the area, which must not be squeezed into it.
                .with_margin_right(area.0 - margin_left - display.0)
                .with_margin_bottom(area.1 - margin_top - display.1)
                .finish();
            let picture: Box<dyn Element> = if state.markup.active || !state.markup.is_empty() {
                let rect = picture_rect(state, *size, viewport);
                let canvas = MarkupCanvas::new(
                    display,
                    *size,
                    state.markup.marks.clone(),
                    state.markup.current().cloned(),
                );
                let mut stacked = Stack::new()
                    .with_child(base)
                    .with_positioned_child(
                        canvas.finish(),
                        OffsetPositioning::offset_from_parent(
                            vec2f(margin_left, margin_top),
                            ParentOffsetBounds::ParentBySize,
                            ParentAnchor::TopLeft,
                            ChildAnchor::TopLeft,
                        ),
                    );
                for (number, at, _, _) in state.markup.pins() {
                    let centre = screen_point(at, rect, *size);
                    let label = Container::new(words(
                        number.to_string(),
                        ui,
                        12.5,
                        ColorU {
                            r: 255,
                            g: 255,
                            b: 255,
                            a: 255,
                        },
                    ))
                    .with_padding_left(4.0)
                    .with_padding_right(4.0)
                    .finish();
                    stacked = stacked.with_positioned_child(
                        label,
                        OffsetPositioning::offset_from_parent(
                            // Roughly centred on the pin: digits are narrow.
                            vec2f(centre.0 - 8.0, centre.1 - 8.0),
                            ParentOffsetBounds::ParentBySize,
                            ParentAnchor::TopLeft,
                            ChildAnchor::TopLeft,
                        ),
                    );
                }
                if let (Some(field), Some(pin_index)) =
                    (note_field, state.markup.editing_pin)
                {
                    if let Some(super::markup::Mark::Pin { at, .. }) =
                        state.markup.marks.get(pin_index)
                    {
                        let centre = screen_point(*at, rect, *size);
                        let near = (
                            (centre.0 + 14.0).min((area.0 - 246.0).max(0.0)),
                            (centre.1 + 14.0).min((area.1 - 44.0).max(0.0)),
                        );
                        stacked = stacked.with_positioned_child(
                            ConstrainedBox::new(ChildView::new(field).finish())
                                .with_width(232.0)
                                .finish(),
                            OffsetPositioning::offset_from_parent(
                                vec2f(near.0, near.1),
                                ParentOffsetBounds::ParentBySize,
                                ParentAnchor::TopLeft,
                                ChildAnchor::TopLeft,
                            ),
                        );
                    }
                }
                stacked.finish()
            } else {
                base
            };
            // The whole area, not only as far as the picture reaches.
            Clipped::new(Align::new(picture).top_left().finish()).finish()
        }
    };

    let picture_box = ConstrainedBox::new(picture)
        .with_width(area.0)
        .with_height(area.1)
        .finish();

    // Picture gestures. The viewer fills the window, so pointer positions
    // are already viewing-area positions. A press off the picture closes;
    // a press on it starts a drag.
    let picture_rect: Option<(f32, f32, f32, f32)> = intrinsic.map(|size| {
        let display = display_size(state, size, viewport);
        let left = (area.0 - display.0) / 2.0 + state.offset.0;
        let top = (area.1 - display.1) / 2.0 + state.offset.1;
        (left, top, left + display.0, top + display.1)
    });
    fn inside(rect: Option<(f32, f32, f32, f32)>, x: f32, y: f32) -> bool {
        rect.is_some_and(|(l, t, r, b)| x >= l && x <= r && y >= t && y <= b)
    }
    let on_drag: Arc<dyn Fn(ViewerAction) + Send + Sync> = on_action.clone();
    let marking = state.markup.active;
    let picture_events = EventHandler::new(picture_box)
        .on_left_mouse_down_with_count({
            let on_action = on_action.clone();
            move |_ctx, _app, position, count| {
                if !marking
                    && count >= 2
                    && inside(picture_rect, position.x(), position.y())
                {
                    on_action(ViewerAction::ZoomToggleAt((position.x(), position.y())));
                    DispatchEventResult::StopPropagation
                } else {
                    DispatchEventResult::PropagateToParent
                }
            }
        })
        .on_left_mouse_down({
            let on_action = on_drag.clone();
            move |_ctx, _app, position| {
                if marking {
                    // Marking: on the picture a mark begins; off it, nothing
                    // (Escape or the button leaves markup).
                    if inside(picture_rect, position.x(), position.y()) {
                        on_action(ViewerAction::MarkDown((position.x(), position.y())));
                    }
                    return DispatchEventResult::StopPropagation;
                }
                if inside(picture_rect, position.x(), position.y()) {
                    on_action(ViewerAction::DragStart((position.x(), position.y())));
                } else {
                    on_action(ViewerAction::Close);
                }
                DispatchEventResult::StopPropagation
            }
        })
        .on_mouse_dragged({
            let on_action = on_action.clone();
            move |_ctx, _app, position| {
                if marking {
                    on_action(ViewerAction::MarkMove((position.x(), position.y())));
                } else {
                    on_action(ViewerAction::DragMove((position.x(), position.y())));
                }
                DispatchEventResult::StopPropagation
            }
        })
        .on_left_mouse_up({
            let on_action = on_action.clone();
            move |_ctx, _app, _position| {
                if marking {
                    on_action(ViewerAction::MarkUp);
                } else {
                    on_action(ViewerAction::DragEnd);
                }
                DispatchEventResult::StopPropagation
            }
        })
        .on_scroll_wheel({
            let on_action = on_action.clone();
            move |_ctx, _app, position, delta, precise, modifiers| match wheel_zoom_factor(
                delta.y(),
                precise,
                modifiers,
            ) {
                Some(factor) => {
                    on_action(ViewerAction::ZoomBy {
                        factor,
                        at: (position.x(), position.y()),
                    });
                    DispatchEventResult::StopPropagation
                }
                // Scrolling moves about in a picture larger than the window.
                None => {
                    on_action(ViewerAction::PanBy(wheel_pan((delta.x(), delta.y()), precise, modifiers)));
                    DispatchEventResult::StopPropagation
                }
            }
        })
        .finish();

    // The time bar, when noting a frame, sits under the picture inside
    // the viewing area (the picture is fitted with air around it).
    let picture_events: Box<dyn Element> = match &frame {
        Some(view) => {
            let bar_width = (area.0 - 28.0).max(1.0);
            let time_bar = ConstrainedBox::new(frame::render_time_bar(
                view,
                14.0,
                bar_width,
                theme,
                ui,
                on_action,
            ))
            .with_width(bar_width)
            .finish();
            Stack::new()
                .with_child(picture_events)
                .with_positioned_child(
                    time_bar,
                    OffsetPositioning::offset_from_parent(
                        vec2f(14.0, -10.0),
                        ParentOffsetBounds::ParentBySize,
                        ParentAnchor::BottomLeft,
                        ChildAnchor::BottomLeft,
                    ),
                )
                .finish()
        }
        None => picture_events,
    };

    let anchored = |x: f32, y: f32, parent: ParentAnchor, child: ChildAnchor| {
        OffsetPositioning::offset_from_parent(vec2f(x, y), ParentOffsetBounds::ParentBySize, parent, child)
    };
    let floor = ConstrainedBox::new(Align::new(picture_events).top_left().finish())
        .with_width(viewport.0.max(1.0))
        .with_height(viewport.1.max(1.0))
        .finish();
    // The buttons lie over the picture, so they hear the pointer first.
    let mut body = Stack::new()
        .with_event_dispatch_mode(EventDispatchMode::Waterfall)
        .with_child(floor)
        .with_positioned_child(
            under_picture(&look, items, current, state, frame.as_ref()),
            anchored(0.0, -14.0, ParentAnchor::BottomMiddle, ChildAnchor::BottomMiddle),
        );
    let middle = -BAR_HEIGHT / 2.0;
    if current > 0 {
        body = body.with_positioned_child(
            round_button(&look, AppIcon::ChevronLeft, ViewerAction::Previous),
            anchored(18.0, middle, ParentAnchor::MiddleLeft, ChildAnchor::MiddleLeft),
        );
    }
    if current + 1 < items.len() {
        body = body.with_positioned_child(
            round_button(&look, AppIcon::ChevronRight, ViewerAction::Next),
            anchored(-18.0, middle, ParentAnchor::MiddleRight, ChildAnchor::MiddleRight),
        );
    }
    body = body.with_positioned_child(
        round_button(&look, AppIcon::XClose, ViewerAction::Close),
        anchored(-18.0, 18.0, ParentAnchor::TopRight, ChildAnchor::TopRight),
    );

    // A press beside the picture closes, there or under it; keys always work.
    EventHandler::new(
        Container::new(Align::new(body.finish()).top_left().finish())
            .with_background_color(theme.scrim(224))
            .finish(),
    )
    .on_left_mouse_down({
        let on_action = on_action.clone();
        move |_ctx, _app, _pos| {
            if !marking {
                on_action(ViewerAction::Close);
            }
            DispatchEventResult::StopPropagation
        }
    })
    .on_keydown({
        let on_action = on_action.clone();
        let marking = state.markup.active;
        let noting = state.markup.editing_pin.is_some();
        let noting_frame = frame.is_some();
        move |_ctx, _app, keystroke| {
            // Escape leaves markup (or finishes a pin note) before it
            // may close the viewer. In a frame, the arrow keys step time
            // (Shift: one frame) instead of stepping pictures.
            let frame_step = (noting_frame
                && !noting
                && matches!(keystroke.key.as_str(), "left" | "right"))
                .then(|| {
                    ViewerAction::StepFrame(frame::step_delta_ms(
                        keystroke.shift,
                        keystroke.key == "right",
                    ))
                });
            let action = if keystroke.key == "escape" && marking {
                Some(ViewerAction::EscapeMarkup)
            } else if noting && matches!(keystroke.key.as_str(), "enter" | "numpadenter") {
                Some(ViewerAction::FinishPinNote)
            } else {
                let pan = (!noting).then(|| key_pan(&keystroke.key, area.1)).flatten();
                frame_step.or(pan).or_else(|| key_action(&keystroke.key))
            };
            match action {
                Some(action) => {
                    on_action(action);
                    DispatchEventResult::StopPropagation
                }
                // The field a pin's note is written in has its keys.
                None if noting || keystroke.cmd || keystroke.ctrl => {
                    DispatchEventResult::PropagateToParent
                }
                // Nothing typed reaches what is behind the picture.
                None => DispatchEventResult::StopPropagation,
            }
        }
    })
    .finish()
}
