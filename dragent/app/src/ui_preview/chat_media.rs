//! Preview scenes for chat images: tiles, a screenshot row, the web
//! permission box, and the viewer. All pictures here are made up in memory.

use std::sync::Arc;

use warpui::elements::{Container, CrossAxisAlignment, Element, Flex, ParentElement, Text};
use warpui::fonts::FamilyId;

use crate::chat::media::{
    render_image_row, render_image_tile, render_image_viewer, render_web_permission, ImageSource,
    MediaError, TileState, ViewerAction, ViewerState,
};
use crate::theme::{text_size, Theme};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ChatMediaScene {
    Tiles,
    Row,
    Permission,
    Viewer,
    ViewerMarking,
    /// Zoomed in with a mark across it, scrolled to its top left corner.
    ViewerZoomed,
}

fn noop() -> Arc<dyn Fn() + Send + Sync> {
    Arc::new(|| {})
}

/// A made-up picture: a soft gradient with a band and a sun, like a screenshot
/// of a window with a chart in it.
pub(super) fn sample_png(width: u32, height: u32, hue_shift: u8) -> Vec<u8> {
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<std::collections::HashMap<(u32, u32, u8), Vec<u8>>>> =
        OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
    if let Some(hit) = cache.lock().unwrap().get(&(width, height, hue_shift)) {
        return hit.clone();
    }
    let made = sample_png_uncached(width, height, hue_shift);
    cache
        .lock()
        .unwrap()
        .insert((width, height, hue_shift), made.clone());
    made
}

fn sample_png_uncached(width: u32, height: u32, hue_shift: u8) -> Vec<u8> {
    let mut img = image::RgbaImage::new(width.max(1), height.max(1));
    for y in 0..height {
        for x in 0..width {
            let fx = x as f32 / width.max(1) as f32;
            let fy = y as f32 / height.max(1) as f32;
            let (mut r, mut g, mut b) = (
                (70.0 + 120.0 * fx) as u8,
                (90.0 + 100.0 * fy) as u8,
                (150.0 + 60.0 * (fx * fy)) as u8,
            );
            if y < height / 6 {
                // Title bar.
                r = r.saturating_sub(50);
                g = g.saturating_sub(50);
                b = b.saturating_sub(50);
            }
            let cx = (x as i32 - (width / 3) as i32).abs();
            let cy = (y as i32 - (height / 2) as i32).abs();
            if cx * cx + cy * cy < (width / 9 * (width / 9)) as i32 {
                r = 245;
                g = 200;
                b = 90;
            }
            if (fx * 6.0).fract() < 0.12 && fy > 0.55 {
                // Chart bars.
                r = 240;
                g = 120;
                b = 110;
            }
            img.put_pixel(
                x,
                y,
                image::Rgba([
                    r.saturating_add(hue_shift),
                    g,
                    b.saturating_sub(hue_shift),
                    255,
                ]),
            );
        }
    }
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .expect("sample png encodes");
    out
}

fn label(text: &str, theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
    Text::new(text.to_string(), ui, text_size(12.5))
        .with_color(theme.sub_text())
        .finish()
}

pub fn preview(scene: ChatMediaScene, theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
    match scene {
        ChatMediaScene::Tiles => tiles(theme, ui),
        ChatMediaScene::Row => row(theme, ui),
        ChatMediaScene::Permission => permission(theme, ui),
        ChatMediaScene::Viewer => viewer(theme, ui, false, false),
        ChatMediaScene::ViewerMarking => viewer(theme, ui, true, false),
        ChatMediaScene::ViewerZoomed => viewer(theme, ui, true, true),
    }
}

fn page(body: Box<dyn Element>, theme: &Theme) -> Box<dyn Element> {
    Container::new(body)
        .with_padding_left(48.0)
        .with_padding_right(48.0)
        .with_padding_top(40.0)
        .with_background_color(theme.background)
        .finish()
}

