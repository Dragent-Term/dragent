//! The dictation shortcut: a tap starts and stops, holding it dictates until
//! it is let go. Escape throws a running dictation away.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use warpui::event::Event;
use warpui::AppContext;

use super::live;
use crate::settings::voice_settings::PressMode;

/// Longer than a tap.
const HOLD: Duration = Duration::from_millis(300);
/// A held key repeats sooner than this; what comes later is a new press.
const REPEAT: Duration = Duration::from_millis(700);

struct Press {
    since: Instant,
    last: Instant,
}

static PRESS: Mutex<Option<Press>> = Mutex::new(None);
static HELD: LazyLock<Arc<AtomicBool>> = LazyLock::new(Arc::default);

/// True while the shortcut is down.
#[cfg(not(target_family = "wasm"))]
pub(super) fn held() -> Arc<AtomicBool> {
    HELD.clone()
}

/// The shortcut came: true when it is a press, not a held key's repeat.
pub fn pressed() -> bool {
    pressed_at(Instant::now())
}

fn pressed_at(now: Instant) -> bool {
    let mut press = PRESS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(press) = press.as_mut().filter(|press| now - press.last < REPEAT) {
        press.last = now;
        return false;
    }
    *press = Some(Press { since: now, last: now });
    HELD.store(true, Ordering::Relaxed);
    true
}

/// The shortcut was let go: true when that ends the dictation.
fn released_at(now: Instant, mode: PressMode) -> bool {
    let press = PRESS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
    HELD.store(false, Ordering::Relaxed);
    press.is_some_and(|press| match mode {
        PressMode::Toggle => false,
        PressMode::Hold => true,
        PressMode::Auto => now - press.since >= HOLD,
    })
}

/// Sees every event before the app does.
pub fn see(event: &mut Event, _app: &mut AppContext) {
    match event {
        Event::KeyDown { keystroke, .. }
            if keystroke.key == "escape"
                && !(keystroke.cmd || keystroke.ctrl || keystroke.alt || keystroke.shift) =>
        {
            if live::cancel() {
                // Taken: it must not also close or stop what is behind.
                *event = Event::TypedCharacters { chars: String::new() };
            }
        }
        Event::ModifierStateChanged { modifiers, .. }
            if !(modifiers.cmd || modifiers.ctrl || modifiers.alt)
                && HELD.load(Ordering::Relaxed) =>
        {
            let mode = crate::settings::AppSettings::global().voice.press;
            if released_at(Instant::now(), mode) {
                live::finish();
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tap_toggles_and_a_hold_ends_when_let_go() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert!(pressed_at(at(0)));
        assert!(!released_at(at(120), PressMode::Auto));
        assert!(pressed_at(at(200)), "a second tap is a press");
        for repeat in [650, 700, 750, 1300] {
            assert!(!pressed_at(at(repeat)), "{repeat}");
        }
        assert!(released_at(at(1400), PressMode::Auto));
        assert!(!released_at(at(1500), PressMode::Hold), "let go already");
        assert!(pressed_at(at(1600)));
        assert!(released_at(at(1650), PressMode::Hold));
        assert!(pressed_at(at(1700)));
        assert!(!released_at(at(9000), PressMode::Toggle));
    }
}
