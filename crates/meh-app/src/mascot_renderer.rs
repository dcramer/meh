use crate::{
    drawing::{Drawing, Shape},
    mascot::Eyes,
    mascot_shading::{EYE, Face, Tone, line_bow, line_shift, mouth_line, sea_shade},
};
use gpui_kit::*;
use std::f32::consts::{PI, TAU};

const LINES_PER_RADIUS: f32 = 84.;
pub const LONG_RAY: f32 = 1.5;
const WAVY_RAY: f32 = 1.4;
const SIMPLE_EYES_BELOW: f32 = 60.;
const SIMPLE_RAYS_BELOW: f32 = 80.;
const DETAILED_FROM: f32 = 80.;
const DOTS_AND_HATCHES_FROM: f32 = 150.;

#[derive(Clone, Copy, PartialEq)]
pub struct Sky {
    pub ground: Rgba,
    pub ink: Rgba,
}

impl Sky {
    fn is_dark(self) -> bool {
        let brightness = |colour: Rgba| colour.r + colour.g + colour.b;
        brightness(self.ground) < brightness(self.ink)
    }
}

#[derive(Clone, Copy)]
pub struct Grain {
    line_gap: f32,
    dot_gap: f32,
}

pub const LARGE: Grain = Grain {
    line_gap: 3.6,
    dot_gap: 2.5,
};
pub const MEDIUM: Grain = Grain {
    line_gap: 2.6,
    dot_gap: 1.8,
};
pub const FINE: Grain = Grain {
    line_gap: 1.95,
    dot_gap: 1.25,
};

struct Star {
    x: f32,
    y: f32,
    size: f32,
}

const fn at(x: f32, y: f32, size: f32) -> Star {
    Star { x, y, size }
}

const STARS: [Star; 8] = [
    at(0.31, 0.12, 6.),
    at(0.14, 0.24, 11.),
    at(0.07, 0.6, 5.),
    at(0.2, 0.86, 8.),
    at(0.72, 0.07, 5.),
    at(0.86, 0.3, 9.),
    at(0.95, 0.12, 6.),
    at(0.81, 0.78, 5.),
];

struct Dot {
    u: f32,
    bow: f32,
    sea_shade: f32,
    tone: Tone,
}

struct Line {
    v: f32,
    is_even: bool,
    dots: Vec<Dot>,
}

impl Line {
    fn crosses_eyes(&self) -> bool {
        (self.v - EYE.y).abs() <= 0.15
    }
}

pub struct MascotRenderer {
    pub is_moon: bool,
    pub sky: Sky,
    pub center: [f32; 2],
    pub radius: f32,
    line_gap: f32,
    eyes: Option<Eyes>,
    eye_lines: Vec<Line>,
    behind_eyes: Drawing,
    around_eyes: Drawing,
    eyeballs: Drawing,
    in_front: Drawing,
}

