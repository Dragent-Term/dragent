//! Native rects for glyphs that must not depend on font coverage.
//!
//! TUIs draw their chrome from box-drawing (U+2500..), block-element
//! (U+2580..) and powerline (U+E0B0..) characters. A monospace font may
//! lack some of them, and even when present the glyph usually stops short
//! of the cell edge, leaving seams between neighbours. Painting these as
//! rectangles that reach the cell edges makes borders continuous in any
//! font. The box-drawing arm/weight table below follows the Unicode
//! names for U+2500..U+257F; shapes rects cannot draw (arcs, diagonals)
//! and the mixed-weight crosses return `None` for the font glyph.

use warpui::geometry::rect::RectF;
use warpui::geometry::vector::vec2f;

/// Rectangles (in cell coordinates) painting one native glyph, plus an
/// alpha multiplier for the shade blocks (░▒▓).
pub struct NativeRects {
    pub rects: Vec<RectF>,
    pub alpha: f32,
}

#[derive(Clone, Copy, PartialEq)]
enum Stroke {
    Light,
    Heavy,
    Double,
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> RectF {
    RectF::new(vec2f(x, y), vec2f(w.max(0.0), h.max(0.0)))
}

/// Stroke thicknesses derived from the smaller cell dimension so lines
/// look right at any font size / mirror scale.
fn light_t(w: f32, h: f32) -> f32 {
    (w.min(h) * 0.14).clamp(1.0, 2.5)
}

fn stroke_t(stroke: Stroke, w: f32, h: f32) -> f32 {
    let t = light_t(w, h);
    match stroke {
        Stroke::Light => t,
        Stroke::Heavy => (t * 1.9).clamp(1.0, 4.0),
        Stroke::Double => (t * 0.8).clamp(1.0, 2.0),
    }
}

/// Horizontal arm from the cell centre to the left (`dir_right == false`)
/// or right edge, extended half a stroke past the centre so perpendicular
/// arms overlap into a seamless joint.
fn h_arm(x: f32, y: f32, w: f32, h: f32, dir_right: bool, stroke: Stroke) -> Vec<RectF> {
    let cy = y + h / 2.0;
    let cx = x + w / 2.0;
    let t = stroke_t(stroke, w, h);
    let lines: Vec<f32> = match stroke {
        Stroke::Double => {
            let d = light_t(w, h);
            vec![cy - d, cy + d]
        }
        _ => vec![cy],
    };
    lines
        .iter()
        .map(|&ly| {
            if dir_right {
                rect(cx - t / 2.0, ly - t / 2.0, x + w - (cx - t / 2.0), t)
            } else {
                rect(x, ly - t / 2.0, cx + t / 2.0 - x, t)
            }
        })
        .collect()
}

/// Vertical arm from the cell centre to the top (`dir_down == false`) or
/// bottom edge. See [`h_arm`].
fn v_arm(x: f32, y: f32, w: f32, h: f32, dir_down: bool, stroke: Stroke) -> Vec<RectF> {
    let cx = x + w / 2.0;
    let cy = y + h / 2.0;
    let t = stroke_t(stroke, w, h);
    let lines: Vec<f32> = match stroke {
        Stroke::Double => {
            let d = light_t(w, h);
            vec![cx - d, cx + d]
        }
        _ => vec![cx],
    };
    lines
        .iter()
        .map(|&lx| {
            if dir_down {
                rect(lx - t / 2.0, cy - t / 2.0, t, y + h - (cy - t / 2.0))
            } else {
                rect(lx - t / 2.0, y, t, cy + t / 2.0 - y)
            }
        })
        .collect()
}

fn arms(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    left: Option<Stroke>,
    right: Option<Stroke>,
    up: Option<Stroke>,
    down: Option<Stroke>,
) -> NativeRects {
    let mut rects = Vec::new();
    if let Some(s) = left {
        rects.extend(h_arm(x, y, w, h, false, s));
    }
    if let Some(s) = right {
        rects.extend(h_arm(x, y, w, h, true, s));
    }
    if let Some(s) = up {
        rects.extend(v_arm(x, y, w, h, false, s));
    }
    if let Some(s) = down {
        rects.extend(v_arm(x, y, w, h, true, s));
    }
    NativeRects { rects, alpha: 1.0 }
}

fn dashed(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    vertical: bool,
    stroke: Stroke,
    segments: usize,
) -> NativeRects {
    let t = stroke_t(stroke, w, h);
    let cx = x + w / 2.0;
    let cy = y + h / 2.0;
    let n = segments.max(1) as f32;
    let seg = 1.0 / n;
    let mut rects = Vec::new();
    for i in 0..segments {
        let f = i as f32 / n;
        if vertical {
            rects.push(rect(cx - t / 2.0, y + h * f, t, h * seg * 0.6));
        } else {
            rects.push(rect(x + w * f, cy - t / 2.0, w * seg * 0.6, t));
        }
    }
    NativeRects { rects, alpha: 1.0 }
}

fn quadrant(x: f32, y: f32, w: f32, h: f32, ul: bool, ur: bool, ll: bool, lr: bool) -> NativeRects {
    let hw = w / 2.0;
    let hh = h / 2.0;
    let mut rects = Vec::new();
    if ul {
        rects.push(rect(x, y, hw, hh));
    }
    if ur {
        rects.push(rect(x + hw, y, hw, hh));
    }
    if ll {
        rects.push(rect(x, y + hh, hw, hh));
    }
    if lr {
        rects.push(rect(x + hw, y + hh, hw, hh));
    }
    NativeRects { rects, alpha: 1.0 }
}

/// Stepped approximation of a powerline triangle: horizontal strips whose
/// widths grow toward the middle, apex at the right (or left) edge.
fn powerline_triangle(x: f32, y: f32, w: f32, h: f32, pointing_right: bool) -> NativeRects {
    const STRIPS: usize = 4;
    let mut rects = Vec::new();
    for i in 0..STRIPS {
        let f = (i as f32 + 0.5) / STRIPS as f32;
        let half = 1.0 - (2.0 * f - 1.0).abs();
        let sw = w * half.max(0.25);
        let sx = if pointing_right { x } else { x + w - sw };
        rects.push(rect(
            sx,
            y + h * (i as f32 / STRIPS as f32),
            sw,
            h / STRIPS as f32,
        ));
    }
    NativeRects { rects, alpha: 1.0 }
}

/// Rects for `ch` inside the cell `(x, y, w, h)`, or `None` to use the
/// font glyph instead.
pub fn native_cell_rects(ch: char, x: f32, y: f32, w: f32, h: f32) -> Option<NativeRects> {
    use Stroke::{Double as D, Heavy as H, Light as L};
    let plain = |r: NativeRects| Some(r);
    match ch {
        // ── straight lines and dashes ─────────────────────────────────────
        '\u{2500}' => plain(arms(x, y, w, h, Some(L), Some(L), None, None)), // ─
        '\u{2501}' => plain(arms(x, y, w, h, Some(H), Some(H), None, None)), // ━
        '\u{2502}' => plain(arms(x, y, w, h, None, None, Some(L), Some(L))), // │
        '\u{2503}' => plain(arms(x, y, w, h, None, None, Some(H), Some(H))), // ┃
        '\u{2504}' => plain(dashed(x, y, w, h, false, L, 3)),                // ┄
        '\u{2505}' => plain(dashed(x, y, w, h, false, H, 3)),                // ┅
        '\u{2506}' => plain(dashed(x, y, w, h, true, L, 3)),                 // ┆
        '\u{2507}' => plain(dashed(x, y, w, h, true, H, 3)),                 // ┇
        '\u{2508}' => plain(dashed(x, y, w, h, false, L, 4)),                // ┈
        '\u{2509}' => plain(dashed(x, y, w, h, false, H, 4)),                // ┉
        '\u{250A}' => plain(dashed(x, y, w, h, true, L, 4)),                 // ┊
        '\u{250B}' => plain(dashed(x, y, w, h, true, H, 4)),                 // ┋
        '\u{254C}' => plain(dashed(x, y, w, h, false, L, 2)),                // ╌
        '\u{254D}' => plain(dashed(x, y, w, h, false, H, 2)),                // ╍
        '\u{254E}' => plain(dashed(x, y, w, h, true, L, 2)),                 // ╎
        '\u{254F}' => plain(dashed(x, y, w, h, true, H, 2)),                 // ╏

        // ── corners (per Unicode names) ───────────────────────────────────
        '\u{250C}' => plain(arms(x, y, w, h, None, Some(L), None, Some(L))), // ┌
        '\u{250D}' => plain(arms(x, y, w, h, None, Some(H), None, Some(L))), // ┍
        '\u{250E}' => plain(arms(x, y, w, h, None, Some(L), None, Some(H))), // ┎
        '\u{250F}' => plain(arms(x, y, w, h, None, Some(H), None, Some(H))), // ┏
        '\u{2510}' => plain(arms(x, y, w, h, Some(L), None, None, Some(L))), // ┐
        '\u{2511}' => plain(arms(x, y, w, h, Some(H), None, None, Some(L))), // ┑
        '\u{2512}' => plain(arms(x, y, w, h, Some(L), None, None, Some(H))), // ┒
        '\u{2513}' => plain(arms(x, y, w, h, Some(H), None, None, Some(H))), // ┓
        '\u{2514}' => plain(arms(x, y, w, h, None, Some(L), Some(L), None)), // └
        '\u{2515}' => plain(arms(x, y, w, h, None, Some(H), Some(L), None)), // ┕
        '\u{2516}' => plain(arms(x, y, w, h, None, Some(L), Some(H), None)), // ┖
        '\u{2517}' => plain(arms(x, y, w, h, None, Some(H), Some(H), None)), // ┗
        '\u{2518}' => plain(arms(x, y, w, h, Some(L), None, Some(L), None)), // ┘
        '\u{2519}' => plain(arms(x, y, w, h, Some(H), None, Some(L), None)), // ┙
        '\u{251A}' => plain(arms(x, y, w, h, Some(L), None, Some(H), None)), // ┚
        '\u{251B}' => plain(arms(x, y, w, h, Some(H), None, Some(H), None)), // ┛

        // ── tees ──────────────────────────────────────────────────────────
        // ├ U+251C..U+2523 (right stem)
        '\u{251C}' => plain(arms(x, y, w, h, None, Some(L), Some(L), Some(L))),
        '\u{251D}' => plain(arms(x, y, w, h, None, Some(H), Some(L), Some(L))),
        '\u{251E}' => plain(arms(x, y, w, h, None, Some(L), Some(H), Some(L))),
        '\u{251F}' => plain(arms(x, y, w, h, None, Some(L), Some(L), Some(H))),
        '\u{2520}' => plain(arms(x, y, w, h, None, Some(L), Some(H), Some(H))),
        '\u{2521}' => plain(arms(x, y, w, h, None, Some(H), Some(H), Some(L))),
        '\u{2522}' => plain(arms(x, y, w, h, None, Some(H), Some(L), Some(H))),
        '\u{2523}' => plain(arms(x, y, w, h, None, Some(H), Some(H), Some(H))),
        // ┤ U+2524..U+252B (left stem)
        '\u{2524}' => plain(arms(x, y, w, h, Some(L), None, Some(L), Some(L))),
        '\u{2525}' => plain(arms(x, y, w, h, Some(H), None, Some(L), Some(L))),
        '\u{2526}' => plain(arms(x, y, w, h, Some(L), None, Some(H), Some(L))),
        '\u{2527}' => plain(arms(x, y, w, h, Some(L), None, Some(L), Some(H))),
        '\u{2528}' => plain(arms(x, y, w, h, Some(L), None, Some(H), Some(H))),
        '\u{2529}' => plain(arms(x, y, w, h, Some(H), None, Some(H), Some(L))),
        '\u{252A}' => plain(arms(x, y, w, h, Some(H), None, Some(L), Some(H))),
        '\u{252B}' => plain(arms(x, y, w, h, Some(H), None, Some(H), Some(H))),
        // ┬ U+252C..U+2533 (down stem)
        '\u{252C}' => plain(arms(x, y, w, h, Some(L), Some(L), None, Some(L))),
        '\u{252D}' => plain(arms(x, y, w, h, Some(H), Some(L), None, Some(L))),
        '\u{252E}' => plain(arms(x, y, w, h, Some(L), Some(H), None, Some(L))),
        '\u{252F}' => plain(arms(x, y, w, h, Some(H), Some(H), None, Some(L))),
        '\u{2530}' => plain(arms(x, y, w, h, Some(L), Some(L), None, Some(H))),
        '\u{2531}' => plain(arms(x, y, w, h, Some(H), Some(L), None, Some(H))),
        '\u{2532}' => plain(arms(x, y, w, h, Some(L), Some(H), None, Some(H))),
        '\u{2533}' => plain(arms(x, y, w, h, Some(H), Some(H), None, Some(H))),
        // ┴ U+2534..U+253B (up stem)
        '\u{2534}' => plain(arms(x, y, w, h, Some(L), Some(L), Some(L), None)),
        '\u{2535}' => plain(arms(x, y, w, h, Some(H), Some(L), Some(L), None)),
        '\u{2536}' => plain(arms(x, y, w, h, Some(L), Some(H), Some(L), None)),
        '\u{2537}' => plain(arms(x, y, w, h, Some(H), Some(H), Some(L), None)),
        '\u{2538}' => plain(arms(x, y, w, h, Some(L), Some(L), Some(H), None)),
        '\u{2539}' => plain(arms(x, y, w, h, Some(H), Some(L), Some(H), None)),
        '\u{253A}' => plain(arms(x, y, w, h, Some(L), Some(H), Some(H), None)),
        '\u{253B}' => plain(arms(x, y, w, h, Some(H), Some(H), Some(H), None)),

        // ── crosses (uniform and dominant-arm variants; the rest glyph) ──
        '\u{253C}' => plain(arms(x, y, w, h, Some(L), Some(L), Some(L), Some(L))), // ┼
        '\u{253F}' => plain(arms(x, y, w, h, Some(H), Some(H), Some(L), Some(L))),
        '\u{2540}' => plain(arms(x, y, w, h, Some(L), Some(L), Some(H), Some(L))),
        '\u{2541}' => plain(arms(x, y, w, h, Some(L), Some(L), Some(L), Some(H))),
        '\u{2542}' => plain(arms(x, y, w, h, Some(L), Some(L), Some(H), Some(H))),
        '\u{2547}' => plain(arms(x, y, w, h, Some(H), Some(H), Some(L), Some(L))),
        '\u{2548}' => plain(arms(x, y, w, h, Some(H), Some(H), Some(L), Some(L))),
        '\u{254B}' => plain(arms(x, y, w, h, Some(H), Some(H), Some(H), Some(H))), // ╋

        // ── double lines (per Unicode names) ──────────────────────────────
        '\u{2550}' => plain(arms(x, y, w, h, Some(D), Some(D), None, None)), // ═
        '\u{2551}' => plain(arms(x, y, w, h, None, None, Some(D), Some(D))), // ║
        '\u{2552}' => plain(arms(x, y, w, h, None, Some(D), None, Some(L))),
        '\u{2553}' => plain(arms(x, y, w, h, None, Some(L), None, Some(D))),
        '\u{2554}' => plain(arms(x, y, w, h, None, Some(D), None, Some(D))), // ╔
        '\u{2555}' => plain(arms(x, y, w, h, Some(D), None, None, Some(L))),
        '\u{2556}' => plain(arms(x, y, w, h, Some(L), None, None, Some(D))),
        '\u{2557}' => plain(arms(x, y, w, h, Some(D), None, None, Some(D))), // ╗
        '\u{2558}' => plain(arms(x, y, w, h, None, Some(D), Some(L), None)),
        '\u{2559}' => plain(arms(x, y, w, h, None, Some(L), Some(D), None)),
        '\u{255A}' => plain(arms(x, y, w, h, None, Some(D), Some(D), None)), // ╚
        '\u{255B}' => plain(arms(x, y, w, h, Some(D), None, Some(L), None)),
        '\u{255C}' => plain(arms(x, y, w, h, Some(L), None, Some(D), None)),
        '\u{255D}' => plain(arms(x, y, w, h, Some(D), None, Some(D), None)), // ╝
        '\u{255E}' => plain(arms(x, y, w, h, None, Some(D), Some(L), Some(L))),
        '\u{255F}' => plain(arms(x, y, w, h, None, Some(L), Some(D), Some(D))),
        '\u{2560}' => plain(arms(x, y, w, h, None, Some(D), Some(D), Some(D))), // ╠
        '\u{2561}' => plain(arms(x, y, w, h, Some(D), None, Some(L), Some(L))),
        '\u{2562}' => plain(arms(x, y, w, h, Some(L), None, Some(D), Some(D))),
        '\u{2563}' => plain(arms(x, y, w, h, Some(D), None, Some(D), Some(D))), // ╣
        '\u{2564}' => plain(arms(x, y, w, h, Some(D), Some(D), None, Some(L))),
        '\u{2565}' => plain(arms(x, y, w, h, Some(L), Some(L), None, Some(D))),
        '\u{2566}' => plain(arms(x, y, w, h, Some(D), Some(D), None, Some(D))), // ╦
        '\u{2567}' => plain(arms(x, y, w, h, Some(D), Some(D), Some(L), None)),
        '\u{2568}' => plain(arms(x, y, w, h, Some(L), Some(L), Some(D), None)),
        '\u{2569}' => plain(arms(x, y, w, h, Some(D), Some(D), Some(D), None)), // ╩
        '\u{256A}' => plain(arms(x, y, w, h, Some(D), Some(D), Some(L), Some(L))),
        '\u{256B}' => plain(arms(x, y, w, h, Some(L), Some(L), Some(D), Some(D))),
        '\u{256C}' => plain(arms(x, y, w, h, Some(D), Some(D), Some(D), Some(D))), // ╬

        // ── half lines ────────────────────────────────────────────────────
        '\u{2574}' => plain(arms(x, y, w, h, Some(L), None, None, None)), // ╴
        '\u{2575}' => plain(arms(x, y, w, h, None, None, Some(L), None)), // ╵
        '\u{2576}' => plain(arms(x, y, w, h, None, Some(L), None, None)), // ╶
        '\u{2577}' => plain(arms(x, y, w, h, None, None, None, Some(L))), // ╷
        '\u{2578}' => plain(arms(x, y, w, h, Some(H), None, None, None)), // ╸
        '\u{2579}' => plain(arms(x, y, w, h, None, None, Some(H), None)), // ╹
        '\u{257A}' => plain(arms(x, y, w, h, None, Some(H), None, None)), // ╺
        '\u{257B}' => plain(arms(x, y, w, h, None, None, None, Some(H))), // ╻
        '\u{257C}' => plain(arms(x, y, w, h, Some(L), Some(H), None, None)), // ╼
        '\u{257D}' => plain(arms(x, y, w, h, None, None, Some(L), Some(H))), // ╽
        '\u{257E}' => plain(arms(x, y, w, h, Some(H), Some(L), None, None)), // ╾
        '\u{257F}' => plain(arms(x, y, w, h, None, None, Some(H), Some(L))), // ╿

        // ── block elements ────────────────────────────────────────────────
        '\u{2580}' => plain(NativeRects {
            rects: vec![rect(x, y, w, h / 2.0)],
            alpha: 1.0,
        }), // ▀
        '\u{2581}' => plain(NativeRects {
            rects: vec![rect(x, y + h * 7.0 / 8.0, w, h / 8.0)],
            alpha: 1.0,
        }),
        '\u{2582}' => plain(NativeRects {
            rects: vec![rect(x, y + h * 3.0 / 4.0, w, h / 4.0)],
            alpha: 1.0,
        }),
        '\u{2583}' => plain(NativeRects {
            rects: vec![rect(x, y + h * 5.0 / 8.0, w, h * 3.0 / 8.0)],
            alpha: 1.0,
        }),
        '\u{2584}' => plain(NativeRects {
            rects: vec![rect(x, y + h / 2.0, w, h / 2.0)],
            alpha: 1.0,
        }), // ▄
        '\u{2585}' => plain(NativeRects {
            rects: vec![rect(x, y + h * 3.0 / 8.0, w, h * 5.0 / 8.0)],
            alpha: 1.0,
        }),
        '\u{2586}' => plain(NativeRects {
            rects: vec![rect(x, y + h / 4.0, w, h * 3.0 / 4.0)],
            alpha: 1.0,
        }),
        '\u{2587}' => plain(NativeRects {
            rects: vec![rect(x, y + h / 8.0, w, h * 7.0 / 8.0)],
            alpha: 1.0,
        }),
        '\u{2588}' => plain(NativeRects {
            rects: vec![rect(x, y, w, h)],
            alpha: 1.0,
        }), // █
        '\u{2589}' => plain(NativeRects {
            rects: vec![rect(x, y, w * 7.0 / 8.0, h)],
            alpha: 1.0,
        }),
        '\u{258A}' => plain(NativeRects {
            rects: vec![rect(x, y, w * 3.0 / 4.0, h)],
            alpha: 1.0,
        }),
        '\u{258B}' => plain(NativeRects {
            rects: vec![rect(x, y, w * 5.0 / 8.0, h)],
            alpha: 1.0,
        }),
        '\u{258C}' => plain(NativeRects {
            rects: vec![rect(x, y, w / 2.0, h)],
            alpha: 1.0,
        }), // ▌
        '\u{258D}' => plain(NativeRects {
            rects: vec![rect(x, y, w * 3.0 / 8.0, h)],
            alpha: 1.0,
        }),
        '\u{258E}' => plain(NativeRects {
            rects: vec![rect(x, y, w / 4.0, h)],
            alpha: 1.0,
        }),
        '\u{258F}' => plain(NativeRects {
            rects: vec![rect(x, y, w / 8.0, h)],
            alpha: 1.0,
        }),
        '\u{2590}' => plain(NativeRects {
            rects: vec![rect(x + w / 2.0, y, w / 2.0, h)],
            alpha: 1.0,
        }), // ▐
        '\u{2591}' => plain(NativeRects {
            rects: vec![rect(x, y, w, h)],
            alpha: 0.25,
        }), // ░
        '\u{2592}' => plain(NativeRects {
            rects: vec![rect(x, y, w, h)],
            alpha: 0.5,
        }), // ▒
        '\u{2593}' => plain(NativeRects {
            rects: vec![rect(x, y, w, h)],
            alpha: 0.75,
        }), // ▓
        '\u{2594}' => plain(NativeRects {
            rects: vec![rect(x, y, w, h / 8.0)],
            alpha: 1.0,
        }),
        '\u{2595}' => plain(NativeRects {
            rects: vec![rect(x + w * 7.0 / 8.0, y, w / 8.0, h)],
            alpha: 1.0,
        }),
        '\u{2596}' => plain(quadrant(x, y, w, h, false, false, true, false)), // ▖
        '\u{2597}' => plain(quadrant(x, y, w, h, false, false, false, true)), // ▗
        '\u{2598}' => plain(quadrant(x, y, w, h, true, false, false, false)), // ▘
        '\u{2599}' => plain(quadrant(x, y, w, h, true, false, true, true)),   // ▙
        '\u{259A}' => plain(quadrant(x, y, w, h, true, false, false, true)),  // ▚
        '\u{259B}' => plain(quadrant(x, y, w, h, true, true, true, false)),   // ▛
        '\u{259C}' => plain(quadrant(x, y, w, h, true, true, false, true)),   // ▜
        '\u{259D}' => plain(quadrant(x, y, w, h, false, true, false, false)), // ▝
        '\u{259E}' => plain(quadrant(x, y, w, h, false, true, true, false)),  // ▞
        '\u{259F}' => plain(quadrant(x, y, w, h, false, true, true, true)),   // ▟

        // ── powerline separators ──────────────────────────────────────────
        '\u{E0B0}' => plain(powerline_triangle(x, y, w, h, true)), // 
        '\u{E0B2}' => plain(powerline_triangle(x, y, w, h, false)), // 
        '\u{E0B1}' | '\u{E0B3}' => plain(NativeRects {
            rects: vec![rect(x + w * 0.35, y, w * 0.3, h)],
            alpha: 1.0,
        }),

        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell() -> (f32, f32, f32, f32) {
        (10.0, 20.0, 8.0, 16.0)
    }

    fn right(r: &RectF) -> f32 {
        r.origin().x() + r.size().x()
    }
    fn bottom(r: &RectF) -> f32 {
        r.origin().y() + r.size().y()
    }
    fn covers(r: &RectF, px: f32, py: f32) -> bool {
        r.origin().x() - 0.01 <= px
            && px <= right(r) + 0.01
            && r.origin().y() - 0.01 <= py
            && py <= bottom(r) + 0.01
    }

    #[test]
    fn horizontal_line_spans_the_full_cell_width() {
        let (x, y, w, h) = cell();
        let n = native_cell_rects('─', x, y, w, h).expect("─ is native");
        let min_x = n
            .rects
            .iter()
            .map(|r| r.origin().x())
            .fold(f32::MAX, f32::min);
        let max_r = n.rects.iter().map(right).fold(f32::MIN, f32::max);
        assert!((min_x - x).abs() < 0.01, "left edge reaches cell left");
        assert!(
            (max_r - (x + w)).abs() < 0.01,
            "right edge reaches cell right"
        );
        // Neighbouring cells butt together with no seam.
        let n2 = native_cell_rects('─', x + w, y, w, h).unwrap();
        let min2 = n2
            .rects
            .iter()
            .map(|r| r.origin().x())
            .fold(f32::MAX, f32::min);
        assert!((min2 - max_r).abs() < 0.01);
    }

    #[test]
    fn corner_draws_two_arms_meeting_at_the_centre() {
        let (x, y, w, h) = cell();
        let n = native_cell_rects('┌', x, y, w, h).unwrap();
        assert_eq!(n.rects.len(), 2);
        // One arm reaches the right edge, the other the bottom edge, and
        // both cover the centre so the joint has no hole.
        assert!(n.rects.iter().any(|r| (right(r) - (x + w)).abs() < 0.01));
        assert!(n.rects.iter().any(|r| (bottom(r) - (y + h)).abs() < 0.01));
        let cx = x + w / 2.0;
        let cy = y + h / 2.0;
        assert!(n.rects.iter().any(|r| covers(r, cx, cy)));
    }

    #[test]
    fn double_line_is_two_parallel_strokes() {
        let (x, y, w, h) = cell();
        let n = native_cell_rects('═', x, y, w, h).unwrap();
        // Left+right arms each contribute a pair (overlapping at the
        // centre); the distinct stroke rows must be exactly two.
        let mut ys: Vec<i32> = n
            .rects
            .iter()
            .map(|r| r.origin().y().round() as i32)
            .collect();
        ys.sort();
        ys.dedup();
        assert_eq!(ys.len(), 2);
        assert!((ys[1] - ys[0]) as f32 > 0.5);
    }

    #[test]
    fn full_block_fills_the_cell_and_upper_half_the_top() {
        let (x, y, w, h) = cell();
        let full = native_cell_rects('█', x, y, w, h).unwrap();
        assert_eq!(full.rects.len(), 1);
        assert!((full.rects[0].size().x() - w).abs() < 0.01);
        assert!((full.rects[0].size().y() - h).abs() < 0.01);

        let upper = native_cell_rects('▀', x, y, w, h).unwrap();
        assert!((upper.rects[0].origin().y() - y).abs() < 0.01);
        assert!((upper.rects[0].size().y() - h / 2.0).abs() < 0.01);
    }

    #[test]
    fn shades_carry_their_alpha() {
        let (x, y, w, h) = cell();
        assert_eq!(native_cell_rects('░', x, y, w, h).unwrap().alpha, 0.25);
        assert_eq!(native_cell_rects('▒', x, y, w, h).unwrap().alpha, 0.5);
        assert_eq!(native_cell_rects('▓', x, y, w, h).unwrap().alpha, 0.75);
    }

    #[test]
    fn powerline_triangle_is_stepped_and_inside_the_cell() {
        let (x, y, w, h) = cell();
        let n = native_cell_rects('\u{E0B0}', x, y, w, h).unwrap();
        assert!(n.rects.len() >= 3);
        for r in &n.rects {
            assert!(r.origin().x() >= x && right(r) <= x + w + 0.01);
            assert!(r.origin().y() >= y && bottom(r) <= y + h + 0.01);
        }
        // Widest strip is a middle one (the apex side stays centred).
        let widths: Vec<f32> = n.rects.iter().map(|r| r.size().x()).collect();
        assert!(widths[1] > widths[0] && widths[2] >= widths[1]);
    }

    #[test]
    fn ordinary_text_is_not_native() {
        let (x, y, w, h) = cell();
        assert!(native_cell_rects('a', x, y, w, h).is_none());
        assert!(native_cell_rects('你', x, y, w, h).is_none());
    }

    #[test]
    fn tee_and_cross_cover_the_centre() {
        let (x, y, w, h) = cell();
        for ch in ['├', '┤', '┬', '┴', '┼'] {
            let n = native_cell_rects(ch, x, y, w, h).unwrap();
            let cx = x + w / 2.0;
            let cy = y + h / 2.0;
            assert!(
                n.rects.iter().any(|r| covers(r, cx, cy)),
                "{ch} should cover the centre"
            );
        }
        // ╬ is a double cross: its centre is the hollow square between
        // the paired strokes, but all four arms must reach the edges.
        let n = native_cell_rects('╬', x, y, w, h).unwrap();
        assert!(n.rects.iter().any(|r| r.origin().x() <= x + 0.01));
        assert!(n.rects.iter().any(|r| (right(r) - (x + w)).abs() < 0.01));
        assert!(n.rects.iter().any(|r| r.origin().y() <= y + 0.01));
        assert!(n.rects.iter().any(|r| (bottom(r) - (y + h)).abs() < 0.01));
    }
}
