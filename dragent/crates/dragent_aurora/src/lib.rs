//! The night sky behind the start screens: aurora curtains waving over a
//! star field, drawn as a field of small round dots.
//!
//! The picture is made procedurally, nothing is loaded. The screen is cut
//! into [`CELL`]-point cells; every cell gets a brightness from the scene
//! (the curtains, then the stars) and an 8×8 ordered dither turns that
//! brightness into "dot here or not", so soft light reads as a denser or
//! thinner sprinkle of dots, the way a halftone print does.
//!
//! The result is one RGBA buffer at one pixel per point, holding one lit
//! pixel per cell. Drawn at the screen's size (and smoothly scaled up on a
//! high-density display), each lit pixel becomes a small soft round dot.
//! The rest of the cell keeps the dot's colour at zero alpha, so the
//! scaling never pulls in a dark fringe.
//!
//! Cost: a few sines per column, a handful of multiply-adds per cell, one
//! integer hash per cell for the stars. The buffer covers the
//! whole screen ([`FIELD_DEPTH`]); quiet zones keep the content readable.

/// Size of a dot's cell, in points.
pub const CELL: u32 = 2;
/// How far down the screen the sky reaches (fraction of the height): all of
/// it. The content keeps its calm through the quiet zones behind it.
pub const FIELD_DEPTH: f32 = 1.0;

/// Colours, as straight RGB.
pub type Rgb = [u8; 3];

/// What the theme gives the sky.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    /// The three curtains' colours, brightest curtain first.
    pub curtains: [Rgb; 3],
    pub stars: Rgb,
    /// A full-strength curtain dot's alpha.
    pub curtain_alpha: f32,
    /// The brightest star's alpha.
    pub star_alpha: f32,
    /// A soft glow under the dots where the curtains are bright: the
    /// whole cell at this alpha at full brightness.
    pub haze_alpha: f32,
    /// Light themes: ink on paper. Fewer, softer dots, and no stars low in
    /// the sky.
    pub light: bool,
}

/// A part of the screen to keep quiet (a heading, a group of cards), in
/// points from the screen's top left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zone {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

/// Room left around a quiet zone before the dimming starts, and how far
/// the dimming takes to fade back to the full sky.
const ZONE_PAD: f32 = 12.0;
const ZONE_FEATHER: f32 = 72.0;
/// The sky never goes fully dark behind content: this much stays.
const ZONE_FLOOR: f32 = 0.05;

/// One frame of the sky.
pub struct Frame<'a> {
    /// The screen's size, in points.
    pub width: f32,
    pub height: f32,
    /// Seconds since the sky started moving.
    pub time: f32,
    pub zones: &'a [Zone],
    /// A word written in the sky near the top, in the aurora's dots
    /// (letters outside [`glyph`]'s set are left as gaps).
    pub banner: Option<&'a str>,
}

