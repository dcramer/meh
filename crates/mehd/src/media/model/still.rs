use super::{
    Covered, Glb, Material, Primitive,
    numbers::Numbers,
    pose::{Pose, When},
    space::{Matrix, Point, cross, dot, less, one_long},
};
use crate::media::{
    CantMake,
    picture::{opened, shrinks::Small},
};
use meh_proto::content::Size;
use serde::Deserialize;
use std::collections::HashMap;

const ACROSS: usize = 640;
const FINER: usize = 2;
const DRAWN: usize = ACROSS * FINER;
const MOST_TEXTURE: u32 = 512;
const MOST_JOINTS: u64 = 1_000_000;
const MOST_CORNERS: u64 = 12_000_000;
const MOST_DOTS: u64 = 400_000_000;
const NEAREST: f32 = 0.01;
const TRIANGLES: u32 = 4;
const STRIP: u32 = 5;
const FAN: u32 = 6;
const AROUND_IT: f32 = 0.52;
const FROM_ABOVE: f32 = 0.5;
const FROM_THE_SUN: f32 = 0.48;
const SHEEN: f32 = 0.04;
const OVER_THE_SHOULDER: Point = [0.5, 1., 1.];
const SEEN_AT_LEAST: f32 = 0.5;
const CAMERA: &str = include_str!("../../../../../web/conversation/src/model/camera.json");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Camera {
    sees_degrees: f32,
    from: Point,
    room_around: f32,
}

struct Eye {
    at: Point,
    right: Point,
    up: Point,
    back: Point,
    zoom: f32,
    nearest: f32,
}

#[derive(Clone, Copy)]
struct Seen {
    x: f32,
    y: f32,
    away: f32,
}

impl Eye {
    fn sees_all(bounds: Bounds) -> Result<Self, CantMake> {
        let camera: Camera = serde_json::from_str(CAMERA).expect("a test reads it too");
        let across = less(bounds.most, bounds.least);
        let radius = dot(across, across).sqrt() / 2.;
        if !radius.is_finite() || radius <= 0. {
            return Err(CantMake::Model("it has no size"));
        }
        let half = (camera.sees_degrees / 2.).to_radians();
        let away = radius * camera.room_around / half.sin();
        let back = one_long(camera.from);
        let right = one_long(cross([0., 1., 0.], back));
        let middle = |i: usize| bounds.least[i] + across[i] / 2.;
        Ok(Self {
            at: std::array::from_fn(|i| middle(i) + back[i] * away),
            right,
            up: cross(back, right),
            back,
            zoom: DRAWN as f32 / 2. / half.tan(),
            nearest: radius * NEAREST,
        })
    }

    fn sees(&self, point: Point) -> Seen {
        let from = less(point, self.at);
        let away = -dot(from, self.back);
        let middle = DRAWN as f32 / 2.;
        Seen {
            x: middle + dot(from, self.right) / away * self.zoom,
            y: middle - dot(from, self.up) / away * self.zoom,
            away,
        }
    }

    fn sun(&self) -> Point {
        let [right, up, back] = one_long(OVER_THE_SHOULDER);
        std::array::from_fn(|i| self.right[i] * right + self.up[i] * up + self.back[i] * back)
    }
}

#[derive(Clone, Copy)]
struct Bounds {
    least: Point,
    most: Point,
}

impl Bounds {
    const NONE: Self = Self {
        least: [f32::INFINITY; 3],
        most: [f32::NEG_INFINITY; 3],
    };

    fn holds(&mut self, point: Point) {
        for (i, side) in point.into_iter().enumerate() {
            self.least[i] = self.least[i].min(side);
            self.most[i] = self.most[i].max(side);
        }
    }

    fn holds_all(&mut self, other: Self, place: &Matrix) {
        for corner in 0..8 {
            let side = |i: usize| match corner >> i & 1 {
                0 => other.least[i],
                _ => other.most[i],
            };
            self.holds(place.point(std::array::from_fn(side)));
        }
    }
}

