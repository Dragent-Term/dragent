//! Built-in browser panes. A browser opens like a terminal (header `+`,
//! sidebar new-tab menu, splits) and shows a page with the system web engine.
//!
//! Memory: a pane starts its engine only when it is first shown, a hidden
//! engine is released after [`engines::IDLE_RELEASE`], and at most
//! [`engines::MAX_HIDDEN`] hidden engines stay alive at once. Pages the user
//! has typed into are kept until the pane closes.
pub mod agent;
mod app_links;
mod design;
#[cfg(not(target_family = "wasm"))]
mod favicon;
pub(crate) mod file_server;
mod find;
#[cfg(target_os = "macos")]
pub mod former_id;
mod history;
pub mod incoming;
pub(crate) mod local_servers;
mod native;
mod passkeys;
#[cfg(target_os = "macos")]
mod popup;
mod surface;
mod user_agent;
mod view;

pub use view::{BrowserAction, BrowserEvent, BrowserView, DockTab};

/// Stable catalog IDs for browser surfaces (`browser.*`).
/// English fallbacks are the current UI copy (the bundled `en` catalog).
pub mod ids {
    pub const APP_LINK_EMAIL: &str = "browser.app-link.email";
    pub const APP_LINK_CALL: &str = "browser.app-link.call";
    pub const APP_LINK_MESSAGES: &str = "browser.app-link.messages";
    pub const APP_LINK_OTHER: &str = "browser.app-link.other";
    pub const DESIGN_INVALID_BOUNDS: &str = "browser.design.invalid-bounds";
    pub const DESIGN_TOO_MUCH_CONTEXT: &str = "browser.design.too-much-context";
    pub const DESIGN_CAPTURE_DECODE: &str = "browser.design.capture-decode";
    pub const DESIGN_OUTSIDE_PAGE: &str = "browser.design.outside-page";
    pub const FIND_NO_RESULTS: &str = "browser.find.no-results";
    pub const FIND_CAPPED: &str = "browser.find.capped";
    pub const FIND_COUNT: &str = "browser.find.count";
    pub const ENGINE_NEEDS_X11: &str = "browser.engine.needs-x11";
    pub const ENGINE_START_FAILED: &str = "browser.engine.start-failed";
    pub const ENGINE_STORAGE_FAILED: &str = "browser.engine.storage-failed";
    pub const DOWNLOAD_UNFINISHED: &str = "browser.download.unfinished";
    pub const CAPTURE_FAILED: &str = "browser.capture.failed";
    pub const CAPTURE_TOO_LARGE: &str = "browser.capture.too-large";
    pub const CAPTURE_UNSUPPORTED: &str = "browser.capture.unsupported";
    pub const CLEAR_DATA_FAILED: &str = "browser.clear-data.failed";
    pub const WEB_VIEWER_ONLY: &str = "browser.web-viewer-only";
    pub const ADDRESS_PLACEHOLDER: &str = "browser.address.placeholder";
    pub const CHROME_DESIGN: &str = "browser.chrome.design";
    pub const CHROME_DESIGN_COUNT: &str = "browser.chrome.design-count";
    pub const CHROME_DRAW: &str = "browser.chrome.draw";
    pub const CHROME_SENDING: &str = "browser.chrome.sending";
    pub const CHROME_SEND_COUNT: &str = "browser.chrome.send-count";
    pub const CHROME_FIND_IN_PAGE: &str = "browser.chrome.find-in-page";
    pub const CHROME_MOBILE_VIEW: &str = "browser.chrome.mobile-view";
    pub const CHROME_COPY_ADDRESS: &str = "browser.chrome.copy-address";
    pub const CHROME_OPEN_EXTERNAL: &str = "browser.chrome.open-external";
    pub const CHROME_SCREENSHOT: &str = "browser.chrome.screenshot";
    pub const CHROME_PRINT: &str = "browser.chrome.print";
    pub const CHROME_RELOAD: &str = "browser.chrome.reload";
    pub const CHROME_RELOAD_NOCACHE: &str = "browser.chrome.reload-nocache";
    pub const CHROME_HISTORY: &str = "browser.chrome.history";
    pub const CHROME_DOWNLOADS: &str = "browser.chrome.downloads";
    pub const CHROME_IMPORT_SIGNINS: &str = "browser.chrome.import-signins";
    pub const CHROME_CLEAR_DATA: &str = "browser.chrome.clear-data";
    pub const CHROME_INSPECT: &str = "browser.chrome.inspect";
    pub const CHROME_HISTORY_EMPTY: &str = "browser.chrome.history-empty";
    pub const CHROME_CLEAR_HISTORY: &str = "browser.chrome.clear-history";
    pub const CHROME_IMPORT_TITLE: &str = "browser.chrome.import-title";
    pub const CHROME_IMPORT_EMPTY: &str = "browser.chrome.import-empty";
    pub const CHROME_IMPORT_NOTE: &str = "browser.chrome.import-note";
    pub const CHROME_CLEAR_TITLE: &str = "browser.chrome.clear-title";
    pub const CHROME_CLEAR_DETAIL: &str = "browser.chrome.clear-detail";
    pub const CHROME_CANCEL: &str = "browser.chrome.cancel";
    pub const CHROME_CLEAR: &str = "browser.chrome.clear";
    pub const CHROME_ZOOM: &str = "browser.chrome.zoom";
    pub const DESIGN_SENT: &str = "browser.design.sent";
    pub const DESIGN_NEEDS_CONTENT: &str = "browser.design.needs-content";
    pub const DESIGN_BAD_CAPTURE: &str = "browser.design.bad-capture";
    pub const DESIGN_TOO_LONG: &str = "browser.design.too-long";
    pub const DESIGN_EDITING: &str = "browser.design.editing";
    pub const DESIGN_SENDING: &str = "browser.design.sending";
    pub const DESIGN_CLEAR_GUARD: &str = "browser.design.clear-guard";
    pub const DESIGN_COPIED_ALL: &str = "browser.design.copied-all";
    pub const DESIGN_COPIED_ONE: &str = "browser.design.copied-one";
    pub const DESIGN_DELETED: &str = "browser.design.deleted";
    pub const DESIGN_COPIED_ELEMENT: &str = "browser.design.copied-element";
    pub const DESIGN_NO_SCREENSHOT: &str = "browser.design.no-screenshot";
    pub const DESIGN_PAGE_CHANGED: &str = "browser.design.page-changed";
    pub const DESIGN_NO_TARGET: &str = "browser.design.no-target";
    pub const DESIGN_NO_REQUEST: &str = "browser.design.no-request";
    pub const DESIGN_SAVE_FAILED: &str = "browser.design.save-failed";
    pub const DESIGN_CONTEXT_LOST: &str = "browser.design.context-lost";
    pub const DESIGN_COPIED_PATH: &str = "browser.design.copied-path";
    pub const DESIGN_COPIED_IMAGE: &str = "browser.design.copied-image";
    pub const DESIGN_UNREADABLE: &str = "browser.design.unreadable";
    pub const DESIGN_STALE_ELEMENT: &str = "browser.design.stale-element";
    pub const DESIGN_GONE: &str = "browser.design.gone";
    pub const DESIGN_INTERRUPTED: &str = "browser.design.interrupted";
    pub const DESIGN_TIMED_OUT: &str = "browser.design.timed-out";
    pub const DESIGN_WORKER_STOPPED: &str = "browser.design.worker-stopped";
    pub const VIEW_FIND_PLACEHOLDER: &str = "browser.view.find-placeholder";
    pub const VIEW_AGENT_PLACEHOLDER: &str = "browser.view.agent-placeholder";
    pub const VIEW_DEFAULT_TITLE: &str = "browser.view.default-title";
    pub const VIEW_LOAD_TIMEOUT: &str = "browser.view.load-timeout";
    pub const VIEW_POPUP_BLOCKED: &str = "browser.view.popup-blocked";
    pub const VIEW_LOCAL_FILE: &str = "browser.view.local-file";
    pub const VIEW_UNSUPPORTED_SCHEME: &str = "browser.view.unsupported-scheme";
    pub const VIEW_DOWNLOADED: &str = "browser.view.downloaded";
    pub const VIEW_NO_WINDOW: &str = "browser.view.no-window";
    pub const VIEW_NEEDS_PAGE_FOR_IMPORT: &str = "browser.view.needs-page-for-import";
    pub const VIEW_READING_SIGNINS: &str = "browser.view.reading-signins";
    pub const VIEW_IMPORTED_SIGNINS_ONE: &str = "browser.view.imported-signins-one";
    pub const VIEW_IMPORTED_SIGNINS_OTHER: &str = "browser.view.imported-signins-other";
    pub const VIEW_NO_DOWNLOADS_DIR: &str = "browser.view.no-downloads-dir";
    pub const VIEW_SCREENSHOT_NAME: &str = "browser.view.screenshot-name";
    pub const VIEW_SCREENSHOT_SAVE: &str = "browser.view.screenshot-save";
    pub const VIEW_PAGE_HIDDEN: &str = "browser.view.page-hidden";
    pub const VIEW_SCREENSHOT_SAVED: &str = "browser.view.screenshot-saved";
    pub const VIEW_IMPORT_EMPTY: &str = "browser.view.import-empty";
    pub const VIEW_IMPORTING: &str = "browser.view.importing";
    pub const VIEW_APP_LINK_OPEN: &str = "browser.view.app-link-open";
    pub const VIEW_NO_SERVERS: &str = "browser.view.no-servers";
    pub const VIEW_START_TITLE: &str = "browser.view.start-title";
    pub const VIEW_START_DETAIL: &str = "browser.view.start-detail";
    pub const VIEW_START_ACTION: &str = "browser.view.start-action";
    pub const VIEW_WAITING_FOR: &str = "browser.view.waiting-for";
    pub const VIEW_WAITING_DETAIL: &str = "browser.view.waiting-detail";
    pub const VIEW_TRY_NOW: &str = "browser.view.try-now";
    pub const VIEW_FAILED_TITLE: &str = "browser.view.failed-title";
    pub const VIEW_RETRY: &str = "browser.view.retry";
    pub const VIEW_CRASHED_TITLE: &str = "browser.view.crashed-title";
    pub const VIEW_CRASHED_DETAIL: &str = "browser.view.crashed-detail";
    pub const VIEW_RELOAD_PAGE: &str = "browser.view.reload-page";
    pub const VIEW_HISTORY_CLEARED: &str = "browser.view.history-cleared";
    pub const VIEW_NEEDS_PAGE_FOR_CLEAR: &str = "browser.view.needs-page-for-clear";
    pub const VIEW_DATA_CLEARED: &str = "browser.view.data-cleared";
}

