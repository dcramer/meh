use gpui_kit::*;
use std::hash::{DefaultHasher, Hash, Hasher};

const FAR_ENOUGH: f32 = 4.;

#[derive(Default)]
pub struct Still {
    drawn: Option<u64>,
    since: Option<Point<Pixels>>,
}

impl Still {
    pub fn drew(&mut self, what: &impl Hash, pointer: Point<Pixels>) {
        let mut hasher = DefaultHasher::new();
        what.hash(&mut hasher);
        let now = hasher.finish();
        if self.drawn.replace(now).is_some_and(|before| before != now) {
            self.since = Some(pointer);
        }
    }

    pub fn is_waiting(&self) -> bool {
        self.since.is_some()
    }

    pub fn moved(&mut self, to: Point<Pixels>) -> bool {
        let is_far = |from: Point<Pixels>| (to - from).magnitude() >= f64::from(FAR_ENOUGH);
        self.since.take_if(|from| is_far(*from)).is_some()
    }

    pub fn scrolled(&mut self) {
        self.since = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    const HERE: Point<Pixels> = point(px(100.), px(100.));

    fn after_an_add() -> Still {
        let mut still = Still::default();
        still.drew(&["Sentry", "Linear"], HERE);
        assert!(!still.is_waiting(), "nothing moved yet");
        still.drew(&["Linear"], HERE);
        still
    }

    #[test]
    fn a_second_click_in_the_same_place_waits_until_the_pointer_moved() {
        let mut still = after_an_add();
        assert!(still.is_waiting());
        assert!(!still.moved(HERE + point(px(1.), px(2.))));
        assert!(still.is_waiting());
        assert!(still.moved(HERE + point(px(0.), px(30.))));
        assert!(!still.is_waiting());
    }

    #[test]
    fn a_page_that_stays_the_same_never_waits() {
        let mut still = after_an_add();
        still.scrolled();
        still.drew(&["Linear"], HERE);
        assert!(!still.is_waiting());
        still.drew(&[""; 0], HERE);
        assert!(still.is_waiting());
    }
}
