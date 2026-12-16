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

const LINE_SHIFT_PER_RELIEF: f32 = 0.16;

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
    let bridge = 0.17 * exp_minus(sq(u / 0.062)) * along;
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
        let (rim, floor) = (exp_minus(sq((d - 1.) / 0.24)), exp_minus(sq(sq(d / 0.75))));
        0.34 * it.size * (rim - floor)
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
            eyeball + 0.05 + 0.07 * under_lid.sqrt()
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

    pub fn tone(self, u: f32, v: f32) -> Tone {
        let inwards = |n: f32| if n > 0. { -0.004 } else { 0.004 };
        let (eu, ev) = (inwards(u), inwards(v));
        let light = if self.is_moon {
            [-0.56, -0.33, 0.76]
        } else {
            [-0.34, -0.3, 0.89]
        };
        let h = self.height(u, v);
        let du = (self.height(u + eu, v) - h) / eu;
        let dv = (self.height(u, v + ev) - h) / ev;
        let facing = light[2] - du * light[0] - dv * light[1];
        let lit = (facing / (du * du + dv * dv + 1.).sqrt()).max(0.);
        let below_lid = v - self.upper_lid(u);
        let brightness = if below_lid >= 0. && depth_in_eye(u, v, 0.) > 0. {
            let lid_shadow = 0.35 + 0.65 * smoothstep(0., 0.03, below_lid);
            (lit * 0.6 + 0.5).min(1.) * lid_shadow
        } else {
            lit
        };
        Tone {
            brightness,
            relief: h - ball(u, v),
        }
    }

    pub fn shifted(self, u: f32, v: f32) -> [f32; 2] {
        [u, v - line_shift(self.height(u, v) - ball(u, v))]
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
            (true, 0.0, 0.00, 0.00, 0.7389, 0.1477),
            (true, 0.0, -0.42, -0.62, 0.9520, -0.0289),
            (true, 0.32, 0.33, -0.12, 0.3585, -0.0105),
            (true, -0.12, -0.30, -0.20, 0.8684, 0.0700),
            (false, 0.0, 0.05, 0.20, 0.0000, 0.1287),
            (false, 0.32, -0.33, -0.10, 1.0000, 0.0046),
            (false, 0.0, 0.10, 0.45, 0.0488, -0.0119),
            (false, -0.12, 0.60, 0.60, 0.1381, 0.0000),
        ];
        for (is_moon, lids_open, u, v, brightness, relief) in tones_from_face_js {
            let ours = Face { is_moon, lids_open }.tone(u, v);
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