impl MascotRenderer {
    pub fn new(
        is_moon: bool,
        sky: Sky,
        center: [f32; 2],
        radius: f32,
        grain: Grain,
        stars_over: Option<Bounds<Pixels>>,
    ) -> Self {
        let fine = if radius > DOTS_AND_HATCHES_FROM {
            0.8
        } else {
            1.
        };
        let line_gap = (radius / LINES_PER_RADIUS).max(grain.line_gap) * fine;
        let mut this = Self {
            is_moon,
            sky,
            center,
            radius,
            line_gap,
            eyes: None,
            eye_lines: vec![],
            behind_eyes: Drawing::default(),
            around_eyes: Drawing::default(),
            eyeballs: Drawing::default(),
            in_front: Drawing::default(),
        };
        let face = Face {
            is_moon,
            lids_open: 0.,
        };
        let has_seas = this.glows();
        let mut lines = vec![];
        let mut y = line_gap / 2. - radius;
        while y < radius {
            let v = y / radius;
            let half = radius * (1. - v * v).max(0.).sqrt();
            let count = (2. * half / grain.dot_gap).ceil() as usize;
            let dot = |at: usize| {
                let u = (at as f32 * grain.dot_gap - half).min(half) / radius;
                let sea_shade = if has_seas { sea_shade(u, v) } else { 0. };
                Dot {
                    u,
                    bow: line_bow(u, v),
                    sea_shade,
                    tone: this.tone(face, u, v, sea_shade),
                }
            };
            lines.push(Line {
                v,
                is_even: lines.len().is_multiple_of(2),
                dots: (0..=count).map(dot).collect(),
            });
            y += line_gap;
        }
        let (eye_lines, still): (Vec<_>, Vec<_>) = lines.into_iter().partition(Line::crosses_eyes);
        this.eye_lines = eye_lines;
        let Sky { ground, ink } = sky;

        let mut behind_eyes = Drawing::default();
        if is_moon {
            for (sky_bounds, Star { x, y, size }) in stars_over.into_iter().flat_map(each_star) {
                let [x, y] = [
                    f32::from(sky_bounds.left() + sky_bounds.size.width * x) - center[0],
                    f32::from(sky_bounds.top() + sky_bounds.size.height * y) - center[1],
                ];
                let is_beside_moon = x.hypot(y) > radius + size;
                if is_beside_moon {
                    behind_eyes.fill(vec![star([x, y], size)], ink);
                }
            }
        } else {
            for i in 0..28 {
                this.ray(i as f32 / 28., i % 2 == 1, &mut behind_eyes);
            }
        }
        behind_eyes.fill(vec![circle([0., 0.], radius)], ground);
        let mut engraved = this.engrave(&still);
        if !sky.is_dark() && radius > DOTS_AND_HATCHES_FROM {
            engraved.extend(this.cross_hatches(face));
        }
        behind_eyes.fill(engraved, ink);
        this.behind_eyes = behind_eyes;

        let mut in_front = Drawing::default();
        in_front.fill(vec![this.lips(face)], this.dark());
        in_front.outline(circle([0., 0.], radius), ink, (radius / 210.).max(1.4));
        if !sky.is_dark() && radius > DETAILED_FROM {
            let away_from_light = -radius * 0.006;
            let mut lit = circle([away_from_light; 2], radius * 0.997);
            lit.reverse();
            in_front.fill(vec![circle([0., 0.], radius), lit], ink);
        }
        this.in_front = in_front;
        this
    }

    pub fn paint(&mut self, window: &mut Window) {
        let center = self.center;
        self.behind_eyes.paint_picture(center, window);
        self.around_eyes.paint_paths(center, window);
        self.eyeballs.paint_paths(center, window);
        self.in_front.paint_picture(center, window);
    }

    pub fn release(&mut self, window: &mut Window) {
        self.behind_eyes.release(window);
        self.in_front.release(window);
    }

    fn glows(&self) -> bool {
        self.sky.is_dark() && self.radius > DETAILED_FROM
    }

    fn tone(&self, face: Face, u: f32, v: f32, sea_shade: f32) -> Tone {
        if self.glows() {
            face.glowing_tone(u, v, sea_shade)
        } else {
            face.tone(u, v)
        }
    }

    fn dark(&self) -> Rgba {
        if self.sky.is_dark() {
            self.sky.ground
        } else {
            self.sky.ink
        }
    }

    fn light(&self) -> Rgba {
        if self.sky.is_dark() {
            self.sky.ink
        } else {
            self.sky.ground
        }
    }

    pub fn redraw_eyes(&mut self, eyes: Eyes) {
        let before = self.eyes.replace(eyes);
        if before == Some(eyes) {
            return;
        }
        let lids_moved = before.is_none_or(|before| before.lids_open != eyes.lids_open);
        let face = Face {
            is_moon: self.is_moon,
            lids_open: eyes.lids_open,
        };
        if lids_moved {
            self.engrave_around_eyes(face);
        }
        let mut eyeballs = Drawing::default();
        for side in [-1., 1.] {
            if self.radius < SIMPLE_EYES_BELOW {
                self.simple_eye(side, eyes, &mut eyeballs);
            } else {
                self.eye(side, eyes, face, &mut eyeballs);
            }
        }
        self.eyeballs = eyeballs;
    }

