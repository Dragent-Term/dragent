//! Finds blocking work on the desktop app's UI thread.
//!
//! The UI thread must never wait on the network, a remote machine, the
//! host service, git or another process: while it waits the whole app is
//! frozen. Blocking entry points wrap their work in [`blocking`]; when that
//! work runs on the UI thread and takes longer than [`SLOW`], the call site
//! is logged once (with the app frames of its backtrace) as
//! `[main-thread] slow blocking …`, so offenders show up in the log long
//! before anyone notices a freeze. Off the UI thread this costs one
//! thread-id comparison.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

/// Blocking work on the UI thread longer than this is reported.
pub const SLOW: Duration = Duration::from_millis(40);

static UI_THREAD: OnceLock<ThreadId> = OnceLock::new();
static REPORTED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

/// Records the calling thread as the UI thread. Call once at startup.
pub fn mark_current_as_ui() {
    let _ = UI_THREAD.set(std::thread::current().id());
}

pub fn on_ui_thread() -> bool {
    UI_THREAD
        .get()
        .is_some_and(|id| *id == std::thread::current().id())
}

/// Times blocking work; see the module docs. Hold the guard for the
/// duration of the work.
#[must_use]
pub fn blocking(what: &'static str) -> BlockingGuard {
    BlockingGuard {
        what,
        started: on_ui_thread().then(Instant::now),
    }
}

pub struct BlockingGuard {
    what: &'static str,
    started: Option<Instant>,
}

impl Drop for BlockingGuard {
    fn drop(&mut self) {
        let Some(started) = self.started else { return };
        let elapsed = started.elapsed();
        if elapsed < SLOW {
            return;
        }
        let trace = std::backtrace::Backtrace::force_capture().to_string();
        let frames = app_frames(&trace);
        let site = frames.first().cloned().unwrap_or_default();
        let reported = REPORTED.get_or_init(|| Mutex::new(HashSet::new()));
        let first = reported
            .lock()
            .map(|mut seen| seen.insert(format!("{}|{site}", self.what)))
            .unwrap_or(false);
        if first {
            log::warn!(
                "[main-thread] slow blocking {} on the UI thread ({} ms); move it to the background:\n  {}",
                self.what,
                elapsed.as_millis(),
                frames.join("\n  ")
            );
        }
    }
}

/// The app's own frames (not std, the guard itself, or framework glue),
/// innermost first, at most 8.
fn app_frames(trace: &str) -> Vec<String> {
    trace
        .lines()
        .map(str::trim)
        .filter_map(|line| line.split_once(": ").map(|(_, name)| name))
        .filter(|name| {
            (name.starts_with("dragent") || name.contains("::dragent"))
                && !name.contains("ui_thread")
        })
        .take(8)
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_marked_thread_is_the_ui_thread() {
        mark_current_as_ui();
        assert!(on_ui_thread());
        let other = std::thread::spawn(on_ui_thread).join().unwrap();
        assert!(!other);
    }

    #[test]
    fn app_frames_skip_std_and_the_guard() {
        let trace = "   0: std::backtrace::Backtrace::create\n   1: dragent_host::ui_thread::BlockingGuard::drop\n   2: dragent_host::discovery::rpc_with_timeout\n             at src/discovery.rs:1\n   3: dragent::remote_fs::read\n";
        assert_eq!(
            app_frames(trace),
            vec![
                "dragent_host::discovery::rpc_with_timeout",
                "dragent::remote_fs::read"
            ]
        );
    }
}
