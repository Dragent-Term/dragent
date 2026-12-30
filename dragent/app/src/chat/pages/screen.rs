//! The screen an open page is tried on: its pane, a computer's or a phone's,
//! and how large it is drawn.

use warpui::geometry::rect::RectF;
use warpui::geometry::vector::vec2f;

/// How wide a page finds a computer's screen and a phone's.
const COMPUTER: f32 = 1_280.0;
const PHONE: f32 = 390.0;
/// Around a phone.
const AROUND: f32 = 16.0;
const STEP: i8 = 25;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Screen {
    /// As wide as the pane happens to be.
    #[default]
    Pane,
    Computer,
    Phone,
}

/// How an open page is looked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sight {
    pub screen: Screen,
    /// In hundredths.
    pub zoom: u8,
}

impl Default for Sight {
    fn default() -> Self {
        Self { screen: Screen::Pane, zoom: 100 }
    }
}

impl Sight {
    /// `screen`, or the pane again when it is on that one.
    pub fn on(self, screen: Screen) -> Self {
        let screen = if self.screen == screen { Screen::Pane } else { screen };
        Self { screen, zoom: 100 }
    }

    /// Larger or smaller; as it was meant for 0.
    pub fn zoomed(self, by: i8) -> Self {
        let zoom = match by.signum() {
            0 => 100,
            by => self.zoom.saturating_add_signed(by * STEP).clamp(50, 200),
        };
        Self { zoom, ..self }
    }

    /// Where the page goes in `pane`, and how large it is drawn there.
    pub fn place(self, pane: RectF) -> (RectF, f32) {
        let zoom = f32::from(self.zoom) / 100.0;
        match self.screen {
            Screen::Pane => (pane, zoom),
            Screen::Computer => (pane, (pane.width() / COMPUTER).min(1.0) * zoom),
            Screen::Phone => {
                let width = (PHONE * zoom).min(pane.width() - AROUND * 2.0).max(1.0).round();
                let height = (pane.height() - AROUND * 2.0).max(1.0);
                let left = ((pane.width() - width) / 2.0).round();
                (RectF::new(pane.origin() + vec2f(left, AROUND), vec2f(width, height)), zoom)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(width: f32) -> RectF {
        RectF::new(vec2f(100.0, 50.0), vec2f(width, 800.0))
    }

    #[test]
    fn a_computers_screen_is_drawn_smaller_in_a_narrow_pane() {
        let sight = Sight::default().on(Screen::Computer);
        assert_eq!(sight.place(pane(640.0)), (pane(640.0), 0.5));
        assert_eq!(sight.place(pane(1_600.0)), (pane(1_600.0), 1.0));
        assert_eq!(sight.on(Screen::Computer), Sight::default());
    }

    #[test]
    fn a_phone_stands_in_the_middle() {
        let sight = Sight::default().on(Screen::Phone);
        let (at, zoom) = sight.place(pane(800.0));
        assert_eq!((at, zoom), (RectF::new(vec2f(305.0, 66.0), vec2f(390.0, 768.0)), 1.0));
        let (at, _) = sight.place(pane(360.0));
        assert_eq!(at.width(), 328.0);
    }

    #[test]
    fn zoom_goes_in_steps_and_stops() {
        let mut sight = Sight::default().zoomed(1);
        assert_eq!(sight.zoom, 125);
        for _ in 0..9 {
            sight = sight.zoomed(1);
        }
        assert_eq!(sight.zoom, 200);
        for _ in 0..9 {
            sight = sight.zoomed(-1);
        }
        assert_eq!((sight.zoom, sight.zoomed(0).zoom), (50, 100));
    }
}
