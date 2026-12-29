//! When the Language Servers panel may open by itself: for a missing server,
//! until the person closes the panel once. After that only its button opens
//! it, in every window and after a restart.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use warpui::ViewContext;

use super::WorkspaceView;

/// Closed since the app started; the file says so for later starts.
pub(super) static CLOSED: AtomicBool = AtomicBool::new(false);

pub(super) fn marker() -> PathBuf {
    dragent_paths::home().join("language-servers-closed")
}

fn remember(marker: &Path) -> std::io::Result<()> {
    if let Some(folder) = marker.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(marker, b"")
}

impl WorkspaceView {
    /// The panel's button, or its ×.
    pub(crate) fn toggle_language_services(&mut self, ctx: &mut ViewContext<Self>) {
        if self.language_services_open {
            self.language_services_open = false;
            if !CLOSED.swap(true, Ordering::Relaxed) {
                crate::bg::detach(|| {
                    if let Err(error) = remember(&marker()) {
                        log::warn!("[lsp] couldn't remember that the panel was closed: {error}");
                    }
                });
            }
        } else {
            self.show_language_services(ctx);
        }
        ctx.notify();
    }

    /// A server the open project needs is missing.
    pub(crate) fn offer_language_services(&mut self, ctx: &mut ViewContext<Self>) {
        if CLOSED.load(Ordering::Relaxed) {
            return;
        }
        let closed = crate::bg::run_result(|| Ok::<_, String>(marker().exists()));
        ctx.spawn(closed, |view, closed, ctx| {
            if closed.unwrap_or(false) {
                CLOSED.store(true, Ordering::Relaxed);
            }
            // A page or rendered Markdown is for reading: nothing goes over it.
            let reading = view
                .project_sidebar_view
                .read(ctx, |sidebar, app| sidebar.rendered_open(app));
            // The person may have closed it while the file was read.
            if !reading && !CLOSED.load(Ordering::Relaxed) && !view.language_services_open {
                view.show_language_services(ctx);
                ctx.notify();
            }
        });
    }

    fn show_language_services(&mut self, ctx: &mut ViewContext<Self>) {
        self.language_services_open = true;
        self.ports_open = false;
        self.watch_language_server_memory(ctx);
    }
}