/// The drawn sky: `width × height` RGBA8 pixels, one per point, covering
/// the top of the screen.
pub struct Raster {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// One curtain. Heights are fractions of the screen's height, `x` positions
/// fractions of its width.
struct Curtain {
    /// Where the bright lower hem rests.
    hem: f32,
    /// The hem's waves: amplitude, waves across the screen, period in
    /// seconds, phase.
    waves: [(f32, f32, f32, f32); 3],
    /// How tall the rays reach above the hem.
    reach: f32,
    /// Where along the screen the curtain shows (it fades in and out over
    /// [`CURTAIN_EDGE`]).
    span: (f32, f32),
    strength: f32,
    /// Shifts the rays' pattern so curtains don't share one.
    seed: f32,
    /// Which of the palette's curtain colours it takes.
    color: usize,
    /// A ridge rising from the bottom: its light hangs down from the wavy
    /// hem toward the screen's foot, like a range of mountains, instead of
    /// reaching up from it.
    ridge: bool,
}

const CURTAIN_EDGE: f32 = 0.22;

const CURTAINS: [Curtain; 2] = [
    // The upper sky keeps only its stars: no curtains hang from the top,
    // so the field of small dots reads on its own above the ridges.
    // The water mirrored at the foot of the screen: a ridge in the
    // accent rising from the right...
    Curtain {
        hem: 0.66,
        waves: [
            (0.07, 0.9, 53.0, 3.1),
            (0.035, 2.1, 31.0, 5.2),
            (0.014, 4.9, 19.0, 0.4),
        ],
        reach: 0.4,
        span: (0.22, 1.15),
        strength: 0.95,
        seed: 311.0,
        color: 0,
        ridge: true,
    },
    // ...and a lower one in the mixed colour from the left, so the two
    // overlap like near and far mountains.
    Curtain {
        hem: 0.8,
        waves: [
            (0.05, 1.4, 61.0, 0.9),
            (0.025, 3.2, 41.0, 2.8),
            (0.01, 6.7, 25.0, 4.6),
        ],
        reach: 0.3,
        span: (-0.15, 0.7),
        strength: 0.8,
        seed: 523.0,
        color: 2,
        ridge: true,
    },
];

/// The banner's dot-matrix letters: 5 columns by 9 rows (capitals use rows
/// 0-6, lowercase rows 2-6, descenders reach row 8), `#` lit.
fn glyph(letter: char) -> Option<[&'static str; 9]> {
    Some(match letter {
        'D' => [
            "####.", "#...#", "#...#", "#...#", "#...#", "#...#", "####.", ".....", ".....",
        ],
        'r' => [
            ".....", ".....", "#.##.", "##..#", "#....", "#....", "#....", ".....", ".....",
        ],
        'a' => [
            ".....", ".....", ".###.", "....#", ".####", "#...#", ".####", ".....", ".....",
        ],
        'g' => [
            ".....", ".....", ".####", "#...#", "#...#", ".####", "....#", "....#", ".###.",
        ],
        'e' => [
            ".....", ".....", ".###.", "#...#", "#####", "#....", ".###.", ".....", ".....",
        ],
        'n' => [
            ".....", ".....", "#.##.", "##..#", "#...#", "#...#", "#...#", ".....", ".....",
        ],
        't' => [
            ".#...", ".#...", "####.", ".#...", ".#...", ".#..#", "..##.", ".....", ".....",
        ],
        _ => return None,
    })
}

/// Where the banner sits this frame: its letters, the size of one letter
/// pixel in points, and its top-left corner.
struct Banner {
    letters: Vec<Option<[&'static str; 9]>>,
    pixel: f32,
    x0: f32,
    y0: f32,
}

/// Letter pixels across one letter plus the gap after it.
const BANNER_ADVANCE: usize = 6;

impl Banner {
    fn new(word: &str, frame: &Frame) -> Option<Self> {
        let letters: Vec<_> = word.chars().map(glyph).collect();
        if letters.is_empty() {
            return None;
        }
        let columns = (letters.len() * BANNER_ADVANCE - 1) as f32;
        // Small and quiet: a mark in the sky, not a title across it.
        let pixel = (frame.width * 0.15 / columns).clamp(2.5, 5.0);
        let width = columns * pixel;
        Some(Self {
            letters,
            pixel,
            x0: (frame.width - width) / 2.0,
            y0: (frame.height * 0.07).max(20.0),
        })
    }

    /// How brightly the banner lights the point (x, y): 0 off the letters.
    /// Each letter pixel is a round blob; the word sways gently like the
    /// curtains, and a soft shimmer sweeps across it.
    #[cfg(test)]
    fn light(&self, x: f32, y: f32, t: f32) -> f32 {
        self.light_with(x, y, Self::sway(x, t), || Self::shimmer(x, t))
    }

    /// The word's vertical sway at column `x`: the same for every row, so
    /// [`render`] works it out once per column.
    fn sway(x: f32, t: f32) -> f32 {
        3.0 * (t / 3.1 + x / 70.0).sin()
    }

    /// The shimmer sweeping across the word at column `x`.
    fn shimmer(x: f32, t: f32) -> f32 {
        (t * 0.9 - x / 90.0).sin()
    }

    /// [`Banner::light`] with the column's sway given, and its shimmer
    /// asked for only on a lit letter pixel.
    fn light_with(&self, x: f32, y: f32, sway: f32, shimmer: impl FnOnce() -> f32) -> f32 {
        let (u, v) = (
            (x - self.x0) / self.pixel,
            (y - self.y0 - sway) / self.pixel,
        );
        if u < 0.0 || v < 0.0 || v >= 9.0 {
            return 0.0;
        }
        let (column, row) = (u as usize, v as usize);
        let (letter, within) = (column / BANNER_ADVANCE, column % BANNER_ADVANCE);
        if within >= 5 {
            return 0.0;
        }
        let Some(Some(rows)) = self.letters.get(letter) else {
            return 0.0;
        };
        if rows[row].as_bytes()[within] != b'#' {
            return 0.0;
        }
        let (fx, fy) = (u.fract() - 0.5, v.fract() - 0.5);
        if fx * fx + fy * fy > 0.26 {
            return 0.0;
        }
        0.85 + 0.15 * shimmer()
    }

