use super::MENU;
use gpui_kit::*;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

#[derive(Clone, Default)]
pub struct Holes(pub Rc<RefCell<Vec<Bounds<Pixels>>>>, pub Rc<Cell<bool>>);

impl Holes {
    pub fn record(&self) -> impl IntoElement + use<> {
        let holes = self.0.clone();
        canvas(
            move |bounds, _, _| holes.borrow_mut().push(bounds),
            |_, (), _, _| {},
        )
        .absolute()
        .inset(px(-1.))
    }
}

#[derive(Clone, Default)]
pub struct Spots(Rc<RefCell<HashMap<ElementId, Bounds<Pixels>>>>);

impl Spots {
    pub fn record(&self, id: ElementId) -> impl IntoElement + use<> {
        self.record_past(px(1.), id)
    }

    pub fn record_borderless(&self, id: ElementId) -> impl IntoElement + use<> {
        self.record_past(px(0.), id)
    }

    fn record_past(&self, border: Pixels, id: ElementId) -> impl IntoElement + use<> {
        let spots = self.0.clone();
        canvas(
            move |bounds, _, _| {
                spots.borrow_mut().insert(id, bounds);
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset(-border)
    }

    pub fn of(&self, id: impl Into<ElementId>) -> Bounds<Pixels> {
        self.0.borrow().get(&id.into()).copied().unwrap_or_default()
    }

    pub fn has(&self, id: impl Into<ElementId>, at: Point<Pixels>) -> bool {
        self.of(id).contains(&at)
    }

    pub fn menu(&self, id: impl Into<ElementId>) -> Point<Pixels> {
        let bounds = self.of(id);
        point(bounds.right() - MENU, bounds.bottom() + px(4.))
    }

    pub fn menu_from_the_left(&self, id: impl Into<ElementId>) -> Point<Pixels> {
        let bounds = self.of(id);
        point(bounds.left(), bounds.bottom() + px(4.))
    }

    pub fn over_first(&self, ids: &[&'static str]) -> Point<Pixels> {
        let spots = self.0.borrow();
        let bounds = ids.iter().find_map(|id| spots.get(&ElementId::from(*id)));
        let bounds = bounds.copied().unwrap_or_default();
        point(bounds.left(), bounds.top() - px(8.))
    }

    pub fn width_of(&self, id: &'static str) -> Pixels {
        self.of(id).size.width
    }

    #[cfg(test)]
    pub fn bounds_of(&self, id: impl Into<ElementId>) -> Bounds<Pixels> {
        self.of(id)
    }

    pub fn beside(
        &self,
        row: impl Into<ElementId>,
        list: &'static str,
        width: Pixels,
        room: Pixels,
    ) -> (Anchor, Point<Pixels>) {
        let (row, list) = (self.of(row), self.of(list));
        let (gap, edge) = (px(4.), px(8.));
        let top = row.top() - px(6.);
        if list.right() + gap + width + edge <= room {
            (Anchor::TopLeft, point(list.right() + gap, top))
        } else {
            (Anchor::TopRight, point(list.left() - gap, top))
        }
    }

    pub fn is_right_of(&self, id: &'static str, other: &'static str) -> bool {
        self.of(id).left() > self.of(other).left()
    }

    pub fn forget(&self, ids: &[&'static str]) {
        let mut spots = self.0.borrow_mut();
        for id in ids {
            spots.remove(&ElementId::from(*id));
        }
    }

    pub fn visible_ring(
        &self,
        id: &ElementId,
        items: &[ElementId],
        container: &'static str,
    ) -> Option<(usize, usize)> {
        let spots = self.0.borrow();
        let outer = spots.get(&ElementId::from(container)).copied();
        let visible = |item: &ElementId| match outer {
            Some(outer) if !outer.is_empty() => spots.get(item).is_none_or(|inner| {
                inner.is_empty() || (inner.bottom() > outer.top() && inner.top() < outer.bottom())
            }),
            _ => true,
        };
        let mut index = None;
        let mut count = 0;
        for item in items {
            if visible(item) {
                if item == id {
                    index = Some(count);
                }
                count += 1;
            }
        }
        Some((index?, count))
    }
}
