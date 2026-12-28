use crate::view::{Side, View};
use meh_link::api::{Area, Pointed};
use std::time::{Duration, Instant};

pub const DIMMED: f32 = 0.66;
const AROUND: f32 = 3.;
const ROUND: f32 = 5.;
const ON_A_CORNER: usize = 5;
const DIMS_FOR: Duration = Duration::from_millis(160);

pub type Contour = Vec<Side>;

#[derive(Clone, Debug, PartialEq)]
pub struct AnnotatedElement {
    pub said: String,
    pub role: String,
    pub name: String,
    area: Option<Area>,
    shape: Vec<Vec<f32>>,
}

pub struct Annotation {
    pub things: Vec<AnnotatedElement>,
    pub is_still: bool,
    pub at: Side,
    opened: Instant,
}

impl AnnotatedElement {
    pub fn read(Pointed { said, area, shape }: Pointed) -> Option<Self> {
        let line = said.lines().next().unwrap_or_default().trim();
        if line.is_empty() {
            return None;
        }
        let quoted = line.strip_suffix('"').and_then(|it| it.split_once(" \""));
        let (role, name) = quoted.unwrap_or(("", line));
        Some(Self {
            role: role.to_owned(),
            name: name.to_owned(),
            said,
            area,
            shape,
        })
    }

    fn surrounds(&self, other: &Self) -> bool {
        let (Some(its), Some(others)) = (self.area, other.area) else {
            return false;
        };
        let is_in = its.x <= others.x
            && its.y <= others.y
            && its.x + its.width >= others.x + others.width
            && its.y + its.height >= others.y + others.height;
        is_in && self != other
    }

    pub fn bounds(&self, view: View) -> Option<Area> {
        let area = self.area?;
        let (x, y) = view.shows((area.x, area.y));
        Some(Area {
            x,
            y,
            width: area.width * view.zoom,
            height: area.height * view.zoom,
        })
    }

    pub fn contours(&self, view: View) -> Vec<Contour> {
        if !self.shape.is_empty() {
            let shapes = self.shape.iter().map(|its| {
                let corners = its.as_chunks().0.iter();
                corners.map(|[x, y]| view.shows((*x, *y))).collect()
            });
            return shapes.collect();
        }
        let around = self.bounds(view).map(|its| Area {
            x: its.x - AROUND,
            y: its.y - AROUND,
            width: its.width + AROUND * 2.,
            height: its.height + AROUND * 2.,
        });
        around.map(|its| rounded(its, ROUND)).into_iter().collect()
    }
}

pub fn rounded(its: Area, by: f32) -> Contour {
    let by = by.min(its.width.min(its.height) / 2.);
    let (left, top) = (its.x + by, its.y + by);
    let (right, bottom) = (its.x + its.width - by, its.y + its.height - by);
    let middles = [(right, bottom), (left, bottom), (left, top), (right, top)];
    let corner = |(quarter, (x, y)): (usize, Side)| {
        (0..=ON_A_CORNER).map(move |step| {
            let turned = quarter as f32 + step as f32 / ON_A_CORNER as f32;
            let (down, across) = (turned * std::f32::consts::FRAC_PI_2).sin_cos();
            (x + across * by, y + down * by)
        })
    };
    middles.into_iter().enumerate().flat_map(corner).collect()
}

pub fn union(one: Area, other: Area) -> Area {
    let (x, y) = (one.x.min(other.x), one.y.min(other.y));
    Area {
        x,
        y,
        width: (one.x + one.width).max(other.x + other.width) - x,
        height: (one.y + one.height).max(other.y + other.height) - y,
    }
}

impl Annotation {
    pub fn new(thing: AnnotatedElement, at: Side) -> Self {
        Self {
            things: vec![thing],
            is_still: true,
            at,
            opened: Instant::now(),
        }
    }

