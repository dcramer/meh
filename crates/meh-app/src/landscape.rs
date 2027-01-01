use crate::{
    drawing::{Drawing, Shape},
    mascot_renderer::{LONG_RAY, Sky, star},
};
use gpui_kit::*;
use meh_client::formatting;

const ALPHA_STEPS: usize = 6;

const LEVEL_ABOVE_BOTTOM: f32 = 74.;
const SMALLEST_WINDOW: f32 = 620.;
const NARROWEST_PANE: f32 = 480.;
const SHARE_OF_HEIGHT: f32 = 0.11;
const SUN_TO_MOON: f32 = 0.76;

pub struct NewThreadHorizon {
    window: [f32; 2],
    is_moon: bool,
    pub center: [f32; 2],
    pub radius: f32,
}

impl NewThreadHorizon {
    pub fn within(pane: Bounds<Pixels>, window: Size<Pixels>, is_moon: bool) -> Option<Self> {
        let window = [window.width, window.height].map(f32::from);
        let (left, width) = (f32::from(pane.left()), f32::from(pane.size.width));
        if window[1] < SMALLEST_WINDOW || width < NARROWEST_PANE {
            return None;
        }
        let moon = (window[1] * SHARE_OF_HEIGHT)
            .min(width * 0.16)
            .min(190.)
            .round();
        let radius = if is_moon {
            moon
        } else {
            (moon * SUN_TO_MOON).round()
        };
        let (across, lower) = match formatting::local(meh_client::now_ms()).hour() {
            6..=11 | 18..=21 => (0.3, 0.9),
            12..=14 | 22..=23 | 0..=3 => (0.5, 1.),
            _ => (0.7, 0.9),
        };
        let level = window[1] - LEVEL_ABOVE_BOTTOM;
        let up = radius * 0.45 * lower;
        Some(Self {
            window,
            is_moon,
            center: [(left + width * across).round(), (level - up).round()],
            radius,
        })
    }

    pub fn reach(&self) -> f32 {
        self.radius * if self.is_moon { 1. } else { LONG_RAY }
    }

    pub fn top(&self) -> f32 {
        self.center[1] - self.reach()
    }

    pub fn landscape(&self, sky: Sky, shown: [f32; 2]) -> Landscape {
        Landscape {
            shown,
            size: self.window,
            water: LEVEL_ABOVE_BOTTOM,
            light_at: self.center[0],
            light_radius: self.radius,
            tall: self.radius * 0.36,
            apart: self.radius * 0.8,
            seed: 31.,
            stars: if self.is_moon { 90 } else { 0 },
            stars_from: self.window[1] * 0.45,
            sky,
        }
    }
}

pub struct Scenery {
    pub landscape: Landscape,
    pub behind_light: Drawing,
    pub before_light: Drawing,
}