/// Browser shortcuts, active while a browser pane (or its page) has focus.
pub fn register_bindings(ctx: &mut warpui::AppContext) {
    use warpui::keymap::macros::*;
    use warpui::keymap::FixedBinding;
    let context = id!("BrowserView");
    ctx.register_fixed_bindings([
        FixedBinding::new(
            "cmdorctrl-l",
            BrowserAction::FocusAddressBar,
            context.clone(),
        ),
        FixedBinding::new("cmdorctrl-r", BrowserAction::Reload, context.clone()),
        FixedBinding::new(
            "cmdorctrl-shift-R",
            BrowserAction::HardReload,
            context.clone(),
        ),
        FixedBinding::new("cmdorctrl-[", BrowserAction::Back, context.clone()),
        FixedBinding::new("cmdorctrl-]", BrowserAction::Forward, context.clone()),
        FixedBinding::new("cmdorctrl-f", BrowserAction::Find, context.clone()),
        FixedBinding::new("cmdorctrl-g", BrowserAction::FindNext(1), context.clone()),
        FixedBinding::new(
            "cmdorctrl-shift-G",
            BrowserAction::FindNext(-1),
            context.clone(),
        ),
        FixedBinding::new("cmdorctrl-=", BrowserAction::Zoom(1), context.clone()),
        FixedBinding::new("cmdorctrl--", BrowserAction::Zoom(-1), context.clone()),
        FixedBinding::new("cmdorctrl-0", BrowserAction::Zoom(0), context.clone()),
        FixedBinding::new(
            "cmdorctrl-shift-M",
            BrowserAction::ToggleMobile,
            context.clone(),
        ),
        FixedBinding::new(
            "cmdorctrl-shift-D",
            BrowserAction::ToggleDesign,
            context.clone(),
        ),
        // A real keystroke, not page script, sends design notes to an agent.
        FixedBinding::new(
            "cmdorctrl-enter",
            BrowserAction::SendDesign,
            context.clone(),
        ),
        FixedBinding::new("escape", BrowserAction::Escape, context),
    ]);
}