struct Left {
    joints: u64,
    corners: u64,
    dots: u64,
}

fn takes(left: &mut u64, many: u64) -> Result<(), CantMake> {
    *left = left
        .checked_sub(many)
        .ok_or(CantMake::Model("it takes too long to draw"))?;
    Ok(())
}

struct Part<'a> {
    its: &'a Primitive,
    place: Matrix,
    joints: Option<Vec<Matrix>>,
    weights: &'a [f32],
}

fn parts<'a>(glb: &'a Glb, pose: &'a Pose, left: &mut Left) -> Result<Vec<Part<'a>>, CantMake> {
    let mut all = vec![];
    for (at, place) in pose.shown() {
        let node = &glb.model.nodes[at];
        let Some(mesh) = node.mesh.and_then(|mesh| glb.model.meshes.get(mesh)) else {
            continue;
        };
        for its in &mesh.primitives {
            let skin = node.skin.filter(|_| its.attributes.joints.is_some());
            let joints = match skin {
                Some(skin) => {
                    let many = glb.model.skins.get(skin).map_or(0, |its| its.joints.len());
                    takes(&mut left.joints, many as u64)?;
                    let joints = pose.joints(glb, skin);
                    Some(joints.ok_or(CantMake::Model("its skin is broken"))?)
                }
                None => None,
            };
            all.push(Part {
                its,
                place,
                joints,
                weights: pose.weights(glb, at),
            });
        }
    }
    Ok(all)
}

struct Corners<'a> {
    positions: Numbers<'a>,
    normals: Option<Numbers<'a>>,
    colours: Option<Numbers<'a>>,
    bends: Option<(&'a [Matrix], Numbers<'a>, Numbers<'a>)>,
    shapes: Vec<(Numbers<'a>, f32)>,
    reach: Point,
    place: Matrix,
}

impl<'a> Corners<'a> {
    fn of(glb: &Glb<'a>, part: &'a Part) -> Option<Self> {
        let named = &part.its.attributes;
        let numbers = |at: Option<usize>| Numbers::of(glb, at?);
        let bends = match &part.joints {
            Some(joints) => {
                let its = |at| numbers(at).filter(|its| its.has(4));
                Some((&joints[..], its(named.joints)?, its(named.weights)?))
            }
            None => None,
        };
        let shapes = part.its.targets.iter().map(|its| its.position);
        let shaped = shapes.clone().zip(part.weights);
        let shaped = shaped.filter(|(_, weight)| **weight != 0.);
        let shaped = shaped
            .filter_map(|(at, weight)| Some((numbers(at).filter(|its| its.has(3))?, *weight)));
        Some(Self {
            shapes: shaped.collect(),
            reach: shapes.flatten().fold([0.; 3], |most, at| {
                let its = glb.model.accessors.get(at);
                let ends = |i: usize| {
                    let its = its.map(|its| [its.min.get(i), its.max.get(i)]);
                    let ends = its.into_iter().flatten().flatten();
                    ends.fold(0f32, |most, end| most.max(end.abs()))
                };
                std::array::from_fn(|i| most[i].max(ends(i)))
            }),
            positions: numbers(named.position).filter(|its| its.has(3))?,
            normals: numbers(named.normal).filter(|its| its.has(3)),
            colours: numbers(named.colour).filter(|its| its.has(3) || its.has(4)),
            bends,
            place: part.place,
        })
    }

    fn position(&self, at: usize) -> Point {
        let mut its = self.positions.at(at);
        for (shape, weight) in &self.shapes {
            let more: Point = shape.at(at);
            its.iter_mut()
                .zip(more)
                .for_each(|(its, more)| *its += more * weight);
        }
        its
    }

    fn work(&self) -> u64 {
        self.positions.count as u64 * (1 + self.shapes.len() as u64)
    }

    fn place(&self, at: usize) -> Matrix {
        let Some((joints, which, weights)) = &self.bends else {
            return self.place;
        };
        let (which, weights) = (which.at::<4>(at), weights.at::<4>(at));
        let mut all = Matrix::NONE;
        for (joint, weight) in which.into_iter().zip(weights) {
            if let Some(joint) = joints.get(joint as usize).filter(|_| weight != 0.) {
                all.adds(*joint, weight);
            }
        }
        all
    }

    fn bounds(&self) -> Bounds {
        let mut bounds = Bounds::NONE;
        let all = 0..self.positions.count;
        if self.bends.is_some() {
            all.for_each(|at| bounds.holds(self.place(at).point(self.position(at))));
            return bounds;
        }
        let mut own = Bounds::NONE;
        all.for_each(|at| own.holds(self.positions.at(at)));
        for (i, reach) in self.reach.into_iter().enumerate() {
            own.least[i] -= reach;
            own.most[i] += reach;
        }
        bounds.holds_all(own, &self.place);
        bounds
    }
}

struct Cover<'a> {
    picture: &'a Small,
    places: Numbers<'a>,
    turn: [f32; 6],
}

