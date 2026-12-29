//! A field of terminal prompt marks (`>`), small and dim where it is dark,
//! large and in the accent where it is lit, so the light rolls across them
//! like hills. The marks never move; the light does.

use crate::{quiet, smoothstep, Frame, Raster, Zone};

/// Room each mark has, in points.
pub const PITCH: (f32, f32) = (22.0, 26.0);
/// Steps of size a mark is drawn in: each has its own [`mask`].
pub const STEPS: usize = 16;
/// Fainter marks than this aren't drawn: what is left behind a card is.
const FAINTEST: f32 = 0.055;

/// Where the field lies, and how it is lit.
pub struct Field<'a> {
    width: f32,
    height: f32,
    time: f32,
    zones: &'a [Zone],
    /// Points for one unit of the hills' pattern.
    unit: (f32, f32),
    /// The part of the height in which the marks come up out of the dark.
    rise: Option<(f32, f32)>,
    /// A clearing for words: its middle and how far it reaches, in points.
    clearing: Option<[(f32, f32); 2]>,
}

/// One mark: the tip of its upper stroke is at (`x`, `y - half height`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub x: f32,
    pub y: f32,
    /// How brightly it is lit, 0 to 1.
    pub level: f32,
}

impl Mark {
    /// Which [`mask`] draws it.
    pub fn step(&self) -> usize {
        ((self.level * (STEPS - 1) as f32).round() as usize).min(STEPS - 1)
    }

    /// How much of the accent it has: dim marks are grey.
    pub fn heat(&self) -> f32 {
        ((self.level - 0.42) / 0.4).clamp(0.0, 1.0)
    }

    pub fn alpha(&self) -> f32 {
        // They come up softly, so none pops in as the light moves.
        (0.25 + 0.75 * self.level) * smoothstep(FAINTEST, 0.14, self.level)
    }
}

impl<'a> Field<'a> {
    /// Hills along the foot of a start screen, under its stars.
    pub fn foot(frame: &Frame<'a>) -> Self {
        Self {
            width: frame.width,
            height: frame.height,
            time: frame.time,
            zones: frame.zones,
            unit: (frame.width.max(1.0) / 712.0, frame.height.max(1.0) / 445.0),
            rise: Some((0.42, 0.68)),
            clearing: None,
        }
    }

    /// The whole of a set-up screen but for a clearing where its words are.
    pub fn around(size: (f32, f32), time: f32, unit: f32, clearing: [(f32, f32); 2]) -> Self {
        Self {
            width: size.0,
            height: size.1,
            time,
            zones: &[],
            unit: (unit.max(0.01), unit.max(0.01)),
            rise: None,
            clearing: Some(clearing),
        }
    }

    /// How brightly the point (x, y) is lit. Can pass 1.
    pub fn level(&self, x: f32, y: f32) -> f32 {
        let down = y / self.height.max(1.0);
        let lift = self
            .rise
            .map_or(1.0, |(from, to)| smoothstep(from, to, down));
        if lift <= 0.0 || down <= 0.0 {
            return 0.0;
        }
        let clear = self.clearing.map_or(1.0, |[at, reach]| {
            let (dx, dy) = ((x - at.0) / reach.0, (y - at.1) / reach.1);
            (dx * dx + dy * dy - 0.55).clamp(0.0, 1.0)
        });
        if clear <= 0.0 {
            return 0.0;
        }
        let turn = std::f32::consts::TAU * self.time;
        let (u, v) = (x / self.unit.0, y / self.unit.1);
        let bend = 1.1 * (v * 0.013 + 0.5 + turn / 37.0).sin();
        let hills = 0.5 + 0.5 * (u * 0.0105 + bend + v * 0.009 + turn / 46.0).sin();
        let ripple = 0.92 + 0.08 * (u * 0.05 + v * 0.04 - turn / 7.0).sin();
        hills.powf(1.7) * down.powf(1.25) * 1.5 * ripple * lift * clear
    }

    /// Every mark there is to draw.
    pub fn marks(&self) -> Vec<Mark> {
        let mut marks = Vec::new();
        // Whole rows from the foot up: a cut one shows only at the top,
        // where it is dark.
        let mut y = self.height - PITCH.1 / 2.0;
        while y > 0.0 {
            let mut x = PITCH.0 / 3.0;
            while x < self.width {
                let level = self.level(x, y).min(1.0);
                if level >= FAINTEST {
                    let level = level * quiet(self.zones, x, y);
                    if level >= FAINTEST {
                        marks.push(Mark { x, y, level });
                    }
                }
                x += PITCH.0;
            }
            y -= PITCH.1;
        }
        marks
    }
}

