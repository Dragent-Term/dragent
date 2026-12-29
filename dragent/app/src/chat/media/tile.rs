//! One image in a reply: a tile that holds its place while it loads, a row
//! of tiles under a step, and the box that asks before a web image loads.

use std::sync::Arc;

use warpui::elements::{
    Align, ConstrainedBox, Container, CrossAxisAlignment, Element, Flex, MainAxisAlignment,
    ParentElement, Text,
};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::Vector2F;
use warpui_core::elements::DispatchEventResult;
use warpui_core::elements::EventHandler;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::source::{ImageSource, MediaError};
use crate::icons::{render_icon, AppIcon};
use crate::theme::{text_size, Theme};

/// A click or a button press, handed back to the caller who owns the state.
pub type Callback = Arc<dyn Fn() + Send + Sync>;

/// What the caller knows about one tile's picture so far.
#[derive(Clone, Debug, PartialEq)]
pub enum TileState {
    /// Not loaded yet; `size` is the real picture size once the header is read.
    Loading { size: Option<(u32, u32)> },
    /// Loaded; `size` is the picture's real size in pixels.
    Ready { size: (u32, u32) },
    /// Missing, refused, or broken — says which, with a Retry button.
    Failed { error: MediaError },
    /// A web image nobody has agreed to load yet (draw the permission box).
    NeedsPermission,
}

/// The choice made in the web permission box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebPermissionChoice {
    /// Load this one image.
    Once,
    /// Load this one and remember the site (the caller saves the choice).
    Always,
}

/// Height a single reply image may reach, however tall it is.
pub const TILE_MAX_HEIGHT: f32 = 520.0;
/// Height screenshots in a row may reach.
pub const ROW_MAX_HEIGHT: f32 = 240.0;
/// Box used before any size is known, so text below never jumps up.
pub const PLACEHOLDER_WIDTH: f32 = 440.0;
pub const PLACEHOLDER_HEIGHT: f32 = 200.0;

const RADIUS: f32 = 10.0;

/// Picture size fitted inside a box, keeping its proportions.
pub fn fit_size(intrinsic: (u32, u32), max_width: f32, max_height: f32) -> (f32, f32) {
    let (w, h) = (intrinsic.0.max(1) as f32, intrinsic.1.max(1) as f32);
    let max_width = max_width.max(1.0);
    let max_height = max_height.max(1.0);
    let scale = (max_width / w).min(max_height / h).min(1.0);
    ((w * scale).max(1.0), (h * scale).max(1.0))
}

/// The tile box for a known or unknown size: real proportions as soon as the
/// header is read, a quiet placeholder before, capped in both directions.
pub fn tile_box_size(size: Option<(u32, u32)>, max_width: f32, max_height: f32) -> (f32, f32) {
    match size {
        Some(size) => fit_size(size, max_width, max_height),
        None => (
            PLACEHOLDER_WIDTH.min(max_width.max(1.0)),
            PLACEHOLDER_HEIGHT.min(max_height.max(1.0)),
        ),
    }
}

/// Gap between tiles sharing a row.
pub const ROW_SPACING: f32 = 8.0;

/// Boxes for one row of tiles sharing `max_width` at one height: two to
/// four pictures line up at the same height, widths following each
/// picture's shape (never wider than its own pixels, so a small picture
/// is not blown up). One picture alone keeps its own fitted size.
pub fn shared_row_boxes(
    sizes: &[Option<(u32, u32)>],
    max_width: f32,
    max_height: f32,
) -> Vec<(f32, f32)> {
    if sizes.len() == 1 {
        return vec![tile_box_size(sizes[0], max_width, max_height)];
    }
    let aspects: Vec<f32> = sizes
        .iter()
        .map(|size| match size {
            Some((w, h)) => (*w).max(1) as f32 / (*h).max(1) as f32,
            None => PLACEHOLDER_WIDTH / PLACEHOLDER_HEIGHT,
        })
        .collect();
    let total: f32 = aspects.iter().sum();
    let available = (max_width - ROW_SPACING * (sizes.len() - 1) as f32).max(80.0);
    let height = (available / total.max(0.01)).min(max_height.max(1.0));
    sizes
        .iter()
        .zip(&aspects)
        .map(|(size, aspect)| {
            let width = height * aspect;
            match size {
                Some((natural, _)) => {
                    let width = width.min((*natural).max(1) as f32);
                    (width, width / aspect)
                }
                None => (width, height),
            }
        })
        .collect()
}

