use serde::{Serialize, Serializer};
use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Colour(pub u32);

struct Lab([f64; 3]);

impl fmt::Display for Colour {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(to, "#{:06x}", self.0)
    }
}

impl fmt::Debug for Colour {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, to)
    }
}

impl Serialize for Colour {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.collect_str(self)
    }
}

impl Colour {
    fn linear(self) -> [f64; 3] {
        [16, 8, 0].map(|shift| {
            let part = f64::from((self.0 >> shift) & 0xff) / 255.;
            match part <= 0.04045 {
                true => part / 12.92,
                false => ((part + 0.055) / 1.055).powf(2.4),
            }
        })
    }

    fn lab(self) -> Lab {
        let [r, g, b] = self.linear();
        let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
        let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
        let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
        Lab([
            0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
            1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
            0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
        ])
    }

    pub fn towards(self, other: Self, at: f64) -> Self {
        let (Lab(from), Lab(to)) = (self.lab(), other.lab());
        let between = |part: usize| from[part] + (to[part] - from[part]) * at;
        Lab([0, 1, 2].map(between)).colour()
    }

    pub fn under(self, over: Self, opacity: f64) -> Self {
        let blended = [16, 8, 0].map(|shift| {
            let part = |colour: Self| f64::from(colour.0 >> shift & 0xff);
            let mixed = part(over) * opacity + part(self) * (1. - opacity);
            (mixed.round() as u32) << shift
        });
        Self(blended.into_iter().sum())
    }

    pub fn as_light_as(self, lightness: f64) -> Self {
        let Lab([_, a, b]) = self.lab();
        Lab([lightness, a, b]).colour()
    }

    pub fn tinted_like(self, other: Self) -> Self {
        let (Lab([lightness, ..]), Lab([_, a, b])) = (self.lab(), other.lab());
        Lab([lightness, a, b]).colour()
    }

    pub fn is_dark(self) -> bool {
        self.lab().0[0] < 0.5
    }

    pub fn contrast(self, other: Self) -> f64 {
        let light = |colour: Self| {
            let [r, g, b] = colour.linear();
            0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
        };
        let (one, other) = (light(self), light(other));
        one.max(other) / one.min(other)
    }

    pub fn apart(self, other: Self) -> f64 {
        let (Lab(one), Lab(other)) = (self.lab(), other.lab());
        let sides = std::iter::zip(one, other).map(|(one, other)| (one - other).powi(2));
        sides.sum::<f64>().sqrt()
    }

    pub fn readable(self, least: f64, grounds: &[Self]) -> Self {
        const STEP: f64 = 0.005;
        let worst = |colour: Self| {
            let found = grounds.iter().map(|ground| colour.contrast(*ground));
            found.fold(f64::INFINITY, f64::min)
        };
        let is_readable = |colour| worst(colour) >= least;
        let step = match worst(Self(0xffffff)) > worst(Self(0x000000)) {
            true => STEP,
            false => -STEP,
        };
        let (mut colour, mut lightness) = (self, self.lab().0[0]);
        while !is_readable(colour) && (0. ..=1.).contains(&lightness) {
            lightness += step;
            colour = self.as_light_as(lightness);
        }
        colour
    }
}

impl Lab {
    fn colour(self) -> Colour {
        let Self([light, a, b]) = self;
        let l = (light + 0.3963377774 * a + 0.2158037573 * b).powi(3);
        let m = (light - 0.1055613458 * a - 0.0638541728 * b).powi(3);
        let s = (light - 0.0894841775 * a - 1.2914855480 * b).powi(3);
        let parts = [
            4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
            -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
            -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s,
        ];
        let whole = parts.into_iter().fold(0, |whole, part| {
            let part = part.clamp(0., 1.);
            let part = match part <= 0.0031308 {
                true => part * 12.92,
                false => 1.055 * part.powf(1. / 2.4) - 0.055,
            };
            (whole << 8) | (part * 255.).round() as u32
        });
        Colour(whole)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_survives_there_and_back() {
        for colour in [0x000000, 0xffffff, 0xf0b341, 0x7cc4dc, 0x191a1d].map(Colour) {
            assert_eq!(colour.lab().colour(), colour);
            assert_eq!(colour.towards(Colour(0x123456), 0.), colour);
            assert_eq!(Colour(0x123456).towards(colour, 1.), colour);
        }
    }

    #[test]
    fn what_can_be_read_stays_and_the_rest_is_nudged_until_it_can() {
        let (white, black) = (Colour(0xffffff), Colour(0x000000));
        assert_eq!(white.readable(4.5, &[black]), white);
        for (colour, ground) in [(0x666666, 0x444444), (0xeeee00, 0xffffff)] {
            let (colour, ground) = (Colour(colour), Colour(ground));
            assert!(colour.contrast(ground) < 4.5);
            let nudged = colour.readable(4.5, &[ground]).contrast(ground);
            assert!((4.5..5.).contains(&nudged), "{nudged}");
        }
    }
}