    fn engrave_around_eyes(&mut self, face: Face) {
        let mut lines = std::mem::take(&mut self.eye_lines);
        for line in &mut lines {
            for dot in &mut line.dots {
                if (dot.u.abs() - EYE.x).abs() < 0.2 {
                    dot.tone = self.tone(face, dot.u, line.v, dot.sea_shade);
                }
            }
        }
        let mut around_eyes = Drawing::default();
        around_eyes.fill(self.engrave(&lines), self.sky.ink);
        self.eye_lines = lines;
        self.around_eyes = around_eyes;
    }

    fn weight(&self, brightness: f32) -> f32 {
        if self.sky.is_dark() {
            (brightness * 1.16 - 0.1).max(0.).powf(1.25).min(0.94)
        } else {
            ((1. - brightness) * 1.5 - 0.06).max(0.).powf(0.85).min(0.9)
        }
    }

    fn engrave(&self, lines: &[Line]) -> Vec<Shape> {
        const THINNEST_LINE: f32 = 0.22;
        let has_dots = self.radius > DOTS_AND_HATCHES_FROM;
        let thinnest_dot = if self.sky.is_dark() { 0.13 } else { 0.03 };
        let mut shapes = vec![];
        for Line { v, is_even, dots } in lines {
            let (mut top, mut bottom) = (vec![], vec![]);
            let mut end = |top: &mut Shape, bottom: &mut Shape, dot: Option<Shape>| {
                if top.len() > 1 {
                    top.extend(bottom.iter().rev());
                    shapes.push(std::mem::take(top));
                }
                top.clear();
                bottom.clear();
                shapes.extend(dot);
            };
            for (i, dot) in dots.iter().enumerate() {
                let half = self.weight(dot.tone.brightness) * self.line_gap / 2.;
                let [x, y] =
                    [dot.u, v - line_shift(dot.tone.relief) + dot.bow].map(|n| n * self.radius);
                if half < THINNEST_LINE {
                    let is_its_turn = i % 4 == if *is_even { 0 } else { 2 };
                    let shows = has_dots && half > thinnest_dot && is_its_turn;
                    let dot = shows.then(|| diamond([x, y], 0.38 + half * 2.));
                    end(&mut top, &mut bottom, dot);
                    continue;
                }
                top.push([x, y - half]);
                bottom.push([x, y + half]);
            }
            end(&mut top, &mut bottom, None);
        }
        shapes
    }

    fn cross_hatches(&self, face: Face) -> Vec<Shape> {
        let mut shapes = vec![];
        let mut ring = 23;
        while (ring as f32) * 0.026 < 0.985 {
            let across = ring as f32 * 0.026;
            let darkest = 0.5 + if ring % 2 == 1 { 0.12 } else { 0. };
            let mut run = vec![];
            for step in 0..=154 {
                let v = -0.9 + step as f32 * 0.012;
                let u = across * (1. - v * v).sqrt();
                let is_dark = self.weight(face.tone(u, v).brightness) > darkest;
                if is_dark {
                    run.push(face.shifted(u, v).map(|n| n * self.radius));
                }
                if !is_dark || step == 154 {
                    if run.len() > 4 {
                        let swells = |at: f32| (PI * at).sin().max(0.).powf(0.6);
                        shapes.push(taper(&run, self.radius / 190., swells));
                    }
                    run.clear();
                }
            }
            ring += 1;
        }
        shapes
    }

