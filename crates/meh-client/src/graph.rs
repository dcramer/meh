mod cards;
mod timeline;

pub use cards::{Asks, Card, Is, cards};
pub use timeline::{Bar, Line as TimelineLine, Timeline, Tone, is_open, timeline};

use meh_proto::thread::State;
use std::collections::BTreeMap;

const NARROWEST: f32 = 190.;
const WIDEST: f32 = 260.;
const BESIDE: f32 = 30.;
const BETWEEN: f32 = 6.;
const BETWEEN_FAMILIES: f32 = 16.;
const INDENT: f32 = 20.;
const DEEPEST_INDENT: usize = 6;
const MARK_AT: f32 = 16.;
const HEAD: f32 = 30.;

pub type Opens = BTreeMap<String, bool>;

#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub at: usize,
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub is_folded: Option<bool>,
    pub hides: Option<(State, bool)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Leads {
    Nowhere,
    ToWork,
    ToAFailure,
    ToYou,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub from: (f32, f32),
    pub to: (f32, f32),
    pub is_across: bool,
    pub leads: Leads,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Graph {
    pub boxes: Vec<Placed>,
    pub lines: Vec<Line>,
    pub height: f32,
}

type Tall<'a> = &'a dyn Fn(usize, f32) -> f32;

struct Family<'a> {
    ids: Vec<Option<String>>,
    cards: &'a [Card],
    below: Vec<Vec<usize>>,
    tops: Vec<usize>,
    folds: &'a Opens,
}

pub fn arrange(cards: &[Card], folds: &Opens, room: f32, tall: Tall) -> Graph {
    let family = Family::of(cards, folds);
    let fit = |width: f32| ((room + BESIDE) / (width + BESIDE)).floor() as usize;
    let deepest = family.tops.iter().map(|top| family.depth(*top)).max();
    let fewest = deepest.unwrap_or_default().max(2);
    let mut graph = if fewest > fit(NARROWEST) {
        family.down(room, tall)
    } else {
        let width = (room - BESIDE * (fewest as f32 - 1.)) / fewest as f32;
        let width = width.min(WIDEST);
        family.across(fit(width).max(fewest), width, tall)
    };
    graph.lines.sort_by_key(|line| line.leads);
    graph
}

impl<'a> Family<'a> {
    fn of(cards: &'a [Card], folds: &'a Opens) -> Self {
        let mut known = BTreeMap::new();
        let ids: Vec<_> = cards
            .iter()
            .enumerate()
            .map(|(at, card)| {
                let is_first = !known.contains_key(&card.id);
                is_first.then(|| {
                    known.insert(card.id.clone(), at);
                    card.id.clone()
                })
            })
            .collect();
        let above = |at: usize| known.get(cards[at].below.as_ref()?).copied();
        let is_in_a_circle = |at: usize| {
            let mut up = std::iter::successors(above(at), |it| above(*it)).take(cards.len());
            up.any(|it| it == at)
        };
        let mut below = vec![vec![]; cards.len()];
        let mut tops = vec![];
        for at in (0..cards.len()).filter(|at| ids[*at].is_some()) {
            match above(at).filter(|_| !is_in_a_circle(at)) {
                Some(above) => below[above].push(at),
                None => tops.push(at),
            }
        }
        Self {
            ids,
            cards,
            below,
            tops,
            folds,
        }
    }

    fn most_urgent_below(&self, at: usize) -> Option<(State, bool)> {
        let mut most = None;
        let mut next = self.below[at].clone();
        while let Some(at) = next.pop() {
            let Card {
                state, is_working, ..
            } = self.cards[at];
            if state != State::Quiet {
                let its = (state, !is_working);
                most = Some(most.map_or(its, |most| its.min(most)));
            }
            next.extend(&self.below[at]);
        }
        most.map(|(state, is_still)| (state, !is_still))
    }

    fn is_folded(&self, at: usize) -> Option<bool> {
        let id = self.ids[at].as_ref()?;
        if self.below[at].is_empty() {
            return None;
        }
        let kept = self.folds.get(id).copied();
        let is_all_there_is = self.tops == [at];
        let is_quiet = || !is_all_there_is && self.most_urgent_below(at).is_none();
        Some(kept.unwrap_or_else(is_quiet))
    }

