//! Sign-in popups on macOS: a real window holding the page a site opened
//! with `window.open`, so it can report back through `window.opener`.
//!
//! Dragent makes these windows itself because the webview library's own ones
//! present a bare embedded web view, which sign-in pages treat as an unknown
//! browser, and never learn that the page closed itself.

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSBackingStoreType, NSWindow, NSWindowDelegate, NSWindowStyleMask};
use objc2_foundation::{NSNotification, NSPoint, NSRect, NSSize, NSString};
use objc2_web_kit::{WKUIDelegate, WKWebView};

/// The size of a popup that asked for none.
const DEFAULT_SIZE: (f64, f64) = (520.0, 680.0);
/// The smallest a page can make its popup, so what it shows can be read.
const MIN_SIZE: (f64, f64) = (320.0, 320.0);

struct Popup {
    window: Retained<NSWindow>,
    page: Retained<WKWebView>,
    delegate: Retained<PopupDelegate>,
}

std::thread_local! {
    /// Open popups (windows live on the main thread only).
    static POPUPS: RefCell<Vec<Popup>> = const { RefCell::new(Vec::new()) };
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct PopupDelegate;

    unsafe impl NSObjectProtocol for PopupDelegate {}

    unsafe impl NSWindowDelegate for PopupDelegate {
        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, notification: &NSNotification) {
            let Some(closing) = notification.object() else {
                return;
            };
            let closed = POPUPS.with_borrow_mut(|popups| {
                let at = popups.iter().position(|popup| {
                    std::ptr::eq(
                        Retained::as_ptr(&popup.window).cast::<u8>(),
                        Retained::as_ptr(&closing).cast::<u8>(),
                    )
                })?;
                Some(popups.remove(at))
            });
            // AppKit is still using the window and this delegate: let the
            // autorelease pool free them once it is done.
            if let Some(popup) = closed {
                let _ = Retained::autorelease_ptr(popup.window);
                let _ = Retained::autorelease_ptr(popup.page);
                let _ = Retained::autorelease_ptr(popup.delegate);
            }
        }
    }

    unsafe impl WKUIDelegate for PopupDelegate {
        /// The page called `window.close()`.
        #[unsafe(method(webViewDidClose:))]
        fn page_closed(&self, page: &WKWebView) {
            close(page);
        }
    }
);

/// Close the popup showing `page`.
fn close(page: &WKWebView) {
    let window = POPUPS.with_borrow(|popups| {
        popups
            .iter()
            .find(|popup| std::ptr::eq(Retained::as_ptr(&popup.page), page))
            .map(|popup| popup.window.clone())
    });
    // Outside the borrow: closing calls back into the delegate.
    if let Some(window) = window {
        window.close();
    }
}

/// Close the popup that asked to: the key window, else the newest.
pub(super) fn close_current() {
    let window = POPUPS.with_borrow(|popups| {
        popups
            .iter()
            .find(|popup| popup.window.isKeyWindow())
            .or_else(|| popups.last())
            .map(|popup| popup.window.clone())
    });
    if let Some(window) = window {
        window.close();
    }
}

/// Open a popup for the page `features` came from. WebKit loads its address.
pub(super) fn open(features: &wry::NewWindowFeatures) -> Option<Retained<WKWebView>> {
    let mtm = MainThreadMarker::new()?;
    let opener = &features.opener;
    let (width, height) = features
        .size
        .map_or(DEFAULT_SIZE, |size| (size.width, size.height));
    let frame = NSRect::new(
        NSPoint::new(0.0, 0.0),
        NSSize::new(width.max(MIN_SIZE.0), height.max(MIN_SIZE.1)),
    );
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            mtm.alloc::<NSWindow>(),
            frame,
            NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::Miniaturizable
                | NSWindowStyleMask::Resizable,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    // Owned by `POPUPS`, not by AppKit.
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitle(&NSString::from_str(&crate::i18n::translate("settings.mobile.sign-in", "Sign in")));

    let page = unsafe {
        WKWebView::initWithFrame_configuration(
            mtm.alloc::<WKWebView>(),
            frame,
            &opener.target_configuration,
        )
    };
    let delegate: Retained<PopupDelegate> =
        unsafe { msg_send![mtm.alloc::<PopupDelegate>(), init] };
    unsafe {
        // The user agent belongs to a view, not to the configuration.
        page.setCustomUserAgent(opener.webview.customUserAgent().as_deref());
        page.setUIDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    }
    window.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    window.setContentView(Some(&page));
    window.center();
    window.makeKeyAndOrderFront(None);
    POPUPS.with_borrow_mut(|popups| {
        popups.push(Popup {
            window,
            page: page.clone(),
            delegate,
        })
    });
    Some(page)
}
