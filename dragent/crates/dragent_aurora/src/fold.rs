//! Dragent's mark drawn large: a band of many threads that comes down from
//! the top, turns at its point, and turns again into the accent. Drawn once
//! for a size; only the sparks that run along the threads move.
//!
//! Places are in units of the mark's own drawing, 712 wide and 445 high;
//! the caller says how large a unit is and where the drawing goes.

use crate::{marks::to_line, Raster, Rgb};

type At = (f32, f32);

const THREADS: usize = 42;
/// The band's outer and inner edge where it turns, and where it ends.
const TIP: [At; 2] = [at(814.0, 512.0), at(606.0, 512.0)];
const TURN: [At; 2] = [at(389.0, 812.0), at(389.0, 670.0)];
/// It comes in along the mark's upper stroke, from beyond the top.
const IN: [At; 2] = [at(-461.0, -388.0), at(-461.0, -246.0)];
/// It leaves along the mark's short stroke, longer than in the mark.
const OUT: [At; 2] = [at(-85.0, 494.0), at(-142.0, 295.0)];
/// How far along the way in the threads come up out of nothing.
const FROM: f32 = 0.45;
/// How far along the way out they are gone.
const GONE: f32 = 0.36;

/// The part of the drawing that has anything in it: left, top, right, bottom.
pub const BOUNDS: [f32; 4] = [168.0, -112.0, 692.0, 420.0];
/// The middle of the glow around the turn, and how far it reaches.
pub const GLOW: (At, f32) = ((407.0, 374.0), 250.0);

/// From the icon's drawing (1024 square) to this one.
const fn at(x: f32, y: f32) -> At {
    (x * 0.66 + 150.0, y * 0.66 - 122.0)
}

/// The threads' colours, each from where a stretch begins to where it ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub coming: [Rgb; 2],
    pub going: [Rgb; 2],
    pub leaving: [Rgb; 2],
    /// Behind the threads: the page, so what is under the band stays hidden.
    pub page: Rgb,
}

fn mix(a: At, b: At, t: f32) -> At {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

fn blend(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|k| (a[k] as f32 + (b[k] as f32 - a[k] as f32) * t).round() as u8)
}

/// A gradient between two points, as (colour, alpha) at each.
struct Ink {
    from: At,
    to: At,
    colours: [Rgb; 2],
    alphas: [f32; 2],
}

impl Ink {
    fn at(&self, p: At) -> (Rgb, f32) {
        let (dx, dy) = (self.to.0 - self.from.0, self.to.1 - self.from.1);
        let t = ((p.0 - self.from.0) * dx + (p.1 - self.from.1) * dy) / (dx * dx + dy * dy);
        let t = t.clamp(0.0, 1.0);
        let alpha = self.alphas[0] + (self.alphas[1] - self.alphas[0]) * t;
        (blend(self.colours[0], self.colours[1], t), alpha)
    }
}

struct Canvas {
    raster: Raster,
    /// Pixels a unit.
    scale: f32,
}

impl Canvas {
    fn over(&mut self, x: i32, y: i32, rgb: Rgb, alpha: f32) {
        if alpha <= 0.002
            || x < 0
            || y < 0
            || x >= self.raster.width as i32
            || y >= self.raster.height as i32
        {
            return;
        }
        let i = (y as usize * self.raster.width as usize + x as usize) * 4;
        let pixel = &mut self.raster.pixels[i..i + 4];
        let under = pixel[3] as f32 / 255.0 * (1.0 - alpha);
        let whole = alpha + under;
        for k in 0..3 {
            pixel[k] = ((rgb[k] as f32 * alpha + pixel[k] as f32 * under) / whole).round() as u8;
        }
        pixel[3] = (whole * 255.0).round() as u8;
    }

    /// Fill between two edges, top to bottom, for every column they share.
    fn fill(&mut self, edges: [[At; 2]; 2], ink: &Ink) {
        let corners = [edges[0][0], edges[0][1], edges[1][1], edges[1][0]].map(|p| self.pixel(p));
        let first = corners
            .iter()
            .map(|p| p.0)
            .fold(f32::MAX, f32::min)
            .max(0.0) as i32;
        let last = corners
            .iter()
            .map(|p| p.0)
            .fold(f32::MIN, f32::max)
            .min(self.raster.width as f32) as i32;
        for x in first..last {
            let column = x as f32 + 0.5;
            let mut span = (f32::MAX, f32::MIN);
            for i in 0..4 {
                let (a, b) = (corners[i], corners[(i + 1) % 4]);
                if (a.0 - column) * (b.0 - column) < 0.0 {
                    let y = a.1 + (b.1 - a.1) * (column - a.0) / (b.0 - a.0);
                    span = (span.0.min(y), span.1.max(y));
                }
            }
            let bottom = span.1.min(self.raster.height as f32);
            for y in span.0.max(0.0).round() as i32..bottom.round() as i32 {
                let (rgb, alpha) = ink.at(self.unit(column, y as f32 + 0.5));
                self.over(x, y, rgb, alpha);
            }
        }
    }