impl<'a> Cover<'a> {
    fn of(
        glb: &Glb<'a>,
        covered: Option<&Covered>,
        part: &Primitive,
        pictures: &'a HashMap<usize, Small>,
    ) -> Option<Self> {
        let covered = covered?;
        let picture = pictures.get(&source(glb, covered)?)?;
        let moved = covered.extensions.moved.as_ref();
        let which = moved.and_then(|its| its.tex_coord);
        let places = match which.unwrap_or(covered.tex_coord) {
            0 => part.attributes.first_places,
            1 => part.attributes.second_places,
            _ => None,
        };
        let turn = moved.map_or([1., 0., 0., 0., 1., 0.], |its| {
            let [wide, tall] = its.scale.unwrap_or([1.; 2]);
            let (sine, cosine) = its.rotation.sin_cos();
            let [across, down] = its.offset;
            [
                cosine * wide,
                sine * tall,
                across,
                -sine * wide,
                cosine * tall,
                down,
            ]
        });
        Some(Self {
            picture,
            places: Numbers::of(glb, places?).filter(|its| its.has(2))?,
            turn,
        })
    }

    fn colour(&self, corners: [usize; 3], shares: Point) -> [f32; 4] {
        let places = corners.map(|at| self.places.at::<2>(at));
        let mixed = |i: usize| (0..3).map(|k| places[k][i] * shares[k]).sum::<f32>();
        let (x, y) = (mixed(0), mixed(1));
        let [a, b, c, d, e, f] = self.turn;
        let Size { width, height } = self.picture.size;
        let at = |place: f32, across: u32| {
            let inside = place.rem_euclid(1.) * across as f32;
            (inside as usize).min(across as usize - 1)
        };
        let (x, y) = (at(a * x + b * y + c, width), at(d * x + e * y + f, height));
        let start = (y * width as usize + x) * 4;
        let its = &self.picture.rgba[start..start + 4];
        [
            to_light(its[0]),
            to_light(its[1]),
            to_light(its[2]),
            f32::from(its[3]) / 255.,
        ]
    }
}

fn to_light(byte: u8) -> f32 {
    (f32::from(byte) / 255.).powf(2.2)
}

fn to_byte(light: f32) -> u8 {
    (light.clamp(0., 1.).powf(1. / 2.2) * 255.).round() as u8
}

fn source(glb: &Glb, covered: &Covered) -> Option<usize> {
    let texture = glb.model.textures.get(covered.index)?;
    let webp = texture.extensions.webp.as_ref();
    webp.map(|its| its.source).or(texture.source)
}

