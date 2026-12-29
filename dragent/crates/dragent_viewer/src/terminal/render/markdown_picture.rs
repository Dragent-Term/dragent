//! Copying a reply piece as a picture: a table drawn from its data, or a
//! diagram from its source. Nothing is drawn until the person asks: the click
//! hands the host a [`CopyImageRequest`] to carry out in the background.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use warpui::color::ColorU;
use warpui_core::EventContext;
use web_time::Instant;

use crate::terminal::render::markdown_bidi::first_strong_is_rtl;
use crate::terminal::render::markdown_state::copied_cell;
use crate::terminal::render::markdown_tables::cell_width_in_chars;
use crate::theme::Theme;

/// The app-wide action carrying a [`CopyImageRequest`], registered by the
/// host next to the text `COPY_ACTION`.
pub const COPY_IMAGE_ACTION: &str = "markdown:copy-image";

const COPIED_FOR: Duration = Duration::from_millis(1600);

/// What a copied diagram lies on, wherever it is pasted: dark and light.
const DIAGRAM_BACKGROUNDS: [ColorU; 2] =
    [ColorU { r: 30, g: 30, b: 30, a: 255 }, ColorU { r: 255, g: 255, b: 255, a: 255 }];

type Make = dyn Fn() -> Result<Vec<u8>, String> + Send + Sync;

/// A picture to be drawn and put on the clipboard.
#[derive(Clone)]
pub struct CopyImageRequest {
    make: Arc<Make>,
    copied: Rc<Cell<Option<Instant>>>,
}

impl CopyImageRequest {
    /// What draws the picture as a PNG. Slow: call it in the background.
    pub fn picture(&self) -> Arc<Make> {
        self.make.clone()
    }

    /// It could not be drawn, so the button must not say it was copied.
    pub fn failed(&self) {
        self.copied.set(None);
    }
}

/// A button that copies a picture, and the tick it shows afterwards.
#[derive(Clone)]
pub(crate) struct PictureCopy {
    make: Arc<Make>,
    copied: Rc<Cell<Option<Instant>>>,
}

thread_local! {
    static OPENS: Cell<bool> = const { Cell::new(false) };
}

/// While it lives, diagrams have a button that opens them by themselves: the
/// host carries out `TerminalAction::OpenDiagram`.
pub struct DiagramsOpen(bool);

pub fn diagrams_open() -> DiagramsOpen {
    DiagramsOpen(OPENS.with(|opens| opens.replace(true)))
}

impl Drop for DiagramsOpen {
    fn drop(&mut self) {
        OPENS.with(|opens| opens.set(self.0));
    }
}

pub(crate) fn can_open_diagrams() -> bool {
    OPENS.with(Cell::get)
}

/// A diagram as a PNG. Slow: call it in the background.
pub fn diagram_png(code: &str, dark: bool) -> Result<Vec<u8>, String> {
    let svg = crate::terminal::render::mermaid_render::svg(code, dark)?;
    svg_to_png(&svg, 2.0, Some(DIAGRAM_BACKGROUNDS[usize::from(!dark)]))
}

impl PictureCopy {
    fn new(key: &str, make: impl Fn() -> Result<Vec<u8>, String> + Send + Sync + 'static) -> Self {
        Self { make: Arc::new(make), copied: copied_cell(key) }
    }

    pub(crate) fn diagram(key: &str, code: &str, dark: bool) -> Self {
        let code = code.to_string();
        Self::new(key, move || diagram_png(&code, dark))
    }

    pub(crate) fn table(
        key: &str,
        rows: Vec<Vec<String>>,
        first_is_header: bool,
        theme: Theme,
    ) -> Self {
        Self::new(key, move || svg_to_png(&table_svg(&rows, first_is_header, theme), 1.0, None))
    }

    pub(crate) fn is_copied(&self) -> bool {
        self.copied.get().is_some_and(|at| at.elapsed() < COPIED_FOR)
    }

    pub(crate) fn copy(&self, event: &mut EventContext) {
        self.copied.set(Some(Instant::now()));
        event.notify_after(COPIED_FOR + Duration::from_millis(20));
        event.dispatch_action(
            COPY_IMAGE_ACTION,
            CopyImageRequest { make: self.make.clone(), copied: self.copied.clone() },
        );
        event.notify();
    }
}

fn font_db() -> Arc<resvg::usvg::fontdb::Database> {
    static DB: OnceLock<Arc<resvg::usvg::fontdb::Database>> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = resvg::usvg::fontdb::Database::new();
        db.load_system_fonts();
        Arc::new(db)
    })
    .clone()
}

