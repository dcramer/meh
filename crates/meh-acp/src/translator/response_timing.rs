use meh_proto::event::{EventKind, Response};
use std::collections::BTreeSet;

type Stretch = (u64, u64);

#[derive(Debug, Default)]
pub struct ResponseTiming {
    is_in_a_turn: bool,
    free_since_ms: Option<u64>,
    longest: Option<Stretch>,
    running: BTreeSet<String>,
    has_done_something: bool,
    waits_for_its_calls: Option<Stretch>,
}

impl ResponseTiming {
    pub fn begins(&mut self, asked_ms: u64) {
        if !std::mem::replace(&mut self.is_in_a_turn, true) {
            self.free_since_ms = Some(asked_ms);
        }
    }

    pub fn writes(&mut self) -> Option<EventKind> {
        if !self.is_in_a_turn {
            return None;
        }
        self.has_done_something = true;
        self.tells_the_one_before()
    }

    pub fn runs(&mut self, call: &str, is_running: bool, now_ms: u64) {
        if !self.is_in_a_turn {
            return;
        }
        self.has_done_something = true;
        let was_free = self.running.is_empty();
        if is_running {
            self.running.insert(call.to_owned());
        } else {
            self.running.remove(call);
        }
        if was_free {
            self.stretch_ends(now_ms);
        }
        self.free_since_ms = self.running.is_empty().then_some(now_ms);
    }

    fn stretch_ends(&mut self, now_ms: u64) -> bool {
        let Some(since_ms) = self.free_since_ms else {
            return false;
        };
        let took = |(began, ended): Stretch| ended.saturating_sub(began);
        let is_longest = self
            .longest
            .is_none_or(|longest| took((since_ms, now_ms)) > took(longest));
        if is_longest {
            self.longest = Some((since_ms, now_ms));
        }
        is_longest
    }

    pub fn has_responded(&mut self, now_ms: u64) -> Vec<EventKind> {
        if !std::mem::take(&mut self.has_done_something) {
            return vec![];
        }
        let before = self.tells_the_one_before();
        let may_still_call = self.stretch_ends(now_ms);
        self.free_since_ms = self.running.is_empty().then_some(now_ms);
        let this = self.longest.take();
        let this = if may_still_call {
            self.waits_for_its_calls = this;
            None
        } else {
            this.map(|times| response(times, false))
        };
        before.into_iter().chain(this).collect()
    }

    pub fn ends(&mut self, was_cut_off: bool, now_ms: u64) -> Vec<EventKind> {
        let before = self.tells_the_one_before();
        let is_writing = self.stretch_ends(now_ms);
        let is_its_own = self.has_done_something && (before.is_none() || is_writing);
        let last = self.longest.filter(|_| is_its_own);
        let last = last.map(|times| response(times, was_cut_off && is_writing));
        *self = Self::default();
        before.into_iter().chain(last).collect()
    }

    fn tells_the_one_before(&mut self) -> Option<EventKind> {
        let times = self.waits_for_its_calls.take()?;
        Some(response(times, false))
    }
}

fn response((began_ms, ended_ms): Stretch, cut_off: bool) -> EventKind {
    EventKind::responded(Response {
        began_ms,
        ended_ms,
        cut_off,
        ..Response::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy)]
    enum Does {
        Writes,
        Runs(u8),
        Ran(u8),
        Used,
    }
    use Does::{Ran, Runs, Used, Writes};

    fn told(does: &[(u64, Does)], was_cut_off: bool, over_ms: u64) -> Vec<(usize, u64, u64, bool)> {
        let mut pace = ResponseTiming::default();
        pace.begins(0);
        let mut all = vec![];
        for (at, (now_ms, does)) in does.iter().enumerate() {
            let said = match does {
                Writes => pace.writes().into_iter().collect(),
                Runs(call) | Ran(call) => {
                    pace.runs(&call.to_string(), matches!(does, Runs(_)), *now_ms);
                    vec![]
                }
                Used => pace.has_responded(*now_ms),
            };
            all.extend(said.into_iter().map(|kind| (at, kind)));
        }
        let last = pace.ends(was_cut_off, over_ms);
        all.extend(last.into_iter().map(|kind| (does.len(), kind)));
        all.into_iter()
            .map(|(at, kind)| match kind {
                EventKind::Responded(it) => (at, it.began_ms, it.ended_ms, it.cut_off),
                other => panic!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn calls_that_run_one_after_another_are_one_response() {
        let one_by_one = [Runs(1), Ran(1), Runs(2), Ran(2), Runs(3), Ran(3)];
        let from = |ms: u64| (ms..).step_by(10).zip(one_by_one);
        let says_so_after: Vec<_> = [(900, Writes)]
            .into_iter()
            .chain(from(1000))
            .chain([(1055, Used)])
            .chain(from(3000))
            .chain([(3055, Used), (5000, Writes), (5100, Used)])
            .collect();
        assert_eq!(
            told(&says_so_after, false, 5200),
            [
                (7, 0, 1000, false),
                (14, 1055, 3000, false),
                (17, 3055, 5100, false)
            ]
        );
        let says_so_before: Vec<_> = [(900, Writes), (990, Used)]
            .into_iter()
            .chain(from(1000))
            .chain([(3000, Used)])
            .chain(from(3010))
            .chain([(5000, Writes), (5100, Used)])
            .collect();
        assert_eq!(
            told(&says_so_before, false, 5200),
            [
                (8, 0, 990, false),
                (15, 1050, 3000, false),
                (17, 3060, 5100, false)
            ]
        );
    }

    #[test]
    fn only_what_it_was_still_writing_is_cut_off() {
        assert_eq!(told(&[(5, Writes)], true, 90), [(1, 0, 90, true)]);
        let runs = [
            (50, Used),
            (60, Used),
            (70, Writes),
            (75, Used),
            (80, Runs(1)),
        ];
        assert_eq!(told(&runs, true, 200), [(5, 0, 75, false)]);
        let runs = [(50, Writes), (60, Runs(1))];
        assert_eq!(told(&runs, true, 200), [(2, 0, 60, false)]);
        let ran = [(50, Writes), (55, Used), (60, Runs(1)), (70, Ran(1))];
        assert_eq!(
            told(&ran, true, 200),
            [(4, 0, 55, false), (4, 70, 200, true)]
        );
    }

    #[test]
    fn nothing_is_said_of_what_happens_between_turns() {
        let mut pace = ResponseTiming::default();
        assert_eq!(pace.writes(), None);
        pace.runs("1", false, 5);
        assert_eq!(pace.has_responded(6), []);
        pace.begins(100);
        pace.writes();
        let told = pace.has_responded(200);
        assert_eq!(
            (told, pace.ends(false, 300)),
            (vec![], vec![response((100, 200), false)])
        );
    }
}