    fn simple_eye(&self, side: f32, eyes: Eyes, drawing: &mut Drawing) {
        let r = self.radius;
        let [x, y] = [side * EYE.x * r, EYE.y * r];
        let [wide, tall] = [0.19 * r, 0.12 * r];
        let (dark, light) = (self.dark(), self.light());
        let arc = |from: f32, to: f32, [x, y]: [f32; 2], [wide, tall]: [f32; 2]| -> Shape {
            let at = |i| {
                let (sin, cos) = (from + (to - from) * i as f32 / 16.).sin_cos();
                [x + wide * cos, y + tall * sin]
            };
            (0..=16).map(at).collect()
        };
        let swells = |least: f32| move |at: f32| least + (1. - least) * (PI * at).sin();
        let lower = arc(0.1, PI - 0.1, [x, y], [wide, tall]);
        let arched = |i: i32| {
            let arch = (i as f32 / 8. * PI).sin();
            let across = (i as f32 / 4. - 1.) * 0.2;
            [x + across * r, y - 0.2 * r - 0.03 * r * arch]
        };
        let brow = taper(
            &(0..9).map(arched).collect::<Shape>(),
            0.05 * r,
            swells(0.4),
        );
        let is_asleep = eyes.lids_open < -0.5;
        if is_asleep {
            let lid = arc(0., 2. * PI, [x, y], [wide * 0.95, tall * 0.9]);
            let closed = taper(&lower, 0.06 * r, swells(0.4));
            drawing.fill(vec![lid], light);
            return drawing.fill(vec![closed, brow], dark);
        }
        drawing.fill(vec![arc(0.06, PI - 0.06, [x, y], [wide, tall])], light);
        let pupil = [x + eyes.gaze[0] * r, y + 0.01 * r];
        let pupil = arc(-0.1, PI + 0.1, pupil, [0.075 * r, 0.085 * r]);
        let lid = [
            [-1.08, 0.012],
            [-0.5, -0.012],
            [0., -0.018],
            [0.5, -0.012],
            [1.08, 0.012],
        ]
        .map(|[across, lift]: [f32; 2]| [x + wide * across, y + lift * r]);
        drawing.fill(vec![pupil], dark);
        drawing.fill(
            vec![
                taper(&lid, 0.062 * r, swells(0.55)),
                taper(&lower, 0.026 * r, |_| 1.),
                brow,
            ],
            dark,
        );
    }

    fn eye(&self, side: f32, eyes: Eyes, face: Face, drawing: &mut Drawing) {
        let r = self.radius;
        let at = |u, v| face.shifted(u, v).map(|n| n * r);
        let (mut upper, mut lower, mut crease) = (vec![], vec![], vec![]);
        for i in 0..=24 {
            let along = i as f32 / 12. - 1.;
            let x = 0.162 * along;
            let u = side * EYE.x + x;
            let low = EYE.y + EYE.tall * (1. - (x / EYE.wide).powi(2)).max(0.).sqrt();
            upper.push(at(u, low.min(face.upper_lid(u)) - 0.006));
            lower.push(at(u, low));
            let x = 0.178 * along;
            let high = EYE.y - (EYE.tall + 0.02) * (1. - (x / 0.186).powi(2)).sqrt();
            crease.push(at(side * EYE.x + x, high - 0.004));
        }
        let opening = EyeOpening { upper, lower };
        let x = (side * EYE.x + eyes.gaze[0]) * r;
        let y = (EYE.y + 0.004 + eyes.gaze[1] + line_bow(EYE.x, EYE.y)) * r;
        let (dark, light) = (self.dark(), self.light());
        drawing.fill(vec![opening.clip_disc([x, y], 0.083 * r)], dark);
        for i in 0..30 {
            let (sin, cos) = (i as f32 / 15. * PI).sin_cos();
            let spoke = |far: f32| [x + cos * far * r, y + sin * far * r];
            let seen = opening.clip_line(spoke(0.046), spoke(0.071));
            drawing.stroke(seen, light, (r / 380.).max(0.8));
        }
        let glint = [x - 0.026 * r, y + 0.022 * r];
        drawing.fill(vec![opening.clip_disc(glint, 0.013 * r)], light);
        let EyeOpening {
            mut upper,
            mut lower,
        } = opening;
        if r < DETAILED_FROM {
            drawing.stroke(upper, dark, r * 0.028);
            drawing.stroke(lower, dark, r * 0.008);
            return;
        }
        if side < 0. {
            upper.reverse();
            lower.reverse();
            crease.reverse();
        }
        if let Some([x, y]) = upper.last().copied() {
            upper.push([x + side * r * 0.016, y + r * 0.004]);
        }
        let creases = |at: f32| (PI * (at * 0.94 + 0.03).min(1.)).sin().max(0.).powf(0.8);
        let lashes = |at: f32| {
            let swell = (PI * (at * 0.86 + 0.04).min(1.)).sin();
            0.3 + 0.7 * swell - 0.3 * (at - 0.8).max(0.) / 0.2
        };
        let rims = |at: f32| 0.35 + 0.65 * (PI * at).sin();
        drawing.fill(
            vec![
                taper(&crease, r * 0.013, creases),
                taper(&upper, r * 0.034, lashes),
                taper(&lower, r * 0.012, rims),
            ],
            dark,
        );
    }

