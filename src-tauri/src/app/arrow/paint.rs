//! The badge as pixels, apart from the window that shows it.

use crate::input::Navigation;

/// Sizes in pixels at 96 DPI.
pub const DIAMETER: f64 = 48.0;
/// Room around the circle for its shadow.
pub const PAD: f64 = 9.0;

/// Calm deep slate (#2d3e4e), matching the Warm Charcoal × Muted Slate theme.
const FILL: [f64; 3] = [45.0 / 255.0, 62.0 / 255.0, 78.0 / 255.0];
const WHITE: [f64; 3] = [1.0; 3];
/// A light rim, so the circle's edge shows on dark pages.
const RIM_ALPHA: f64 = 0.4;
/// A soft shadow below, so it stands out on light pages.
const SHADOW_ALPHA: f64 = 0.3;
const SHADOW_DROP: f64 = 2.0;
const SHADOW_INSIDE: f64 = 3.0;
const SHADOW_OUTSIDE: f64 = 6.0;
/// The arrow pointing right, from the middle of the circle: shaft, then head.
const ARROW: [[(f64, f64); 2]; 3] = [
    [(-9.0, 0.0), (9.0, 0.0)],
    [(9.0, 0.0), (1.0, -8.0)],
    [(9.0, 0.0), (1.0, 8.0)],
];
const STROKE: f64 = 2.6;

/// Premultiplied BGRA, top row first, as a layered window takes it.
pub struct Bitmap {
    pub side: usize,
    pub pixels: Vec<u8>,
}

/// Sizes at 96 DPI scaled to `dpi`, in whole pixels.
pub fn scaled(size: f64, dpi: u32) -> i32 {
    (size * f64::from(dpi) / 96.0).round() as i32
}

/// A circle with an arrow pointing the way of `direction`.
pub fn badge(direction: Navigation, dpi: u32) -> Bitmap {
    let unit = f64::from(dpi) / 96.0;
    let side = (scaled(DIAMETER, dpi) + 2 * scaled(PAD, dpi)) as usize;
    let radius = f64::from(scaled(DIAMETER, dpi)) / 2.0;
    let facing = match direction {
        Navigation::Back => -1.0,
        Navigation::Forward => 1.0,
    };
    // Pixel centres from the middle, so that mirrored pixels are exact negatives.
    let offset = |i: usize| i as f64 + 0.5 - side as f64 / 2.0;
    let rim = unit.max(1.0);

    let mut pixels = Vec::with_capacity(side * side * 4);
    for y in (0..side).map(offset) {
        for x in (0..side).map(offset) {
            let from_edge = x.hypot(y) - radius;
            let shadow = (x.hypot(y - SHADOW_DROP * unit) - radius + SHADOW_INSIDE * unit)
                / ((SHADOW_INSIDE + SHADOW_OUTSIDE) * unit);
            let t = shadow.clamp(0.0, 1.0);
            // Premultiplied RGB and alpha.
            let mut colour = [
                0.0,
                0.0,
                0.0,
                SHADOW_ALPHA * (1.0 - t * t * (3.0 - 2.0 * t)),
            ];
            let disc = coverage(from_edge);
            over(&mut colour, FILL, disc);
            over(
                &mut colour,
                WHITE,
                RIM_ALPHA * (disc - coverage(from_edge + rim)),
            );
            let stroke = ARROW
                .iter()
                .map(|[a, b]| {
                    let scale = |p: &(f64, f64)| (p.0 * unit, p.1 * unit);
                    distance((x * facing, y), scale(a), scale(b))
                })
                .fold(f64::INFINITY, f64::min);
            over(&mut colour, WHITE, coverage(stroke - STROKE * unit / 2.0));

            let [r, g, b, a] = colour.map(|v| (v * 255.0).round() as u8);
            pixels.extend([b, g, r, a]);
        }
    }
    Bitmap { side, pixels }
}

/// How much of a pixel a shape covers, from the distance of its centre to the
/// shape's edge, negative inside.
fn coverage(distance: f64) -> f64 {
    (0.5 - distance).clamp(0.0, 1.0)
}

fn over(below: &mut [f64; 4], rgb: [f64; 3], alpha: f64) {
    let [r, g, b] = rgb;
    for (under, top) in below.iter_mut().zip([r, g, b, 1.0]) {
        *under = top * alpha + *under * (1.0 - alpha);
    }
}

/// From `p` to the segment from `a` to `b`.
fn distance(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = ((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy);
    let t = t.clamp(0.0, 1.0);
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Navigation::{Back, Forward};

    const DPIS: [u32; 5] = [96, 120, 144, 168, 192];

    fn pixel(bitmap: &Bitmap, x: usize, y: usize) -> [u8; 4] {
        let at = (y * bitmap.side + x) * 4;
        bitmap.pixels[at..at + 4].try_into().unwrap()
    }

    #[test]
    fn has_the_size_of_the_circle_and_its_shadow() {
        for dpi in DPIS {
            let bitmap = badge(Back, dpi);
            let side = scaled(DIAMETER, dpi) + 2 * scaled(PAD, dpi);
            assert_eq!(bitmap.side, side as usize);
            assert_eq!(bitmap.pixels.len(), bitmap.side * bitmap.side * 4);
        }
        assert_eq!(badge(Back, 96).side, 66);
        assert_eq!(badge(Back, 192).side, 132);
    }

    #[test]
    fn the_two_directions_are_mirror_images() {
        for dpi in DPIS {
            let (back, forward) = (badge(Back, dpi), badge(Forward, dpi));
            assert_ne!(back.pixels, forward.pixels);
            for y in 0..back.side {
                for x in 0..back.side {
                    let mirrored = pixel(&forward, back.side - 1 - x, y);
                    assert_eq!(pixel(&back, x, y), mirrored, "{dpi} {x} {y}");
                }
            }
        }
    }

    #[test]
    fn no_colour_exceeds_its_alpha() {
        for dpi in DPIS {
            for [b, g, r, a] in badge(Forward, dpi)
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .copied()
            {
                assert!(b <= a && g <= a && r <= a, "{b} {g} {r} {a}");
            }
        }
    }

    #[test]
    fn is_solid_inside_clear_in_the_corners_and_smooth_between() {
        for dpi in DPIS {
            let bitmap = badge(Back, dpi);
            let last = bitmap.side - 1;
            for (x, y) in [(0, 0), (last, 0), (0, last), (last, last)] {
                assert_eq!(pixel(&bitmap, x, y), [0; 4]);
            }
            // Above the arrow, inside the circle.
            let top = pixel(&bitmap, bitmap.side / 2, scaled(PAD + 6.0, dpi) as usize);
            assert_eq!(top[3], 255);
            let partial = bitmap
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[3] > 0 && p[3] < 255)
                .count();
            assert!(partial > bitmap.side, "{partial}");
        }
    }

    #[test]
    fn the_arrow_points_its_way() {
        let white = |bitmap: &Bitmap, columns: std::ops::Range<usize>| {
            (0..bitmap.side)
                .flat_map(|y| columns.clone().map(move |x| (x, y)))
                .filter(|&(x, y)| {
                    let [b, g, r, _] = pixel(bitmap, x, y);
                    b > 230 && g > 230 && r > 230
                })
                .count()
        };
        let bitmap = badge(Back, 192);
        let half = bitmap.side / 2;
        // The head has more ink than the tail.
        assert!(white(&bitmap, 0..half) > white(&bitmap, half..bitmap.side) * 3 / 2);
    }
}