fn words(
    content: impl Into<String>,
    ui: FamilyId,
    size: f32,
    color: warpui::color::ColorU,
) -> Box<dyn Element> {
    Text::new(content.into(), ui, text_size(size))
        .with_color(color)
        .finish()
}

/// A small bordered button; `primary` gets the accent fill.
pub fn media_button(
    label: &str,
    primary: bool,
    theme: &Theme,
    ui: FamilyId,
    on_click: Callback,
) -> Box<dyn Element> {
    let inner = Container::new(words(
        label.to_string(),
        ui,
        12.5,
        if primary {
            theme.background
        } else {
            theme.main_text()
        },
    ))
    .with_padding_left(10.0)
    .with_padding_right(10.0)
    .with_padding_top(4.0)
    .with_padding_bottom(4.0)
    .with_background_color(if primary {
        theme.accent
    } else {
        theme.surface_2()
    })
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
    .then_border(primary, theme)
    .finish();
    EventHandler::new(inner)
        .on_left_mouse_down(move |_ctx, _app, _pos| {
            on_click();
            DispatchEventResult::StopPropagation
        })
        .finish()
}

trait ButtonBorder {
    fn then_border(self, primary: bool, theme: &Theme) -> Self;
}

impl ButtonBorder for Container {
    fn then_border(self, primary: bool, theme: &Theme) -> Self {
        if primary {
            self
        } else {
            self.with_border(Border::all(1.0).with_border_color(theme.outline()))
        }
    }
}

fn framed(body: Box<dyn Element>, width: f32, height: f32, theme: &Theme) -> Box<dyn Element> {
    Container::new(
        ConstrainedBox::new(body)
            .with_width(width)
            .with_height(height)
            .finish(),
    )
    .with_background_color(theme.surface_1())
    .with_border(Border::all(1.0).with_border_color(theme.outline()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(RADIUS)))
    .finish()
}

fn image_element(source: &ImageSource) -> Box<dyn Element> {
    use warpui_core::image_cache::CacheOption;
    warpui::elements::Image::new(source.asset_source(), CacheOption::Original)
        .contain()
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(RADIUS)))
        .finish()
}

fn centered_text(content: String, ui: FamilyId, theme: &Theme) -> Box<dyn Element> {
    Align::new(words(content, ui, 12.5, theme.sub_text())).finish()
}

/// One image in a reply; `on_open` fires on click (viewer), `on_retry` on Retry.
pub fn render_image_tile(
    source: &ImageSource,
    state: &TileState,
    max_width: f32,
    max_height: f32,
    theme: &Theme,
    ui: FamilyId,
    on_open: Option<Callback>,
    on_retry: Option<Callback>,
) -> Box<dyn Element> {
    let max_height = if max_height > 0.0 {
        max_height
    } else {
        TILE_MAX_HEIGHT
    };
    let known_size = match state {
        TileState::Loading { size } => *size,
        TileState::Ready { size } => Some(*size),
        _ => None,
    };
    let (width, height) = tile_box_size(known_size, max_width, max_height);
    tile_with_box(source, state, width, height, theme, ui, on_open, on_retry)
}

