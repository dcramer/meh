pub struct Eye {
    pub x: f32,
    pub y: f32,
    pub wide: f32,
    pub tall: f32,
}

pub const EYE: Eye = Eye {
    x: 0.33,
    y: -0.12,
    wide: 0.165,
    tall: 0.115,
};

struct Crater {
    x: f32,
    y: f32,
    size: f32,
}

const fn crater(x: f32, y: f32, size: f32) -> Crater {
    Crater { x, y, size }
}

const CRATERS: [Crater; 8] = [
    crater(-0.42, -0.62, 0.085),
    crater(-0.2, -0.76, 0.045),
    crater(0.5, -0.55, 0.06),
    crater(-0.7, 0.18, 0.065),
    crater(0.58, 0.42, 0.08),
    crater(-0.46, 0.62, 0.055),
    crater(0.28, 0.8, 0.05),
    crater(0.1, -0.6, 0.03),
];

struct Sea {
    center: [f32; 2],
    size: [f32; 2],
}

const fn sea(x: f32, y: f32, wide: f32, tall: f32) -> Sea {
    Sea {
        center: [x, y],
        size: [wide, tall],
    }
}

const SEAS: [Sea; 5] = [
    sea(-0.66, -0.2, 0.2, 0.3),
    sea(0.2, -0.62, 0.34, 0.15),
    sea(-0.3, -0.42, 0.24, 0.13),
    sea(0.62, -0.1, 0.16, 0.2),
    sea(-0.5, 0.42, 0.26, 0.2),
];

const LINE_SHIFT_PER_RELIEF: f32 = 0.16;
const LINE_BOW: f32 = 0.13;

#[derive(Clone, Copy)]
pub struct Face {
    pub is_moon: bool,
    pub lids_open: f32,
}

pub struct Tone {
    pub brightness: f32,
    pub relief: f32,
}

fn sq(n: f32) -> f32 {
    n * n
}

fn exp_minus(n: f32) -> f32 {
    const TOO_SMALL_TO_SEE: f32 = 9.;
    if n > TOO_SMALL_TO_SEE { 0. } else { (-n).exp() }
}

fn gaussian(u: f32, v: f32, center: [f32; 2], size: [f32; 2]) -> f32 {
    exp_minus(sq((u - center[0]) / size[0]) + sq((v - center[1]) / size[1]))
}

