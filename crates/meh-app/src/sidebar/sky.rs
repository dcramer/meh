use crate::{
    mascot::Eyes,
    mascot_renderer::{FINE, MascotRenderer, Sky},
    theme::{AppTheme, look, mix},
};
use gpui_kit::*;
use std::f32::consts::PI;

const HORIZON_HEIGHT: f32 = 144.;
const STAR_CELL: f32 = 24.;

fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

fn unit(seed: u32) -> f32 {
    (hash_u32(seed) & 0x00ff_ffff) as f32 / 16_777_216.
}

fn chance(i: f32, j: f32) -> f32 {
    let n = (i * 12.9898 + j * 78.233).sin() * 43_758.547;
    n - n.floor()
}

fn edge_fade(x: f32, w: f32) -> f32 {
    let margin = (w * 0.14).max(1.);
    (x / margin).min((w - x) / margin).clamp(0., 1.)
}

fn alpha_bucket(alpha: f32) -> Option<usize> {
    if alpha <= 0.04 {
        return None;
    }
    Some(((alpha.clamp(0., 1.) * 5.).ceil() as usize).clamp(1, 5) - 1)
}

fn bucket_alpha(bucket: usize) -> f32 {
    (bucket + 1) as f32 * 0.2
}

struct StrokeBatch {
    width: f32,
    buckets: [Vec<([f32; 2], [f32; 2])>; 5],
}

impl StrokeBatch {
    fn new(width: f32) -> Self {
        Self {
            width,
            buckets: Default::default(),
        }
    }

    fn push(&mut self, a: [f32; 2], b: [f32; 2], alpha: f32) {
        if let Some(bucket) = alpha_bucket(alpha) {
            self.buckets[bucket].push((a, b));
        }
    }

    fn paint(self, ox: f32, oy: f32, ink: Rgba, window: &mut Window) {
        for (bucket, segments) in self.buckets.into_iter().enumerate() {
            if segments.is_empty() {
                continue;
            }
            let mut path = PathBuilder::stroke(px(self.width));
            for (a, b) in segments {
                path.move_to(point(px(ox + a[0]), px(oy + a[1])));
                path.line_to(point(px(ox + b[0]), px(oy + b[1])));
            }
            if let Ok(built) = path.build() {
                let colour = Rgba {
                    a: ink.a * bucket_alpha(bucket),
                    ..ink
                };
                window.paint_path(built, colour);
            }
        }
    }
}

fn paint_sparkle(ox: f32, oy: f32, x: f32, y: f32, size: f32, ink: Rgba, window: &mut Window) {
    let mut path = PathBuilder::fill();
    let points: Vec<_> = (0..8)
        .map(|i| {
            let (sin, cos) = (i as f32 / 4. * PI).sin_cos();
            let far = if i % 2 == 1 { size * 0.226 } else { size };
            point(px(ox + x + cos * far), px(oy + y + sin * far))
        })
        .collect();
    path.add_polygon(&points, true);
    if let Ok(built) = path.build() {
        window.paint_path(built, ink);
    }
}

#[expect(clippy::too_many_arguments, reason = "woodcut ridge parameters")]
fn paint_range(
    ox: f32,
    oy: f32,
    w: f32,
    level: f32,
    peaks: &[(f32, f32)],
    seed: f32,
    rough: f32,
    wide: f32,
    alpha: f32,
    ground: Rgba,
    ink: Rgba,
    window: &mut Window,
) {
    let steps = (w / 2.).ceil() as usize;
    let mut top = Vec::with_capacity(steps + 1);
    for step in 0..=steps {
        let at = (step as f32 * 2.).min(w);
        let idx = peaks
            .iter()
            .position(|&(p, _)| p * w >= at)
            .unwrap_or(peaks.len() - 1)
            .max(1);
        let (a, ha) = peaks[idx - 1];
        let (b, hb) = peaks[idx];
        let span = ((b - a) * w).max(0.001);
        let t = ((at - a * w) / span).clamp(0., 1.);
        let height = (ha
            + (hb - ha) * t
            + rough * (chance(at, seed) - 0.5)
            + rough * (at * 0.19 + seed).sin())
        .max(0.);
        top.push([at, level - height]);
    }

    let mut fill_path = PathBuilder::fill();
    fill_path.move_to(point(px(ox), px(oy + level)));
    for &[x, y] in &top {
        fill_path.line_to(point(px(ox + x), px(oy + y)));
    }
    fill_path.line_to(point(px(ox + w), px(oy + level)));
    fill_path.close();
    if let Ok(built) = fill_path.build() {
        window.paint_path(built, ground);
    }

    let mut outline = StrokeBatch::new(wide);
    for pair in top.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let mid_x = (a[0] + b[0]) * 0.5;
        outline.push(a, b, alpha * edge_fade(mid_x, w));
    }
    outline.paint(ox, oy, ink, window);

    let mut hatches = StrokeBatch::new(wide * 0.72);
    let last = top.len().saturating_sub(1);
    for (i, &[a, y]) in top.iter().enumerate() {
        let next = top[(i + 3).min(last)][1];
        let before = top[i.saturating_sub(3)][1];
        let shade = next > before;
        let room = (level - y).max(0.);
        let long = if shade {
            room * (0.62 + 0.30 * chance(i as f32, seed + 1.))
        } else if i.is_multiple_of(3) {
            room * (0.16 + 0.16 * chance(i as f32, seed + 2.))
        } else {
            0.
        };
        if long > 2. {
            let fade = edge_fade(a, w);
            let x1 = (a + long * 0.42).min(w);
            let y1 = (y + long).min(level);
            hatches.push([a, y + 1.], [x1, y1], alpha * fade);
        }
    }
    hatches.paint(ox, oy, ink, window);
}