/// One image in a tile of an exact box (a row sharing a height).
#[allow(clippy::too_many_arguments)]
fn tile_with_box(
    source: &ImageSource,
    state: &TileState,
    width: f32,
    height: f32,
    theme: &Theme,
    ui: FamilyId,
    on_open: Option<Callback>,
    on_retry: Option<Callback>,
) -> Box<dyn Element> {

    // A web image nobody agreed to load yet shows the permission box instead.
    if matches!(state, TileState::NeedsPermission) {
        return framed(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_main_axis_alignment(MainAxisAlignment::Center)
                .with_spacing(6.0)
                .with_child(words(crate::i18n::translate_static("chat.media.web-not-loaded", "Web image not loaded"), ui, 12.5, theme.sub_text()))
                .finish(),
            width,
            height,
            theme,
        );
    }

    if let TileState::Failed { error } = state {
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_alignment(MainAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(render_icon(AppIcon::File, theme.disabled_text(), 20.0))
            .with_child(centered_text(error.message(), ui, theme));
        if let Some(retry) = on_retry {
            column = column.with_child(media_button(crate::i18n::translate_static("chat.media.retry", "Retry"), false, theme, ui, retry));
        }
        return framed(Align::new(column.finish()).finish(), width, height, theme);
    }

    let body: Box<dyn Element> = match state {
        TileState::Loading { size: None } => centered_text(crate::i18n::translate_static("chat.media.loading", "Loading image…").into(), ui, theme),
        TileState::Loading { size: Some(_) } => {
            // Exact box already reserves the picture's proportions.
            centered_text(crate::i18n::translate_static("chat.media.loading", "Loading image…").into(), ui, theme)
        }
        TileState::Ready { .. } => image_element(source),
        TileState::Failed { .. } | TileState::NeedsPermission => unreachable!(),
    };
    let tile = framed(body, width, height, theme);
    match (state, on_open) {
        (TileState::Ready { .. }, Some(open)) => EventHandler::new(tile)
            .on_left_mouse_down(move |_ctx, _app, _pos| {
                open();
                DispatchEventResult::StopPropagation
            })
            .finish(),
        _ => tile,
    }
}

/// Several screenshots side by side under a step; callbacks get the tile index.
pub fn render_image_row(
    items: &[(ImageSource, TileState)],
    max_width: f32,
    theme: &Theme,
    ui: FamilyId,
    on_open: &Arc<dyn Fn(usize) + Send + Sync>,
    on_retry: &Arc<dyn Fn(usize) + Send + Sync>,
    // A right click, and where in the window it was.
    on_menu: &Arc<dyn Fn(usize, Vector2F) + Send + Sync>,
) -> Box<dyn Element> {
    if items.is_empty() {
        return warpui::elements::Empty::new().finish();
    }
    let sizes: Vec<Option<(u32, u32)>> = items
        .iter()
        .map(|(_, state)| match state {
            TileState::Ready { size } => Some(*size),
            TileState::Loading { size } => *size,
            _ => None,
        })
        .collect();
    let boxes = shared_row_boxes(&sizes, max_width, ROW_MAX_HEIGHT);
    let mut row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(ROW_SPACING);
    for (index, ((source, state), (width, height))) in
        items.iter().zip(&boxes).enumerate()
    {
        let open: Callback = {
            let on_open = on_open.clone();
            Arc::new(move || on_open(index))
        };
        let retry: Callback = {
            let on_retry = on_retry.clone();
            Arc::new(move || on_retry(index))
        };
        let tile = tile_with_box(
            source,
            state,
            *width,
            *height,
            theme,
            ui,
            Some(open),
            Some(retry),
        );
        let on_menu = on_menu.clone();
        let tile = EventHandler::new(tile).on_right_mouse_down(move |_, _, at| {
            on_menu(index, at);
            DispatchEventResult::StopPropagation
        });
        row = row.with_child(tile.finish());
    }
    row.finish()
}

/// Ask before loading a web image; the choice goes back to the caller to save.
pub fn render_web_permission(
    source: &ImageSource,
    theme: &Theme,
    ui: FamilyId,
    on_choice: &Arc<dyn Fn(WebPermissionChoice) + Send + Sync>,
) -> Box<dyn Element> {
    let site = source.web_site().unwrap_or_else(|| crate::i18n::translate("chat.media.this-site", "this site"));
    let once: Callback = {
        let on_choice = on_choice.clone();
        Arc::new(move || on_choice(WebPermissionChoice::Once))
    };
    let always: Callback = {
        let on_choice = on_choice.clone();
        Arc::new(move || on_choice(WebPermissionChoice::Always))
    };
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(8.0)
        .with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(render_icon(AppIcon::Globe, theme.sub_text(), 16.0))
                .with_child(words(
                    crate::i18n::translate_fmt("chat.media.show-from-site", "Show image from {site}?", &[("site", site.as_str())]),
                    ui,
                    13.5,
                    theme.main_text(),
                ))
                .finish(),
        )
        .with_child(words(
            crate::i18n::translate("chat.media.loading-sends", "Loading it sends a request to that site."),
            ui,
            12.5,
            theme.sub_text(),
        ))
        .with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(media_button(crate::i18n::translate_static("chat.media.show-image", "Show image"), true, theme, ui, once))
                .with_child(media_button(
                    crate::i18n::translate_static("chat.media.always-show", "Always show from this site"),
                    false,
                    theme,
                    ui,
                    always,
                ))
                .finish(),
        );
    column = column.with_child(words(
        format!("{} · {}", source.display_name(), site),
        ui,
        11.5,
        theme.disabled_text(),
    ));
    Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(column.finish())
            .finish(),
    )
    .with_padding_left(14.0)
    .with_padding_right(14.0)
    .with_padding_top(12.0)
    .with_padding_bottom(12.0)
    .with_background_color(theme.surface_1())
    .with_border(Border::all(1.0).with_border_color(theme.outline()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(RADIUS)))
    .finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fitting_keeps_proportions_and_caps_both_ways() {
        // Wide picture in a narrow reply: width caps, height follows.
        assert_eq!(fit_size((1600, 800), 400.0, 520.0), (400.0, 200.0));
        // Tall picture: height caps first.
        assert_eq!(fit_size((200, 2000), 400.0, 520.0), (52.0, 520.0));
        // Small picture is never blown up.
        assert_eq!(fit_size((120, 90), 400.0, 520.0), (120.0, 90.0));
        // Degenerate sizes stay positive so layout never sees zero.
        let (w, h) = fit_size((0, 0), 0.0, 0.0);
        assert!(w >= 1.0 && h >= 1.0);
    }

    #[test]
    fn placeholder_holds_place_before_size_known() {
        let (w, h) = tile_box_size(None, 700.0, 520.0);
        assert_eq!((w, h), (PLACEHOLDER_WIDTH, PLACEHOLDER_HEIGHT));
        // Once known, the real proportions take over without later jumps.
        let (w, h) = tile_box_size(Some((800, 400)), 700.0, 520.0);
        assert_eq!((w, h), (700.0, 350.0));
        // Placeholder never exceeds the reply either.
        let (w, _) = tile_box_size(None, 200.0, 520.0);
        assert_eq!(w, 200.0);
    }

    #[test]
    fn two_to_four_pictures_share_a_row_at_equal_height() {
        // Two: heights equal, widths follow each picture's shape.
        let boxes = shared_row_boxes(&[Some((1600, 1200)), Some((800, 1200))], 640.0, 240.0);
        assert_eq!(boxes.len(), 2);
        assert!((boxes[0].1 - boxes[1].1).abs() < 0.01, "{boxes:?}");
        assert!(boxes[0].1 <= 240.0);
        assert!(boxes[0].0 + boxes[1].0 + ROW_SPACING <= 640.0);

        // Four wide pictures in a narrow reply: the row fits by height.
        let four = [Some((1600, 900)); 4];
        let boxes = shared_row_boxes(&four, 640.0, 240.0);
        assert_eq!(boxes.len(), 4);
        for (w, h) in &boxes {
            assert!((w / h - 16.0 / 9.0).abs() < 0.01);
            assert_eq!(*h, boxes[0].1);
        }
        let total: f32 = boxes.iter().map(|(w, _)| w).sum::<f32>() + ROW_SPACING * 3.0;
        assert!(total <= 640.0, "row too wide: {total}");

        // A small picture is not blown up to the row height.
        let boxes = shared_row_boxes(&[Some((1600, 1200)), Some((60, 60))], 640.0, 240.0);
        assert_eq!(boxes[1], (60.0, 60.0));

        // Unknown sizes share the placeholder's shape at one height.
        let boxes = shared_row_boxes(&[None, None], 640.0, 240.0);
        assert!((boxes[0].1 - boxes[1].1).abs() < 0.01);
    }

    #[test]
    fn one_picture_alone_keeps_its_size() {
        // Fitted as a single tile: not shrunk to a share, not blown up.
        let boxes = shared_row_boxes(&[Some((1600, 800))], 640.0, 240.0);
        assert!((boxes[0].0 - 480.0).abs() < 0.01, "{boxes:?}");
        assert!((boxes[0].1 - 240.0).abs() < 0.01, "{boxes:?}");
        let boxes = shared_row_boxes(&[Some((300, 150))], 640.0, 240.0);
        assert_eq!(boxes[0], (300.0, 150.0));
    }
}
