use super::{Leads, Node};

const BESIDE: f32 = 62.;
const BETWEEN: f32 = 14.;
const BETWEEN_FAMILIES: f32 = 40.;
const AROUND: f32 = 12.;
const A_GROUP: usize = 3;
const WIDER_THAN_TALL: f32 = 1.5;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Placed {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl Placed {
    pub fn middle(&self) -> f32 {
        self.top + self.height / 2.
    }

    pub fn right(&self) -> f32 {
        self.left + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.top + self.height
    }

    pub fn around(all: impl IntoIterator<Item = Self>) -> Option<Self> {
        all.into_iter().reduce(|a, b| {
            let (left, top) = (a.left.min(b.left), a.top.min(b.top));
            Self {
                left,
                top,
                width: a.right().max(b.right()) - left,
                height: a.bottom().max(b.bottom()) - top,
            }
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub from: usize,
    pub to: (f32, f32),
    pub leads: Leads,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Arranged {
    pub placed: Vec<Placed>,
    pub groups: Vec<Placed>,
    pub lines: Vec<Line>,
}

#[derive(Default)]
struct Family {
    size: Size,
    middle: f32,
    cards: Vec<(usize, Placed)>,
    groups: Vec<Placed>,
    lines: Vec<Line>,
}

impl Family {
    fn takes_in(&mut self, other: Self, left: f32, top: f32) {
        let moved = |it: Placed| Placed {
            left: it.left + left,
            top: it.top + top,
            ..it
        };
        let cards = other.cards.into_iter();
        self.cards.extend(cards.map(|(at, it)| (at, moved(it))));
        self.groups.extend(other.groups.into_iter().map(moved));
        let lines = other.lines.into_iter();
        self.lines.extend(lines.map(|line| Line {
            to: (line.to.0 + left, line.to.1 + top),
            ..line
        }));
        self.size.width = self.size.width.max(left + other.size.width);
        self.size.height = self.size.height.max(top + other.size.height);
    }

    fn side_by_side(all: Vec<Self>) -> Self {
        let wide = all.iter().map(|it| it.size.width).fold(0., f32::max) + BETWEEN;
        let taken = all.iter().map(|it| wide * (it.size.height + BETWEEN));
        let across = (taken.sum::<f32>() * WIDER_THAN_TALL).sqrt() / wide;
        let columns = (across.round() as usize).clamp(1, all.len());
        let mut bottoms = vec![AROUND; columns];
        let mut group = Self::default();
        for it in all {
            let shortest = (0..columns).min_by(|a, b| bottoms[*a].total_cmp(&bottoms[*b]));
            let column = shortest.unwrap_or_default();
            let (top, height) = (bottoms[column], it.size.height);
            group.takes_in(it, AROUND + column as f32 * wide, top);
            bottoms[column] = top + height + BETWEEN;
        }
        group.size.width += AROUND;
        group.size.height += AROUND;
        group.middle = group.size.height / 2.;
        let Size { width, height } = group.size;
        let ground = Placed {
            width,
            height,
            ..Placed::default()
        };
        group.groups.insert(0, ground);
        group
    }
}

struct Tree<'a> {
    nodes: &'a [Node],
    sizes: &'a [Size],
    below: Vec<Vec<usize>>,
}

impl Tree<'_> {
    fn family(&self, at: usize) -> Family {
        let Size { width, height } = self.sizes[at];
        let is_quiet = |it: &usize| self.nodes[*it].leads == Leads::Nowhere;
        let puts_together = self.nodes[at].above.is_none() || !is_quiet(&at);
        let mut below = Family::default();
        let mut ends = vec![];
        let mut top = 0.;
        let is_same = |a: &usize, b: &usize| is_quiet(a) && is_quiet(b);
        for run in self.below[at].chunk_by(is_same) {
            let families = run.iter().map(|it| self.family(*it)).collect::<Vec<_>>();
            let families = match puts_together && is_quiet(&run[0]) && run.len() >= A_GROUP {
                true => vec![Family::side_by_side(families)],
                false => families,
            };
            for family in families {
                let (middle, tall) = (top + family.middle, family.size.height);
                ends.push((self.nodes[run[0]].leads, middle));
                below.takes_in(family, 0., top);
                top += tall + BETWEEN;
            }
        }
        let leads = ends.iter().any(|(leads, _)| *leads != Leads::Nowhere);
        let mut those = ends
            .iter()
            .filter(|(its, _)| !leads || *its != Leads::Nowhere)
            .map(|(_, middle)| *middle);
        let first = those.next();
        let last = those.next_back().or(first);
        let beside = first.zip(last).map_or(0., |(a, b)| f32::midpoint(a, b));
        let middle = beside.max(height / 2.);
        let left = width + BESIDE;
        let lines = ends.into_iter().map(|(leads, end)| Line {
            from: at,
            to: (0., end),
            leads,
        });
        below.lines.extend(lines);
        let mut family = Family {
            size: self.sizes[at],
            middle,
            ..Family::default()
        };
        let own = Placed {
            left: 0.,
            top: middle - height / 2.,
            width,
            height,
        };
        family.cards.push((at, own));
        family.size.height = own.bottom();
        if !self.below[at].is_empty() {
            family.takes_in(below, left, middle - beside);
        }
        family
    }
}

pub fn arrange(nodes: &[Node], sizes: &[Size]) -> Arranged {
    let mut below = vec![vec![]; nodes.len()];
    let mut tops = vec![];
    for (at, node) in nodes.iter().enumerate() {
        match node.above {
            Some(above) => below[above].push(at),
            None => tops.push(at),
        }
    }
    let tree = Tree {
        nodes,
        sizes,
        below,
    };
    let mut all = Family::default();
    let mut top = 0.;
    for it in tops {
        let family = tree.family(it);
        let tall = family.size.height;
        all.takes_in(family, 0., top);
        top += tall + BETWEEN_FAMILIES;
    }
    let mut placed = vec![Placed::default(); nodes.len()];
    for (at, it) in all.cards {
        placed[at] = it;
    }
    all.lines.sort_by_key(|line| line.leads);
    Arranged {
        placed,
        groups: all.groups,
        lines: all.lines,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn under(above: &[Option<usize>]) -> Vec<Node> {
        let node = |above: &Option<usize>| Node {
            above: *above,
            ..Node::default()
        };
        above.iter().map(node).collect()
    }

    fn sized(heights: &[f32]) -> Vec<Size> {
        let size = |height: &f32| Size {
            width: 100.,
            height: *height,
        };
        heights.iter().map(size).collect()
    }

    #[test]
    fn what_came_of_it_is_to_the_right_with_what_started_it_in_the_middle() {
        let nodes = under(&[None, Some(0), Some(1), Some(1), Some(0), None, Some(5)]);
        let sizes = sized(&[40., 60., 30., 90., 20., 300., 20.]);
        let placed = arrange(&nodes, &sizes).placed;
        for (at, node) in nodes.iter().enumerate() {
            let left = node
                .above
                .map_or(0., |above| placed[above].right() + BESIDE);
            assert_eq!(placed[at].left, left);
        }
        let middle = |at: usize| placed[at].middle();
        assert_eq!(middle(0), f32::midpoint(middle(1), middle(4)));
        assert_eq!(middle(1), f32::midpoint(middle(2), middle(3)));
        assert_eq!(middle(5), middle(6), "one that's taller than what's below");
        for (at, a) in placed.iter().enumerate() {
            for b in placed[..at].iter().filter(|b| b.left == a.left) {
                assert!(a.top >= b.bottom() || b.top >= a.bottom(), "{a:?} {b:?}");
            }
        }
        assert!(placed[5].top >= placed[3].bottom());
    }

    #[test]
    fn what_goes_on_is_beside_what_it_belongs_to_however_much_came_before() {
        let mut nodes = under(&[None, Some(0), Some(0), Some(0), Some(0), Some(0)]);
        (nodes[4].leads, nodes[5].leads) = (Leads::ToWork, Leads::ToYou);
        let all = arrange(&nodes, &sized(&[40.; 6]));
        let middle = |at: usize| all.placed[at].middle();
        assert_eq!(middle(0), f32::midpoint(middle(4), middle(5)));
        let ends = all.lines.iter().map(|line| (line.leads, line.to.1));
        let group = all.groups[0];
        assert_eq!(
            ends.collect::<Vec<_>>(),
            [
                (Leads::Nowhere, group.middle()),
                (Leads::ToWork, middle(4)),
                (Leads::ToYou, middle(5)),
            ],
            "one line to all that's done"
        );
    }

    #[test]
    fn whats_done_is_side_by_side_and_never_on_top_of_each_other() {
        let mut above = vec![None];
        above.extend([Some(0); 32]);
        above.extend((1..=32).map(Some));
        above.extend((1..=16).map(Some));
        let nodes = under(&above);
        let heights = (0..nodes.len()).map(|at| 40. + (at % 5) as f32 * 9.);
        let sizes = sized(&heights.collect::<Vec<_>>());
        let all = arrange(&nodes, &sizes);
        let [group] = all.groups[..] else {
            panic!("{:?}", all.groups)
        };
        let shape = group.width / group.height;
        assert!((0.9..2.4).contains(&shape), "{shape}");
        for (at, a) in all.placed.iter().enumerate() {
            let is_inside = a.left >= group.left && a.right() <= group.right();
            assert!(at == 0 || is_inside && a.bottom() <= group.bottom());
            for b in &all.placed[..at] {
                let is_beside = a.right() <= b.left || b.right() <= a.left;
                assert!(is_beside || a.bottom() <= b.top || b.bottom() <= a.top);
            }
        }
    }

    #[test]
    fn everything_together_is_as_big_as_its_edges() {
        let one = |left, top| Placed {
            left,
            top,
            width: 10.,
            height: 10.,
        };
        let all = Placed::around([one(5., 0.), one(-5., 20.)]).unwrap();
        assert_eq!(
            (all.left, all.top, all.width, all.height),
            (-5., 0., 20., 30.)
        );
        assert_eq!(Placed::around([]), None);
    }
}
