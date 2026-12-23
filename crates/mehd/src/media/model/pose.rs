use super::{
    Glb, Node,
    numbers::Numbers,
    space::{Matrix, Point, Turn},
};
use std::collections::BTreeMap;

const CUBIC: &str = "CUBICSPLINE";

#[derive(Clone, Copy)]
struct Placed {
    to: Point,
    turn: Turn,
    size: Point,
}

impl Placed {
    fn of(node: &Node) -> Self {
        Self {
            to: node.translation.unwrap_or_default(),
            turn: node.rotation.unwrap_or([0., 0., 0., 1.]),
            size: node.scale.unwrap_or([1.; 3]),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum When {
    AtRest,
    ItBegins,
}

pub struct Pose {
    places: Vec<Option<Matrix>>,
    weights: BTreeMap<usize, Vec<f32>>,
}

impl Pose {
    pub fn of(glb: &Glb, when: When) -> Option<Self> {
        let model = &glb.model;
        let moved = match when {
            When::AtRest => Begun::default(),
            When::ItBegins => begun(glb),
        };
        let own = |at: usize| {
            let node = &model.nodes[at];
            match (node.matrix, moved.placed.get(&at)) {
                (Some(matrix), None) => Matrix(matrix),
                (_, Some(placed)) => Matrix::placed(placed.to, placed.turn, placed.size),
                (None, None) => {
                    let placed = Placed::of(node);
                    Matrix::placed(placed.to, placed.turn, placed.size)
                }
            }
        };
        let mut places = vec![None; model.nodes.len()];
        let roots = &model.scenes.get(model.scene)?.nodes;
        let mut next: Vec<_> = roots.iter().map(|root| (*root, Matrix::STILL)).collect();
        while let Some((at, around)) = next.pop() {
            let Some(place @ None) = places.get_mut(at) else {
                continue;
            };
            let its = around.of(own(at));
            *place = Some(its);
            let inside = model.nodes[at].children.iter();
            next.extend(inside.map(|child| (*child, its)));
        }
        Some(Self {
            places,
            weights: moved.weights,
        })
    }

    pub fn weights<'a>(&'a self, glb: &'a Glb, at: usize) -> &'a [f32] {
        let node = &glb.model.nodes[at];
        let of_mesh = || Some(&glb.model.meshes.get(node.mesh?)?.weights);
        let its = self.weights.get(&at).or(node.weights.as_ref());
        its.or_else(of_mesh).map_or(&[], Vec::as_slice)
    }

    pub fn shown(&self) -> impl Iterator<Item = (usize, Matrix)> {
        let places = self.places.iter().enumerate();
        places.filter_map(|(at, place)| Some((at, (*place)?)))
    }

    pub fn joints(&self, glb: &Glb, skin: usize) -> Option<Vec<Matrix>> {
        let skin = glb.model.skins.get(skin)?;
        let back = match skin.inverse_bind_matrices {
            Some(at) => Some(Numbers::of(glb, at).filter(|its| its.has(16))?),
            None => None,
        };
        let joint = |(i, node): (usize, &usize)| {
            let place = (*self.places.get(*node)?).unwrap_or(Matrix::STILL);
            Some(match &back {
                Some(back) if i < back.count => place.of(Matrix(back.at(i))),
                Some(_) => return None,
                None => place,
            })
        };
        skin.joints.iter().enumerate().map(joint).collect()
    }
}

#[derive(Default)]
struct Begun {
    placed: BTreeMap<usize, Placed>,
    weights: BTreeMap<usize, Vec<f32>>,
}

fn begun(glb: &Glb) -> Begun {
    let mut begun = Begun::default();
    let mut times = BTreeMap::<(usize, &str), f32>::new();
    for animation in &glb.model.animations {
        for channel in &animation.channels {
            let Some((at, node)) = channel
                .target
                .node
                .and_then(|at| Some((at, glb.model.nodes.get(at)?)))
            else {
                continue;
            };
            let Some(sampler) = animation.samplers.get(channel.sampler) else {
                continue;
            };
            let Some(numbers) = Numbers::of(glb, sampler.output) else {
                continue;
            };
            let first = usize::from(sampler.interpolation == CUBIC);
            let path = channel.target.path.as_str();
            let time = times.entry((at, path)).or_default();
            *time += 1.;
            let part = 1. / *time;
            if path == "weights" {
                let many = node.mesh.and_then(|mesh| glb.model.meshes.get(mesh));
                let many = many.map_or(0, |mesh| mesh.shapes());
                let its = begun.weights.entry(at).or_insert_with(|| vec![0.; many]);
                for (i, its) in its.iter_mut().enumerate() {
                    let [more] = numbers.at(first * many + i);
                    *its += (more - *its) * part;
                }
                continue;
            }
            let its = begun.placed.entry(at).or_insert_with(|| Placed::of(node));
            match path {
                "translation" => mixes(&mut its.to, numbers.at(first), part),
                "scale" => mixes(&mut its.size, numbers.at(first), part),
                "rotation" => turns(&mut its.turn, numbers.at(first), part),
                _ => {}
            }
        }
    }
    begun
}

fn mixes<const N: usize>(its: &mut [f32; N], more: [f32; N], part: f32) {
    for (its, more) in its.iter_mut().zip(more) {
        *its += (more - *its) * part;
    }
}

fn turns(its: &mut Turn, more: Turn, part: f32) {
    let along: f32 = its.iter().zip(more).map(|(a, b)| a * b).sum();
    let way = if along < 0. { -1. } else { 1. };
    mixes(its, more.map(|side| side * way), part);
    let long = its.iter().map(|side| side * side).sum::<f32>().sqrt();
    if long > 0. {
        *its = its.map(|side| side / long);
    }
}