fn smoothstep(from: f32, to: f32, at: f32) -> f32 {
    let t = ((at - from) / (to - from)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn ball(u: f32, v: f32) -> f32 {
    0.9 * (1. - u * u - v * v).max(0.0004).sqrt()
}

pub fn line_bow(u: f32, v: f32) -> f32 {
    LINE_BOW * (1. - u * u - v * v).max(0.).sqrt()
}

pub fn sea_shade(u: f32, v: f32) -> f32 {
    let deepest = SEAS
        .iter()
        .map(|sea| gaussian(u, v, sea.center, sea.size))
        .fold(0., f32::max);
    0.15 * smoothstep(0.35, 0.75, deepest)
}

pub fn mouth_line(u: f32) -> f32 {
    0.45 + 0.22 * u * u + 0.05 * u
}

fn depth_in_eye(u: f32, v: f32, margin: f32) -> f32 {
    1. - sq((u.abs() - EYE.x) / (EYE.wide + margin)) - sq((v - EYE.y) / (EYE.tall + margin))
}

fn brows(u: f32, v: f32) -> f32 {
    let a = u.abs();
    let right = smoothstep(-0.12, 0.12, u);
    let brow = -0.303 - 0.057 * right + (a - 0.3) * (0.14 - 0.09 * right);
    let hollow_below = gaussian(a, v, [0.3, -0.16], [0.17, 0.1]);
    0.075 * gaussian(a, v, [0.32, brow], [0.2, 0.05]) - 0.1 * hollow_below
}

fn nose(u: f32, v: f32) -> f32 {
    let along = smoothstep(-0.34, 0.1, v) * (1. - smoothstep(0.17, 0.25, v));
    let bridge = 0.155 * exp_minus(sq(u / 0.074)) * along;
    let tip = 0.1 * gaussian(u, v, [0., 0.16], [0.078, 0.066]);
    let nostrils = 0.05 * gaussian(u.abs(), v, [0.082, 0.185], [0.038, 0.038]);
    let groove_below = 0.014 * gaussian(u, v, [0., 0.31], [0.028, 0.06]);
    bridge + tip + nostrils - groove_below
}

fn cheeks(u: f32, v: f32) -> f32 {
    let a = u.abs();
    let along = ((a - 0.13) * 0.14 + (v - 0.2) * 0.25) / (sq(0.14) + sq(0.25));
    let along = along.clamp(0., 1.);
    let off = sq(a - 0.13 - 0.14 * along - 0.03 * (along * 3.1).sin()) + sq(v - 0.2 - 0.25 * along);
    let fold_to_mouth = 0.017 * exp_minus(off / sq(0.024));
    0.08 * gaussian(a, v, [0.44, 0.17], [0.19, 0.16]) - fold_to_mouth
}

fn mouth_and_chin(u: f32, v: f32) -> f32 {
    let line = mouth_line(u);
    let upper_lip = 0.03 * gaussian(u, v, [0., line - 0.04], [0.2, 0.03]);
    let lower_lip = 0.045 * gaussian(u, v, [0., line + 0.045], [0.17, 0.036]);
    let between = 0.03 * exp_minus(sq((v - line) / 0.014)) * (1. - smoothstep(0.22, 0.31, u.abs()));
    let chin = 0.06 * gaussian(u, v, [0., 0.72], [0.15, 0.09]);
    let above_chin = 0.03 * gaussian(u, v, [0., 0.59], [0.15, 0.035]);
    upper_lip + lower_lip - between + chin - above_chin
}

fn bags_under_eyes(u: f32, v: f32) -> f32 {
    let a = u.abs();
    0.04 * gaussian(a, v, [0.33, 0.045], [0.13, 0.03])
        - 0.03 * gaussian(a, v, [0.34, 0.095], [0.13, 0.016])
}

fn craters(u: f32, v: f32) -> f32 {
    let near = |it: &&Crater| (u - it.x).abs() <= 2. * it.size && (v - it.y).abs() <= 2. * it.size;
    let one = |it: &Crater| {
        let d = (sq(u - it.x) + sq(v - it.y)).sqrt() / it.size;
        let (rim, floor) = (exp_minus(sq((d - 1.) / 0.32)), exp_minus(sq(sq(d / 0.8))));
        0.27 * it.size * (rim - floor)
    };
    CRATERS.iter().filter(near).map(one).sum()
}

impl Face {
    pub fn upper_lid(self, u: f32) -> f32 {
        let tilt = if u < 0. { -0.006 } else { 0.008 };
        EYE.y + 0.012 - self.lids_open * 0.075 + 0.12 * sq(u.abs() - EYE.x) + tilt
    }

    fn eyes(self, u: f32, v: f32) -> f32 {
        let eyeball = 0.07 * depth_in_eye(u, v, 0.).max(0.).sqrt();
        let under_lid = depth_in_eye(u, v, 0.02);
        if under_lid > 0. && v < self.upper_lid(u) {
            eyeball + 0.115 * smoothstep(-0.02, 0.85, under_lid)
        } else {
            eyeball
        }
    }

    fn height(self, u: f32, v: f32) -> f32 {
        let face = brows(u, v)
            + nose(u, v)
            + cheeks(u, v)
            + mouth_and_chin(u, v)
            + self.eyes(u, v)
            + bags_under_eyes(u, v);
        let craters = if self.is_moon { craters(u, v) } else { 0. };
        ball(u, v) + face + craters
    }

    fn light(self) -> [f32; 3] {
        if self.is_moon {
            [-0.56, -0.33, 0.76]
        } else {
            [-0.34, -0.3, 0.89]
        }
    }

    fn slope(self, u: f32, v: f32, height: f32) -> [f32; 2] {
        let inwards = |n: f32| if n > 0. { -0.004 } else { 0.004 };
        let (eu, ev) = (inwards(u), inwards(v));
        [
            (self.height(u + eu, v) - height) / eu,
            (self.height(u, v + ev) - height) / ev,
        ]
    }

    pub fn tone(self, u: f32, v: f32) -> Tone {
        let height = self.height(u, v);
        self.tone_on(u, v, height, self.slope(u, v, height))
    }

    pub fn glowing_tone(self, u: f32, v: f32, sea_shade: f32) -> Tone {
        let [x, y, z] = self.light();
        let height = self.height(u, v);
        let [du, dv] = self.slope(u, v, height);
        let Tone { brightness, relief } = self.tone_on(u, v, height, [du, dv]);
        let on_lit_side = u * x + v * y + (1. - u * u - v * v).max(0.).sqrt() * z;
        let from_behind = (0.5 + du * 0.6 - dv * 0.15) / (du * du + dv * dv + 1.).sqrt();
        let earthshine =
            (0.31 + 0.1 * from_behind.max(0.)) * (1. - smoothstep(-0.02, 0.2, on_lit_side));
        Tone {
            brightness: (brightness * (1. - sea_shade)).max(earthshine),
            relief,
        }
    }

    fn tone_on(self, u: f32, v: f32, height: f32, [du, dv]: [f32; 2]) -> Tone {
        let [x, y, z] = self.light();
        let lit = ((z - du * x - dv * y) / (du * du + dv * dv + 1.).sqrt()).max(0.);
        let below_lid = v - self.upper_lid(u);
        let brightness = if below_lid >= 0. && depth_in_eye(u, v, 0.) > 0. {
            let on_lit_side = smoothstep(-0.1, 0.2, u * x + v * y + ball(u, v) * z);
            let lid_shadow = 0.35 + 0.65 * smoothstep(0., 0.03, below_lid);
            (lit * 0.6 + 0.5 * on_lit_side).min(1.) * lid_shadow
        } else {
            lit
        };
        Tone {
            brightness,
            relief: height - ball(u, v),
        }
    }

    pub fn shifted(self, u: f32, v: f32) -> [f32; 2] {
        let shift = line_shift(self.height(u, v) - ball(u, v));
        [u, v - shift + line_bow(u, v)]
    }
}

pub fn line_shift(relief: f32) -> f32 {
    LINE_SHIFT_PER_RELIEF * relief
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn is_the_same_face_as_the_websites() {
        let tones_from_face_js = [
            (true, 0.0, 0.00, 0.00, 0.7705, 0.7705, 0.1347),
            (true, 0.0, -0.42, -0.62, 0.9519, 0.9519, -0.0230),
            (true, 0.32, 0.33, -0.12, 0.3585, 0.3585, -0.0105),
            (true, -0.12, -0.30, -0.20, 0.6822, 0.6822, 0.0602),
            (false, 0.0, 0.05, 0.20, 0.0000, 0.0000, 0.1352),
            (false, 0.32, -0.33, -0.10, 1.0000, 1.0000, 0.0046),
            (false, 0.0, 0.10, 0.45, 0.0488, 0.0488, -0.0119),
            (false, -0.12, 0.60, 0.60, 0.1381, 0.1628, 0.0000),
        ];
        for (is_moon, lids_open, u, v, brightness, glowing, relief) in tones_from_face_js {
            let face = Face { is_moon, lids_open };
            let ours = [face.tone(u, v), face.glowing_tone(u, v, sea_shade(u, v))];
            for (ours, brightness) in ours.into_iter().zip([brightness, glowing]) {
                assert!(
                    (ours.brightness - brightness).abs() < 0.01,
                    "brightness at {u}, {v}: {}",
                    ours.brightness
                );
                assert!(
                    (ours.relief - relief).abs() < 0.001,
                    "relief at {u}, {v}: {}",
                    ours.relief
                );
            }
        }
    }
}
