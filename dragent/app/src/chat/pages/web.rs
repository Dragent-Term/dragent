//! One page in its own private web view.
//!
//! It has none of the Browser pane's scripts, no cookies or storage
//! (incognito), no downloads, no new windows, no file access and only the
//! first load is allowed: every later navigation is refused, on top of a
//! document policy that forbids the network entirely.
//!
//! The web view is a native layer above our scene. On macOS it sits in a
//! clipping view of our own the size of the part on screen, so it never covers
//! the message box, and the page itself keeps its full size: scrolling it
//! doesn't lay it out again.

use std::rc::Rc;

use warpui::geometry::rect::RectF;
use warpui::geometry::vector::{vec2f, Vector2F};

/// Where a page is told what the page said.
pub type Say = Rc<dyn Fn(String)>;

/// What a page looked like, as RGBA rows.
#[derive(Clone, PartialEq)]
pub struct Shot {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl std::fmt::Debug for Shot {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "Shot({}x{})", self.width, self.height)
    }
}

/// Whether this platform can take a picture of a page. Where it can't, a page
/// is a plain frame with an Open button until the person points at it.
pub const PICTURES: bool = cfg!(target_os = "macos");

/// Far outside any window: the engine still runs a page there.
const AWAY: f32 = 30_000.0;

/// One page's private web view, or a stand-in where there is no engine
/// (the web viewer) or in tests.
pub struct PageWeb {
    #[cfg(all(not(target_family = "wasm"), not(test)))]
    live: live::Live,
    #[cfg(any(target_family = "wasm", test))]
    pub scripts: std::cell::RefCell<Vec<String>>,
    size: Vector2F,
    on_screen: bool,
    zoom: f32,
}

impl PageWeb {
    /// Start `html` out of sight, `size` large. On the interface thread only.
    pub fn create(
        window: Rc<dyn warpui::platform::Window>,
        html: &str,
        size: Vector2F,
        say: Say,
    ) -> Result<Self, String> {
        Self::start(window, html, size, say, false)
    }

    /// The same page with an address of its own: only then does the engine say
    /// what went wrong in a script, instead of a bare "Script error.".
    pub fn create_to_check(
        window: Rc<dyn warpui::platform::Window>,
        html: &str,
        size: Vector2F,
        say: Say,
    ) -> Result<Self, String> {
        Self::start(window, html, size, say, true)
    }

    fn start(
        window: Rc<dyn warpui::platform::Window>,
        html: &str,
        size: Vector2F,
        say: Say,
        addressed: bool,
    ) -> Result<Self, String> {
        #[cfg(all(not(target_family = "wasm"), not(test)))]
        {
            let live = live::Live::create(window, html, size, say, addressed)?;
            Ok(Self { live, size, on_screen: false, zoom: 1.0 })
        }
        #[cfg(any(target_family = "wasm", test))]
        {
            let _ = (window, html, say, addressed);
            Ok(Self { scripts: Default::default(), size, on_screen: false, zoom: 1.0 })
        }
    }

    /// Load another document in the same view.
    pub fn load(&mut self, html: &str) {
        #[cfg(all(not(target_family = "wasm"), not(test)))]
        self.live.load(html);
        #[cfg(any(target_family = "wasm", test))]
        let _ = html;
    }

    /// Show the part `visible` of the page that lies at `page`, both in window
    /// points.
    pub fn place(&mut self, visible: RectF, page: RectF) {
        self.size = page.size();
        self.on_screen = true;
        #[cfg(all(not(target_family = "wasm"), not(test)))]
        self.live.place(visible, page);
        #[cfg(any(target_family = "wasm", test))]
        let _ = visible;
    }

    /// Draw it larger or smaller: it finds itself on a narrower or wider screen.
    pub fn zoom(&mut self, zoom: f32) {
        if (self.zoom - zoom).abs() < 0.001 {
            return;
        }
        self.zoom = zoom;
        #[cfg(all(not(target_family = "wasm"), not(test)))]
        self.live.zoom(zoom);
    }