fn pictures(glb: &Glb) -> HashMap<usize, Small> {
    let covers = |material: &'_ Material| {
        let surface = material.pbr_metallic_roughness.base_color_texture.as_ref();
        let both = [surface, material.emissive_texture.as_ref()];
        both.map(|its| its.and_then(|its| source(glb, its)))
    };
    let mut all = HashMap::new();
    let mut tried = std::collections::BTreeSet::new();
    for at in glb.model.materials.iter().flat_map(covers).flatten() {
        if !tried.insert(at) {
            continue;
        }
        let view = glb.model.images.get(at).and_then(|its| its.buffer_view);
        let bytes = view.and_then(|view| glb.view(view));
        let bytes = bytes.filter(|bytes| Size::of_image(bytes).is_some());
        if let Some(Ok(opened)) = bytes.map(|bytes| opened::open(bytes, fits)) {
            all.insert(at, opened.small);
        }
    }
    all
}

fn fits(size: Size) -> Size {
    let side = |side: u32| side.clamp(1, MOST_TEXTURE);
    Size {
        width: side(size.width),
        height: side(size.height),
    }
}

struct Canvas {
    colours: Vec<[f32; 3]>,
    away: Vec<f32>,
}

impl Canvas {
    fn new() -> Self {
        Self {
            colours: vec![[0.; 3]; DRAWN * DRAWN],
            away: vec![f32::INFINITY; DRAWN * DRAWN],
        }
    }

    fn triangle(
        &mut self,
        seen: [Seen; 3],
        dots: &mut u64,
        colour: impl Fn(Point) -> Option<[f32; 3]>,
    ) -> Result<(), CantMake> {
        let [a, b, c] = seen;
        let twice = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
        if !twice.is_finite() || twice == 0. {
            return Ok(());
        }
        let span = |of: fn(&Seen) -> f32| {
            let sides = seen.each_ref().map(of);
            let least = sides.into_iter().fold(f32::INFINITY, f32::min);
            let most = sides.into_iter().fold(f32::NEG_INFINITY, f32::max);
            let last = DRAWN as f32 - 1.;
            (least <= last && most >= 0.)
                .then(|| least.clamp(0., last) as usize..=most.clamp(0., last) as usize)
        };
        let (Some(across), Some(down)) = (span(|its| its.x), span(|its| its.y)) else {
            return Ok(());
        };
        let many = (across.end() - across.start() + 1) * (down.end() - down.start() + 1);
        takes(dots, many as u64)?;
        let nearness = seen.map(|its| 1. / its.away);
        for y in down {
            for x in across.clone() {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let first = ((c.x - b.x) * (py - b.y) - (c.y - b.y) * (px - b.x)) / twice;
                let second = ((a.x - c.x) * (py - c.y) - (a.y - c.y) * (px - c.x)) / twice;
                let shares = [first, second, 1. - first - second];
                if shares.iter().any(|share| *share < 0.) {
                    continue;
                }
                let near: f32 = (0..3).map(|i| shares[i] * nearness[i]).sum();
                let (away, at) = (1. / near, y * DRAWN + x);
                if away >= self.away[at] {
                    continue;
                }
                let shares = std::array::from_fn(|i| shares[i] * nearness[i] * away);
                if let Some(colour) = colour(shares) {
                    (self.away[at], self.colours[at]) = (away, colour);
                }
            }
        }
        Ok(())
    }

    fn done(self) -> Small {
        let mut rgba = Vec::with_capacity(ACROSS * ACROSS * 4);
        for y in 0..ACROSS {
            for x in 0..ACROSS {
                let (mut sums, mut many) = ([0f32; 3], 0f32);
                for at in 0..FINER * FINER {
                    let (dx, dy) = (at % FINER, at / FINER);
                    let at = (y * FINER + dy) * DRAWN + x * FINER + dx;
                    if self.away[at].is_finite() {
                        many += 1.;
                        for (sum, one) in sums.iter_mut().zip(self.colours[at]) {
                            *sum += one;
                        }
                    }
                }
                let colour = sums.map(|sum| to_byte(sum / many.max(1.)));
                let seen = many / (FINER * FINER) as f32 * 255.;
                rgba.extend([colour[0], colour[1], colour[2], seen.round() as u8]);
            }
        }
        let side = ACROSS as u32;
        Small {
            size: Size {
                width: side,
                height: side,
            },
            rgba,
        }
    }
}

