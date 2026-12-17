use crate::{
    face::Eyes,
    look::hex,
    relief::{EYE, Face, Tone, line_shift, mouth_line},
};
use gpui_kit::*;
use std::f32::consts::{PI, TAU};

const LINES_PER_RADIUS: f32 = 84.;
pub const LONG_RAY: f32 = 1.5;
const WAVY_RAY: f32 = 1.4;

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
pub const SMALL: Grain = Grain {
    line_gap: 2.6,
    dot_gap: 1.6,
};

pub const NIGHT: Sky = Sky {
    ground: hex(0x191a1d),
    ink: hex(0xeceae6),
};
pub const DAY: Sky = Sky {
    ground: hex(0xf0b341),
    ink: hex(0x1b1c1e),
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
    tone: Tone,
}

struct Line {
    v: f32,
    dots: Vec<Dot>,
}

impl Line {
    fn crosses_eyes(&self) -> bool {
        (self.v - EYE.y).abs() <= 0.15
    }
}

pub struct Engraving {
    pub is_moon: bool,
    pub sky: Sky,
    pub center: [f32; 2],
    pub radius: f32,
    line_gap: f32,
    eyes: Option<Eyes>,
    eye_lines: Vec<Line>,
    behind_eyes: Vec<(Path, Rgba)>,
    around_eyes: Vec<(Path, Rgba)>,
    in_front: Vec<(Path, Rgba)>,
}

impl Engraving {
    pub fn new(
        is_moon: bool,
        sky: Sky,
        center: [f32; 2],
        radius: f32,
        grain: Grain,
        stars_over: Option<Bounds<Pixels>>,
    ) -> Self {
        let line_gap = (radius / LINES_PER_RADIUS).max(grain.line_gap);
        let face = Face {
            is_moon,
            lids_open: 0.,
        };
        let mut lines = vec![];
        let mut y = line_gap / 2. - radius;
        while y < radius {
            let v = y / radius;
            let half = radius * (1. - v * v).max(0.).sqrt();
            let count = (2. * half / grain.dot_gap) as usize;
            let dot = |at: usize| {
                let u = (at as f32 * grain.dot_gap - half) / radius;
                Dot {
                    u,
                    tone: face.tone(u, v),
                }
            };
            lines.push(Line {
                v,
                dots: (0..=count).map(dot).collect(),
            });
            y += line_gap;
        }
        let (eye_lines, still): (Vec<_>, Vec<_>) = lines.into_iter().partition(Line::crosses_eyes);
        let mut this = Self {
            is_moon,
            sky,
            center,
            radius,
            line_gap,
            eyes: None,
            eye_lines,
            behind_eyes: vec![],
            around_eyes: vec![],
            in_front: vec![],
        };
        let Sky { ground, ink } = sky;

        let mut behind_eyes = Pen::new(center);
        if is_moon {
            for (sky_bounds, Star { x, y, size }) in stars_over.into_iter().flat_map(each_star) {
                let [x, y] = [
                    f32::from(sky_bounds.left() + sky_bounds.size.width * x) - center[0],
                    f32::from(sky_bounds.top() + sky_bounds.size.height * y) - center[1],
                ];
                let is_beside_moon = x.hypot(y) > radius + size;
                if is_beside_moon {
                    behind_eyes.fill(&[star([x, y], size)], ink);
                }
            }
        } else {
            for i in 0..28 {
                this.ray(i as f32 / 28., i % 2 == 1, &mut behind_eyes);
            }
        }
        behind_eyes.fill(&[circle([0., 0.], radius)], ground);
        behind_eyes.fill(&this.engrave(&still), ink);
        this.behind_eyes = behind_eyes.drawn;

        let mut in_front = Pen::new(center);
        in_front.fill(&[this.lips(face)], this.dark());
        in_front.outline(&circle([0., 0.], radius), ink, (radius / 210.).max(1.4));
        this.in_front = in_front.drawn;
        this
    }

