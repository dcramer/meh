pub struct Corners {
    pub small: f32,
    pub control: f32,
    pub card: f32,
    pub popup: f32,
    pub frame: f32,
}

impl Corners {
    pub const DESKTOP: Self = Self {
        small: 4.,
        control: 6.,
        card: 8.,
        popup: 10.,
        frame: 12.,
    };
    pub const PHONE: Self = Self {
        small: 6.,
        control: 10.,
        card: 14.,
        popup: 16.,
        frame: 20.,
    };
}

pub struct Bubble {
    pub corner: f32,
    pub side: f32,
    pub over: f32,
}

impl Bubble {
    pub const DESKTOP: Self = Self {
        corner: 12.,
        side: 12.,
        over: 8.,
    };
    pub const PHONE: Self = Self {
        corner: 16.,
        side: 14.,
        over: 9.,
    };
}
