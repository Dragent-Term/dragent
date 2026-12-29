//! Drawing a page out of sight: for the picture a page has in the
//! conversation, and for the agent's `page_preview` tool, which gets the
//! picture, the page's height and any script errors, so it can fix the page
//! before showing it.
//!
//! [`PreviewJob`] keeps what the page said; [`draw`] runs it in a private view
//! parked outside the window, a step at a time as the page answers, and never
//! waits on the interface thread. Other platforms than macOS have no picture
//! of a web view, so they answer with a plain error.

use std::rc::Rc;
use std::time::Duration;

use async_channel::Sender;
use warpui::geometry::vector::vec2f;
use warpui::r#async::Timer;
use warpui::{View, ViewContext};

use super::document;
use super::message::{script_error, HeightLimit};
use super::web::{PageWeb, Shot};
use crate::theme::Theme;

/// The height a page starts with, for one that fills whatever it is given.
pub const FIRST_HEIGHT: f32 = 640.0;
/// How long a page may still change after it first told its height.
const SETTLE: Duration = Duration::from_millis(250);
/// How long it gets to draw itself at its own height.
const REDRAW: Duration = Duration::from_millis(150);
/// The most a preview may take.
pub const LIMIT: Duration = Duration::from_secs(10);
/// The most script errors kept.
const MAX_ERRORS: usize = 20;

/// What the tool gets back.
#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    /// The page at the asked width.
    pub shot: Shot,
    /// The page's height in points.
    pub height: f32,
    /// What its scripts complained about, in order.
    pub script_errors: Vec<String>,
}

/// One preview in progress.
pub struct PreviewJob {
    document: String,
    width: f32,
    height: Option<f32>,
    limit: HeightLimit,
    errors: Vec<String>,
    picture: Option<Shot>,
}

impl PreviewJob {
    pub fn new(html: &str, width: f32, theme: &Theme) -> Self {
        Self {
            document: document::wrap_for_preview(html, theme),
            ..Self::blank(width.max(1.0))
        }
    }

    fn blank(width: f32) -> Self {
        Self {
            document: String::new(),
            width,
            height: None,
            limit: HeightLimit::new(),
            errors: Vec::new(),
            picture: None,
        }
    }

    /// The page to load.
    pub fn document(&self) -> &str {
        &self.document
    }

    pub fn width(&self) -> f32 {
        self.width
    }

    pub fn height(&self) -> Option<f32> {
        self.height
    }

    pub fn script_errors(&self) -> &[String] {
        &self.errors
    }

    /// Read one message from the page.
    pub fn receive(&mut self, text: &str, now_ms: u64) {
        if let Some(error) = script_error(text) {
            if self.errors.len() < MAX_ERRORS && !self.errors.contains(&error) {
                self.errors.push(error);
            }
            return;
        }
        let Some(message) = super::message::parse(text) else {
            return;
        };
        if let super::message::PageMessage::Height(height) = message {
            self.height = Some(self.limit.observe(height, now_ms, false));
        }
    }

    /// Keep the captured picture.
    pub fn set_picture(&mut self, shot: Shot) {
        self.picture = Some(shot);
    }

    /// The answer, or why there is none.
    pub fn finish(self) -> Result<Preview, String> {
        let height = self.height.ok_or_else(|| {
            crate::i18n::translate(
                "chat.page.preview-no-height",
                "The page did not report its height in time.",
            )
        })?;
        let shot = self.picture.ok_or_else(|| {
            crate::i18n::translate(
                "chat.page.preview-no-picture",
                "The page could not be pictured.",
            )
        })?;
        Ok(Preview { shot, height, script_errors: self.errors })
    }
}

