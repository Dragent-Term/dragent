//! How long a test's own work takes. A clock on the wall also counts the time
//! other programs had the processor, and a busy machine fails the test.

use std::time::Duration;

/// The work this thread did since it was asked for.
pub(crate) struct Worked(Duration);

impl Worked {
    pub(crate) fn now() -> Self {
        Self(so_far())
    }

    pub(crate) fn elapsed(&self) -> Duration {
        so_far().saturating_sub(self.0)
    }
}

#[cfg(unix)]
fn so_far() -> Duration {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `time` is ours to write to.
    let told = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
    assert_eq!(told, 0, "no clock");
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

/// Its thread clock is too coarse to time anything here.
#[cfg(not(unix))]
fn so_far() -> Duration {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed()
}
