use gpui_kit::*;
use meh_link::shared::ToolOwner;
use std::hash::{DefaultHasher, Hash, Hasher};

const FAR_ENOUGH: f32 = 4.;

#[derive(Default)]
pub struct Still {
    drawn: Option<u64>,
    since: Option<Point<Pixels>>,
    signs_in: Option<ToolOwner>,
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

    pub fn signs_in(&mut self, id: ToolOwner) {
        self.signs_in = Some(id);
    }

    pub fn cancels(&self, clicks: usize) -> Option<ToolOwner> {
        self.signs_in.filter(|_| clicks == 1)
    }

    pub fn moved(&mut self, to: Point<Pixels>) -> bool {
        let is_far = |from: Point<Pixels>| (to - from).magnitude() >= f64::from(FAR_ENOUGH);
        let has_moved = self.since.is_some_and(is_far);
        if has_moved {
            self.scrolled();
        }
        has_moved
    }

    pub fn scrolled(&mut self) {
        self.since = None;
        self.signs_in = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::id::ConnectorId;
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
    fn cancel_works_where_sign_in_was_but_not_for_the_rest_of_a_double_click() {
        let id = ConnectorId::made_at(1).into();
        let mut still = after_an_add();
        assert_eq!(still.cancels(1), None, "nobody pressed Sign in");
        still.signs_in(id);
        still.drew(&["Cancel"], HERE);
        assert_eq!(still.cancels(2), None);
        assert_eq!(still.cancels(1), Some(id));
        assert!(still.moved(HERE + point(px(0.), px(30.))));
        assert_eq!(still.cancels(1), None, "the button itself hears it now");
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