/// A PNG of `shot`, `width` wide: what a sharp screen adds helps nobody who
/// only reads it.
#[cfg(not(target_family = "wasm"))]
pub fn png(shot: Shot, width: u32) -> Option<Vec<u8>> {
    let image = image::RgbaImage::from_raw(shot.width, shot.height, shot.pixels)?;
    let image = if image.width() > width {
        let height = (image.height() * width).div_ceil(image.width()).max(1);
        image::imageops::thumbnail(&image, width.max(1), height)
    } else {
        image
    };
    let mut png = std::io::Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

/// What happens to a page being drawn.
enum Step {
    Said(String),
    /// It had time to settle: give it its own height.
    Size,
    Shoot,
    Shot(Option<Shot>),
    Broken(String),
    TimeUp,
}

fn later<V: View>(ctx: &mut ViewContext<V>, wait: Duration, steps: &Sender<Step>, step: Step) {
    let steps = steps.clone();
    ctx.spawn(Timer::after(wait), move |_, _, _| {
        let _ = steps.try_send(step);
    });
}

/// Draw `html` out of sight, `width` wide and at most `tallest` tall, and hand
/// over what came of it. Always answers, within [`LIMIT`].
pub fn draw<V: View>(
    ctx: &mut ViewContext<V>,
    html: &str,
    width: f32,
    tallest: f32,
    theme: &Theme,
    done: impl FnOnce(&mut V, Result<Preview, String>, &mut ViewContext<V>) + 'static,
) {
    let mut job = PreviewJob::new(html, width, theme);
    let (steps, heard) = async_channel::unbounded::<Step>();
    let say = steps.clone();
    let say = Rc::new(move |text| {
        let _ = say.try_send(Step::Said(text));
    });
    let size = vec2f(job.width(), FIRST_HEIGHT.min(tallest));
    let window = ctx.windows().platform_window(ctx.window_id());
    let web = window
        .ok_or_else(|| crate::i18n::translate("chat.page.no-window", "A page needs the app's window."))
        .and_then(|window| match super::web::PICTURES {
            true => PageWeb::create_to_check(window, job.document(), size, say),
            false => Err(crate::i18n::translate(
                "chat.page.preview-unsupported",
                "A page can't be drawn out of sight on this platform.",
            )),
        });
    let mut web = match web {
        Ok(web) => Some(web),
        Err(why) => {
            let _ = steps.try_send(Step::Broken(why));
            None
        }
    };
    later(ctx, LIMIT, &steps, Step::TimeUp);
    let started = web_time::Instant::now();
    let closing = heard.clone();
    let mut done = Some(done);
    let mut sized = false;
    ctx.spawn_stream_on_main_thread(
        heard,
        move |view, step, ctx| {
            let Some(page) = web.as_mut() else {
                // Either it never started, or it is over.
                if let (Step::Broken(why), Some(done)) = (step, done.take()) {
                    closing.close();
                    done(view, Err(why), ctx);
                }
                return;
            };
            match step {
                Step::Said(text) => {
                    let known = job.height().is_some();
                    job.receive(&text, started.elapsed().as_millis() as u64);
                    if !known && job.height().is_some() {
                        later(ctx, SETTLE, &steps, Step::Size);
                    }
                    return;
                }
                Step::Size => {
                    if !std::mem::replace(&mut sized, true) {
                        let height = job.height().unwrap_or(FIRST_HEIGHT).clamp(1.0, tallest);
                        page.park(vec2f(job.width(), height));
                        later(ctx, REDRAW, &steps, Step::Shoot);
                    }
                    return;
                }
                Step::Shoot => {
                    let steps = steps.clone();
                    page.picture(Box::new(move |shot| {
                        let _ = steps.try_send(Step::Shot(shot));
                    }));
                    return;
                }
                Step::Shot(shot) => job.picture = shot,
                Step::Broken(_) | Step::TimeUp => {}
            }
            web = None;
            closing.close();
            if let Some(done) = done.take() {
                let width = job.width;
                let job = std::mem::replace(&mut job, PreviewJob::blank(width));
                done(view, job.finish(), ctx);
            }
        },
        |_, _| {},
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme() -> Theme {
        Theme::dark()
    }

    #[test]
    fn a_preview_needs_a_height_and_a_picture() {
        assert!(PreviewJob::new("", 1.0, &theme()).finish().is_err());
        let shot = Shot { width: 1, height: 1, pixels: vec![1, 2, 3, 255] };
        let mut job = PreviewJob::new("<p>hi</p>", 400.0, &theme());
        job.receive(r#"{"kind":"height","height":220}"#, 0);
        job.set_picture(shot.clone());
        let preview = job.finish().unwrap();
        assert_eq!((preview.height, &preview.shot), (220.0, &shot));
        assert!(png(shot, 1).unwrap().starts_with(b"\x89PNG"));
    }

    #[test]
    fn script_errors_are_collected_once_each() {
        let mut job = PreviewJob::new("", 300.0, &theme());
        job.receive(r#"{"kind":"error","message":"x is not defined"}"#, 0);
        job.receive(r#"{"kind":"error","message":"x is not defined"}"#, 0);
        job.receive(r#"{"kind":"error","message":"y is not a function"}"#, 0);
        assert_eq!(
            job.script_errors(),
            ["x is not defined", "y is not a function"]
        );
        // Errors are not heights.
        assert_eq!(job.height(), None);
    }

    #[test]
    fn a_runaway_page_is_stopped_in_a_preview_too() {
        let mut job = PreviewJob::new("", 300.0, &theme());
        let mut height = 100.0;
        for step in 0..40 {
            job.receive(
                &format!(r#"{{"kind":"height","height":{height}}}"#),
                step * 20,
            );
            height += 500.0;
        }
        let frozen = job.height().unwrap();
        job.receive(r#"{"kind":"height","height":19000}"#, 2_000);
        assert_eq!(job.height(), Some(frozen));
    }

    #[test]
    fn the_document_is_wrapped_with_errors_reported() {
        let job = PreviewJob::new("<h1>One</h1>", 300.0, &theme());
        assert!(job.document().contains("<h1>One</h1>"));
        assert!(job.document().contains("unhandledrejection"));
        assert!(job.document().contains("default-src 'none'"));
    }
}
