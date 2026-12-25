use meh_proto::{
    goal::{Goal, StuckBy},
    thread::Summary,
};
use serde::{Deserialize, Serialize};

const MOST_ALONE: u32 = 100;
const MOST_IDLE: u32 = 3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(default)]
pub struct GoalTurns {
    alone: u32,
    idle: u32,
    is_one: bool,
    is_changed: bool,
}

impl GoalTurns {
    pub fn is_plain(&self) -> bool {
        *self == Self::default()
    }

    pub fn starts(&mut self, for_its_goal: bool) {
        self.is_one = for_its_goal;
        self.alone = self.alone.saturating_add(u32::from(for_its_goal));
    }

    pub fn finishes(&mut self, did_something: bool) {
        let was_one = std::mem::take(&mut self.is_one);
        self.idle = match did_something {
            true => 0,
            false => self.idle.saturating_add(u32::from(was_one)),
        };
    }

    #[must_use]
    pub fn was_changed(self) -> Self {
        Self {
            is_changed: true,
            ..Self::default()
        }
    }

    pub fn heard_a_person_since(&self) -> bool {
        self.alone == 0 && !self.is_changed
    }

    pub fn stuck_by(&self) -> Option<StuckBy> {
        match self {
            its if its.idle >= MOST_IDLE => Some(StuckBy::NoProgress),
            its if its.alone >= MOST_ALONE => Some(StuckBy::TurnLimit),
            _ => None,
        }
    }
}

#[must_use]
pub fn is_after_its_goal(summary: &Summary) -> bool {
    let is_open = |goal: &Goal| goal.stuck.is_none();
    let is_put_off =
        summary.archived.is_some() || summary.sign_in.is_some() || summary.pause().is_some();
    summary.goal.as_ref().is_some_and(is_open) && !is_put_off && !summary.asks_something()
}

#[must_use]
pub fn goes_on_for_its_goal(summary: &Summary, was_just_changed: bool) -> bool {
    let is_held_up = summary.now().failed
        || summary.waits_for_its_background()
        || !summary.waits.is_empty()
        || !summary.wake_ups.is_empty();
    is_after_its_goal(summary) && (was_just_changed || !is_held_up)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_that_do_nothing_or_never_end_get_stuck() {
        let mut turns = GoalTurns::default();
        let mut takes = |did_something| {
            turns.starts(true);
            turns.finishes(did_something);
            turns.stuck_by()
        };
        assert_eq!(takes(false), None);
        assert_eq!(takes(false), None);
        assert_eq!(takes(true), None);
        assert_eq!(takes(false), None);
        assert_eq!(takes(false), None);
        assert_eq!(takes(false), Some(StuckBy::NoProgress));
        for _ in 6..MOST_ALONE - 1 {
            assert_eq!(takes(true), None);
        }
        assert_eq!(takes(true), Some(StuckBy::TurnLimit));
    }

    #[test]
    fn a_turn_that_something_else_began_isnt_counted() {
        let mut turns = GoalTurns::default();
        for _ in 0..2 * MOST_ALONE {
            turns.starts(false);
            turns.finishes(false);
        }
        assert_eq!(turns.stuck_by(), None);
        assert!(turns.heard_a_person_since());
    }
}