pub fn render_stars(sidebar_width: f32, top_height: f32, look: AppTheme) -> AnyElement {
    if !look.dark {
        return Empty.into_any_element();
    }
    let ink = look.text;
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let w = f32::from(bounds.size.width);
            let h = f32::from(bounds.size.height);
            if w <= 0. || h <= 0. {
                return;
            }
            let cols = (w / STAR_CELL).ceil() as u32;
            let rows = (h / STAR_CELL).ceil() as u32;
            for row in 0..rows {
                let base_y = row as f32 * STAR_CELL;
                let in_top = base_y < top_height + 16.;
                let max_col = if in_top {
                    cols
                } else {
                    ((sidebar_width + STAR_CELL) / STAR_CELL).ceil() as u32
                };
                for col in 0..max_col.min(cols) {
                    let seed = row.wrapping_mul(73_856_093) ^ col.wrapping_mul(19_349_663);
                    let jx = unit(seed ^ 0x1357_9bdf);
                    let jy = unit(seed ^ 0x2468_ace0);
                    let x = col as f32 * STAR_CELL + jx * (STAR_CELL - 2.);
                    let y = base_y + jy * (STAR_CELL - 2.);
                    if !in_top && x > sidebar_width {
                        continue;
                    }
                    let y_ratio = (y / h).clamp(0., 1.);
                    let bottom_pull = y_ratio * y_ratio;
                    let in_sidebar = x <= sidebar_width;
                    let threshold = if in_sidebar {
                        0.26 + 0.56 * bottom_pull
                    } else {
                        0.22
                    };
                    if unit(seed ^ 0x9e37_79b9) > threshold {
                        continue;
                    }
                    let size_roll = unit(seed ^ 0x517c_c1b7);
                    let diameter = if size_roll > 0.88 {
                        1.8
                    } else if size_roll > 0.45 {
                        1.3
                    } else {
                        1.0
                    };
                    let brightness = unit(seed ^ 0x6a09_e667);
                    let alpha = if in_sidebar {
                        (0.06 + 0.14 * bottom_pull) * (0.65 + 0.6 * brightness)
                    } else {
                        0.06 * (0.6 + 0.7 * brightness)
                    };
                    let colour = Rgba {
                        a: alpha.min(0.32),
                        ..ink
                    };
                    let origin = bounds.origin + point(px(x), px(y));
                    let quad = Bounds::new(origin, size(px(diameter), px(diameter)));
                    window.paint_quad(fill(quad, colour).corner_radii(px(diameter / 2.)));
                }
            }
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

pub fn render_horizon(needs_you: bool, cx: &App) -> AnyElement {
    let look = look(cx);
    let is_moon = look.dark;
    let ground = look.rail;
    let ink = mix(look.rail, look.text, if look.dark { 0.60 } else { 0.56 });
    let sky = Sky { ground, ink };
    let eyes = if needs_you {
        Eyes {
            gaze: [0.05, -0.03],
            lids_open: 0.4,
        }
    } else {
        Eyes {
            gaze: [0., 0.03],
            lids_open: -1.0,
        }
    };

    let paint = move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
        let w = f32::from(bounds.size.width);
        let h = f32::from(bounds.size.height);
        if w < 100. || h < 80. {
            return;
        }
        let ox = f32::from(bounds.origin.x);
        let oy = f32::from(bounds.origin.y);
        let level = h - 27.;
        let mid = w * 0.67;
        let radius = if is_moon { 38. } else { 29. };
        let up = if needs_you {
            radius + if is_moon { 26. } else { 34. }
        } else {
            radius * 0.92
        };

        let clip = Bounds::new(bounds.origin, size(bounds.size.width, px(level)));
        window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
            let mut renderer = MascotRenderer::new(
                is_moon,
                sky,
                [ox + mid, oy + level - up],
                radius,
                FINE,
                None,
            );
            renderer.redraw_eyes(eyes);
            for (path, colour) in renderer.paths() {
                window.paint_path(path, colour);
            }
        });

        if is_moon {
            for (sx, sy, sz) in [
                (0.12, 0.20, 3.0),
                (0.40, 0.10, 2.2),
                (0.93, 0.30, 2.4),
                (0.30, 0.34, 1.6),
            ] {
                let x = sx * w;
                let fade = edge_fade(x, w);
                let colour = Rgba {
                    a: ink.a * fade,
                    ..ink
                };
                paint_sparkle(ox, oy, x, sy * h, sz, colour, window);
            }
        }

        let far_peaks: &[(f32, f32)] = &[
            (0.0, 34.),
            (0.09, 47.),
            (0.17, 33.),
            (0.30, 58.),
            (0.42, 30.),
            (0.52, 37.),
            (0.66, 18.),
            (0.80, 34.),
            (0.90, 24.),
            (1.0, 40.),
        ];
        paint_range(
            ox, oy, w, level, far_peaks, 3., 2.2, 0.8, 0.6, ground, ink, window,
        );

        let near_peaks: &[(f32, f32)] = &[
            (0.0, 22.),
            (0.10, 12.),
            (0.24, 27.),
            (0.40, 10.),
            (0.56, 6.),
            (0.74, 9.),
            (0.88, 21.),
            (1.0, 12.),
        ];
        paint_range(
            ox, oy, w, level, near_peaks, 8., 1.4, 1.0, 1.0, ground, ink, window,
        );

        let mut trees = StrokeBatch::new(1.1);
        let mut at = 1.0f32;
        let mut i = 0u32;
        while at < w {
            let tall = if at < w * 0.34 || at > w * 0.80 {
                5.
            } else {
                2.
            } * (0.5 + chance(i as f32, 5.));
            trees.push([at, level], [at, level - tall], edge_fade(at, w));
            at += 2.3;
            i += 1;
        }
        trees.paint(ox, oy, ink, window);

        let mut shore = StrokeBatch::new(0.9);
        let segs = (w / 8.).ceil() as usize;
        for s in 0..segs {
            let x0 = s as f32 * 8.;
            let x1 = (x0 + 8.).min(w);
            shore.push([x0, level], [x1, level], edge_fade((x0 + x1) * 0.5, w));
        }
        shore.paint(ox, oy, ink, window);

        let mut lit_water = StrokeBatch::new(1.5);
        let mut dim_water = StrokeBatch::new(0.7);
        let rise_factor = (up / radius).clamp(0., 1.);
        for row in 1..7 {
            let rf = row as f32;
            let y = level + 2.4 * rf.powf(1.25);
            let half = radius * (0.8 - rf * 0.07) * rise_factor;
            let row_alpha = 1. - rf / 8.;
            let mut x = chance(rf, 0.) * 14.;
            let mut j = 1u32;
            while x < w {
                let long = 5. + chance(rf, j as f32) * 17.;
                let center = x + long * 0.5;
                let lit = (center - mid).abs() < half;
                if lit || chance(j as f32, rf) < 0.3 {
                    let span = long * if lit { 0.8 } else { 1.0 };
                    let x1 = (x + span).min(w);
                    let fade = edge_fade((x + x1) * 0.5, w);
                    if lit {
                        lit_water.push([x, y], [x1, y], row_alpha * fade);
                    } else {
                        dim_water.push([x, y], [x1, y], row_alpha * fade);
                    }
                }
                x += long + 3. + chance(j as f32, rf + 9.) * 5.;
                j += 1;
            }
        }
        dim_water.paint(ox, oy, ink, window);
        lit_water.paint(ox, oy, ink, window);
    };

    div()
        .id("sidebar-horizon")
        .flex_none()
        .w_full()
        .h(px(HORIZON_HEIGHT))
        .overflow_hidden()
        .child(canvas(|_, _, _| (), paint).size_full())
        .into_any_element()
}