impl Scenery {
    pub fn keep<'a>(
        kept: &'a mut Option<Self>,
        landscape: Landscape,
        window: &mut Window,
    ) -> &'a mut Self {
        if let Some(mut before) = kept.take_if(|it| it.landscape != landscape) {
            before.behind_light.release(window);
            before.before_light.release(window);
        }
        kept.get_or_insert_with(|| {
            let [left, right] = landscape.shown;
            Self {
                behind_light: landscape.behind_light().between(left, right),
                before_light: landscape.before_light().between(left, right),
                landscape,
            }
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Landscape {
    pub shown: [f32; 2],
    pub size: [f32; 2],
    pub water: f32,
    pub light_at: f32,
    pub light_radius: f32,
    pub tall: f32,
    pub apart: f32,
    pub seed: f32,
    pub stars: usize,
    pub stars_from: f32,
    pub sky: Sky,
}

struct Range {
    tall: f32,
    apart: f32,
    seed: f32,
    alpha: f32,
    cut: f32,
    gap: f32,
}

fn chance(i: f32, j: f32) -> f32 {
    let n = (f64::from(i) * 12.9898 + f64::from(j) * 78.233).sin() * 43_758.547;
    (n - n.floor()) as f32
}

fn noise(x: f32, seed: f32) -> f32 {
    let i = x.floor();
    let t = x - i;
    let share = t * t * (3. - 2. * t);
    chance(i, seed) * (1. - share) + chance(i + 1., seed) * share
}

fn cut([x0, y0]: [f32; 2], [x1, y1]: [f32; 2], wide: f32) -> Shape {
    let (dx, dy) = (x1 - x0, y1 - y0);
    let half = wide / 2. / dx.hypot(dy).max(1.);
    let (nx, ny) = (-dy * half, dx * half);
    let (mx, my) = (x0 + dx * 0.3, y0 + dy * 0.3);
    vec![[x0, y0], [mx + nx, my + ny], [x1, y1], [mx - nx, my - ny]]
}

#[derive(Default)]
struct Cuts([Vec<Shape>; ALPHA_STEPS]);

impl Cuts {
    fn push(&mut self, alpha: f32, shape: Shape) {
        let step = (alpha * ALPHA_STEPS as f32).round().max(1.) as usize;
        self.0[step.min(ALPHA_STEPS) - 1].push(shape);
    }

    fn draw(self, ink: Rgba, drawing: &mut Drawing) {
        for (step, shapes) in self.0.into_iter().enumerate() {
            if !shapes.is_empty() {
                let a = ink.a * (step + 1) as f32 / ALPHA_STEPS as f32;
                drawing.fill(shapes, Rgba { a, ..ink });
            }
        }
    }
}

impl Landscape {
    pub fn level(&self) -> f32 {
        self.size[1] - self.water
    }

    pub fn behind_light(&self) -> Drawing {
        let mut drawing = Drawing::default();
        let mut cuts = Cuts::default();
        let [width, _] = self.size;
        let room = self.level() * 0.92 - self.stars_from;
        for i in 0..self.stars {
            let i = i as f32;
            let at = [
                chance(i, 1.) * width,
                self.stars_from + chance(i, 2.).powf(1.25) * room,
            ];
            let size = 0.7 + 5.2 * chance(i, 3.).powi(6);
            let bright = chance(i, 4.);
            if size < 1.5 {
                let half = size / 2.;
                let [x, y] = at;
                let dot = vec![
                    [x - half, y - half],
                    [x + half, y - half],
                    [x + half, y + half],
                    [x - half, y + half],
                ];
                cuts.push(0.35 + 0.5 * bright, dot);
            } else {
                cuts.push(0.5 + 0.5 * bright, star(at, size));
            }
        }
        cuts.draw(self.sky.ink, &mut drawing);
        drawing
    }

    pub fn before_light(&self) -> Drawing {
        let mut drawing = Drawing::default();
        let Self {
            tall, apart, seed, ..
        } = *self;
        let ranges = [
            Range {
                tall,
                apart,
                seed,
                alpha: 0.42,
                cut: 0.75,
                gap: 3.1,
            },
            Range {
                tall: tall * 0.62,
                apart: apart * 0.72,
                seed: seed + 5.,
                alpha: 0.68,
                cut: 0.95,
                gap: 2.8,
            },
            Range {
                tall: tall * 0.3,
                apart: apart * 0.6,
                seed: seed + 11.,
                alpha: 1.,
                cut: 1.15,
                gap: 2.5,
            },
        ];
        for range in ranges {
            self.range(&range, &mut drawing);
        }
        let ([width, _], level) = (self.size, self.level());
        let shore = vec![
            [0., level - 0.5],
            [width, level - 0.5],
            [width, level + 0.6],
            [0., level + 0.6],
        ];
        drawing.fill(vec![shore], self.sky.ink);
        self.water(&mut drawing);
        drawing
    }

    fn peaks(&self, range: &Range) -> Vec<[f32; 2]> {
        let Range {
            tall, apart, seed, ..
        } = *range;
        let mut peaks = vec![];
        let (mut x, mut i) = (-apart, 0.);
        while x < self.size[0] + apart * 2. {
            let from_light = ((x - self.light_at).abs() / (self.light_radius * 1.6)).min(1.);
            let height = tall * (0.4 + 0.75 * chance(i, seed + 7.)) * (0.62 + 0.38 * from_light);
            peaks.push([x, height]);
            x += apart * (0.55 + 0.9 * chance(i, seed));
            i += 1.;
        }
        peaks
    }

    fn range(&self, range: &Range, drawing: &mut Drawing) {
        let Range {
            tall,
            seed,
            alpha,
            cut: wide,
            gap,
            ..
        } = *range;
        let (level, [width, _]) = (self.level(), self.size);
        let peaks = self.peaks(range);
        let top = |x: f32| {
            let height = peaks
                .iter()
                .filter_map(|[at, height]| {
                    let off = (x - at).abs() / (height * 1.75 + 12.);
                    (off < 1.).then(|| height * (1. - off).powf(1.12))
                })
                .fold(0., f32::max);
            let rough =
                (noise(x / 9., seed) - 0.5) * 0.09 + (noise(x / 3.3, seed + 1.) - 0.5) * 0.045;
            level - height - (rough + 0.05) * tall
        };
        let ridge: Shape = (0..=(width / 2.).ceil() as usize)
            .map(|i| i as f32 * 2.)
            .map(|x| [x, top(x).min(level)])
            .collect();
        let mut ground = vec![[0., level]];
        ground.extend(&ridge);
        ground.push([ridge.last().map_or(0., |[x, _]| *x), level]);
        drawing.fill(vec![ground], self.sky.ground);

        let mut cuts = Cuts::default();
        let mut x = -tall;
        while x < width {
            let from = x + (chance(x, seed + 2.) - 0.5) * gap * 0.5;
            let y = top(from);
            let slope = (top(from + 4.) - top(from - 4.)) / 8.;
            let room = level - y;
            let roll = chance(x, seed + 3.);
            let at = x;
            x += gap;
            if room < 3. {
                continue;
            }
            let away = ((slope + 0.12) / 0.55).clamp(0., 1.);
            if away > 0.12 {
                let long = room * (0.3 + 0.62 * away) * (0.6 + 0.4 * roll);
                let to = [from + long * 0.46, (y + long).min(level - 0.5)];
                cuts.push(alpha, cut([from, y], to, wide * (0.55 + 0.75 * away)));
            } else if roll > 0.72 {
                let long = room * (0.1 + 0.2 * chance(at, seed + 4.));
                let to = [from - long * 0.3, y + 1. + long];
                cuts.push(alpha * 0.8, cut([from, y + 1.], to, wide * 0.6));
            }
            if away > 0.5 && roll > 0.35 && room > 14. {
                let down = room * (0.34 + 0.25 * roll);
                let left = room - down;
                let start = [from + down * 0.2, y + down];
                let end = [
                    start[0] + left * 0.4 * roll,
                    (start[1] + left * 0.75 * roll).min(level - 0.5),
                ];
                cuts.push(alpha * 0.8, cut(start, end, wide * 0.7));
            }
        }
        let ink = self.sky.ink;
        cuts.draw(ink, drawing);
        let a = ink.a * alpha;
        drawing.stroke(ridge, Rgba { a, ..ink }, wide * 0.95);
    }

    fn water(&self, drawing: &mut Drawing) {
        let (level, [width, height]) = (self.level(), self.size);
        let mut cuts = Cuts::default();
        for row in 1..60 {
            let row = row as f32;
            let y = level + 2.6 * row.powf(1.27);
            if y > height {
                break;
            }
            let near = (y - level) / self.water;
            let narrows = 0.3 * (std::f32::consts::PI * (near * 1.1).min(1.)).sin();
            let half = self.light_radius * (0.62 - narrows + 0.22 * near);
            let (mut x, mut j) = (-chance(row, 0.) * 60., 1.);
            while x < width {
                let off = (x - self.light_at).abs() / half;
                let roll = chance(row, j);
                let (long, apart) = if off < 1. {
                    let widens = (0.45 + self.light_radius / 260.).min(1.);
                    let long = (5. + 26. * roll * (1. - off * 0.55)) * (0.7 + near * 0.8) * widens;
                    if chance(j, row) > 0.12 + off * 0.45 {
                        let wide = (1.1 + 1.3 * near + 0.8 * (1. - off))
                            * (0.55 + self.light_radius / 400.).min(1.);
                        let lit = (1. - off * 0.45).max(0.35);
                        cuts.push(lit, cut([x, y], [x + long, y], wide));
                    }
                    (long, 3. + chance(j, row + 9.) * 6.)
                } else {
                    let long = (10. + 50. * roll * roll) * (0.6 + near);
                    if chance(j, row + 3.) < 0.3 - near * 0.1 {
                        cuts.push(0.42, cut([x, y], [x + long, y], 0.8 + 0.5 * near));
                    }
                    (long, 14. + chance(j, row + 9.) * 40.)
                };
                let (next, road) = (x + long + apart, self.light_at - half);
                let skips_road = x < road && next > road;
                x = if skips_road { road + roll * 4. } else { next };
                j += 1.;
            }
        }
        cuts.draw(self.sky.ink, drawing);
    }
}