    /// Keep it running out of sight at `size`, to take its picture.
    pub fn park(&mut self, size: Vector2F) {
        self.zoom(1.0);
        self.size = size;
        self.on_screen = false;
        #[cfg(all(not(target_family = "wasm"), not(test)))]
        {
            let away = RectF::new(vec2f(AWAY, 0.0), size);
            self.live.place(away, away);
        }
    }

    /// Off the screen; the page keeps its state.
    pub fn hide(&mut self) {
        self.on_screen = false;
        #[cfg(all(not(target_family = "wasm"), not(test)))]
        self.live.hide();
    }

    pub fn on_screen(&self) -> bool {
        self.on_screen
    }

    pub fn size(&self) -> Vector2F {
        self.size
    }

    /// The whole page as it looks now, also the part that is cut off.
    pub fn picture(&self, done: Box<dyn FnOnce(Option<Shot>)>) {
        #[cfg(all(not(target_family = "wasm"), not(test)))]
        self.live.picture(done);
        #[cfg(any(target_family = "wasm", test))]
        done(None);
    }

    /// Run a short script of ours in the page.
    pub fn run(&self, script: &str) {
        #[cfg(all(not(target_family = "wasm"), not(test)))]
        self.live.run(script);
        #[cfg(any(target_family = "wasm", test))]
        self.scripts.borrow_mut().push(script.to_string());
    }
}

#[cfg(all(not(target_family = "wasm"), not(test)))]
mod live {
    use std::cell::Cell;

    use super::*;

    struct Parent(raw_window_handle::RawWindowHandle);

