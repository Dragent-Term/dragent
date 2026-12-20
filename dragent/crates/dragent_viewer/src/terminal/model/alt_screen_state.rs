//! UI-side state for the alternate screen (selection, dirty tracking).

use dragent_terminal::CursorShape;

use super::selection::CellSelection;

/// Per-alt-screen UI metadata. The VT grid lives in the session [`Emulator`](dragent_terminal::Emulator).
#[derive(Clone, Debug, Default)]
pub struct AltScreenState {
    /// Monotonic paint generation — bumped when model signals alt output changed.
    pub paint_generation: u64,
    /// Cell-range selection overlay (Shift+drag or Select mouse mode).
    pub selection: Option<CellSelection>,
    /// Cursor shape the running app requested via DECSCUSR (`CSI n SP q`)
    /// for the currently displayed screen, re-derived from the owning
    /// emulator (per-screen in the emulator itself). `None` when the app
    /// set none (or reset it with DECSCUSR 0); painters fall back to the
    /// user preference then.
    pub app_cursor_shape: Option<CursorShape>,
    /// The primary screen's DECSCUSR shape, kept separately so exiting the
    /// alt screen restores it (and running blocks on the primary screen can
    /// honor an app-set shape while that app runs). `None` = user pref.
    pub primary_app_cursor_shape: Option<CursorShape>,
}

impl AltScreenState {
    pub fn bump_paint(&mut self) {
        self.paint_generation = self.paint_generation.wrapping_add(1);
    }

    pub fn clear_selection(&mut self) {
        self.selection = None;
    }
}
