pub struct TextSizes {
    pub title: f32,
    pub dialog_title: f32,
    pub body: f32,
    pub control: f32,
    pub label: f32,
    pub note: f32,
    pub fine: f32,
}

impl TextSizes {
    pub const DESKTOP: Self = Self {
        title: 22.,
        dialog_title: 16.,
        body: 15.,
        control: 14.,
        label: 13.,
        note: 12.,
        fine: 11.,
    };
    pub const PHONE: Self = Self {
        title: 22.,
        dialog_title: 17.,
        body: 15.,
        control: 14.,
        label: 13.,
        note: 12.,
        fine: 11.,
    };
}

pub struct PhoneTextSizes {
    pub name: f32,
    pub name_by_camera: f32,
    pub bar_title: f32,
    pub thread_title: f32,
    pub greeting: f32,
}

impl PhoneTextSizes {
    pub const USUAL: Self = Self {
        name: 20.,
        name_by_camera: 25.,
        bar_title: 17.,
        thread_title: 16.,
        greeting: 32.,
    };
}

pub struct PhoneSizes {
    pub row: f32,
    pub thread: f32,
    pub needs_you_thread: f32,
    pub project: f32,
    pub between_threads: f32,
    pub above_project: f32,
    pub above_section: f32,
    pub project_tile: f32,
    pub bar: f32,
    pub icon: f32,
    pub icon_alone: f32,
    pub mark_column: f32,
}

impl PhoneSizes {
    pub const USUAL: Self = Self {
        row: 44.,
        thread: 44.,
        needs_you_thread: 61.,
        project: 40.,
        between_threads: 1.,
        above_project: 14.,
        above_section: 4.,
        project_tile: 24.,
        bar: 52.,
        icon: 16.,
        icon_alone: 20.,
        mark_column: 18.,
    };
}
