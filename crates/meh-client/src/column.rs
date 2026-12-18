#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Column {
    pub margin: f32,
    pub bleed: f32,
}

impl Column {
    pub const READING: f32 = 700.;
    pub(crate) const NARROW_UP_TO: f32 = 520.;
    pub(crate) const NARROW: Self = Self {
        margin: 16.,
        bleed: 10.,
    };
    pub(crate) const WIDE: Self = Self {
        margin: 24.,
        bleed: 12.,
    };

    pub fn within(width: f32) -> Self {
        if width <= Self::NARROW_UP_TO {
            Self::NARROW
        } else {
            Self::WIDE
        }
    }

    pub fn beside_ground(self) -> f32 {
        self.margin - self.bleed
    }

    pub fn widest_ground(self) -> f32 {
        Self::READING + self.bleed * 2.
    }
}
