pub(crate) struct Corners {
    pub control: f32,
    pub card: f32,
    pub popup: f32,
    pub frame: f32,
}

impl Corners {
    pub(crate) const DESKTOP: Self = Self {
        control: 6.,
        card: 8.,
        popup: 10.,
        frame: 12.,
    };
    pub(crate) const PHONE: Self = Self {
        control: 10.,
        card: 14.,
        popup: 20.,
        frame: 26.,
    };
}