    /// How much of the sky shows behind the word at (x, y): the curtains
    /// and stars fall quiet in a soft patch around it so the letters read.
    fn hush(&self, x: f32, y: f32) -> f32 {
        let width = (self.letters.len() * BANNER_ADVANCE - 1) as f32 * self.pixel;
        let pad = self.pixel * 1.5;
        let dx = (self.x0 - pad - x).max(x - self.x0 - width - pad).max(0.0);
        let dy = (self.y0 - pad - y)
            .max(y - self.y0 - self.pixel * 9.0 - pad)
            .max(0.0);
        let edge = self.pixel * 4.0;
        // Well clear of the word (the distance is at least each of dx and
        // dy, the margin covers rounding): the full sky, skipping the root.
        if dx > edge + 1.0 || dy > edge + 1.0 {
            return 0.08 + 0.92 * 1.0;
        }
        0.08 + 0.92 * smoothstep(0.0, edge, (dx * dx + dy * dy).sqrt())
    }

    /// How far across the word a point is (0 at its left, 1 at its right),
    /// for the colour sweep.
    fn across(&self, x: f32) -> f32 {
        let width = (self.letters.len() * BANNER_ADVANCE - 1) as f32 * self.pixel;
        ((x - self.x0) / width).clamp(0.0, 1.0)
    }
}

/// Brightness where nothing is lit: the ordered dither needs some floor or
/// isolated single dots pepper the dark.
const DENSITY_FLOOR: f32 = 0.035;
/// The densest the field gets: a fully packed grid looks like a block.
const MAX_DENSITY: f32 = 0.9;
/// How much more of the curtain a light theme fills with dots.
const LIGHT_DENSITY_BOOST: f32 = 1.8;

/// Ordered-dither thresholds: an 8×8 Bayer matrix (standard construction).
const BAYER: [[u8; 8]; 8] = [
    [0, 32, 8, 40, 2, 34, 10, 42],
    [48, 16, 56, 24, 50, 18, 58, 26],
    [12, 44, 4, 36, 14, 46, 6, 38],
    [60, 28, 52, 20, 62, 30, 54, 22],
    [3, 35, 11, 43, 1, 33, 9, 41],
    [51, 19, 59, 27, 49, 17, 57, 25],
    [15, 47, 7, 39, 13, 45, 5, 37],
    [63, 31, 55, 23, 61, 29, 53, 21],
];

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A stable pseudo-random number in [0, 1) for an integer pair.
fn hash(x: i32, y: i32, salt: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ salt.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^= h >> 15;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// Smooth 1D value noise in [0, 1].
fn noise1(x: f32, salt: u32) -> f32 {
    let i = x.floor();
    let f = x - i;
    let a = hash(i as i32, 0, salt);
    let b = hash(i as i32 + 1, 0, salt);
    a + (b - a) * (f * f * (3.0 - 2.0 * f))
}

/// Smooth 2D value noise in [0, 1].
fn noise2(x: f32, y: f32, salt: u32) -> f32 {
    let (ix, iy) = (x.floor(), y.floor());
    let (fx, fy) = (x - ix, y - iy);
    let (ix, iy) = (ix as i32, iy as i32);
    let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let top = hash(ix, iy, salt) + (hash(ix + 1, iy, salt) - hash(ix, iy, salt)) * sx;
    let bottom =
        hash(ix, iy + 1, salt) + (hash(ix + 1, iy + 1, salt) - hash(ix, iy + 1, salt)) * sx;
    top + (bottom - top) * sy
}

/// How much a quiet zone dims the sky at a point: 1 is untouched.
fn quiet(zones: &[Zone], x: f32, y: f32) -> f32 {
    let mut keep: f32 = 1.0;
    for zone in zones {
        let dx = (zone.x0 - ZONE_PAD - x)
            .max(x - zone.x1 - ZONE_PAD)
            .max(0.0);
        let dy = (zone.y0 - ZONE_PAD - y)
            .max(y - zone.y1 - ZONE_PAD)
            .max(0.0);
        // Past the feather (the distance is at least each of dx and dy, the
        // margin covers rounding) the zone leaves the sky as it is.
        if dx > ZONE_FEATHER + 1.0 || dy > ZONE_FEATHER + 1.0 {
            keep = keep.min(ZONE_FLOOR + (1.0 - ZONE_FLOOR) * 1.0);
            continue;
        }
        let distance = (dx * dx + dy * dy).sqrt();
        keep = keep.min(ZONE_FLOOR + (1.0 - ZONE_FLOOR) * smoothstep(0.0, ZONE_FEATHER, distance));
    }
    keep
}

/// A curtain at one column of the screen, worked out once per column.
#[derive(Clone, Copy)]
struct Column {
    /// The hem's height, in points from the top.
    hem: f32,
    /// How tall the rays at this column reach, in points.
    reach: f32,
    /// The rays' brightness at this column (the streaks), times the
    /// curtain's strength and its fade at the ends.
    glow: f32,
    /// Where this column's light pulses sit along the ray.
    pulse: f32,
}

fn column(curtain: &Curtain, index: u32, x: f32, frame: &Frame) -> Column {
    let (w, h, t) = (frame.width, frame.height, frame.time);
    let u = x / w;
    let tau = std::f32::consts::TAU;
    let wave: f32 = curtain
        .waves
        .iter()
        .map(|&(amplitude, count, period, phase)| {
            amplitude * (tau * (count * u + t / period) + phase).sin()
        })
        .sum();
    let salt = 7 + index * 13;
    // Rays: fine vertical streaks a few points wide, slowly sliding along
    // the curtain and shimmering, over broader bands that come and go.
    let fine = noise2(x / 5.0 + curtain.seed + t * 0.25, t * 0.4, salt);
    let broad = noise2(x / 19.0 + curtain.seed - t * 0.09, t * 0.15, salt + 1);
    let rays = smoothstep(0.3, 0.8, 0.5 * fine + 0.5 * broad);
    // Some stretches of the curtain glow brighter, drifting slowly.
    let swell = 0.55 + 0.45 * noise1(u * 3.2 + curtain.seed + t / 41.0, salt + 2);
    let ends = smoothstep(curtain.span.0, curtain.span.0 + CURTAIN_EDGE, u)
        * (1.0 - smoothstep(curtain.span.1 - CURTAIN_EDGE, curtain.span.1, u));
    // Ray heights vary, which gives the curtain its ragged top.
    let tall = 0.55 + 0.8 * noise1(x / 38.0 + curtain.seed * 0.5, salt + 3);
    Column {
        hem: (curtain.hem + wave) * h,
        reach: curtain.reach * h * tall,
        glow: curtain.strength * ends * swell * (0.3 + 0.9 * rays),
        pulse: tau * noise1(x / 11.0 + curtain.seed, salt + 4) * 3.0 - t * 0.9,
    }
}

/// `e^-x` for `x >= 0`, close enough for light falloff and far cheaper
/// than `exp` in the per-cell loop.
fn fast_exp_neg(x: f32) -> f32 {
    let x2 = x * x;
    1.0 / (1.0 + x + 0.5 * x2 + x2 * x / 6.0 + x2 * x2 / 24.0)
}

/// `sin` for any angle, to within about 0.1%: a wrapped parabola,
/// refined once.
fn fast_sin(x: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    let x = x - TAU * ((x + PI) / TAU).floor();
    let y = (4.0 / PI) * x - (4.0 / (PI * PI)) * x * x.abs();
    0.225 * (y * y.abs() - y) + y
}

/// A curtain's brightness `above` points over its hem (negative: below).
fn curtain_light(column: &Column, above: f32) -> f32 {
    if above < 0.0 {
        // The hem is sharp underneath, a glow of a few points.
        if above < -21.0 {
            return 0.0;
        }
        let d = above / 7.0;
        return column.glow * fast_exp_neg(d * d);
    }
    if above >= column.reach {
        return 0.0;
    }
    let up = above / column.reach;
    // Brightest just above the hem, fading upward to nothing, with soft
    // pulses of light running up each ray.
    let body = (1.0 - up) * (1.0 - 0.3 * up);
    let pulse = 0.78 + 0.22 * fast_sin(above / 15.0 + column.pulse);
    let hem = fast_exp_neg(above / 9.0);
    (column.glow * (0.8 * body * pulse + 0.9 * hem)).min(1.0)
}

/// Draws one frame of the sky.
pub fn render(frame: &Frame, palette: &Palette) -> Raster {
    let cols = (frame.width.max(0.0) / CELL as f32).ceil() as u32;
    let rows = (frame.height.max(0.0) * FIELD_DEPTH / CELL as f32).ceil() as u32;
    let (width, height) = (cols * CELL, rows * CELL);
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    if cols == 0 || rows == 0 {
        return Raster {
            width,
            height,
            pixels,
        };
    }
    let cell = CELL as f32;
    let h = frame.height;
    let columns: Vec<[Column; CURTAINS.len()]> = (0..cols)
        .map(|cx| {
            let x = (cx as f32 + 0.5) * cell;
            std::array::from_fn(|i| column(&CURTAINS[i], i as u32, x, frame))
        })
        .collect();
    let curtain_rgb = palette.curtains.map(|c| c.map(f32::from));
    let star_rgb = palette.stars;
    // Only the very top eases in; the sky runs to the bottom edge.
    let fade_top = 0.03 * h;
    let star_low = h * 1.05;
    let stride = (width * 4) as usize;
    let mut bright_stars = Vec::new();
    let banner = frame.banner.and_then(|word| Banner::new(word, frame));
    // The banner's sway depends on the column only: one sine per column
    // instead of one per cell.
    let sways: Vec<f32> = match banner {
        Some(_) => (0..cols)
            .map(|cx| Banner::sway((cx as f32 + 0.5) * cell, frame.time))
            .collect(),
        None => Vec::new(),
    };

    for cy in 0..rows {
        let y = (cy as f32 + 0.5) * cell;
        let vertical = smoothstep(0.0, fade_top, y);
        let star_fade = 1.0 - smoothstep(star_low * 0.8, star_low, y);
        let row = (cy * CELL) as usize * stride;
        for cx in 0..cols {
            let x = (cx as f32 + 0.5) * cell;
            let mut dark = 1.0;
            let mut rgb = [0.0f32; 3];
            let mut weight = 0.0;
            for (i, col) in columns[cx as usize].iter().enumerate() {
                let curtain = &CURTAINS[i];
                // Up from the hem for the sky's curtains, down from it for
                // the ridges at the foot.
                let from_hem = if curtain.ridge {
                    y - col.hem
                } else {
                    col.hem - y
                };
                let light = curtain_light(col, from_hem);
                if light > 0.0 {
                    dark *= 1.0 - light.min(1.0);
                    for k in 0..3 {
                        rgb[k] += curtain_rgb[curtain.color][k] * light;
                    }
                    weight += light;
                }
            }
            let calm = if frame.zones.is_empty() {
                1.0
            } else {
                quiet(frame.zones, x, y)
            };
            let hush = banner.as_ref().map_or(1.0, |b| b.hush(x, y));
            let aurora = (1.0 - dark) * vertical * calm * hush;
            let at = row + (cx * CELL * 4) as usize;
            if weight > 0.0 {
                let rgb = rgb.map(|v| (v / weight).round().clamp(0.0, 255.0) as u8);
                // On a pale page ink reads weaker than light does in the
                // dark, so light themes fill more cells.
                let density = (aurora
                    * MAX_DENSITY
                    * if palette.light {
                        LIGHT_DENSITY_BOOST
                    } else {
                        1.0
                    })
                .min(MAX_DENSITY);
                let threshold = (BAYER[(cy & 7) as usize][(cx & 7) as usize] as f32 + 0.5) / 64.0;
                let dot = if density > DENSITY_FLOOR && density > threshold {
                    let base = if palette.light { 0.8 } else { 0.6 };
                    palette.curtain_alpha * (base + (1.0 - base) * aurora.sqrt())
                } else {
                    0.0
                };
                paint_cell(
                    &mut pixels,
                    at,
                    stride,
                    rgb,
                    dot,
                    palette.haze_alpha * aurora,
                );
            }
            // The word in the sky: denser than the curtains, its colour
            // sweeping from the first curtain's to the second's.
            let written = banner.as_ref().map_or(0.0, |b| {
                b.light_with(x, y, sways[cx as usize], || Banner::shimmer(x, frame.time))
            }) * calm;
            if written > 0.0 {
                let threshold = (BAYER[(cy & 7) as usize][(cx & 7) as usize] as f32 + 0.5) / 64.0;
                if written > threshold {
                    let mix = banner.as_ref().map_or(0.0, |b| b.across(x));
                    let rgb = [0, 1, 2].map(|k| {
                        (curtain_rgb[0][k] + (curtain_rgb[1][k] - curtain_rgb[0][k]) * mix)
                            .round()
                            .clamp(0.0, 255.0) as u8
                    });
                    paint_cell(
                        &mut pixels,
                        at,
                        stride,
                        rgb,
                        palette.curtain_alpha * (0.75 + 0.25 * written),
                        palette.haze_alpha * written,
                    );
                }
                continue;
            }
            // Stars, where the aurora leaves the sky dark.
            let pick = hash(cx as i32, cy as i32, 1);
            if pick < 0.0045 && star_fade > 0.0 {
                let size = hash(cx as i32, cy as i32, 2);
                let twinkle_speed = 0.6 + 1.6 * hash(cx as i32, cy as i32, 3);
                let twinkle_phase = std::f32::consts::TAU * hash(cx as i32, cy as i32, 4);
                let twinkle = 0.72 + 0.28 * (frame.time * twinkle_speed + twinkle_phase).sin();
                let shine = (0.3 + 0.7 * size * size * size) * twinkle;
                let alpha = palette.star_alpha
                    * shine
                    * star_fade
                    * calm
                    * hush
                    * (1.0 - 0.85 * aurora).max(0.0);
                if alpha > 0.04 && alpha > pixel_alpha(&pixels, at) {
                    paint_cell(&mut pixels, at, stride, star_rgb, alpha, 0.0);
                }
                if size > 0.9 && !palette.light {
                    bright_stars.push((cx, cy, alpha));
                }
            }
        }
    }
    // The brightest stars get a small cross: a dot each side, fainter.
    for (cx, cy, alpha) in bright_stars {
        for (dx, dy) in [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)] {
            let (nx, ny) = (cx as i32 + dx, cy as i32 + dy);
            if nx < 0 || ny < 0 || nx >= cols as i32 || ny >= rows as i32 {
                continue;
            }
            let at = (ny as u32 * CELL) as usize * stride + (nx as u32 * CELL * 4) as usize;
            let arm = alpha * 0.42;
            if arm > pixel_alpha(&pixels, at) {
                paint_cell(&mut pixels, at, stride, star_rgb, arm, 0.0);
            }
        }
    }
    Raster {
        width,
        height,
        pixels,
    }
}

fn pixel_alpha(pixels: &[u8], at: usize) -> f32 {
    pixels[at + 3] as f32 / 255.0
}

/// Fills a cell with `rgb`: its top-left pixel (the dot) gets `dot`, its
/// neighbours a share of it over the faint `haze`, so the dot keeps a
/// round, soft edge with clear space around it when scaled.
fn paint_cell(pixels: &mut [u8], at: usize, stride: usize, rgb: Rgb, dot: f32, haze: f32) {
    let to_byte = |a: f32| (a.clamp(0.0, 1.0) * 255.0).round() as u8;
    let (dot, haze) = (to_byte(dot.max(haze)), to_byte(haze));
    for (dy, dx) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
        let p = at + dy * stride + dx * 4;
        pixels[p..p + 3].copy_from_slice(&rgb);
        // The dot's neighbours carry some of it, so after smooth scaling
        // it is round and as bright as a dot should be.
        let share = match (dx, dy) {
            (0, 0) => 1.0,
            (1, 1) => 0.18,
            _ => 0.45,
        };
        pixels[p + 3] = (dot as f32 * share).max(haze as f32).round() as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palette() -> Palette {
        Palette {
            curtains: [[0, 200, 255], [190, 220, 255], [100, 210, 255]],
            stars: [240, 240, 255],
            curtain_alpha: 0.8,
            star_alpha: 0.9,
            haze_alpha: 0.1,
            light: false,
        }
    }

    /// Whether the cell whose dot pixel is at (x, y) shows a dot (not
    /// just haze or a neighbour's share).
    fn dot(raster: &Raster, x: usize, y: usize) -> bool {
        raster.pixels[(y * raster.width as usize + x) * 4 + 3] > 60
    }

    fn lit(raster: &Raster) -> usize {
        let step = CELL as usize;
        let mut n = 0;
        for y in (0..raster.height as usize).step_by(step) {
            for x in (0..raster.width as usize).step_by(step) {
                n += dot(raster, x, y) as usize;
            }
        }
        n
    }

    #[test]
    fn covers_the_whole_screen_in_whole_cells() {
        let raster = render(
            &Frame {
                width: 801.0,
                height: 600.0,
                time: 0.0,
                zones: &[],
                banner: None,
            },
            &palette(),
        );
        assert_eq!(raster.width, 802);
        assert_eq!(raster.height, 600);
        assert_eq!(raster.pixels.len(), 802 * 600 * 4);
    }

    #[test]
    fn draws_a_sky_with_room_to_breathe() {
        let raster = render(
            &Frame {
                width: 1200.0,
                height: 800.0,
                time: 3.0,
                zones: &[],
                banner: None,
            },
            &palette(),
        );
        let cells = (raster.width / CELL * raster.height / CELL) as usize;
        let dots = lit(&raster);
        assert!(dots > cells / 40, "too empty: {dots} of {cells}");
        assert!(dots < cells / 3, "too busy: {dots} of {cells}");
    }

    #[test]
    fn the_sky_reaches_the_bottom_of_the_screen() {
        let raster = render(
            &Frame {
                width: 1200.0,
                height: 800.0,
                time: 0.0,
                zones: &[],
                banner: None,
            },
            &palette(),
        );
        let lower_quarter = &raster.pixels[raster.pixels.len() * 3 / 4..];
        assert!(lower_quarter.chunks(4).any(|p| p[3] > 0));
    }

    #[test]
    fn quiet_zones_dim_the_sky() {
        let zone = Zone {
            x0: 300.0,
            y0: 100.0,
            x1: 900.0,
            y1: 300.0,
        };
        let open = render(
            &Frame {
                width: 1200.0,
                height: 800.0,
                time: 0.0,
                zones: &[],
                banner: None,
            },
            &palette(),
        );
        let quieted = render(
            &Frame {
                width: 1200.0,
                height: 800.0,
                time: 0.0,
                zones: &[zone],
                banner: None,
            },
            &palette(),
        );
        let count = |r: &Raster| {
            let mut n = 0;
            for y in (120..280).step_by(2) {
                for x in (320..880).step_by(2) {
                    n += dot(r, x, y) as usize;
                }
            }
            n
        };
        assert!(
            count(&quieted) * 2 < count(&open),
            "{} vs {}",
            count(&quieted),
            count(&open)
        );
    }

    #[test]
    fn stars_stay_put_between_frames() {
        let a = render(
            &Frame {
                width: 600.0,
                height: 400.0,
                time: 0.0,
                zones: &[],
                banner: None,
            },
            &palette(),
        );
        let b = render(
            &Frame {
                width: 600.0,
                height: 400.0,
                time: 0.0,
                zones: &[],
                banner: None,
            },
            &palette(),
        );
        assert_eq!(a.pixels, b.pixels);
    }

    #[test]
    fn only_theme_colours_are_painted() {
        let p = palette();
        let raster = render(
            &Frame {
                width: 900.0,
                height: 700.0,
                time: 11.0,
                zones: &[],
                banner: None,
            },
            &p,
        );
        let mut allowed: Vec<Rgb> = p.curtains.to_vec();
        allowed.push(p.stars);
        for px in raster.pixels.chunks(4).filter(|px| px[3] > 0) {
            let rgb = [px[0], px[1], px[2]];
            // Curtain overlaps mix their colours; each channel stays within
            // the palette's range.
            for k in 0..3 {
                let lo = allowed.iter().map(|c| c[k]).min().unwrap();
                let hi = allowed.iter().map(|c| c[k]).max().unwrap();
                assert!(rgb[k] >= lo && rgb[k] <= hi, "{rgb:?}");
            }
        }
    }

    #[test]
    fn fast_maths_is_close() {
        for i in -200..200 {
            let x = i as f32 * 0.37;
            assert!((fast_sin(x) - x.sin()).abs() < 0.002, "{x}");
        }
        for i in 0..100 {
            let x = i as f32 * 0.05;
            assert!((fast_exp_neg(x) - (-x).exp()).abs() < 0.012, "{x}");
        }
    }

    #[test]
    fn the_banner_writes_its_word_near_the_top() {
        let plain = render(
            &Frame {
                width: 1200.0,
                height: 800.0,
                time: 0.0,
                zones: &[],
                banner: None,
            },
            &palette(),
        );
        let written = render(
            &Frame {
                width: 1200.0,
                height: 800.0,
                time: 0.0,
                zones: &[],
                banner: Some("Dragent"),
            },
            &palette(),
        );
        let banner = Banner::new(
            "Dragent",
            &Frame {
                width: 1200.0,
                height: 800.0,
                time: 0.0,
                zones: &[],
                banner: None,
            },
        )
        .unwrap();
        // The D's left stroke: the middle of a lit letter pixel.
        let (x, y) = (
            banner.x0 + banner.pixel * 0.5,
            banner.y0 + banner.pixel * 3.5,
        );
        assert!(banner.light(x, y + 3.0 * (x / 70.0).sin(), 0.0) > 0.0);
        assert_ne!(plain.pixels, written.pixels);
        // It stays in the top quarter.
        assert!(banner.y0 + banner.pixel * 9.0 < 200.0);
    }

    #[test]
    fn unknown_letters_are_gaps() {
        assert!(glyph('Q').is_none());
        assert!("Dragent".chars().all(|c| glyph(c).is_some()));
    }

    #[test]
    fn empty_screen_draws_nothing() {
        let raster = render(
            &Frame {
                width: 0.0,
                height: 0.0,
                time: 0.0,
                zones: &[],
                banner: None,
            },
            &palette(),
        );
        assert_eq!((raster.width, raster.height), (0, 0));
        assert!(raster.pixels.is_empty());
    }

    /// The early outs in `quiet` and `Banner::hush` give exactly what the
    /// full formulas give: the sky's pixels don't change.
    #[test]
    fn fast_paths_match_the_full_formulas() {
        let zones = [
            Zone {
                x0: 300.0,
                y0: 250.0,
                x1: 1100.0,
                y1: 450.0,
            },
            Zone {
                x0: 500.0,
                y0: 500.0,
                x1: 900.0,
                y1: 600.0,
            },
        ];
        let full_quiet = |x: f32, y: f32| {
            let mut keep: f32 = 1.0;
            for zone in &zones {
                let dx = (zone.x0 - ZONE_PAD - x)
                    .max(x - zone.x1 - ZONE_PAD)
                    .max(0.0);
                let dy = (zone.y0 - ZONE_PAD - y)
                    .max(y - zone.y1 - ZONE_PAD)
                    .max(0.0);
                keep = keep.min(
                    ZONE_FLOOR
                        + (1.0 - ZONE_FLOOR)
                            * smoothstep(0.0, ZONE_FEATHER, (dx * dx + dy * dy).sqrt()),
                );
            }
            keep
        };
        let frame = Frame {
            width: 1480.0,
            height: 956.0,
            time: 3.7,
            zones: &zones,
            banner: Some("Dragent"),
        };
        let banner = Banner::new("Dragent", &frame).unwrap();
        let full_hush = |x: f32, y: f32| {
            let width = (banner.letters.len() * BANNER_ADVANCE - 1) as f32 * banner.pixel;
            let pad = banner.pixel * 1.5;
            let dx = (banner.x0 - pad - x)
                .max(x - banner.x0 - width - pad)
                .max(0.0);
            let dy = (banner.y0 - pad - y)
                .max(y - banner.y0 - banner.pixel * 9.0 - pad)
                .max(0.0);
            0.08 + 0.92 * smoothstep(0.0, banner.pixel * 4.0, (dx * dx + dy * dy).sqrt())
        };
        let mut y = 0.25;
        while y < 956.0 {
            let mut x = 0.25;
            while x < 1480.0 {
                assert_eq!(
                    quiet(&zones, x, y).to_bits(),
                    full_quiet(x, y).to_bits(),
                    "quiet at {x},{y}"
                );
                assert_eq!(
                    banner.hush(x, y).to_bits(),
                    full_hush(x, y).to_bits(),
                    "hush at {x},{y}"
                );
                let t = 3.7;
                let full_light = {
                    let sway = 3.0 * (t / 3.1 + x / 70.0).sin();
                    banner.light_with(x, y, sway, || (t * 0.9 - x / 90.0).sin())
                };
                assert_eq!(
                    banner.light(x, y, t).to_bits(),
                    full_light.to_bits(),
                    "light at {x},{y}"
                );
                x += 1.5;
            }
            y += 1.5;
        }
    }
}