pub(crate) mod engines {
    use std::cell::RefCell;
    use std::rc::{Rc, Weak};
    use std::time::Duration;

    use super::surface::SurfaceState;

    /// A hidden page's engine is released after this long.
    pub const IDLE_RELEASE: Duration = Duration::from_secs(5 * 60);
    /// Hidden engines kept alive beyond the visible ones.
    pub const MAX_HIDDEN: usize = 2;

    thread_local! {
        static LIVE: RefCell<Vec<Weak<RefCell<SurfaceState>>>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn register(surface: &Rc<RefCell<SurfaceState>>) {
        LIVE.with(|live| {
            let mut live = live.borrow_mut();
            let known = live.iter().any(|entry| {
                entry
                    .upgrade()
                    .is_some_and(|entry| Rc::ptr_eq(&entry, surface))
            });
            if !known {
                live.push(Rc::downgrade(surface));
            }
        });
    }

    /// Before starting another engine, release the least recently seen hidden
    /// ones beyond the budget. Visible and edited pages are never released.
    pub(super) fn make_room(starting: &Rc<RefCell<SurfaceState>>) {
        LIVE.with(|live| {
            let mut live = live.borrow_mut();
            live.retain(|surface| {
                surface.upgrade().is_some_and(|surface| {
                    surface.try_borrow().map_or(true, |s| s.engine.is_some())
                })
            });
            let mut hidden: Vec<Rc<RefCell<SurfaceState>>> = live
                .iter()
                .filter_map(Weak::upgrade)
                .filter(|surface| !Rc::ptr_eq(surface, starting))
                .filter(|surface| {
                    surface
                        .try_borrow()
                        .is_ok_and(|s| s.engine.is_some() && s.is_idle() && !s.keep_alive)
                })
                .collect();
            if hidden.len() <= MAX_HIDDEN {
                return;
            }
            hidden.sort_by_key(|surface| surface.borrow().last_visible);
            for surface in hidden.iter().take(hidden.len() - MAX_HIDDEN) {
                let engine = surface.borrow_mut().engine.take();
                drop(engine);
            }
        });
    }
}

pub(crate) mod ports {
    use std::net::{TcpStream, ToSocketAddrs};
    use std::time::Duration;

    pub fn is_listening(host: &str, port: u16) -> bool {
        let Ok(addresses) = (host, port).to_socket_addrs() else {
            return false;
        };
        addresses
            .into_iter()
            .any(|address| TcpStream::connect_timeout(&address, Duration::from_millis(250)).is_ok())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn detects_a_listening_loopback_port() {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            assert!(is_listening("127.0.0.1", port));
            drop(listener);
            assert!(!is_listening("127.0.0.1", port));
        }
    }
}
