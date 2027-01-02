#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Column {
    pub margin: f32,
    pub padding: f32,
}

impl Column {
    pub const READING: f32 = 700.;
    pub const BOX_INSET: f32 = 14.;
    pub const BOX_BUTTON_INSET: f32 = 8.;
    pub const RELATED_GAP: f32 = 16.;
    pub const GROUP_GAP: f32 = 32.;
    pub(crate) const NARROW_UP_TO: f32 = 520.;
    pub(crate) const NARROW: Self = Self {
        margin: 16.,
        padding: 10.,
    };
    pub(crate) const WIDE: Self = Self {
        margin: 24.,
        padding: 12.,
    };

    pub fn within(width: f32) -> Self {
        if width <= Self::NARROW_UP_TO {
            Self::NARROW
        } else {
            Self::WIDE
        }
    }

    pub fn bottom_gap(self) -> f32 {
        self.margin - self.padding
    }
}
