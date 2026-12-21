//! Width of the right sidebar while it shows the card grid (no tab open).
//!
//! With tabs open the sidebar is the explorer plus the editor side. The
//! card grid needs far less, so it keeps its own width: by default the
//! tabbed width, narrowed by dragging the sidebar's edge down to about the
//! cards themselves, and never wider than the tabbed width.

use warpui::elements::ResizableStateHandle;

/// Narrowest the card grid goes: two cards and their gap, plus a margin.
pub(crate) const MIN_CARDS_WIDTH: f32 = 280.0;

/// The card grid's width, given the tabbed sidebar's `full` width. Unset
/// (0) means the person never narrowed it: the tabbed width.
pub(crate) fn width(state: &ResizableStateHandle, full: f32) -> f32 {
    let saved = state.lock().ok().map(|state| state.size()).unwrap_or(0.0);
    resolve(saved, full)
}

fn resolve(saved: f32, full: f32) -> f32 {
    let max = full.max(MIN_CARDS_WIDTH);
    if saved <= 0.0 {
        max
    } else {
        saved.clamp(MIN_CARDS_WIDTH, max)
    }
}

/// Apply a drag of the sidebar's outer edge (`delta` > 0 moves it right,
/// narrowing the sidebar).
pub(crate) fn drag(state: &ResizableStateHandle, full: f32, delta: f32) {
    if let Ok(mut state) = state.lock() {
        let current = resolve(state.size(), full);
        let max = full.max(MIN_CARDS_WIDTH);
        state.set_size((current - delta).clamp(MIN_CARDS_WIDTH, max));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use warpui::elements::resizable_state_handle;

    #[test]
    fn unset_width_is_the_tabbed_width() {
        let state = resizable_state_handle(0.0);
        assert_eq!(width(&state, 620.0), 620.0);
    }

    #[test]
    fn dragging_narrows_down_to_the_cards_and_never_past_the_tabbed_width() {
        let state = resizable_state_handle(0.0);
        drag(&state, 620.0, 200.0);
        assert_eq!(width(&state, 620.0), 420.0);
        drag(&state, 620.0, 1000.0);
        assert_eq!(width(&state, 620.0), MIN_CARDS_WIDTH);
        drag(&state, 620.0, -2000.0);
        assert_eq!(width(&state, 620.0), 620.0);
    }

    #[test]
    fn a_narrowed_width_follows_a_smaller_tabbed_width() {
        let state = resizable_state_handle(500.0);
        assert_eq!(width(&state, 400.0), 400.0);
    }
}