    fn lips(&self, face: Face) -> Shape {
        let thicker = if self.radius < SIMPLE_EYES_BELOW {
            2.2
        } else {
            1.
        };
        let at = |i: i32, side: f32| {
            let along = i as f32 / 20.;
            let u = along * 0.285;
            let half = (0.0035 + 0.0085 * (1. - along * along)) * thicker;
            face.shifted(u, mouth_line(u) + side * half)
                .map(|n| n * self.radius)
        };
        let top = (-20..=20).map(|i| at(i, -1.));
        top.chain((-20..=20).rev().map(|i| at(i, 1.))).collect()
    }

    fn ray(&self, share_of_turn: f32, wavy: bool, drawing: &mut Drawing) {
        let r = self.radius;
        let (from, to) = (r * 1.035, r * if wavy { WAVY_RAY } else { LONG_RAY });
        let heading = (share_of_turn - 0.25) * TAU;
        let on = |across: f32, along: f32| {
            let sway = if wavy {
                (along * PI * 2.1).sin() * 0.05 * (0.35 + along)
            } else {
                0.
            };
            let angle = heading + across * (PI / 28.) * 0.93 * (1. - along) + sway;
            let far = from + (to - from) * along;
            [angle.cos() * far, angle.sin() * far]
        };
        let side = |across: f32, end: f32| (0..=20).map(move |i| on(across, i as f32 / 20. * end));
        let edge: Shape = side(-1., 1.).chain(side(1., 1.).rev()).collect();
        let Sky { ground, ink } = self.sky;
        let is_simple = r < SIMPLE_RAYS_BELOW;
        let (hatches, apart, outline, hatch) = if is_simple {
            (3, 2., 1., 0.6)
        } else {
            (6, 1., 1.3, 1.)
        };
        let shaded = if heading.sin() * 0.75 > heading.cos() * 0.66 {
            1.
        } else {
            -1.
        };
        drawing.fill(vec![edge.clone()], ground);
        drawing.outline(edge, ink, (r / 230.).max(outline));
        for i in 0..hatches {
            let i = i as f32;
            let [across, end] = [0.86 - i * apart * 0.17, 0.9 - i * apart * 0.13];
            let width = (r / 330.).max(hatch) * (1.25 - i * 0.09);
            drawing.stroke(side(shaded * across, end).collect(), ink, width);
        }
        if !is_simple {
            let edge: Shape = side(shaded, 1.).collect();
            let narrows = |at: f32| (1. - at).max(0.).sqrt();
            drawing.fill(vec![taper(&edge, r / 62., narrows)], ink);
        }
    }
}

struct EyeOpening {
    upper: Shape,
    lower: Shape,
}

impl EyeOpening {
    fn top_and_bottom(&self, x: f32) -> Option<(f32, f32)> {
        let next = self.upper.iter().position(|[there, _]| *there >= x)?;
        let last = next.checked_sub(1)?;
        let (from, to) = (self.upper[last][0], self.upper[next][0]);
        let share = (x - from) / (to - from);
        let on = |edge: &[[f32; 2]]| edge[last][1] + (edge[next][1] - edge[last][1]) * share;
        Some((on(&self.upper), on(&self.lower)))
    }