    fn shown_below(&self, at: usize) -> &[usize] {
        match self.is_folded(at) {
            Some(true) => &[],
            _ => &self.below[at],
        }
    }

    fn depth(&self, top: usize) -> usize {
        let mut next = vec![(top, 1)];
        let mut deepest = 0;
        while let Some((at, depth)) = next.pop() {
            deepest = deepest.max(depth);
            next.extend(self.shown_below(at).iter().map(|it| (*it, depth + 1)));
        }
        deepest
    }

    fn placed(&self, at: usize, left: f32, top: f32, (width, height): (f32, f32)) -> Placed {
        let is_folded = self.is_folded(at);
        let hides = is_folded.filter(|is_folded| *is_folded);
        Placed {
            at,
            left,
            top,
            width,
            height,
            is_folded,
            hides: hides.and_then(|_| self.most_urgent_below(at)),
        }
    }

    fn leads(&self, at: usize) -> Leads {
        let card = &self.cards[at];
        let hides = self.is_folded(at).filter(|is_folded| *is_folded);
        let hides = hides.and_then(|_| self.most_urgent_below(at));
        let hides = |state| hides.is_some_and(|(hidden, _)| hidden == state);
        let works = |state| state == State::Working;
        match card.is {
            Is::Asks => Leads::ToYou,
            _ if hides(State::NeedsYou) => Leads::ToYou,
            Is::Failed => Leads::ToAFailure,
            _ if works(card.state) => Leads::ToWork,
            _ if self.has_work_below(at) => Leads::ToWork,
            _ => Leads::Nowhere,
        }
    }

    fn has_work_below(&self, at: usize) -> bool {
        let mut next = self.below[at].clone();
        while let Some(at) = next.pop() {
            if self.cards[at].state == State::Working {
                return true;
            }
            next.extend(&self.below[at]);
        }
        false
    }

    fn across(&self, columns: usize, width: f32, tall: Tall) -> Graph {
        let step = width + BESIDE;
        let mut graph = Graph::default();
        let has_below = |top: &usize| !self.below[*top].is_empty();
        let (families, alone): (Vec<usize>, Vec<usize>) =
            self.tops.iter().copied().partition(has_below);
        for top in families {
            let height = self.height(top, width, tall);
            self.place_across(top, 0, width, tall, graph.height, &mut graph);
            graph.height += height + BETWEEN_FAMILIES;
        }
        for row in alone.chunks(columns) {
            let heights = row.iter().map(|at| tall(*at, width));
            let tallest = heights.clone().fold(0., f32::max);
            for ((column, at), height) in row.iter().enumerate().zip(heights) {
                let left = column as f32 * step;
                let placed = self.placed(*at, left, graph.height, (width, height));
                graph.boxes.push(placed);
            }
            graph.height += tallest + BETWEEN;
        }
        graph
    }

    fn height(&self, at: usize, width: f32, tall: Tall) -> f32 {
        tall(at, width).max(self.height_below(at, width, tall))
    }

    fn height_below(&self, at: usize, width: f32, tall: Tall) -> f32 {
        let below = self.shown_below(at);
        let heights = below.iter().map(|it| self.height(*it, width, tall));
        let gaps = below.len().saturating_sub(1) as f32 * BETWEEN;
        heights.sum::<f32>() + gaps
    }

    fn place_across(
        &self,
        at: usize,
        column: usize,
        width: f32,
        tall: Tall,
        top: f32,
        graph: &mut Graph,
    ) -> f32 {
        let left = column as f32 * (width + BESIDE);
        let own = tall(at, width);
        let below = self.height_below(at, width, tall);
        let all = own.max(below);
        let middle = top + all / 2.;
        let mut next = top + (all - below) / 2.;
        for it in self.shown_below(at) {
            let its = self.place_across(*it, column + 1, width, tall, next, graph);
            graph.lines.push(Line {
                from: (left + width, middle),
                to: (left + width + BESIDE, its),
                is_across: true,
                leads: self.leads(*it),
            });
            next += self.height(*it, width, tall) + BETWEEN;
        }
        let placed = self.placed(at, left, middle - own / 2., (width, own));
        graph.boxes.push(placed);
        middle
    }