/// Rasterize an SVG string to PNG bytes at `scale` times its size.
pub(crate) fn svg_to_png(svg: &str, scale: f32, behind: Option<ColorU>) -> Result<Vec<u8>, String> {
    let options = resvg::usvg::Options {
        fontdb: font_db(),
        ..Default::default()
    };
    let tree = resvg::usvg::Tree::from_data(svg.as_bytes(), &options)
        .map_err(|e| format!("picture: {e}"))?;
    let size = tree.size();
    let (w, h) = (size.width().max(1.0), size.height().max(1.0));
    // A huge one is made smaller, keeping its shape.
    let scale = scale.min(4000.0 / w).min(12000.0 / h);
    let target_w = ((w * scale) as u32).max(1);
    let target_h = ((h * scale) as u32).max(1);
    let scale_x = target_w as f32 / w;
    let scale_y = target_h as f32 / h;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(target_w, target_h)
        .ok_or_else(|| "picture: bad size".to_string())?;
    if let Some(color) = behind {
        pixmap.fill(resvg::tiny_skia::Color::from_rgba8(color.r, color.g, color.b, color.a));
    }
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale_x, scale_y),
        &mut pixmap.as_mut(),
    );
    let img = image::RgbaImage::from_vec(target_w, target_h, pixmap.take())
        .ok_or_else(|| "picture: bad pixels".to_string())?;
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|e| format!("picture: {e}"))?;
    Ok(png)
}

fn hex(color: ColorU) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
}

fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

/// `text` in lines of at most `width` average characters, broken at spaces
/// where there are any.
fn cell_lines(text: &str, width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let line = lines.last_mut().expect("never empty");
        if line.is_empty() {
            line.push_str(word);
        } else if cell_width_in_chars(line) + 1 + cell_width_in_chars(word) <= width {
            line.push(' ');
            line.push_str(word);
        } else {
            lines.push(word.to_string());
        }
        while lines.last().is_some_and(|line| cell_width_in_chars(line) > width) {
            let long = lines.pop().unwrap_or_default();
            let mut at = 0;
            for (index, c) in long.char_indices() {
                if index > 0 && cell_width_in_chars(&long[..index + c.len_utf8()]) > width {
                    break;
                }
                at = index + c.len_utf8();
            }
            let (first, rest) = long.split_at(at);
            lines.push(first.to_string());
            if rest.is_empty() {
                break;
            }
            lines.push(rest.to_string());
        }
    }
    lines
}