    pub fn takes(&mut self, thing: AnnotatedElement) {
        let there = self.things.iter().position(|it| it.said == thing.said);
        match there {
            Some(at) => drop(self.things.remove(at)),
            None => self.things.push(thing),
        }
    }

    pub fn holes(&self, view: View) -> Vec<Contour> {
        let is_seen = |thing: &&AnnotatedElement| !self.things.iter().any(|it| it.surrounds(thing));
        let seen = self.things.iter().filter(is_seen);
        seen.flat_map(|thing| thing.contours(view)).collect()
    }

    pub fn lines(&self, view: View) -> Vec<Contour> {
        let several = Some(&self.things).filter(|things| things.len() > 1);
        let things = several.into_iter().flatten();
        things.flat_map(|thing| thing.contours(view)).collect()
    }

    pub fn dims(&self, now: Instant, pace: f32) -> f32 {
        let since = now.saturating_duration_since(self.opened);
        (since.as_secs_f32() / DIMS_FOR.mul_f32(pace).as_secs_f32().max(0.001)).min(1.)
    }

    pub fn says(&self) -> (String, String) {
        match &*self.things {
            [one] => (one.role.clone(), one.name.clone()),
            many => {
                let names: Vec<_> = many.iter().map(|it| &*it.name).collect();
                (format!("{} things", many.len()), names.join(", "))
            }
        }
    }

    pub fn around(&self, view: View) -> Area {
        let all = self.things.iter().filter_map(|it| it.bounds(view));
        all.reduce(union).unwrap_or_else(|| {
            let (x, y) = view.shows(self.at);
            Area {
                x,
                y,
                ..Area::default()
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHOLE: View = View {
        x: 0.,
        y: 0.,
        zoom: 1.,
    };

    fn thing(said: &str, x: f32, y: f32, side: f32) -> AnnotatedElement {
        let area = Area {
            x,
            y,
            width: side,
            height: side,
        };
        let pointed = Pointed {
            said: said.to_owned(),
            area: Some(area),
            ..Pointed::default()
        };
        AnnotatedElement::read(pointed).unwrap()
    }

    #[test]
    fn it_says_what_it_is_and_its_name() {
        let read = |said| {
            let thing = thing(said, 0., 0., 1.);
            (thing.role, thing.name)
        };
        let both = |role: &str, name: &str| (role.to_owned(), name.to_owned());
        assert_eq!(read("button \"Buy\"\nIn the page"), both("button", "Buy"));
        assert_eq!(read("text \"a \"b\"\""), both("text", "a \"b\""));
        assert_eq!(read("Nose\nA cone"), both("", "Nose"));
        assert_eq!(AnnotatedElement::read(Pointed::default()), None);
    }

    #[test]
    fn a_thing_inside_another_leaves_its_light_on() {
        let mut note = Annotation::new(thing("card", 10., 10., 200.), (0., 0.));
        assert!(note.lines(WHOLE).is_empty());
        note.takes(thing("button", 20., 20., 30.));
        note.takes(thing("link", 300., 300., 30.));
        assert_eq!(note.holes(WHOLE).len(), 2);
        assert_eq!(note.lines(WHOLE).len(), 3);
        assert_eq!(note.says().0, "3 things");
        note.takes(thing("card", 10., 10., 200.));
        assert_eq!(note.things.len(), 2);
        let around = note.around(WHOLE);
        assert_eq!((around.x, around.y), (20., 20.));
        assert_eq!((around.width, around.height), (310., 310.));
    }

    #[test]
    fn a_thing_without_a_place_is_where_you_clicked() {
        let pointed = Pointed {
            said: "Nose".to_owned(),
            ..Pointed::default()
        };
        let note = Annotation::new(AnnotatedElement::read(pointed).unwrap(), (40., 60.));
        let around = note.around(WHOLE);
        assert_eq!((around.x, around.y, around.width), (40., 60., 0.));
        assert!(note.holes(WHOLE).is_empty());
    }
}