fn tiles(theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
    let big = ImageSource::bytes_named(sample_png(800, 470, 0), "chart.png");
    let loading_sized = ImageSource::bytes_named(sample_png(560, 350, 30), "half-loaded.png");
    let missing = ImageSource::local("/screenshots/gone.png");
    let broken = ImageSource::bytes_named(b"not a picture".to_vec(), "notes.txt");
    let w = 530.0;
    let tile =
        |caption: &str, source: &ImageSource, state: TileState, retry: bool| -> Box<dyn Element> {
            let mut column = Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Start)
                .with_spacing(8.0)
                .with_child(label(caption, theme, ui))
                .with_child(render_image_tile(
                    source,
                    &state,
                    w,
                    340.0,
                    theme,
                    ui,
                    Some(noop()),
                    retry.then(noop),
                ));
            column.finish()
        };
    let left = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(14.0)
        .with_child(tile(
            "Shown",
            &big,
            TileState::Ready { size: (800, 470) },
            false,
        ))
        .with_child(tile(
            "Loading, size not known yet",
            &big,
            TileState::Loading { size: None },
            false,
        ))
        .finish();
    let right = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(14.0)
        .with_child(tile(
            "Loading, header read (holds its shape)",
            &loading_sized,
            TileState::Loading {
                size: Some((560, 350)),
            },
            false,
        ))
        .with_child(tile(
            "Missing file",
            &missing,
            TileState::Failed {
                error: MediaError::Missing(missing.resolved_path().unwrap()),
            },
            true,
        ))
        .with_child(tile(
            "Not an image",
            &broken,
            TileState::Failed {
                error: MediaError::NotImage("the content is not a known image type".into()),
            },
            true,
        ))
        .finish();
    let columns = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(28.0)
        .with_child(left)
        .with_child(right)
        .finish();
    page(columns, theme)
}

fn row(theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
    let items = vec![
        (
            ImageSource::bytes_named(sample_png(480, 320, 0), "step-1.png"),
            TileState::Ready { size: (480, 320) },
        ),
        (
            ImageSource::bytes_named(sample_png(350, 450, 25), "step-2.png"),
            TileState::Ready { size: (350, 450) },
        ),
        (
            ImageSource::local("/shots/step-3.png"),
            TileState::Loading { size: None },
        ),
    ];
    let on_open: Arc<dyn Fn(usize) + Send + Sync> = Arc::new(|_| {});
    let on_retry: Arc<dyn Fn(usize) + Send + Sync> = Arc::new(|_| {});
    let on_menu: Arc<dyn Fn(usize, warpui::geometry::vector::Vector2F) + Send + Sync> = Arc::new(|_, _| {});
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(10.0)
        .with_child(label("Screenshots under a step", theme, ui))
        .with_child(render_image_row(
            &items, 1020.0, theme, ui, &on_open, &on_retry, &on_menu,
        ));
    column = column.with_child(label(
        "The third shot is still loading and keeps its place.",
        theme,
        ui,
    ));
    page(column.finish(), theme)
}

fn permission(theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
    let source = ImageSource::web("https://cdn.example.com/photos/team-lunch.jpg");
    let on_choice: Arc<dyn Fn(crate::chat::media::WebPermissionChoice) + Send + Sync> =
        Arc::new(|_| {});
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(12.0)
        .with_child(label("An image from the web asks first", theme, ui))
        .with_child(render_web_permission(&source, theme, ui, &on_choice));
    column = column.with_child(label(
        "Nothing is fetched until one of these is pressed.",
        theme,
        ui,
    ));
    page(column.finish(), theme)
}

fn viewer(theme: &Theme, ui: FamilyId, marking: bool, zoomed: bool) -> Box<dyn Element> {
    let items = vec![
        (
            ImageSource::bytes_named(sample_png(900, 580, 0), "first.png"),
            TileState::Ready { size: (900, 580) },
        ),
        (
            ImageSource::bytes_named(sample_png(640, 640, 40), "second.png"),
            TileState::Ready { size: (640, 640) },
        ),
        (
            ImageSource::bytes_named(sample_png(1024, 576, 70), "third.png"),
            TileState::Ready { size: (1024, 576) },
        ),
    ];
    let mut state = ViewerState::default();
    if marking {
        state.markup.toggle();
        state.markup.down((120.0, 140.0));
        state.markup.moved((420.0, 300.0));
        state.markup.up();
    }
    if zoomed {
        state.markup.set_tool(crate::chat::media::MarkTool::Arrow);
        state.markup.down((260.0, 220.0));
        state.markup.moved((60.0, 40.0));
        state.markup.up();
    }
    if zoomed {
        for action in [ViewerAction::ZoomBy { factor: 2.5, at: (0.0, 0.0) }, ViewerAction::PanBy((1.0e6, 1.0e6))] {
            state.apply(&action, Some((640, 640)), (1180.0, 900.0));
        }
    }
    let on_action: Arc<dyn Fn(ViewerAction) + Send + Sync> = Arc::new(|_| {});
    render_image_viewer(&items, 1, &state, (1180.0, 900.0), theme, ui, &on_action)
}