/// A table as an SVG picture at twice its logical size: header shading,
/// row rules, right-aligned right-to-left cells.
pub(crate) fn table_svg(rows: &[Vec<String>], first_is_header: bool, theme: Theme) -> String {
    const SCALE: f32 = 2.0;
    const FONT: f32 = 15.0;
    const LINE_H: f32 = 21.0;
    const PAD_X: f32 = 12.0;
    const PAD_Y: f32 = 8.0;
    const CHAR_W: f32 = 8.0;
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
    let mut widths: Vec<f32> = (0..cols)
        .map(|col| {
            let chars = rows
                .iter()
                .map(|row| {
                    row.get(col)
                        .map_or(0, |cell| cell_width_in_chars(&cell.replace('\n', " ")))
                })
                .max()
                .unwrap_or(0);
            ((chars.max(3) as f32) * CHAR_W + PAD_X * 2.0).clamp(72.0, 460.0)
        })
        .collect();
    let total: f32 = widths.iter().sum();
    if total > 1800.0 {
        let shrink = 1800.0 / total;
        for width in &mut widths {
            *width *= shrink;
        }
    }
    let width: f32 = widths.iter().sum();
    let cells: Vec<Vec<Vec<String>>> = rows
        .iter()
        .map(|row| {
            row.iter()
                .zip(&widths)
                .map(|(cell, width)| {
                    cell_lines(cell, (((width - PAD_X * 2.0) / CHAR_W) as usize).max(1))
                })
                .collect()
        })
        .collect();
    let heights: Vec<f32> = cells
        .iter()
        .map(|row| {
            row.iter().map(Vec::len).max().unwrap_or(1).max(1) as f32 * LINE_H + PAD_Y * 2.0
        })
        .collect();
    let height = heights.iter().sum::<f32>().max(1.0);
    let bg = hex(theme.content_background());
    let header_bg = hex(theme.surface_1());
    let ink = hex(theme.main_text());
    let sub = hex(theme.sub_text());
    let line = hex(theme.outline());

    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {width} {height}\">",
        (width * SCALE) as u32,
        (height * SCALE) as u32,
    );
    svg.push_str(&format!(
        "<rect x=\"0\" y=\"0\" width=\"{width}\" height=\"{height}\" fill=\"{bg}\"/>"
    ));
    let mut top = 0.0f32;
    for (row_index, (row, row_height)) in cells.iter().zip(&heights).enumerate() {
        let is_header = first_is_header && row_index == 0;
        if is_header {
            svg.push_str(&format!(
                "<rect x=\"0\" y=\"0\" width=\"{width}\" height=\"{row_height}\" fill=\"{header_bg}\"/>"
            ));
        }
        if row_index > 0 {
            svg.push_str(&format!(
                "<line x1=\"0\" y1=\"{top}\" x2=\"{width}\" y2=\"{top}\" stroke=\"{line}\" stroke-width=\"1\"/>"
            ));
        }
        let (color, weight) = if is_header { (&ink, "700") } else { (&sub, "400") };
        let mut left = 0.0f32;
        for (lines, col_width) in row.iter().zip(&widths) {
            let (anchor, x) = if lines.first().is_some_and(|text| first_strong_is_rtl(text)) {
                ("end", left + col_width - PAD_X)
            } else {
                ("start", left + PAD_X)
            };
            for (index, text) in lines.iter().enumerate() {
                let y = top + PAD_Y + LINE_H * (index as f32 + 0.5);
                svg.push_str(&format!(
                    "<text x=\"{x}\" y=\"{y}\" font-family=\"sans-serif\" font-size=\"{FONT}\" font-weight=\"{weight}\" fill=\"{color}\" text-anchor=\"{anchor}\" dominant-baseline=\"middle\">{}</text>",
                    xml_escape(text)
                ));
            }
            left += col_width;
        }
        top += row_height;
    }
    svg.push_str(&format!(
        "<rect x=\"0.5\" y=\"0.5\" width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"{line}\" stroke-width=\"1\"/>",
        width - 1.0,
        height - 1.0
    ));
    svg.push_str("</svg>");
    svg
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(data: &[&[&str]]) -> Vec<Vec<String>> {
        data.iter()
            .map(|row| row.iter().map(|cell| cell.to_string()).collect())
            .collect()
    }

    #[test]
    fn table_svg_escapes_text_and_shades_the_header() {
        let svg = table_svg(
            &rows(&[&["Name", "a < b & c"], &["build", "yes"]]),
            true,
            Theme::dark(),
        );
        assert!(svg.contains("a &lt; b &amp; c"), "{svg}");
        assert!(svg.contains("font-weight=\"700\""), "{svg}");
        assert!(svg.starts_with("<svg"), "{svg}");
        assert!(svg.ends_with("</svg>"), "{svg}");
    }

    #[test]
    fn table_svg_right_aligns_rtl_cells() {
        let svg = table_svg(&rows(&[&["שלום", "plain"]]), false, Theme::light());
        assert!(svg.contains("text-anchor=\"end\""), "{svg}");
        assert!(svg.contains("text-anchor=\"start\""), "{svg}");
    }

    #[test]
    fn table_svg_caps_very_wide_tables() {
        let wide = vec![vec!["x".repeat(200); 12]];
        let svg = table_svg(&wide, false, Theme::dark());
        let width_at = svg.find("width=\"").map(|at| &svg[at + 7..]);
        let width: f32 = width_at
            .and_then(|rest| rest.split('"').next())
            .and_then(|n| n.parse().ok())
            .unwrap_or(0.0);
        assert!(width > 0.0 && width <= 3610.0, "width {width}: {svg}");
    }

    #[test]
    fn svg_rasterizes_to_png_bytes() {
        let png = svg_to_png(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"10\"><rect width=\"20\" height=\"10\" fill=\"#ff0000\"/></svg>",
            2.0,
            None,
        )
        .expect("rasterizes");
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    }

    #[test]
    fn long_cells_are_broken_into_lines() {
        let lines = cell_lines("one two three four five six", 12);
        assert!(lines.len() > 1, "{lines:?}");
        assert_eq!(lines.join(" "), "one two three four five six");
        let long = "y".repeat(50);
        let lines = cell_lines(&long, 10);
        assert!(lines.iter().all(|line| cell_width_in_chars(line) <= 10), "{lines:?}");
        assert_eq!(lines.concat(), long);
        assert_eq!(cell_lines("", 10), vec![String::new()]);
        assert_eq!(cell_lines("字字", 1).concat(), "字字");
    }
}