    fn down(&self, room: f32, tall: Tall) -> Graph {
        let mut graph = Graph::default();
        let mut next: Vec<_> = self.tops.iter().rev().map(|top| (*top, 0, None)).collect();
        while let Some((at, depth, above)) = next.pop() {
            if depth == 0 && graph.height > 0. {
                graph.height += BETWEEN;
            }
            let left = INDENT * depth.min(DEEPEST_INDENT) as f32;
            let width = room - left;
            let height = tall(at, width);
            let top = graph.height;
            graph
                .boxes
                .push(self.placed(at, left, top, (width, height)));
            graph.lines.extend(above.map(|from| Line {
                from,
                to: (left, top + height.min(HEAD) / 2.),
                is_across: false,
                leads: self.leads(at),
            }));
            graph.height += height + BETWEEN;
            let from = Some((left + MARK_AT, top + height));
            let below = self.shown_below(at).iter().rev();
            next.extend(below.map(|it| (*it, depth + 1, from)));
        }
        graph
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: f32 = 700.;
    const NARROW: f32 = 400.;

    fn made(all: &[(&str, &str, State)]) -> Vec<Card> {
        let cards = all.iter().map(|(id, below, state)| Card {
            id: (*id).to_owned(),
            below: (!below.is_empty()).then(|| (*below).to_owned()),
            title: (*id).to_owned(),
            is: match state {
                State::NeedsYou => Is::Asks,
                State::Working => Is::Going,
                _ => Is::Done,
            },
            state: *state,
            ..Card::default()
        });
        cards.collect()
    }

    fn tall(all: &[(&str, &str, State)], at: usize) -> f32 {
        match all[at].2 {
            State::NeedsYou => 130.,
            State::Quiet => 24.,
            _ => 48.,
        }
    }

    fn arranged(all: &[(&str, &str, State)], folds: &[(&str, bool)], room: f32) -> Graph {
        let folds = folds.iter().map(|(id, is)| ((*id).to_owned(), *is));
        arrange(&made(all), &folds.collect(), room, &|at, _| tall(all, at))
    }

    fn shown<'a>(graph: &Graph, all: &[(&'a str, &str, State)]) -> Vec<&'a str> {
        let mut boxes: Vec<_> = graph.boxes.iter().collect();
        boxes.sort_by(|a, b| a.left.total_cmp(&b.left).then(a.top.total_cmp(&b.top)));
        boxes.into_iter().map(|it| all[it.at].0).collect()
    }

    fn find<'a>(graph: &'a Graph, all: &[(&str, &str, State)], id: &str) -> &'a Placed {
        graph.boxes.iter().find(|it| all[it.at].0 == id).unwrap()
    }

    const CHECKOUT: [(&str, &str, State); 5] = [
        ("checkout", "", State::Later),
        ("api", "checkout", State::Working),
        ("page", "checkout", State::NeedsYou),
        ("load", "api", State::Working),
        ("footer", "", State::Quiet),
    ];

    #[test]
    fn where_theres_room_each_step_down_is_a_column_and_nothing_overlaps() {
        for wide in [WIDE, 2. * WIDE] {
            let graph = arranged(&CHECKOUT, &[], wide);
            let left = |id| find(&graph, &CHECKOUT, id).left;
            assert!(left("checkout") < left("api") && left("api") < left("load"));
            assert_eq!(left("api"), left("page"));
            assert_eq!((left("checkout"), left("footer")), (0., 0.));
            assert_eq!(graph.lines.len(), 3);
            for a in &graph.boxes {
                assert!(a.width <= WIDEST && a.top >= 0.);
                assert!(a.left + a.width <= wide && a.top + a.height <= graph.height);
                for b in graph.boxes.iter().filter(|b| b.at != a.at) {
                    let beside = a.left + a.width <= b.left || b.left + b.width <= a.left;
                    let apart = a.top + a.height <= b.top || b.top + b.height <= a.top;
                    assert!(beside || apart, "{a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn one_taller_than_all_below_it_keeps_them_beside_its_middle() {
        let tall = [
            ("asks", "", State::NeedsYou),
            ("done", "asks", State::Quiet),
            ("next", "", State::Working),
        ];
        let graph = arranged(&tall, &[("asks", false)], WIDE);
        let (asks, done) = (find(&graph, &tall, "asks"), find(&graph, &tall, "done"));
        let middle = |it: &Placed| it.top + it.height / 2.;
        assert_eq!(middle(asks), middle(done));
        assert!(find(&graph, &tall, "next").top >= asks.top + asks.height);
    }

    #[test]
    fn a_line_shows_where_work_and_what_you_owe_are_and_urgent_ones_are_on_top() {
        let graph = arranged(&CHECKOUT, &[], WIDE);
        let leads: Vec<_> = graph.lines.iter().map(|line| line.leads).collect();
        assert_eq!(leads, [Leads::ToWork, Leads::ToWork, Leads::ToYou]);
        let above = [
            ("top", "", State::Quiet),
            ("quiet", "top", State::Quiet),
            ("works", "quiet", State::Working),
        ];
        let graph = arranged(&above, &[], WIDE);
        assert!(graph.lines.iter().all(|line| line.leads == Leads::ToWork));
    }

    #[test]
    fn without_room_its_a_list_with_each_one_under_what_started_it() {
        let graph = arranged(&CHECKOUT, &[], NARROW);
        let mut order: Vec<_> = graph.boxes.iter().collect();
        order.sort_by(|a, b| a.top.total_cmp(&b.top));
        let order: Vec<_> = order.iter().map(|it| CHECKOUT[it.at].0).collect();
        assert_eq!(order, ["checkout", "api", "load", "page", "footer"]);
        assert!(graph.boxes.iter().all(|it| it.left + it.width == NARROW));
        assert!(!graph.lines[0].is_across);
        let deep: Vec<_> = (0..9).map(|at| (at.to_string(), at)).collect();
        let deep: Vec<_> = deep
            .iter()
            .map(|(id, at)| {
                let above = if *at == 0 { "" } else { &deep[at - 1].0 };
                (id.as_str(), above, State::Working)
            })
            .collect();
        let graph = arranged(&deep, &[], WIDE);
        assert!(!graph.lines[0].is_across, "too deep");
        assert!(graph.boxes.iter().all(|it| it.width > NARROWEST));
    }

    #[test]
    fn what_has_only_quiet_ones_below_starts_folded() {
        let quiet = [
            ("top", "", State::Working),
            ("a", "top", State::Quiet),
            ("b", "a", State::Quiet),
            ("other", "", State::Working),
        ];
        for room in [WIDE, NARROW] {
            let graph = arranged(&quiet, &[], room);
            assert_eq!(shown(&graph, &quiet), ["top", "other"]);
            assert_eq!(find(&graph, &quiet, "top").is_folded, Some(true));
            let open = arranged(&quiet, &[("top", false)], room);
            assert_eq!(shown(&open, &quiet), ["top", "other", "a"]);
            assert_eq!(find(&open, &quiet, "a").is_folded, Some(true));
            let alone = arranged(&quiet[..3], &[], room);
            let there = shown(&alone, &quiet);
            assert_eq!(there, ["top", "a"], "there's nothing else to show");
        }
    }

    #[test]
    fn a_folded_one_shows_the_most_urgent_mark_below_it() {
        let graph = arranged(&CHECKOUT, &[("checkout", true)], WIDE);
        assert_eq!(shown(&graph, &CHECKOUT), ["checkout", "footer"]);
        let hides = Some((State::NeedsYou, false));
        assert_eq!(find(&graph, &CHECKOUT, "checkout").hides, hides);
        let open = arranged(&CHECKOUT, &[], WIDE);
        assert_eq!(find(&open, &CHECKOUT, "checkout").hides, None);
    }

    #[test]
    fn what_names_nothing_thats_there_or_goes_in_a_circle_is_at_the_top() {
        let odd = [
            ("a", "b", State::Working),
            ("b", "a", State::Working),
            ("itself", "itself", State::Working),
            ("orphan", "gone", State::Working),
            ("on-a", "a", State::Working),
            ("orphan", "a", State::Quiet),
        ];
        let graph = arranged(&odd, &[], WIDE);
        assert_eq!(graph.boxes.len(), 5, "the first of two counts");
        assert_eq!(graph.lines.len(), 1, "only on-a is below one");
        assert_eq!(find(&graph, &odd, "a").is_folded, Some(false));
        assert_eq!(arranged(&[], &[], WIDE), Graph::default());
    }
}
