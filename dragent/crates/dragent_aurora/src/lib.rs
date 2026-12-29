//! What moves behind the start screens and the set-up screens.
//!
//! Here: the night sky, small round stars and a word written among them. In
//! [`marks`]: the field of terminal prompt marks that rolls like hills along
//! the foot of the screen. In [`fold`]: Dragent's mark, drawn large as many
//! threads that turn together.
//!
//! Everything is made procedurally, nothing is loaded. The sky is one RGBA
//! buffer at one pixel per point, cut into [`CELL`]-point cells with one lit
//! pixel each. Drawn at the screen's size (and smoothly scaled up on a
//! high-density display), each lit pixel becomes a small soft round dot.
//! The rest of the cell keeps the dot's colour at zero alpha, so the
//! scaling never pulls in a dark fringe.

pub mod fold;
pub mod marks;

/// Size of a dot's cell, in points.
pub const CELL: u32 = 2;

/// Colours, as straight RGB.
pub type Rgb = [u8; 3];

/// What the theme gives the sky.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    /// The written word's colours: it sweeps from the first to the second.
    pub word: [Rgb; 2],
    pub stars: Rgb,
    /// The brightest star's alpha.
    pub star_alpha: f32,
    /// A soft glow under the written word: the whole cell at this alpha.
    pub haze_alpha: f32,
    /// Light themes: ink on paper, without the brightest stars' crosses.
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
    /// A word written in the sky near the top, in small dots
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
    /// Each letter pixel is a round blob; the word sways gently,
    /// and a soft shimmer sweeps across it.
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

    /// How much of the sky shows behind the word at (x, y): the
    /// stars fall quiet in a soft patch around it so the letters read.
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

/// Draws one frame of the sky.
pub fn render(frame: &Frame, palette: &Palette) -> Raster {
    let cols = (frame.width.max(0.0) / CELL as f32).ceil() as u32;
    let rows = (frame.height.max(0.0) / CELL as f32).ceil() as u32;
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
    let word_rgb = palette.word.map(|c| c.map(f32::from));
    let star_rgb = palette.stars;
    // The sky runs to the bottom edge.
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
        let star_fade = 1.0 - smoothstep(star_low * 0.8, star_low, y);
        let row = (cy * CELL) as usize * stride;
        for cx in 0..cols {
            let x = (cx as f32 + 0.5) * cell;
            let at = row + (cx * CELL * 4) as usize;
            // The word in the sky, its colour sweeping across it.
            let written = banner.as_ref().map_or(0.0, |b| {
                b.light_with(x, y, sways[cx as usize], || Banner::shimmer(x, frame.time))
            });
            let written = if written > 0.0 { written * quiet(frame.zones, x, y) } else { 0.0 };
            if written > 0.0 {
                let threshold = (BAYER[(cy & 7) as usize][(cx & 7) as usize] as f32 + 0.5) / 64.0;
                if written > threshold {
                    let mix = banner.as_ref().map_or(0.0, |b| b.across(x));
                    let rgb = [0, 1, 2].map(|k| {
                        (word_rgb[0][k] + (word_rgb[1][k] - word_rgb[0][k]) * mix)
                            .round()
                            .clamp(0.0, 255.0) as u8
                    });
                    paint_cell(
                        &mut pixels,
                        at,
                        stride,
                        rgb,
                        0.75 + 0.25 * written,
                        palette.haze_alpha * written,
                    );
                }
                continue;
            }
            // Stars, dimmer where the prompt marks are bright.
            let pick = hash(cx as i32, cy as i32, 1);
            if pick < 0.0045 && star_fade > 0.0 {
                let size = hash(cx as i32, cy as i32, 2);
                let twinkle_speed = 0.6 + 1.6 * hash(cx as i32, cy as i32, 3);
                let twinkle_phase = std::f32::consts::TAU * hash(cx as i32, cy as i32, 4);
                let twinkle = 0.72 + 0.28 * (frame.time * twinkle_speed + twinkle_phase).sin();
                let shine = (0.3 + 0.7 * size * size * size) * twinkle;
                let calm = quiet(frame.zones, x, y);
                let hush = banner.as_ref().map_or(1.0, |b| b.hush(x, y));
                let hills = marks::Field::foot(frame).level(x, y).min(1.0) * calm;
                let alpha = palette.star_alpha
                    * shine
                    * star_fade
                    * calm
                    * hush
                    * (1.0 - 0.85 * hills);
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
            word: [[0, 200, 255], [190, 220, 255]],
            stars: [240, 240, 255],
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
        assert!(dots > cells / 1000, "too empty: {dots} of {cells}");
        assert!(dots < cells / 50, "too busy: {dots} of {cells}");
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
        let mut allowed: Vec<Rgb> = p.word.to_vec();
        allowed.push(p.stars);
        for px in raster.pixels.chunks(4).filter(|px| px[3] > 0) {
            let rgb = [px[0], px[1], px[2]];
            // The word mixes its two colours; each channel stays within the
            // palette's range.
            for k in 0..3 {
                let lo = allowed.iter().map(|c| c[k]).min().unwrap();
                let hi = allowed.iter().map(|c| c[k]).max().unwrap();
                assert!(rgb[k] >= lo && rgb[k] <= hi, "{rgb:?}");
            }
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