    pub fn paths(&self) -> Vec<(Path, Rgba)> {
        let parts = [&self.behind_eyes, &self.around_eyes, &self.in_front];
        parts.into_iter().flatten().cloned().collect()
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
        if self.eyes.replace(eyes) == Some(eyes) {
            return;
        }
        let face = Face {
            is_moon: self.is_moon,
            lids_open: eyes.lids_open,
        };
        for line in &mut self.eye_lines {
            for dot in &mut line.dots {
                if (dot.u.abs() - EYE.x).abs() < 0.2 {
                    dot.tone = face.tone(dot.u, line.v);
                }
            }
        }
        let mut pen = Pen::new(self.center);
        pen.fill(&self.engrave(&self.eye_lines), self.sky.ink);
        for side in [-1., 1.] {
            self.eye(side, eyes, face, &mut pen);
        }
        self.around_eyes = pen.drawn;
    }

    fn engrave(&self, lines: &[Line]) -> Vec<Vec<[f32; 2]>> {
        let mut shapes = vec![];
        for Line { v, dots } in lines {
            let (mut top, mut bottom) = (vec![], vec![]);
            let mut end = |top: &mut Vec<[f32; 2]>, bottom: &mut Vec<[f32; 2]>| {
                if top.len() > 1 {
                    top.extend(bottom.iter().rev());
                    shapes.push(std::mem::take(top));
                }
                top.clear();
                bottom.clear();
            };
            for dot in dots {
                let weight = if self.sky.is_dark() {
                    (dot.tone.brightness * 1.16 - 0.1).max(0.).powf(1.25)
                } else {
                    ((1. - dot.tone.brightness) * 1.5 - 0.06).max(0.).powf(0.85)
                };
                let half = weight.min(0.94) * self.line_gap / 2.;
                if half < 0.22 {
                    end(&mut top, &mut bottom);
                    continue;
                }
                let [x, y] = [dot.u, v - line_shift(dot.tone.relief)].map(|n| n * self.radius);
                top.push([x, y - half]);
                bottom.push([x, y + half]);
            }
            end(&mut top, &mut bottom);
        }
        shapes
    }

    fn eye(&self, side: f32, eyes: Eyes, face: Face, pen: &mut Pen) {
        let r = self.radius;
        let at = |u, v| face.shifted(u, v).map(|n| n * r);
        let (mut upper, mut lower) = (vec![], vec![]);
        for i in 0..=24 {
            let x = 0.162 * (i as f32 / 12. - 1.);
            let u = side * EYE.x + x;
            let low = EYE.y + EYE.tall * (1. - (x / EYE.wide).powi(2)).max(0.).sqrt();
            upper.push(at(u, low.min(face.upper_lid(u)) - 0.006));
            lower.push(at(u, low));
        }
        let opening = EyeOpening { upper, lower };
        let x = (side * EYE.x + eyes.gaze[0]) * r;
        let y = (EYE.y + 0.004 + eyes.gaze[1]) * r;
        let (dark, light) = (self.dark(), self.light());
        pen.fill(&[opening.clip_disc([x, y], 0.083 * r)], dark);
        for i in 0..30 {
            let (sin, cos) = (i as f32 / 15. * PI).sin_cos();
            let spoke = |far: f32| [x + cos * far * r, y + sin * far * r];
            let seen = opening.clip_line(spoke(0.046), spoke(0.071));
            pen.stroke(&seen, light, (r / 380.).max(0.8));
        }
        let glint = [x - 0.026 * r, y + 0.022 * r];
        pen.fill(&[opening.clip_disc(glint, 0.013 * r)], light);
        pen.stroke(&opening.upper, dark, r * 0.028);
        pen.stroke(&opening.lower, dark, r * 0.008);
    }

    fn lips(&self, face: Face) -> Vec<[f32; 2]> {
        let at = |i: i32, side: f32| {
            let along = i as f32 / 20.;
            let u = along * 0.285;
            let half = 0.0035 + 0.0085 * (1. - along * along);
            face.shifted(u, mouth_line(u) + side * half)
                .map(|n| n * self.radius)
        };
        let top = (-20..=20).map(|i| at(i, -1.));
        top.chain((-20..=20).rev().map(|i| at(i, 1.))).collect()
    }

