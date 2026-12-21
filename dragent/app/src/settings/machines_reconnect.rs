//! The bounded reconnect ladder for a saved machine whose connection dropped.
//!
//! When a connected machine goes away (network flap, sleep/wake, address
//! change), the store retries with [`next_delay`] backoff — 1s, 2s, 5s, 10s,
//! 30s, then every 60s — until the machine answers again. The ladder stops
//! when a failure is permanent (sign-in or host-key failures, and install
//! failures, never retry: see [`super::connect_errors`]), when the person
//! explicitly disconnects, or when the machine is removed. A successful
//! connection resets the ladder, so a later drop starts at 1s again.
//!
//! Sleep/wake and network changes are watched for in the background (see
//! [`ensure_watcher`]): the store forces an immediate ladder attempt when
//! the [`wake_generation`] moves, instead of waiting out the backoff.
use std::net::{IpAddr, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Once;
use std::time::{Duration, Instant, SystemTime};

/// How long to wait before attempt `attempt + 1` (attempts are 0-based):
/// 1s, 2s, 5s, 10s, 30s, then every 60s.
pub fn next_delay(attempt: u32) -> Duration {
    match attempt {
        0 => Duration::from_secs(1),
        1 => Duration::from_secs(2),
        2 => Duration::from_secs(5),
        3 => Duration::from_secs(10),
        4 => Duration::from_secs(30),
        _ => Duration::from_secs(60),
    }
}

/// When the next attempt for a ladder at `attempt` falls due, counted from
/// `now`.
pub fn next_due(now: Instant, attempt: u32) -> Instant {
    now + next_delay(attempt)
}

/// Whether the ladder should keep going: the machine still exists, the
/// person hasn't explicitly disconnected, the last failure wasn't permanent,
/// and no attempt is already in flight.
pub fn ladder_should_continue(
    machine_exists: bool,
    suspended: bool,
    permanent_failure: bool,
    attempt_in_flight: bool,
) -> bool {
    machine_exists && !suspended && !permanent_failure && !attempt_in_flight
}

/// Whether a due ladder (when one is armed) should fire an attempt now.
pub fn ladder_due(now: Instant, due: Option<Instant>) -> bool {
    due.is_some_and(|due| due <= now)
}

static WAKE_GENERATION: AtomicU64 = AtomicU64::new(0);
static WATCHER: Once = Once::new();

/// How many wake/network-change signals have been seen. The store compares
/// this on every poll tick; a change forces armed ladders to retry now.
pub fn wake_generation() -> u64 {
    WAKE_GENERATION.load(Ordering::Relaxed)
}

fn note_wake() {
    WAKE_GENERATION.fetch_add(1, Ordering::Relaxed);
}

/// Start watching for sleep/wake and network changes (once, process-wide).
/// Cheap and off the UI thread: a blocking observer on macOS plus a
/// two-second loop comparing wall and monotonic clocks and the egress
/// address, which detects sleep and network changes on every platform.
pub fn ensure_watcher() {
    WATCHER.call_once(|| {
        #[cfg(target_os = "macos")]
        macos_wake::install();
        let _ = std::thread::Builder::new()
            .name("machine-wake-watch".into())
            .spawn(watch_loop);
    });
}

fn egress_ip() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    socket.local_addr().ok().map(|addr| addr.ip())
}

fn watch_loop() {
    let mut last_mono = Instant::now();
    let mut last_wall = SystemTime::now();
    let mut last_ip = egress_ip();
    loop {
        std::thread::sleep(Duration::from_secs(2));
        let mono = Instant::now();
        let wall = SystemTime::now();
        let mono_elapsed = mono.duration_since(last_mono);
        // Sleep freezes the monotonic clock while the wall clock keeps
        // moving; a large disagreement between the two means we slept
        // (or the clock was reset).
        let jumped = match wall.duration_since(last_wall) {
            Ok(wall_elapsed) => {
                wall_elapsed > mono_elapsed + Duration::from_secs(10)
                    || mono_elapsed > wall_elapsed + Duration::from_secs(10)
            }
            Err(_) => true,
        };
        if jumped {
            note_wake();
        }
        let ip = egress_ip();
        if ip.is_some() && last_ip.is_some() && ip != last_ip {
            note_wake();
        }
        if ip.is_some() {
            last_ip = ip;
        }
        last_mono = mono;
        last_wall = wall;
    }
}

/// macOS wake delivery via a block observer on the workspace notification
/// center. The block and its token intentionally leak: the observer lives
/// for the process and only bumps an atomic.
#[cfg(target_os = "macos")]
mod macos_wake {
    use super::note_wake;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    pub(super) fn install() {
        use block2::RcBlock;
        use objc2_foundation::NSString;
        // SAFETY: plain AppKit messaging on borrowed singletons; nothing is
        // retained past the calls except the observer token, by design.
        unsafe {
            let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
            if workspace.is_null() {
                return;
            }
            let center: *mut AnyObject = msg_send![workspace, notificationCenter];
            if center.is_null() {
                return;
            }
            let name = NSString::from_str("NSWorkspaceDidWakeNotification");
            let block = RcBlock::new(|| note_wake());
            let _: *mut AnyObject = msg_send![center,
                addObserverForName: &*name
                object: std::ptr::null::<AnyObject>()
                queue: std::ptr::null::<AnyObject>()
                usingBlock: &*block];
            std::mem::forget(block);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_is_bounded_and_caps_at_sixty_seconds() {
        let delays: Vec<u64> = (0..9)
            .map(|attempt| next_delay(attempt).as_secs())
            .collect();
        assert_eq!(delays, vec![1, 2, 5, 10, 30, 60, 60, 60, 60]);
    }

    #[test]
    fn ladder_continues_only_while_wanted_possible_and_idle() {
        assert!(ladder_should_continue(true, false, false, false));
        // Explicit disconnect wins over everything.
        assert!(!ladder_should_continue(true, true, false, false));
        // Auth / host-key / install failures stop the ladder.
        assert!(!ladder_should_continue(true, false, true, false));
        // A removed machine stops it.
        assert!(!ladder_should_continue(false, false, false, false));
        // Never two attempts at once.
        assert!(!ladder_should_continue(true, false, false, true));
    }

    #[test]
    fn only_due_armed_ladders_fire() {
        let now = Instant::now();
        assert!(!ladder_due(now, None));
        assert!(!ladder_due(now, Some(now + Duration::from_secs(5))));
        assert!(ladder_due(now, Some(now)));
        assert!(ladder_due(now, Some(now - Duration::from_secs(5))));
    }

    #[test]
    fn wake_notes_advance_the_generation() {
        let before = wake_generation();
        note_wake();
        assert_eq!(wake_generation(), before + 1);
        // The egress probe never panics, online or off.
        let _ = egress_ip();
        ensure_watcher();
        ensure_watcher();
    }

    #[test]
    fn delays_count_from_the_failure() {
        let now = Instant::now();
        assert_eq!(next_due(now, 0), now + Duration::from_secs(1));
        assert_eq!(next_due(now, 4), now + Duration::from_secs(30));
        assert_eq!(next_due(now, 40), now + Duration::from_secs(60));
    }
}
