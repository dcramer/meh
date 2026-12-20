use super::Node;

const BESIDE: f32 = 62.;
const BETWEEN: f32 = 14.;
const BETWEEN_FAMILIES: f32 = 40.;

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

#[derive(Clone, Copy, Default)]
struct Room {
    up: f32,
    down: f32,
    to_the_first: f32,
}

pub fn arrange(nodes: &[Node], sizes: &[Size]) -> Vec<Placed> {
    let mut below = vec![vec![]; nodes.len()];
    let mut tops = vec![];
    for (at, node) in nodes.iter().enumerate() {
        match node.above {
            Some(above) => below[above].push(at),
            None => tops.push(at),
        }
    }
    let mut rooms = vec![Room::default(); nodes.len()];
    for at in (0..nodes.len()).rev() {
        rooms[at] = room_for(sizes[at].height / 2., &below[at], &rooms);
    }
    let mut placed = vec![Placed::default(); nodes.len()];
    let mut middles = vec![0.; nodes.len()];
    let mut next = 0.;
    for top in tops {
        middles[top] = next + rooms[top].up;
        next += rooms[top].up + rooms[top].down + BETWEEN_FAMILIES;
    }
    for at in 0..nodes.len() {
        let Size { width, height } = sizes[at];
        let above = nodes[at].above.map(|above| placed[above]);
        placed[at] = Placed {
            left: above.map_or(0., |above| above.right() + BESIDE),
            top: middles[at] - height / 2.,
            width,
            height,
        };
        let mut top = middles[at] - rooms[at].to_the_first;
        for it in &below[at] {
            middles[*it] = top + rooms[*it].up;
            top += rooms[*it].up + rooms[*it].down + BETWEEN;
        }
    }
    placed
}

fn room_for(half: f32, below: &[usize], rooms: &[Room]) -> Room {
    let (Some(first), Some(last)) = (below.first(), below.last()) else {
        return Room {
            up: half,
            down: half,
            to_the_first: 0.,
        };
    };
    let all = below.iter().map(|it| rooms[*it].up + rooms[*it].down);
    let all = all.sum::<f32>() + (below.len() - 1) as f32 * BETWEEN;
    let to_the_first = f32::midpoint(rooms[*first].up, all - rooms[*last].down);
    Room {
        up: half.max(to_the_first),
        down: half.max(all - to_the_first),
        to_the_first,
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
        let placed = arrange(&nodes, &sizes);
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