    fn ray(&self, share_of_turn: f32, wavy: bool, pen: &mut Pen) {
        let r = self.radius;
        let (from, to) = (r * 1.035, r * if wavy { WAVY_RAY } else { LONG_RAY });
        let on = |across: f32, along: f32| {
            let sway = if wavy {
                (along * PI * 2.1).sin() * 0.05 * (0.35 + along)
            } else {
                0.
            };
            let angle =
                (share_of_turn - 0.25) * TAU + across * (PI / 28.) * 0.93 * (1. - along) + sway;
            let far = from + (to - from) * along;
            [angle.cos() * far, angle.sin() * far]
        };
        let side = |across: f32, end: f32| (0..=20).map(move |i| on(across, i as f32 / 20. * end));
        let edge: Vec<_> = side(-1., 1.).chain(side(1., 1.).rev()).collect();
        pen.fill(std::slice::from_ref(&edge), self.sky.ground);
        pen.outline(&edge, self.sky.ink, (r / 230.).max(1.3));
        for i in 0..6 {
            let i = i as f32;
            let line: Vec<_> = side(0.86 - i * 0.17, 0.9 - i * 0.13).collect();
            pen.stroke(&line, self.sky.ink, (r / 330.).max(1.));
        }
    }
}

struct EyeOpening {
    upper: Vec<[f32; 2]>,
    lower: Vec<[f32; 2]>,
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

    fn clip_disc(&self, [x, y]: [f32; 2], radius: f32) -> Vec<[f32; 2]> {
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

    fn clip_line(&self, from: [f32; 2], to: [f32; 2]) -> Vec<[f32; 2]> {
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

fn circle([x, y]: [f32; 2], radius: f32) -> Vec<[f32; 2]> {
    let corners_too_blunt_to_see = (radius.sqrt() * 12.) as usize + 8;
    let corner = |i: usize| {
        let (sin, cos) = (i as f32 / corners_too_blunt_to_see as f32 * TAU).sin_cos();
        [x + cos * radius, y + sin * radius]
    };
    (0..corners_too_blunt_to_see).map(corner).collect()
}

fn star([x, y]: [f32; 2], size: f32) -> Vec<[f32; 2]> {
    let corner = |i: usize| {
        let (sin, cos) = (i as f32 / 4. * PI).sin_cos();
        let far = if i % 2 == 1 { size * 0.226 } else { size };
        [x + cos * far, y + sin * far]
    };
    (0..8).map(corner).collect()
}

struct Pen {
    center: [f32; 2],
    drawn: Vec<(Path, Rgba)>,
}

impl Pen {
    fn new(center: [f32; 2]) -> Self {
        Self {
            center,
            drawn: vec![],
        }
    }

    fn point(&self, [x, y]: [f32; 2]) -> Point<Pixels> {
        point(px(self.center[0] + x), px(self.center[1] + y))
    }

    fn fill(&mut self, shapes: &[Vec<[f32; 2]>], colour: Rgba) {
        let mut path = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions {
            fill_rule: FillRule::NonZero,
        }));
        for shape in shapes.iter().filter(|shape| shape.len() > 2) {
            let points: Vec<_> = shape.iter().map(|at| self.point(*at)).collect();
            path.add_polygon(&points, true);
        }
        self.keep(path, colour);
    }

    fn stroke(&mut self, line: &[[f32; 2]], colour: Rgba, width: f32) {
        self.draw(line, false, colour, width);
    }

    fn outline(&mut self, shape: &[[f32; 2]], colour: Rgba, width: f32) {
        self.draw(shape, true, colour, width);
    }

    fn draw(&mut self, line: &[[f32; 2]], closed: bool, colour: Rgba, width: f32) {
        if line.len() < 2 {
            return;
        }
        let mut path =
            PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(StrokeOptions {
                line_width: width,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            }));
        let points: Vec<_> = line.iter().map(|at| self.point(*at)).collect();
        path.add_polygon(&points, closed);
        self.keep(path, colour);
    }

    fn keep(&mut self, path: PathBuilder, colour: Rgba) {
        self.drawn
            .extend(path.build().ok().map(|path| (path, colour)));
    }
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
        assert_eq!(opening.clip_disc([40., 1.], 6.), Vec::<[f32; 2]>::new());
        assert_eq!(
            opening.clip_line([10., 8.], [10., 12.]),
            Vec::<[f32; 2]>::new()
        );
    }
}
