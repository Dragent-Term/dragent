//! Writes one frame of the sky as a PPM over a plain background, scaled 2×
//! with bilinear filtering like a high-density display does:
//! `cargo run -p dragent_aurora --example sky -- out.ppm [light] [time]`.
use dragent_aurora::{render, Frame, Palette, Zone};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let light = args.get(2).is_some_and(|a| a == "light");
    let time: f32 = args.get(3).and_then(|t| t.parse().ok()).unwrap_or(0.0);
    let (bg, palette) = if light {
        (
            [245u8, 245, 247],
            Palette {
                curtains: [[20, 104, 157], [29, 88, 157], [24, 96, 157]],
                stars: [28, 28, 30],
                curtain_alpha: 0.5,
                star_alpha: 0.45,
                haze_alpha: 0.05,
                light: true,
            },
        )
    } else {
        (
            [8u8, 8, 10],
            Palette {
                curtains: [[0, 194, 255], [193, 227, 254], [96, 210, 255]],
                stars: [230, 236, 255],
                curtain_alpha: 1.0,
                star_alpha: 1.0,
                haze_alpha: 0.12,
                light: false,
            },
        )
    };
    let (w, h) = (1100.0, 760.0);
    let zones = [
        Zone {
            x0: 330.0,
            y0: 250.0,
            x1: 770.0,
            y1: 330.0,
        },
        Zone {
            x0: 250.0,
            y0: 360.0,
            x1: 850.0,
            y1: 560.0,
        },
    ];
    let start = std::time::Instant::now();
    let r = render(
        &Frame {
            width: w,
            height: h,
            time,
            zones: &zones,
            banner: Some("Dragent"),
        },
        &palette,
    );
    eprintln!("render {:?} {}x{}", start.elapsed(), r.width, r.height);
    let (ow, oh) = ((w * 2.0) as usize, (h * 2.0) as usize);
    let mut out = Vec::with_capacity(ow * oh * 3);
    for y in 0..oh {
        for x in 0..ow {
            let sx = (x as f32 + 0.5) / 2.0 - 0.5;
            let sy = (y as f32 + 0.5) / 2.0 - 0.5;
            let (x0, y0) = (sx.floor(), sy.floor());
            let (fx, fy) = (sx - x0, sy - y0);
            let mut acc = [0f32; 4];
            for (dx, dy, wgt) in [
                (0, 0, (1.0 - fx) * (1.0 - fy)),
                (1, 0, fx * (1.0 - fy)),
                (0, 1, (1.0 - fx) * fy),
                (1, 1, fx * fy),
            ] {
                let px = (x0 as i32 + dx).clamp(0, r.width as i32 - 1) as usize;
                let py = y0 as i32 + dy;
                if py < 0 || py >= r.height as i32 {
                    continue;
                }
                let p = &r.pixels[(py as usize * r.width as usize + px) * 4..][..4];
                for k in 0..4 {
                    acc[k] += p[k] as f32 * wgt;
                }
            }
            let a = acc[3] / 255.0;
            for k in 0..3 {
                out.push((bg[k] as f32 * (1.0 - a) + acc[k] * a) as u8);
            }
        }
    }
    let mut file = format!("P6 {ow} {oh} 255\n").into_bytes();
    file.extend(out);
    std::fs::write(&args[1], file).unwrap();
}
