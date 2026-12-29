//! Shares the window's width between the main panes and the right sidebar
//! (its explorer and the editor beside it).
//!
//! The person's own widths are wishes: each is kept while there is room. When
//! the window gets narrower the sidebar gives way, so it never runs past the
//! window's edge and takes its buttons with it, and the panes stay usable.

use super::environment_panel::MIN_DOCKED_EDITOR_WIDTH;
use super::view::MIN_RIGHT_PANEL_WIDTH;

/// What the main panes keep while the sidebar can still narrow.
const MAIN_COMFORTABLE: f32 = 360.0;
/// What they keep once the sidebar is at its narrowest.
const MAIN_TIGHT: f32 = 240.0;

/// The sidebar's columns, as wished for or as they fit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Columns {
    pub tree: f32,
    /// 0 without an editor side.
    pub editor: f32,
}

impl Columns {
    pub(crate) fn total(self) -> f32 {
        self.tree + self.editor
    }

    fn least(self) -> f32 {
        if self.editor > 0.0 {
            MIN_RIGHT_PANEL_WIDTH + MIN_DOCKED_EDITOR_WIDTH
        } else {
            MIN_RIGHT_PANEL_WIDTH
        }
    }
}

/// The most the sidebar may take of `room` (the window right of the left
/// panel), given the narrowest it reads well at. Never more than `room`.
pub(crate) fn limit(room: f32, least: f32) -> f32 {
    let room = room.max(0.0);
    (room - MAIN_COMFORTABLE)
        .max(least.min(room - MAIN_TIGHT))
        .max(MIN_RIGHT_PANEL_WIDTH.min(room))
}

/// Whether the "select a file" pane has a place beside the explorer. It has
/// nothing to show, so it goes before anything else gets squeezed.
pub(crate) fn empty_editor_fits(room: f32) -> bool {
    room - MAIN_COMFORTABLE >= MIN_RIGHT_PANEL_WIDTH + MIN_DOCKED_EDITOR_WIDTH
}

/// `wished` narrowed to fit beside the main panes: the editor gives way
/// first, then the explorer, then both alike.
pub(crate) fn beside_panes(room: f32, wished: Columns) -> Columns {
    narrow(wished, limit(room, wished.least()))
}

/// The same for a page that takes both columns as one (Review, the browser).
pub(crate) fn single_page(room: f32, wished: Columns) -> Columns {
    narrow(wished, limit(room, MIN_DOCKED_EDITOR_WIDTH))
}

/// The explorer's width while the sidebar is expanded over the panes.
pub(crate) fn expanded_tree(room: f32, tree: f32) -> f32 {
    tree.min((room - MIN_DOCKED_EDITOR_WIDTH).max(MIN_RIGHT_PANEL_WIDTH))
        .min(room.max(0.0))
}

fn narrow(wished: Columns, limit: f32) -> Columns {
    let mut fit = wished;
    let mut over = fit.total() - limit;
    if over <= 0.0 {
        return fit;
    }
    let editor = over.min((fit.editor - MIN_DOCKED_EDITOR_WIDTH).max(0.0));
    fit.editor -= editor;
    over -= editor;
    let tree = over.min((fit.tree - MIN_RIGHT_PANEL_WIDTH).max(0.0));
    fit.tree -= tree;
    over -= tree;
    if over > 0.0 && fit.total() > 0.0 {
        let share = limit / fit.total();
        fit.tree *= share;
        fit.editor *= share;
    }
    fit
}

/// A column's width after its edge moved by `delta` (> 0 narrows it), within
/// `min..=max` and the `room` left for it. A column already squeezed below its
/// minimum stays as it is.
pub(crate) fn dragged(width: f32, delta: f32, min: f32, max: f32, room: f32) -> f32 {
    let max = max.min(room);
    if max < min {
        return width;
    }
    (width - delta).clamp(min, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WISHED: Columns = Columns {
        tree: 300.0,
        editor: 500.0,
    };

    #[test]
    fn a_wide_window_keeps_the_persons_widths() {
        assert_eq!(beside_panes(1400.0, WISHED), WISHED);
    }

    #[test]
    fn the_editor_gives_way_before_the_explorer() {
        let fit = beside_panes(1060.0, WISHED);
        assert_eq!((fit.tree, fit.editor), (300.0, 400.0));
        let fit = beside_panes(960.0, WISHED);
        assert_eq!((fit.tree, fit.editor), (280.0, 320.0));
    }

    #[test]
    fn the_sidebar_never_runs_past_the_window() {
        for wished in [
            WISHED,
            Columns { tree: 900.0, editor: 1100.0 },
            Columns { tree: 700.0, editor: 0.0 },
        ] {
            for room in 0..2000 {
                let room = room as f32;
                for fit in [beside_panes(room, wished), single_page(room, wished)] {
                    assert!(fit.total() <= room + 0.01, "{room}: {fit:?}");
                    assert!(fit.tree >= 0.0 && fit.editor >= 0.0);
                    let sidebar_at_least = MIN_RIGHT_PANEL_WIDTH.min(room);
                    assert!(fit.total() + 0.01 >= sidebar_at_least, "{room}: {fit:?}");
                    if room >= MIN_RIGHT_PANEL_WIDTH + MAIN_TIGHT {
                        assert!(room - fit.total() + 0.01 >= MAIN_TIGHT, "{room}: {fit:?}");
                    }
                }
                assert!(expanded_tree(room, wished.tree) <= room);
            }
        }
    }

    #[test]
    fn a_drag_stays_in_the_room_there_is() {
        assert_eq!(dragged(400.0, -500.0, 320.0, 900.0, 450.0), 450.0);
        assert_eq!(dragged(400.0, 500.0, 320.0, 900.0, 450.0), 320.0);
        // Squeezed below its minimum: the edge doesn't jump.
        assert_eq!(dragged(250.0, 5.0, 320.0, 900.0, 250.0), 250.0);
    }
}