    fn clip_disc(&self, [x, y]: [f32; 2], radius: f32) -> Shape {
        const STEPS: i32 = 32;
        let (mut top, mut bottom) = (vec![], vec![]);
        for i in -STEPS..=STEPS {
            let across = i as f32 / STEPS as f32;
            let half = radius * (1. - across * across).sqrt();
            let x = x + across * radius;
            if let Some((upper, lower)) = self.top_and_bottom(x)
                && upper.max(y - half) <= lower.min(y + half)
            {
                top.push([x, upper.max(y - half)]);
                bottom.push([x, lower.min(y + half)]);
            }
        }
        top.extend(bottom.iter().rev());
        top
    }

    fn clip_line(&self, from: [f32; 2], to: [f32; 2]) -> Shape {
        let on = |i: i32| {
            let share = i as f32 / 8.;
            [0, 1].map(|n| from[n] + (to[n] - from[n]) * share)
        };
        let open = |[x, y]: &[f32; 2]| {
            let edges = self.top_and_bottom(*x);
            edges.is_some_and(|(upper, lower)| (upper..=lower).contains(y))
        };
        (0..=8).map(on).filter(open).collect()
    }
}

fn each_star(over: Bounds<Pixels>) -> impl Iterator<Item = (Bounds<Pixels>, Star)> {
    STARS.into_iter().map(move |star| (over, star))
}

fn circle([x, y]: [f32; 2], radius: f32) -> Shape {
    let corners_too_blunt_to_see = (radius.sqrt() * 12.) as usize + 8;
    let corner = |i: usize| {
        let (sin, cos) = (i as f32 / corners_too_blunt_to_see as f32 * TAU).sin_cos();
        [x + cos * radius, y + sin * radius]
    };
    (0..corners_too_blunt_to_see).map(corner).collect()
}

pub fn star([x, y]: [f32; 2], size: f32) -> Shape {
    let corner = |i: usize| {
        let (sin, cos) = (i as f32 / 4. * PI).sin_cos();
        let far = if i % 2 == 1 { size * 0.226 } else { size };
        [x + cos * far, y + sin * far]
    };
    (0..8).map(corner).collect()
}

fn diamond([x, y]: [f32; 2], size: f32) -> Shape {
    vec![[x, y - size], [x + size, y], [x, y + size], [x - size, y]]
}

fn taper(line: &[[f32; 2]], width: f32, share: impl Fn(f32) -> f32) -> Shape {
    let last = line.len().saturating_sub(1);
    let side = |side: f32, i: usize| {
        let ([x0, y0], [x1, y1]) = (line[i.saturating_sub(1)], line[(i + 1).min(last)]);
        let (dx, dy) = (x1 - x0, y1 - y0);
        let half = side * width * share(i as f32 / last.max(1) as f32) / 2.;
        let long = dx.hypot(dy).max(f32::EPSILON);
        let [x, y] = line[i];
        [x + dy / long * half, y - dx / long * half]
    };
    let over = (0..line.len()).map(|i| side(1., i));
    over.chain((0..line.len()).rev().map(|i| side(-1., i)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn a_pupil_never_shows_outside_its_eye() {
        let opening = EyeOpening {
            upper: vec![[0., 0.], [10., -2.], [20., 0.]],
            lower: vec![[0., 0.], [10., 4.], [20., 0.]],
        };
        for [x, y] in opening.clip_disc([12., 1.], 6.) {
            let (upper, lower) = opening.top_and_bottom(x).unwrap();
            assert!(y >= upper - 0.001 && y <= lower + 0.001, "{x}, {y}");
        }
        assert_eq!(opening.clip_disc([40., 1.], 6.), Shape::new());
        assert_eq!(opening.clip_line([10., 8.], [10., 12.]), Shape::new());
    }
}
