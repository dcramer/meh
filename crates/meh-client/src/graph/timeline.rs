use super::{Card, Family, Is, Opens};
use crate::words;
use meh_proto::thread::{Did, Spent, State};

const MINUTE: u64 = 60_000;
const DAY: u64 = 24 * 60 * MINUTE;
const A_BREAK: u64 = 30 * MINUTE;
const SHORTEST: u64 = 2 * MINUTE;
const EVERY: [u64; 11] = [1, 2, 5, 10, 15, 30, 60, 120, 180, 360, 720];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Worked,
    Works,
    Asked,
    Asks,
    Waits,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub tone: Tone,
    pub from: f32,
    pub to: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub card: usize,
    pub step: Option<usize>,
    pub depth: usize,
    pub bars: Vec<Bar>,
    pub is_open: bool,
    pub begins_a_family: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timeline {
    pub ticks: Vec<(f32, String)>,
    pub lines: Vec<Line>,
}

struct Window {
    from: u64,
    now: u64,
}

impl Window {
    fn of(cards: &[Card], now: u64) -> Self {
        let began = |card: &Card| {
            let mut began = now;
            for span in card.spans.iter().rev() {
                if span.to_ms.unwrap_or(now) + A_BREAK < began {
                    break;
                }
                began = span.from_ms;
            }
            began
        };
        let shown = cards.iter().filter(|card| card.state != State::Quiet);
        let first = shown.map(began).min().unwrap_or(now);
        let last_work = || {
            let spans = cards.iter().flat_map(|card| card.spans.last());
            spans.map(|span| span.from_ms).max().unwrap_or(now)
        };
        let first = if first < now { first } else { last_work() };
        let from = first.clamp(now.saturating_sub(DAY), now.saturating_sub(SHORTEST));
        Self { from, now }
    }

    fn at(&self, ms: u64) -> f32 {
        let past = ms.clamp(self.from, self.now) - self.from;
        past as f32 / (self.now - self.from).max(1) as f32
    }

    fn bar(&self, tone: Tone, from: u64, to: u64) -> Option<Bar> {
        (to > self.from).then(|| Bar {
            tone,
            from: self.at(from),
            to: self.at(to),
        })
    }

    fn ticks(&self, most: usize) -> Vec<(f32, String)> {
        let long = self.now - self.from;
        let every = EVERY.iter().map(|every| every * MINUTE);
        let fits = |every: &u64| long / every <= most as u64;
        let every = every.clone().find(fits).unwrap_or(DAY);
        let midnight = words::start_of_day(self.from);
        let first = midnight + (self.from - midnight).div_ceil(every) * every;
        let ticks = (first..self.now).step_by(every as usize);
        ticks.map(|at| (self.at(at), words::clock(at))).collect()
    }

    fn bars(&self, card: &Card) -> Vec<Bar> {
        let until = card.until_ms.unwrap_or(self.now);
        let bars = card.spans.iter().filter_map(|span| {
            let tone = match (span.is, span.to_ms) {
                (Spent::Working, None) if card.until_ms.is_none() => Tone::Works,
                (Spent::Working, _) => Tone::Worked,
                (Spent::Asking, None) => Tone::Asks,
                (Spent::Asking, Some(_)) => Tone::Asked,
                (Spent::Waiting, _) => Tone::Waits,
            };
            self.bar(tone, span.from_ms, span.to_ms.unwrap_or(until))
        });
        let mut bars: Vec<_> = bars.collect();
        if let Some(last) = bars.last().copied().filter(|_| card.is == Is::Failed) {
            bars.push(Bar {
                tone: Tone::Failed,
                from: last.to,
                to: last.to,
            });
        }
        bars
    }

    fn step(&self, did: &Did) -> Vec<Bar> {
        let (tone, to) = match did.to_ms {
            Some(to) => (Tone::Worked, to),
            None => (Tone::Works, self.now),
        };
        self.bar(tone, did.from_ms, to).into_iter().collect()
    }
}

pub fn timeline(cards: &[Card], opens: &Opens, now_ms: u64, most_ticks: usize) -> Timeline {
    let window = Window::of(cards, now_ms);
    let folds = Opens::default();
    let family = Family::of(cards, &folds);
    let mut lines = vec![];
    let mut next: Vec<_> = family.tops.iter().rev().map(|top| (*top, 0)).collect();
    while let Some((at, depth)) = next.pop() {
        let card = &cards[at];
        let is_open = is_open(cards, opens, at);
        lines.push(Line {
            card: at,
            step: None,
            depth,
            bars: window.bars(card),
            is_open,
            begins_a_family: depth == 0 && !lines.is_empty(),
        });
        let steps = card.steps.iter().enumerate().filter(|_| is_open);
        lines.extend(steps.map(|(step, did)| Line {
            card: at,
            step: Some(step),
            depth: depth + 1,
            bars: window.step(did),
            is_open: false,
            begins_a_family: false,
        }));
        let below = family.below[at].iter().rev();
        next.extend(below.map(|it| (*it, depth + 1)));
    }
    Timeline {
        ticks: window.ticks(most_ticks),
        lines,
    }
}