fn as_the_viewer_tones(colour: Point) -> Point {
    const COMPRESSES_FROM: f32 = 0.76;
    const FADES: f32 = 0.15;
    let least = colour.into_iter().fold(f32::INFINITY, f32::min);
    let less = match least < 0.08 {
        true => least - 6.25 * least * least,
        false => 0.04,
    };
    let colour = colour.map(|side| side - less);
    let peak = colour.into_iter().fold(0., f32::max);
    if peak < COMPRESSES_FROM {
        return colour;
    }
    let room = 1. - COMPRESSES_FROM;
    let lower = 1. - room * room / (peak + room - COMPRESSES_FROM);
    let fades = 1. - 1. / (FADES * (peak - lower) + 1.);
    colour.map(|side| {
        let side = side * lower / peak;
        side + (lower - side) * fades
    })
}

fn draw(
    glb: &Glb,
    part: &Part,
    eye: &Eye,
    pictures: &HashMap<usize, Small>,
    canvas: &mut Canvas,
    left: &mut Left,
) -> Result<(), CantMake> {
    let broken = || CantMake::Model("a part of it is broken");
    let mode = part.its.mode.unwrap_or(TRIANGLES);
    if ![TRIANGLES, STRIP, FAN].contains(&mode) {
        return Ok(());
    }
    let corners = Corners::of(glb, part).ok_or_else(broken)?;
    let count = corners.positions.count;
    takes(&mut left.corners, corners.work())?;
    let placed: Vec<_> = (0..count)
        .map(|at| {
            let place = corners.place(at);
            let point = place.point(corners.position(at));
            let normal = corners.normals.as_ref();
            let normal = normal.map(|its| one_long(place.way(its.at(at))));
            (eye.sees(point), point, normal)
        })
        .collect();
    let order = match part.its.indices {
        Some(at) => Some(Numbers::of(glb, at).ok_or_else(broken)?),
        None => None,
    };
    let many = order.as_ref().map_or(count, |its| its.count);
    let corner = |at: usize| order.as_ref().map_or(at, |its| its.index(at));
    let triangles = match mode {
        TRIANGLES => many / 3,
        _ => many.saturating_sub(2),
    };
    takes(&mut left.corners, many as u64)?;
    let plain = Material::default();
    let material = part.its.material.and_then(|at| glb.model.materials.get(at));
    let material = material.unwrap_or(&plain);
    let surface = &material.pbr_metallic_roughness;
    let cover = |its| Cover::of(glb, its, part.its, pictures);
    let colours = cover(surface.base_color_texture.as_ref());
    let glows = cover(material.emissive_texture.as_ref());
    let base = surface.base_color_factor.unwrap_or([1.; 4]);
    let hides_under = match material.alpha_mode.as_str() {
        "MASK" => material.alpha_cutoff.unwrap_or(SEEN_AT_LEAST),
        "BLEND" => SEEN_AT_LEAST,
        _ => f32::NEG_INFINITY,
    };
    let (sun, is_mirrored) = (eye.sun(), part.place.is_mirrored());
    for at in 0..triangles {
        let its = match mode {
            TRIANGLES => [at * 3, at * 3 + 1, at * 3 + 2],
            STRIP => [at, at + 1 + at % 2, at + 2 - at % 2],
            _ => [0, at + 1, at + 2],
        };
        let its = its.map(corner);
        let [Some(a), Some(b), Some(c)] = its.map(|at| placed.get(at)) else {
            continue;
        };
        let seen = [a.0, b.0, c.0];
        if seen.iter().any(|its| its.away < eye.nearest) {
            continue;
        }
        let flat = one_long(cross(less(b.1, a.1), less(c.1, a.1)));
        let is_front = (dot(flat, less(eye.at, a.1)) > 0.) != is_mirrored;
        if !is_front && !material.double_sided {
            continue;
        }
        let towards = if is_front { 1. } else { -1. };
        let colour = |shares: Point| {
            let mut colour = base;
            if let Some(numbers) = &corners.colours {
                let all = its.map(|at| numbers.at::<4>(at));
                for (i, side) in colour.iter_mut().enumerate() {
                    *side *= (0..3).map(|k| all[k][i] * shares[k]).sum::<f32>();
                }
            }
            if let Some(cover) = &colours {
                let its = cover.colour(its, shares);
                colour.iter_mut().zip(its).for_each(|(a, b)| *a *= b);
            }
            if colour[3] < hides_under {
                return None;
            }
            let smooth = [a, b, c].map(|its| its.2.unwrap_or(flat));
            let normal =
                std::array::from_fn(|i| (0..3).map(|k| smooth[k][i] * shares[k]).sum::<f32>());
            let normal = one_long(normal).map(|side| side * towards);
            let light = AROUND_IT
                + FROM_ABOVE * (normal[1] + 1.) / 2.
                + FROM_THE_SUN * dot(normal, sun).max(0.);
            let glow = glows.as_ref().map(|its_glow| its_glow.colour(its, shares));
            let lit = std::array::from_fn(|i| {
                (colour[i] + SHEEN) * light
                    + material.emissive_factor[i] * glow.map_or(1., |its| its[i])
            });
            Some(as_the_viewer_tones(lit))
        };
        canvas.triangle(seen, &mut left.dots, colour)?;
    }
    Ok(())
}