    /// A thread, never steeper than it is wide.
    fn thread(&mut self, a: At, b: At, width: f32, ink: &Ink) {
        let (a, b) = (self.pixel(a), self.pixel(b));
        let (a, b) = if a.0 < b.0 { (a, b) } else { (b, a) };
        let slope = (b.1 - a.1) / (b.0 - a.0);
        let across = 1.0 / slope.hypot(1.0);
        // Never thinner than a pixel: paler instead.
        let half = (width * self.scale / 2.0).max(0.5);
        let strength = (width * self.scale).min(1.0);
        let reach = ((half + 0.5) / across).ceil() as i32;
        for x in a.0.max(0.0) as i32..b.0.min(self.raster.width as f32).ceil() as i32 {
            let column = x as f32 + 0.5;
            let middle = a.1 + (column - a.0) * slope;
            let (rgb, alpha) = ink.at(self.unit(column, middle));
            for y in middle as i32 - reach..=middle as i32 + reach {
                let far = (y as f32 + 0.5 - middle).abs() * across;
                self.over(
                    x,
                    y,
                    rgb,
                    alpha * strength * (half + 0.5 - far).clamp(0.0, 1.0),
                );
            }
        }
    }

    fn pixel(&self, p: At) -> At {
        (
            (p.0 - BOUNDS[0]) * self.scale,
            (p.1 - BOUNDS[1]) * self.scale,
        )
    }

    fn unit(&self, x: f32, y: f32) -> At {
        (x / self.scale + BOUNDS[0], y / self.scale + BOUNDS[1])
    }

    /// A stretch of the band between two of its edges.
    fn stretch(&mut self, from: [At; 2], to: [At; 2], ink: &Ink, behind: &Ink) {
        self.fill([from, to], behind);
        for i in 0..THREADS {
            let t = i as f32 / (THREADS - 1) as f32;
            let width = if i == 0 || i == THREADS - 1 {
                1.7
            } else {
                1.05
            };
            self.thread(mix(from[0], from[1], t), mix(to[0], to[1], t), width, ink);
        }
    }
}

/// The band, [`BOUNDS`] of it, at `scale` pixels a unit.
pub fn render(scale: f32, look: &Look) -> Raster {
    let size = |low: f32, high: f32| ((high - low) * scale).ceil().max(1.0) as u32;
    let (width, height) = (size(BOUNDS[0], BOUNDS[2]), size(BOUNDS[1], BOUNDS[3]));
    let pixels = vec![0u8; width as usize * height as usize * 4];
    let mut canvas = Canvas {
        raster: Raster {
            width,
            height,
            pixels,
        },
        scale,
    };
    let ink = |from, to, colours, alphas| Ink {
        from,
        to,
        colours,
        alphas,
    };
    let solid = |from, to| ink(from, to, [look.page; 2], [0.93; 2]);
    let last = mix(TURN[0], OUT[0], GONE);

    let going = ink(TIP[0], TURN[0], look.going, [1.0; 2]);
    canvas.stretch(TIP, TURN, &going, &solid(TIP[0], TURN[0]));
    let leaving = ink(TURN[0], last, look.leaving, [1.0, 0.0]);
    let warm = [blend(look.page, look.leaving[0], 0.22), look.page];
    let behind = ink(
        TURN[0],
        mix(TURN[0], OUT[0], GONE * 0.85),
        warm,
        [0.93, 0.0],
    );
    canvas.stretch(TURN, OUT, &leaving, &behind);
    let first = mix(IN[0], TIP[0], FROM);
    let coming = ink(first, TIP[0], look.coming, [0.0, 1.0]);
    let behind = ink(first, mix(first, TIP[0], 0.4), [look.page; 2], [0.0, 0.93]);
    canvas.stretch(IN, TIP, &coming, &behind);
    canvas.raster
}