/// Half a mark's height, and its stroke's width, in points.
fn shape(step: usize) -> (f32, f32) {
    let level = step as f32 / (STEPS - 1) as f32;
    (2.6 + 5.0 * level, 1.5 + 1.7 * level)
}

/// A mark's size in points, its strokes and a pixel of room included.
pub fn mask_size(step: usize) -> (f32, f32) {
    let (half, stroke) = shape(step);
    (
        (half * 1.15 + stroke + 2.0).ceil(),
        (half * 2.0 + stroke + 2.0).ceil(),
    )
}

/// The mark at `scale` pixels a point, to be tinted when drawn: every
/// channel says how much of the pixel it covers.
/// The tips of its strokes are `mask_size().1 / 2 ± half` down, just inside
/// its left edge.
pub fn mask(step: usize, scale: f32) -> Raster {
    let (half, stroke) = shape(step);
    let (w, h) = mask_size(step);
    let (width, height) = ((w * scale) as u32, (h * scale) as u32);
    let (left, middle) = (stroke / 2.0 + 1.0, h / 2.0);
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for py in 0..height {
        for px in 0..width {
            let x = (px as f32 + 0.5) / scale - left;
            // The lower stroke mirrors the upper one.
            let y = -((py as f32 + 0.5) / scale - middle).abs();
            let far = to_line((x, y), (0.0, -half), (half * 1.15, 0.0));
            let cover = ((stroke / 2.0 - far) * scale + 0.5).clamp(0.0, 1.0);
            pixels.extend([(cover * 255.0).round() as u8; 4]);
        }
    }
    Raster {
        width,
        height,
        pixels,
    }
}

/// How far `p` is from the line between `a` and `b`.
pub(crate) fn to_line(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let along = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    (p.0 - a.0 - along * dx).hypot(p.1 - a.1 - along * dy)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(time: f32, zones: &[Zone]) -> Frame<'_> {
        Frame {
            width: 1400.0,
            height: 900.0,
            time,
            zones,
            banner: None,
        }
    }

    #[test]
    fn the_hills_stay_at_the_foot_and_leave_the_sky_to_the_stars() {
        for time in [0.0, 9.0, 31.0, 77.0] {
            let marks = Field::foot(&frame(time, &[])).marks();
            assert!(marks.len() > 80, "{}", marks.len());
            assert!(marks.iter().all(|mark| mark.y > 900.0 * 0.42));
            assert!(
                marks.iter().any(|mark| mark.level > 0.8),
                "bright somewhere at {time}"
            );
        }
    }

    #[test]
    fn the_light_moves_and_the_marks_do_not() {
        let (now, later) = (frame(0.0, &[]), frame(8.0, &[]));
        let (now, later) = (Field::foot(&now).marks(), Field::foot(&later).marks());
        assert_ne!(now, later);
        for mark in later {
            let column = (mark.x - PITCH.0 / 3.0) / PITCH.0;
            assert!((column - column.round()).abs() < 0.01, "{}", mark.x);
        }
    }

    #[test]
    fn marks_are_dim_behind_cards_and_gone_behind_words() {
        let zone = [Zone {
            x0: 200.0,
            y0: 600.0,
            x1: 1200.0,
            y1: 900.0,
        }];
        let behind = |marks: &[Mark]| {
            marks
                .iter()
                .filter(|m| m.x > 220.0 && m.x < 1180.0 && m.y > 620.0)
                .count()
        };
        assert!(behind(&Field::foot(&frame(0.0, &[])).marks()) > 50);
        assert!(behind(&Field::foot(&frame(0.0, &zone)).marks()) < 10);
        let words = Field::around((1400.0, 900.0), 0.0, 2.0, [(250.0, 660.0), (660.0, 460.0)]);
        assert!(words
            .marks()
            .iter()
            .all(|m| (m.x - 250.0).hypot(m.y - 660.0) > 300.0));
        assert!(words.marks().len() > 100);
    }

    #[test]
    fn a_mask_is_a_prompt_mark() {
        for step in 0..STEPS {
            let mask = mask(step, 2.0);
            let (w, h) = (mask.width as usize, mask.height as usize);
            assert_eq!(mask.pixels.len(), w * h * 4);
            let alpha = |x: usize, y: usize| mask.pixels[(y * w + x) * 4 + 3];
            assert_eq!((alpha(0, 0), alpha(w - 1, 0), alpha(0, h / 2)), (0, 0, 0));
            assert!(
                (0..w).any(|x| alpha(x, h / 2) == 255),
                "its point, step {step}"
            );
        }
    }
}
