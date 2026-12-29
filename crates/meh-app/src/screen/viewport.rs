use gpui_kit::*;
use meh_screens::{view::Side, viewport};
use std::ops::{Deref, DerefMut};

#[derive(Default)]
pub struct Sight {
    pub from: Point<Pixels>,
    sight: viewport::Viewport,
}

impl Deref for Sight {
    type Target = viewport::Viewport;

    fn deref(&self) -> &Self::Target {
        &self.sight
    }
}

impl DerefMut for Sight {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.sight
    }
}

pub fn sides(size: Size<Pixels>) -> Side {
    (size.width.as_f32(), size.height.as_f32())
}

impl Sight {
    pub fn space(&self) -> Bounds<Pixels> {
        let (width, height) = self.room;
        Bounds::new(self.from, size(px(width), px(height)))
    }

    pub fn within(&self, at: Point<Pixels>) -> Side {
        let at = at - self.from;
        (at.x.as_f32(), at.y.as_f32())
    }

    pub fn place(&self, (x, y): Side) -> Point<Pixels> {
        self.from + point(px(x), px(y))
    }

    pub fn finds_at(&self, at: Point<Pixels>) -> Option<Side> {
        self.finds(self.within(at))
    }

    pub fn nearest_to(&self, at: Point<Pixels>) -> Option<Side> {
        self.nearest(self.within(at))
    }
}