pub fn is_open(cards: &[Card], opens: &Opens, at: usize) -> bool {
    let card = &cards[at];
    let is_the_only_thread = || cards.iter().filter(|card| !card.is_helper).count() == 1;
    let kept = opens.get(&card.id).copied();
    kept.unwrap_or_else(|| !card.is_helper && is_the_only_thread()) && card.has_more()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::{event::StepKind, thread::Span};

    const NOW: u64 = 100 * DAY;

    fn card(id: &str, below: &str, state: State, spans: &[(Spent, u64, Option<u64>)]) -> Card {
        let ago = |minutes: u64| NOW - minutes * MINUTE;
        let spans = spans.iter().map(|(is, from, to)| Span {
            is: *is,
            from_ms: ago(*from),
            to_ms: to.map(ago),
        });
        Card {
            id: id.into(),
            below: (!below.is_empty()).then(|| below.into()),
            state,
            spans: spans.collect(),
            ..Card::default()
        }
    }

    fn of(line: &Line) -> Vec<(Tone, u8, u8)> {
        let percent = |at: f32| (at * 100.).round() as u8;
        let bars = line.bars.iter();
        bars.map(|bar| (bar.tone, percent(bar.from), percent(bar.to)))
            .collect()
    }

    #[test]
    fn it_begins_where_the_work_now_going_on_did() {
        let cards = [
            card(
                "checkout",
                "",
                State::Later,
                &[
                    (Spent::Working, 900, Some(880)),
                    (Spent::Working, 100, Some(90)),
                    (Spent::Waiting, 90, None),
                ],
            ),
            card(
                "page",
                "checkout",
                State::NeedsYou,
                &[(Spent::Working, 90, Some(50)), (Spent::Asking, 50, None)],
            ),
            card("docs", "", State::Quiet, &[(Spent::Working, 200, Some(75))]),
        ];
        let its = timeline(&cards, &Opens::default(), NOW, 4);
        assert_eq!(
            of(&its.lines[0]),
            [(Tone::Worked, 0, 10), (Tone::Waits, 10, 100)]
        );
        assert_eq!(
            of(&its.lines[1]),
            [(Tone::Worked, 10, 50), (Tone::Asks, 50, 100)]
        );
        assert_eq!(
            of(&its.lines[2]),
            [(Tone::Worked, 0, 25)],
            "cut at the start"
        );
        let depths: Vec<_> = its
            .lines
            .iter()
            .map(|it| (it.depth, it.begins_a_family))
            .collect();
        assert_eq!(depths, [(0, false), (1, false), (0, true)]);
        assert!((3..=4).contains(&its.ticks.len()), "{:?}", its.ticks);
        assert!(its.ticks.iter().all(|(at, _)| (0. ..1.).contains(at)));
    }

    #[test]
    fn an_open_one_shows_its_steps_and_one_whose_device_is_off_ends_there() {
        let mut one = card("a", "", State::Working, &[(Spent::Working, 20, None)]);
        one.steps = vec![Did {
            id: "s".into(),
            kind: StepKind::Run,
            what: "make".into(),
            from_ms: NOW - 10 * MINUTE,
            to_ms: None,
        }];
        let its = timeline(&[one.clone()], &Opens::default(), NOW, 4);
        assert_eq!(its.lines.len(), 2, "the only thread is open");
        assert_eq!(of(&its.lines[1]), [(Tone::Works, 50, 100)]);
        let shut = Opens::from([("a".into(), false)]);
        assert_eq!(timeline(&[one.clone()], &shut, NOW, 4).lines.len(), 1);
        one.until_ms = Some(NOW - 5 * MINUTE);
        let its = timeline(&[one], &shut, NOW, 4);
        assert_eq!(of(&its.lines[0]), [(Tone::Worked, 0, 75)]);
    }

    #[test]
    fn a_failure_is_marked_where_it_happened_and_nothing_yet_is_fine() {
        let mut failed = card("a", "", State::Failed, &[(Spent::Working, 40, Some(20))]);
        failed.is = Is::Failed;
        let its = timeline(&[failed], &Opens::default(), NOW, 4);
        assert_eq!(of(&its.lines[0])[1], (Tone::Failed, 50, 50));
        let its = timeline(
            &[card("b", "", State::Quiet, &[])],
            &Opens::default(),
            NOW,
            4,
        );
        assert!(its.lines[0].bars.is_empty() && !its.ticks.is_empty());
        assert!(timeline(&[], &Opens::default(), NOW, 4).lines.is_empty());
    }
}