pub fn still(bytes: &[u8]) -> Result<Small, CantMake> {
    let glb = Glb::checked(bytes).map_err(|_| CantMake::Model("it can't be shown"))?;
    let mut left = Left {
        joints: MOST_JOINTS,
        corners: MOST_CORNERS,
        dots: MOST_DOTS,
    };
    let posed = |when| Pose::of(&glb, when).ok_or(CantMake::Model("it has no scene"));
    let mut bounds = Bounds::NONE;
    let (rests, begins) = (posed(When::AtRest)?, posed(When::ItBegins)?);
    let at_rest = parts(&glb, &rests, &mut left)?;
    for part in &at_rest {
        let corners = Corners::of(&glb, part).ok_or(CantMake::Model("a part of it is broken"))?;
        takes(&mut left.corners, corners.work())?;
        let its = corners.bounds();
        bounds.holds(its.least);
        bounds.holds(its.most);
    }
    let eye = Eye::sees_all(bounds)?;
    let pictures = pictures(&glb);
    let mut canvas = Canvas::new();
    for part in &parts(&glb, &begins, &mut left)? {
        draw(&glb, part, &eye, &pictures, &mut canvas, &mut left)?;
    }
    Ok(canvas.done())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::{
        model::tests::Builds,
        picture::tests::{file, picture},
    };
    use image::ImageFormat;
    use serde_json::json;

    const CORNERS: [f32; 12] = [-1., -1., 0., 1., -1., 0., 1., 1., 0., -1., 1., 0.];
    const ORDER: [u16; 6] = [0, 1, 2, 0, 2, 3];

    fn square() -> Builds {
        let mut built = Builds::new();
        let position = built.floats("VEC3", 3, &CORNERS);
        let order = built.shorts("SCALAR", 1, &ORDER);
        built.about["meshes"] = json!([{"primitives": [
            {"attributes": {"POSITION": position}, "indices": order, "material": 0},
        ]}]);
        built.about["materials"] = json!([{}]);
        built.coloured([0.8, 0., 0., 1.]);
        built
    }

    impl Builds {
        fn coloured(&mut self, colour: [f32; 4]) {
            let surface = json!({"baseColorFactor": colour});
            self.about["materials"][0]["pbrMetallicRoughness"] = surface;
        }
    }

    fn dot_at(small: &Small, x: usize, y: usize) -> [u8; 4] {
        small.rgba[(y * ACROSS + x) * 4..][..4].try_into().unwrap()
    }

    fn is_red([r, g, b, a]: [u8; 4]) -> bool {
        r > 120 && g < 90 && b < 90 && a == 255
    }

    fn middle_of(small: &Small) -> Option<(usize, usize)> {
        let (mut many, mut across, mut down) = (0, 0, 0);
        for at in (0..ACROSS * ACROSS).filter(|at| small.rgba[at * 4 + 3] > 0) {
            (many, across, down) = (many + 1, across + at % ACROSS, down + at / ACROSS);
        }
        (many > 0).then(|| (across / many, down / many))
    }

    #[test]
    fn a_model_is_in_the_middle_with_nothing_around_it() {
        let small = still(&square().done()).unwrap();
        assert_eq!(small.size.width, 640);
        assert!(is_red(dot_at(&small, 320, 320)));
        assert_eq!(dot_at(&small, 5, 5)[3], 0);
        let (x, y) = middle_of(&small).unwrap();
        assert!(x.abs_diff(320) < 20 && y.abs_diff(320) < 20, "{x} {y}");
    }

    #[test]
    fn its_texture_is_the_right_way_round() {
        let mut built = square();
        let texture = built.file(&file(&picture(64, 64), ImageFormat::Png));
        let places = built.floats("VEC2", 2, &[0., 1., 1., 1., 1., 0., 0., 0.]);
        built.coloured([1.; 4]);
        let about = &mut built.about;
        about["images"] = json!([{"bufferView": texture, "mimeType": "image/png"}]);
        about["textures"] = json!([{"source": 0}]);
        about["materials"][0]["pbrMetallicRoughness"]["baseColorTexture"] = json!({"index": 0});
        about["meshes"][0]["primitives"][0]["attributes"]["TEXCOORD_0"] = json!(places);
        let small = still(&built.done()).unwrap();
        let [left, right] = [240, 400].map(|x| dot_at(&small, x, 320));
        assert!(left[0] > left[2], "{left:?}");
        assert!(right[2] > right[0], "{right:?}");
    }

    #[test]
    fn the_back_of_it_shows_only_if_it_has_two_sides() {
        let mut built = square();
        built.about["nodes"][0]["rotation"] = json!([0., 1., 0., 0.]);
        let mut both = square();
        both.about["nodes"][0]["rotation"] = json!([0., 1., 0., 0.]);
        both.about["materials"][0]["doubleSided"] = json!(true);
        assert_eq!(middle_of(&still(&built.done()).unwrap()), None);
        assert!(is_red(dot_at(&still(&both.done()).unwrap(), 320, 320)));
    }

    #[test]
    fn it_stands_as_its_animation_begins() {
        let mut built = square();
        let times = built.floats("SCALAR", 1, &[0., 1.]);
        let ways = built.floats("VEC3", 3, &[0., 0.8, 0., 0., 0., 0.]);
        built.about["animations"] = json!([{
            "channels": [{"sampler": 0, "target": {"node": 0, "path": "translation"}}],
            "samplers": [{"input": times, "output": ways}],
        }]);
        let (_, y) = middle_of(&still(&built.done()).unwrap()).unwrap();
        assert!(y < 280, "{y}");
    }

    #[test]
    fn it_has_the_shape_its_animation_begins_with_and_room_for_the_others() {
        let shaped = |begins: f32| {
            let mut built = square();
            let raised = built.floats("VEC3", 3, &[0., 0.8, 0.].repeat(4));
            built.about["accessors"][raised]["min"] = json!([0., 0.8, 0.]);
            built.about["accessors"][raised]["max"] = json!([0., 0.8, 0.]);
            built.about["meshes"][0]["primitives"][0]["targets"] = json!([{"POSITION": raised}]);
            let times = built.floats("SCALAR", 1, &[0., 1.]);
            let ways = built.floats("SCALAR", 1, &[begins, 0.5]);
            built.about["animations"] = json!([{
                "channels": [{"sampler": 0, "target": {"node": 0, "path": "weights"}}],
                "samplers": [{"input": times, "output": ways}],
            }]);
            still(&built.done()).unwrap()
        };
        let (flat, raised) = (shaped(0.), shaped(1.));
        let (_, y) = middle_of(&flat).unwrap();
        assert!(y.abs_diff(320) < 20, "{y}");
        let (_, y) = middle_of(&raised).unwrap();
        assert!(y < 280, "{y}");
        let covers = |small: &Small| small.rgba.chunks(4).filter(|dot| dot[3] > 0).count();
        assert!(covers(&flat) < covers(&still(&square().done()).unwrap()));
    }

    #[test]
    fn a_skin_moves_it_and_its_own_place_does_not() {
        let mut built = square();
        let joints = built.shorts("VEC4", 4, &[0; 16]);
        let weights = [1., 0., 0., 0.].repeat(4);
        let weights = built.floats("VEC4", 4, &weights);
        let about = &mut built.about;
        about["nodes"] = json!([
            {"mesh": 0, "skin": 0, "translation": [50., 0., 0.]},
            {"scale": [2., 2., 2.]},
        ]);
        about["scenes"] = json!([{"nodes": [0, 1]}]);
        about["skins"] = json!([{"joints": [1]}]);
        let named = &mut about["meshes"][0]["primitives"][0]["attributes"];
        named["JOINTS_0"] = json!(joints);
        named["WEIGHTS_0"] = json!(weights);
        assert_eq!(
            still(&built.done()).unwrap().rgba,
            still(&square().done()).unwrap().rgba,
            "it's as large as the room it gets"
        );
    }

    #[test]
    fn a_broken_model_has_no_still_and_ends_quickly() {
        let with = |changes: fn(&mut Builds)| {
            let mut built = square();
            changes(&mut built);
            still(&built.done())
        };
        assert!(with(|its| its.about["accessors"][0]["count"] = json!(900)).is_err());
        assert!(with(|its| its.about["accessors"][0]["byteOffset"] = json!(u64::MAX)).is_err());
        assert!(with(|its| its.about["accessors"][0]["sparse"] = json!({})).is_err());
        assert!(with(|its| its.about["bufferViews"][0]["byteStride"] = json!(1)).is_err());
        assert!(with(|its| its.about["nodes"][0]["scale"] = json!([0., 0., 0.])).is_err());
        assert!(with(|its| its.about["scenes"] = json!([])).is_err());
        assert!(with(|its| its.about["scenes"] = json!([{"nodes": [7]}])).is_err());
        let around = with(|its| its.about["nodes"][0]["children"] = json!([0, 0]));
        assert!(is_red(dot_at(&around.unwrap(), 320, 320)));
        let astray = with(|its| {
            let order = its.shorts("SCALAR", 1, &[0, 1, 2, 0, 9, 60_000]);
            its.about["meshes"][0]["primitives"][0]["indices"] = json!(order);
        });
        assert!(middle_of(&astray.unwrap()).is_some());
    }

    #[test]
    fn one_that_takes_too_long_is_left() {
        let mut built = square();
        let part = built.about["meshes"][0]["primitives"][0].clone();
        built.about["meshes"][0]["primitives"] = json!(vec![part; 2_000]);
        let why = still(&built.done()).unwrap_err().to_string();
        assert!(why.contains("too long"), "{why}");
    }
}