    impl raw_window_handle::HasWindowHandle for Parent {
        fn window_handle(
            &self,
        ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
            // The view behind it is held for the web view's whole life.
            Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(self.0) })
        }
    }

    fn rect(bounds: RectF) -> wry::Rect {
        let (at, size) = (bounds.origin(), bounds.size());
        wry::Rect {
            position: wry::dpi::LogicalPosition::new(at.x() as f64, at.y() as f64).into(),
            size: wry::dpi::LogicalSize::new(size.x() as f64, size.y() as f64).into(),
        }
    }

    pub struct Live {
        // Dropped before the view it sits in.
        view: wry::WebView,
        #[cfg(target_os = "macos")]
        clip: mac::Clip,
        _window: Rc<dyn warpui::platform::Window>,
        /// The one load that is allowed: the first, and each of [`Self::load`].
        allow: Rc<Cell<bool>>,
        placed: Option<(RectF, RectF)>,
        visible: bool,
    }

    impl Live {
        pub fn create(
            window: Rc<dyn warpui::platform::Window>,
            html: &str,
            size: Vector2F,
            say: Say,
            addressed: bool,
        ) -> Result<Self, String> {
            let host = window.native_window_handle().ok_or_else(|| {
                crate::i18n::translate("chat.page.no-window", "A page needs the app's window.")
            })?;
            #[cfg(target_os = "linux")]
            {
                use raw_window_handle::RawWindowHandle::{Xcb, Xlib};
                // Wry embeds into X11 windows only.
                if !matches!(host, Xlib(_) | Xcb(_)) {
                    return Err(crate::i18n::translate(
                        "chat.page.needs-x11",
                        "The page needs an X11 session on Linux.",
                    ));
                }
                gtk::init().map_err(|error| error.to_string())?;
            }
            let away = RectF::new(vec2f(AWAY, 0.0), size);
            #[cfg(target_os = "macos")]
            let clip = mac::Clip::inside(host, away)?;
            #[cfg(target_os = "macos")]
            let (host, bounds) = (clip.handle(), RectF::new(Vector2F::zero(), size));
            #[cfg(not(target_os = "macos"))]
            let bounds = away;

            let allow = Rc::new(Cell::new(true));
            let may_load = allow.clone();
            let builder = if addressed {
                let page = html.as_bytes().to_vec();
                wry::WebViewBuilder::new()
                    .with_custom_protocol("dragent-page".into(), move |_, _| {
                        wry::http::Response::builder()
                            .header("Content-Type", "text/html; charset=utf-8")
                            .body(page.clone().into())
                            .unwrap_or_default()
                    })
                    .with_url("dragent-page://page/")
            } else {
                wry::WebViewBuilder::new().with_html(html)
            };
            let view = builder
                .with_bounds(rect(bounds))
                .with_visible(true)
                .with_focused(false)
                .with_accept_first_mouse(true)
                .with_incognito(true)
                .with_background_throttling(wry::BackgroundThrottlingPolicy::Suspend)
                // A page is a reply, not a browser: nothing it asks for is given.
                .with_permission_handler(|_| wry::PermissionResponse::Deny)
                .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
                .with_download_started_handler(|_, _| false)
                // A link, a form or a script never navigates.
                .with_navigation_handler(move |_| may_load.replace(false))
                .with_ipc_handler(move |request| say(request.body().clone()))
                .build_as_child(&Parent(host))
                .map_err(|error| error.to_string())?;
            Ok(Self {
                view,
                #[cfg(target_os = "macos")]
                clip,
                _window: window,
                allow,
                placed: Some((away, away)),
                visible: true,
            })
        }

        pub fn load(&mut self, html: &str) {
            self.allow.set(true);
            let _ = self.view.load_html(html);
        }

        pub fn place(&mut self, visible: RectF, page: RectF) {
            // Without a clipping view the page would be squeezed into the part
            // on screen: it is only shown whole.
            #[cfg(not(target_os = "macos"))]
            if visible.height() + 1.0 < page.height() || visible.width() + 1.0 < page.width() {
                return self.hide();
            }
            if self.placed != Some((visible, page)) {
                #[cfg(target_os = "macos")]
                {
                    self.clip.place(visible);
                    let inside = RectF::new(page.origin() - visible.origin(), page.size());
                    let _ = self.view.set_bounds(rect(inside));
                }
                #[cfg(not(target_os = "macos"))]
                let _ = self.view.set_bounds(rect(page));
                self.placed = Some((visible, page));
            }
            if !self.visible {
                self.show(true);
            }
        }

        pub fn zoom(&self, zoom: f32) {
            let _ = self.view.zoom(f64::from(zoom));
        }

        fn show(&mut self, visible: bool) {
            #[cfg(target_os = "macos")]
            self.clip.show(visible);
            #[cfg(not(target_os = "macos"))]
            let _ = self.view.set_visible(visible);
            self.visible = visible;
        }

        pub fn hide(&mut self) {
            if self.visible {
                self.give_keyboard_back();
                self.show(false);
            }
        }

        fn give_keyboard_back(&self) {
            #[cfg(target_os = "macos")]
            self.clip.give_keyboard_back();
            #[cfg(not(target_os = "macos"))]
            let _ = self.view.focus_parent();
        }

        pub fn run(&self, script: &str) {
            let _ = self.view.evaluate_script(script);
        }

        pub fn picture(&self, done: Box<dyn FnOnce(Option<Shot>)>) {
            #[cfg(target_os = "macos")]
            {
                use wry::WebViewExtMacOS;
                mac::snapshot(&self.view.webview(), done);
            }
            #[cfg(not(target_os = "macos"))]
            done(None);
        }
    }

    impl Drop for Live {
        fn drop(&mut self) {
            self.give_keyboard_back();
        }
    }

    #[cfg(target_os = "macos")]
    mod mac {
        use std::cell::RefCell;
        use std::ptr::NonNull;

        use block2::RcBlock;
        use objc2::rc::Retained;
        use objc2::runtime::AnyObject;
        use objc2::{class, msg_send, MainThreadMarker};
        use objc2_app_kit::NSView;
        use objc2_foundation::{NSPoint, NSRect, NSSize};
        use raw_window_handle::{AppKitWindowHandle, RawWindowHandle};
        use warpui::geometry::rect::RectF;

        use super::Shot;

        /// A view that cuts off whatever sticks out of it.
        pub struct Clip {
            view: Retained<NSView>,
            host: Retained<NSView>,
        }

        impl Clip {
            pub fn inside(host: RawWindowHandle, bounds: RectF) -> Result<Self, String> {
                let RawWindowHandle::AppKit(handle) = host else {
                    return Err("not a macOS window".into());
                };
                let mtm = MainThreadMarker::new().ok_or("not on the main thread")?;
                let host = unsafe { Retained::retain(handle.ns_view.as_ptr().cast::<NSView>()) }
                    .ok_or("the window is gone")?;
                let frame = frame(&host, bounds);
                let view = NSView::initWithFrame(mtm.alloc::<NSView>(), frame);
                view.setClipsToBounds(true);
                host.addSubview(&view);
                Ok(Self { view, host })
            }

            pub fn handle(&self) -> RawWindowHandle {
                RawWindowHandle::AppKit(AppKitWindowHandle::new(NonNull::from(&*self.view).cast()))
            }

            pub fn place(&self, bounds: RectF) {
                self.view.setFrame(frame(&self.host, bounds));
            }

            pub fn show(&self, visible: bool) {
                self.view.setHidden(!visible);
            }

            /// Only when the page has it: the person may type elsewhere.
            pub fn give_keyboard_back(&self) {
                let Some(window) = self.view.window() else { return };
                let Some(responder) = window.firstResponder() else { return };
                let Ok(view) = responder.downcast::<NSView>() else { return };
                if view.isDescendantOf(&self.view) {
                    window.makeFirstResponder(Some(&self.host));
                }
            }
        }

        impl Drop for Clip {
            fn drop(&mut self) {
                self.view.removeFromSuperview();
            }
        }

        /// `bounds` counts from the top of `host`.
        fn frame(host: &NSView, bounds: RectF) -> NSRect {
            let (x, y) = (bounds.origin_x() as f64, bounds.origin_y() as f64);
            let (width, height) = (bounds.width() as f64, bounds.height() as f64);
            let y = if host.isFlipped() { y } else { host.frame().size.height - y - height };
            NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
        }

        pub fn snapshot(webview: &NSView, done: Box<dyn FnOnce(Option<Shot>)>) {
            let done = RefCell::new(Some(done));
            let block = RcBlock::new(move |image: *mut AnyObject, _error: *mut AnyObject| {
                if let Some(done) = done.borrow_mut().take() {
                    done(unsafe { image.as_ref().and_then(|image| pixels(image)) });
                }
            });
            unsafe {
                let _: () = msg_send![
                    webview,
                    takeSnapshotWithConfiguration: std::ptr::null::<AnyObject>(),
                    completionHandler: &*block
                ];
            }
        }

        /// The image's pixels as sRGB, the way our own scene is drawn.
        unsafe fn pixels(image: &AnyObject) -> Option<Shot> {
            let tiff: *mut AnyObject = msg_send![image, TIFFRepresentation];
            let map: *mut AnyObject =
                msg_send![class!(NSBitmapImageRep), imageRepWithData: tiff.as_ref()?];
            let space: *mut AnyObject = msg_send![class!(NSColorSpace), sRGBColorSpace];
            let map: *mut AnyObject = msg_send![
                map.as_ref()?,
                bitmapImageRepByConvertingToColorSpace: space.as_ref()?,
                renderingIntent: 0isize
            ];
            let map = map.as_ref()?;
            let width: isize = msg_send![map, pixelsWide];
            let height: isize = msg_send![map, pixelsHigh];
            let row: isize = msg_send![map, bytesPerRow];
            let samples: isize = msg_send![map, samplesPerPixel];
            let bits: isize = msg_send![map, bitsPerSample];
            let planar: bool = msg_send![map, isPlanar];
            let format: usize = msg_send![map, bitmapFormat];
            // `NSBitmapFormatAlphaFirst` and `…FloatingPointSamples`.
            if bits != 8 || planar || !(3..=4).contains(&samples) || format & 0b101 != 0 {
                return None;
            }
            let data: *const u8 = msg_send![map, bitmapData];
            if data.is_null() || width <= 0 || height <= 0 {
                return None;
            }
            let step: isize = msg_send![map, bitsPerPixel];
            let step = (step / 8) as usize;
            let (width, height, row) = (width as usize, height as usize, row as usize);
            let bytes = std::slice::from_raw_parts(data, row * height);
            let mut pixels = Vec::with_capacity(width * height * 4);
            for line in bytes.chunks_exact(row) {
                for pixel in line.chunks_exact(step).take(width) {
                    pixels.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
                }
            }
            Some(Shot { width: width as u32, height: height as u32, pixels })
        }
    }
}