/// A round glow, strongest in the middle, to be tinted: every channel says
/// how strong it is.
pub fn glow(side: u32) -> Raster {
    let middle = side as f32 / 2.0;
    let mut pixels = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let far = (x as f32 + 0.5 - middle).hypot(y as f32 + 0.5 - middle) / middle;
            let light = 1.0 - crate::smoothstep(0.0, 1.0, far);
            pixels.extend([(light * 255.0).round() as u8; 4]);
        }
    }
    Raster {
        width: side,
        height: side,
        pixels,
    }
}

/// A spark's size, in units, and how thick it is.
pub const SPARK: At = (42.0, 30.0);
const SPARK_WIDTH: f32 = 1.8;
/// Which threads have one, as parts of the band's width.
const RUNS: [f32; 5] = [0.12, 0.34, 0.56, 0.76, 0.97];
/// Seconds from the way in to the point.
const RUN: f32 = 8.5;

/// A spark lying along the way in, to be tinted like [`glow`].
pub fn spark(scale: f32) -> Raster {
    let (width, height) = (
        (SPARK.0 * scale).ceil() as u32,
        (SPARK.1 * scale).ceil() as u32,
    );
    let inset = SPARK_WIDTH;
    let (a, b) = (
        (inset, inset * 0.72),
        (SPARK.0 - inset, SPARK.1 - inset * 0.72),
    );
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let p = ((x as f32 + 0.5) / scale, (y as f32 + 0.5) / scale);
            let cover = ((SPARK_WIDTH / 2.0 - to_line(p, a, b)) * scale + 0.5).clamp(0.0, 1.0);
            // Brightest at its head.
            let head = 0.25 + 0.75 * (p.0 / SPARK.0);
            pixels.extend([(cover * head * 255.0).round() as u8; 4]);
        }
    }
    Raster {
        width,
        height,
        pixels,
    }
}

/// Where the sparks are after `time` seconds: the middle of each, and how
/// bright it is. They come up as the threads do and go out at the point.
pub fn sparks(time: f32) -> impl Iterator<Item = (At, f32)> {
    RUNS.iter().enumerate().map(move |(n, thread)| {
        let run = (time / RUN + n as f32 * 0.2).fract();
        let along = FROM + (0.96 - FROM) * run;
        let (from, to) = (mix(IN[0], IN[1], *thread), mix(TIP[0], TIP[1], *thread));
        let bright = crate::smoothstep(0.05, 0.3, run) * (1.0 - crate::smoothstep(0.9, 1.0, run));
        (mix(from, to, along), bright)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOOK: Look = Look {
        coming: [[140, 146, 156], [255, 255, 255]],
        going: [[164, 169, 179], [51, 54, 61]],
        leaving: [[242, 97, 45], [255, 154, 92]],
        page: [17, 17, 17],
    };

    #[test]
    fn it_has_the_marks_shape() {
        let band = render(1.0, &LOOK);
        let alpha = |x: f32, y: f32| {
            let (x, y) = ((x - BOUNDS[0]) as usize, (y - BOUNDS[1]) as usize);
            band.pixels[(y * band.width as usize + x) * 4 + 3]
        };
        assert!(alpha(620.0, 214.0) > 200, "its point");
        assert!(alpha(440.0, 350.0) > 200, "the way back");
        assert!(alpha(395.0, 370.0) > 150, "the turn");
        assert_eq!(alpha(400.0, 216.0), 0, "open inside");
        assert_eq!(alpha(680.0, 380.0), 0, "nothing beside it");
    }

    #[test]
    fn nothing_is_cut_off_at_its_bounds() {
        let band = render(1.0, &LOOK);
        let (w, h) = (band.width as usize, band.height as usize);
        let alpha = |x: usize, y: usize| band.pixels[(y * w + x) * 4 + 3];
        for x in 0..w {
            assert!(alpha(x, 0) < 8 && alpha(x, h - 1) < 8, "column {x}");
        }
        for y in 0..h {
            assert!(alpha(0, y) < 8 && alpha(w - 1, y) < 8, "row {y}");
        }
    }

    #[test]
    fn sparks_stay_on_the_way_in() {
        for tenth in 0..200 {
            for ((x, y), bright) in sparks(tenth as f32 / 10.0) {
                assert!((0.0..=1.0).contains(&bright));
                assert!(x < TIP[0].0 && y < TIP[0].1 + 1.0, "{x},{y}");
            }
        }
    }
}
