use meh_proto::{thread::State, ui::GraphBox};
use std::collections::BTreeMap;

const NARROWEST: f32 = 190.;
const WIDEST: f32 = 240.;
const BESIDE: f32 = 34.;
const TALL: f32 = 50.;
const SHORT: f32 = 32.;
const BETWEEN: f32 = 8.;
const BETWEEN_FAMILIES: f32 = 14.;
const INDENT: f32 = 20.;
const DEEPEST_INDENT: usize = 6;
const FOLD_AT: f32 = 13.;

pub type Folds = BTreeMap<String, bool>;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Its {
    pub state: State,
    pub is_working: bool,
    pub has_detail: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub at: usize,
    pub id: String,
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub is_folded: Option<bool>,
    pub hides: Option<(State, bool)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Line {
    Across { from: (f32, f32), to: (f32, f32) },
    Down { from: (f32, f32), to: (f32, f32) },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Graph {
    pub boxes: Vec<Placed>,
    pub lines: Vec<Line>,
    pub height: f32,
}

struct Family<'a> {
    ids: Vec<Option<String>>,
    its: &'a [Its],
    below: Vec<Vec<usize>>,
    tops: Vec<usize>,
    folds: &'a Folds,
}

pub fn arrange(boxes: &[GraphBox], its: &[Its], folds: &Folds, room: f32) -> Graph {
    let family = Family::of(boxes, its, folds);
    let fit = |width: f32| ((room + BESIDE) / (width + BESIDE)).floor() as usize;
    let deepest = family.tops.iter().map(|top| family.depth(*top)).max();
    let fewest = deepest.unwrap_or_default().max(2);
    if fewest > fit(NARROWEST) {
        return family.down(room);
    }
    let width = (room - BESIDE * (fewest as f32 - 1.)) / fewest as f32;
    let width = width.min(WIDEST);
    family.across(fit(width).max(fewest), width)
}

impl<'a> Family<'a> {
    fn of(boxes: &[GraphBox], its: &'a [Its], folds: &'a Folds) -> Self {
        let mut known = BTreeMap::new();
        let ids: Vec<_> = boxes
            .iter()
            .enumerate()
            .map(|(at, it)| {
                let id = it.id().unwrap_or_else(|| format!("#{at}"));
                let is_first = !known.contains_key(&id);
                is_first.then(|| {
                    known.insert(id.clone(), at);
                    id
                })
            })
            .collect();
        let above = |at: usize| known.get(boxes[at].below.as_ref()?).copied();
        let is_in_a_circle = |at: usize| {
            let mut up = std::iter::successors(above(at), |it| above(*it)).take(boxes.len());
            up.any(|it| it == at)
        };
        let mut below = vec![vec![]; boxes.len()];
        let mut tops = vec![];
        for at in (0..boxes.len()).filter(|at| ids[*at].is_some()) {
            match above(at).filter(|_| !is_in_a_circle(at)) {
                Some(above) => below[above].push(at),
                None => tops.push(at),
            }
        }
        Self {
            ids,
            its,
            below,
            tops,
            folds,
        }
    }

    fn most_urgent_below(&self, at: usize) -> Option<(State, bool)> {
        let mut most = None;
        let mut next = self.below[at].clone();
        while let Some(at) = next.pop() {
            let Its {
                state, is_working, ..
            } = self.its[at];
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
            id: self.ids[at].clone().unwrap_or_default(),
            left,
            top,
            width,
            height,
            is_folded,
            hides: hides.and_then(|_| self.most_urgent_below(at)),
        }
    }

    fn across(&self, columns: usize, width: f32) -> Graph {
        let step = width + BESIDE;
        let mut graph = Graph::default();
        let has_below = |top: &usize| !self.below[*top].is_empty();
        let (families, alone): (Vec<usize>, Vec<usize>) =
            self.tops.iter().copied().partition(has_below);
        for top in families {
            self.place_across(top, 0, width, &mut graph);
            graph.height += BETWEEN_FAMILIES;
        }
        for row in alone.chunks(columns) {
            for (column, at) in row.iter().enumerate() {
                let left = column as f32 * step;
                let placed = self.placed(*at, left, graph.height, (width, TALL));
                graph.boxes.push(placed);
            }
            graph.height += TALL + BETWEEN;
        }
        graph
    }

    fn place_across(&self, at: usize, column: usize, width: f32, graph: &mut Graph) -> f32 {
        let left = column as f32 * (width + BESIDE);
        let below = self.shown_below(at).iter();
        let below: Vec<_> = below
            .map(|it| self.place_across(*it, column + 1, width, graph))
            .collect();
        let top = match (below.first(), below.last()) {
            (Some(first), Some(last)) => f32::midpoint(*first, *last),
            _ => {
                let top = graph.height;
                graph.height += TALL + BETWEEN;
                top
            }
        };
        graph.boxes.push(self.placed(at, left, top, (width, TALL)));
        let from = (left + width, top + TALL / 2.);
        let to = |below: f32| (left + width + BESIDE, below + TALL / 2.);
        let lines = below.into_iter().map(|below| Line::Across {
            from,
            to: to(below),
        });
        graph.lines.extend(lines);
        top
    }

    fn down(&self, room: f32) -> Graph {
        let mut graph = Graph::default();
        let mut next: Vec<_> = self.tops.iter().rev().map(|top| (*top, 0, None)).collect();
        while let Some((at, depth, above)) = next.pop() {
            let left = INDENT * depth.min(DEEPEST_INDENT) as f32;
            let height = if self.its[at].has_detail { TALL } else { SHORT };
            let top = graph.height;
            let placed = self.placed(at, left, top, (room - left, height));
            graph.boxes.push(placed);
            graph.lines.extend(above.map(|from| Line::Down {
                from,
                to: (left, top + height / 2.),
            }));
            graph.height += height + BETWEEN / 2.;
            let from = Some((left + FOLD_AT, top + height));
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

    fn made(all: &[(&str, &str, State)]) -> (Vec<GraphBox>, Vec<Its>) {
        let boxes = all.iter().map(|(id, below, _)| GraphBox {
            id: Some((*id).to_owned()),
            below: (!below.is_empty()).then(|| (*below).to_owned()),
            ..GraphBox::default()
        });
        let its = all.iter().map(|(_, _, state)| Its {
            state: *state,
            ..Its::default()
        });
        (boxes.collect(), its.collect())
    }

    fn arranged(all: &[(&str, &str, State)], folds: &[(&str, bool)], room: f32) -> Graph {
        let (boxes, its) = made(all);
        let folds = folds.iter().map(|(id, is)| ((*id).to_owned(), *is));
        arrange(&boxes, &its, &folds.collect(), room)
    }

    fn shown(graph: &Graph) -> Vec<&str> {
        let mut boxes: Vec<_> = graph.boxes.iter().collect();
        boxes.sort_by(|a, b| a.top.total_cmp(&b.top).then(a.left.total_cmp(&b.left)));
        boxes.into_iter().map(|it| it.id.as_str()).collect()
    }

    fn find<'a>(graph: &'a Graph, id: &str) -> &'a Placed {
        graph.boxes.iter().find(|it| it.id == id).unwrap()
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
        let graph = arranged(&CHECKOUT, &[], WIDE);
        let left = |id| find(&graph, id).left;
        assert!(left("checkout") < left("api") && left("api") < left("load"));
        assert_eq!(left("api"), left("page"));
        assert_eq!((left("checkout"), left("footer")), (0., 0.));
        let roomy = arranged(&CHECKOUT, &[], 2. * WIDE);
        assert!(find(&roomy, "api").width == WIDEST && find(&graph, "api").width < WIDEST);
        assert_eq!(graph.lines.len(), 3);
        for a in &graph.boxes {
            assert!(a.left + a.width <= WIDE && a.top + a.height <= graph.height);
            for b in graph.boxes.iter().filter(|b| b.id != a.id) {
                let beside = a.left + a.width <= b.left || b.left + b.width <= a.left;
                let apart = a.top + a.height <= b.top || b.top + b.height <= a.top;
                assert!(beside || apart, "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn without_room_its_a_list_with_each_one_under_what_started_it() {
        let order = ["checkout", "api", "load", "page", "footer"];
        let graph = arranged(&CHECKOUT, &[], NARROW);
        assert_eq!(shown(&graph), order);
        assert!(graph.boxes.iter().all(|it| it.left + it.width == NARROW));
        assert!(matches!(graph.lines[0], Line::Down { .. }));
        let deep: Vec<_> = (0..9).map(|at| (at.to_string(), at)).collect();
        let deep: Vec<_> = deep
            .iter()
            .map(|(id, at)| {
                let above = if *at == 0 { "" } else { &deep[at - 1].0 };
                (id.as_str(), above, State::Working)
            })
            .collect();
        let graph = arranged(&deep, &[], WIDE);
        assert!(matches!(graph.lines[0], Line::Down { .. }), "too deep");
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
            assert_eq!(shown(&graph), ["top", "other"]);
            assert_eq!(find(&graph, "top").is_folded, Some(true));
            let open = arranged(&quiet, &[("top", false)], room);
            assert_eq!(shown(&open), ["top", "a", "other"]);
            assert_eq!(find(&open, "a").is_folded, Some(true));
            let alone = arranged(&quiet[..3], &[], room);
            assert_eq!(shown(&alone), ["top", "a"], "there's nothing else to show");
        }
    }

    #[test]
    fn a_folded_one_shows_the_most_urgent_mark_below_it() {
        let graph = arranged(&CHECKOUT, &[("checkout", true)], WIDE);
        assert_eq!(shown(&graph), ["checkout", "footer"]);
        let hides = Some((State::NeedsYou, false));
        assert_eq!(find(&graph, "checkout").hides, hides);
        let open = arranged(&CHECKOUT, &[], WIDE);
        assert_eq!(find(&open, "checkout").hides, None);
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
        assert_eq!(find(&graph, "a").is_folded, Some(false));
        assert_eq!(arranged(&[], &[], WIDE), Graph::default());
    }
}
