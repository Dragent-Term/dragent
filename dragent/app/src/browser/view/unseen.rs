//! An agent at work in a page nobody is looking at. The person may be in
//! another workspace, or another browser tab may be in front: the page runs
//! all the same, out of sight, until the agent has been quiet for a while.

use std::time::Duration;

use warpui::geometry::rect::RectF;
use warpui::geometry::vector::vec2f;
use warpui::r#async::Timer;
use warpui::ViewContext;

use super::BrowserView;

/// How long a page keeps running unseen after an agent's last command.
const UNSEEN: Duration = Duration::from_secs(60);
/// The size of a page that was never on screen: a laptop's window.
const SIZE: (f32, f32) = (1280.0, 800.0);

impl BrowserView {
    /// An agent's command came. Its page has to run, seen or not.
    pub(super) fn run_unseen(&mut self, ctx: &mut ViewContext<Self>) {
        {
            let mut surface = self.surface.borrow_mut();
            let bounds = surface.seen_at.unwrap_or_else(|| RectF::new(vec2f(0.0, 0.0), vec2f(SIZE.0, SIZE.1)));
            surface.unseen = Some(bounds);
            if surface.placement.is_none() {
                surface.sync_engine();
                // Starts the page's engine when it has none.
                let _ = surface.wake.try_send(());
            }
        }
        #[cfg(target_os = "linux")]
        self.arm_gtk_pump(ctx);
        ctx.spawn(Timer::after(UNSEEN + Duration::from_millis(100)), |view, _, _| {
            // A later command brought its own timer.
            if view.last_agent_command.is_none_or(|at| at.elapsed() >= UNSEEN) {
                let mut surface = view.surface.borrow_mut();
                surface.unseen = None;
                surface.sync_engine();
                let _ = surface.wake.try_send(());
            }
        });
    }

    /// Whether the page runs: on screen, or for an agent.
    pub(super) fn runs(&self) -> bool {
        self.active || self.surface.borrow().unseen.is_some()
    }
}
