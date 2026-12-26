use meh_link::api::Area;
use serde::Serialize;

pub const CLOSEST: f32 = 3.;
const READABLE: f32 = 0.5;
const WHEEL: f32 = 450.;
const MOST_AT_ONCE: f32 = 0.5;
const CALM: f32 = 0.7;
const ROUNDING: f32 = 0.01;

pub type Side = (f32, f32);

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct View {
    pub x: f32,
    pub y: f32,
    pub zoom: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Keeps {
    #[default]
    Agent,
    All,
    Still,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fits {
    pub its: Side,
    pub room: Side,
}

pub fn by_wheel(by: f32) -> f32 {
    (by / WHEEL).clamp(-MOST_AT_ONCE, MOST_AT_ONCE).exp()
}

impl Fits {
    pub fn is_there(&self) -> bool {
        let sides = [self.its.0, self.its.1, self.room.0, self.room.1];
        sides.into_iter().all(|side| side > 0.)
    }

    pub fn least(&self) -> f32 {
        let (across, down) = (self.room.0 / self.its.0, self.room.1 / self.its.1);
        across.min(down).min(1.)
    }

    pub fn near(&self) -> f32 {
        let least = self.least();
        if least >= READABLE {
            return least;
        }
        let (across, down) = (self.room.0 / self.its.0, self.room.1 / self.its.1);
        across.max(down).min(1.)
    }

    pub fn held(&self, view: View) -> View {
        let zoom = view.zoom.clamp(self.least(), CLOSEST);
        let along = |at: f32, its: f32, room: f32| {
            let left = room - its * zoom;
            if left > -ROUNDING {
                left / 2.
            } else {
                at.clamp(left, 0.)
            }
        };
        View {
            x: along(view.x, self.its.0, self.room.0),
            y: along(view.y, self.its.1, self.room.1),
            zoom,
        }
    }

    pub fn whole(&self) -> View {
        self.held(View::default())
    }

    pub fn on(&self, (x, y): Side, zoom: f32) -> View {
        let zoom = zoom.clamp(self.least(), CLOSEST);
        self.held(View {
            x: self.room.0 / 2. - x * zoom,
            y: self.room.1 / 2. - y * zoom,
            zoom,
        })
    }

    pub fn agent(&self, at: Option<Side>) -> View {
        self.on(at.unwrap_or((self.its.0 / 2., 0.)), self.near())
    }

    pub fn follows(&self, view: View, at: Side) -> View {
        let (x, y) = view.shows(at);
        let is_calm = |at: f32, room: f32| (at - room / 2.).abs() <= room * CALM / 2.;
        let is_near = (view.zoom - self.near()).abs() < 0.001;
        match is_near && is_calm(x, self.room.0) && is_calm(y, self.room.1) {
            true => self.held(view),
            false => self.agent(Some(at)),
        }
    }

    pub fn zoomed(&self, view: View, by: f32, (x, y): Side) -> View {
        let zoom = (view.zoom * by).clamp(self.least(), CLOSEST);
        let by = zoom / view.zoom;
        self.held(View {
            x: x - (x - view.x) * by,
            y: y - (y - view.y) * by,
            zoom,
        })
    }

    pub fn moved(&self, view: View, (x, y): Side) -> (View, Side) {
        let to = self.held(View {
            x: view.x + x,
            y: view.y + y,
            zoom: view.zoom,
        });
        (to, (x - (to.x - view.x), y - (to.y - view.y)))
    }

    pub fn is_whole(&self, view: View) -> bool {
        view.zoom <= self.least() * 1.001
    }

    pub fn sees(&self, view: View) -> Area {
        let (left, top) = view.finds((0., 0.));
        let (right, bottom) = view.finds(self.room);
        let (x, y) = (left.max(0.), top.max(0.));
        Area {
            x,
            y,
            width: right.min(self.its.0) - x,
            height: bottom.min(self.its.1) - y,
        }
    }
}

impl View {
    pub fn shows(&self, (x, y): Side) -> Side {
        (x * self.zoom + self.x, y * self.zoom + self.y)
    }

    pub fn finds(&self, (x, y): Side) -> Side {
        ((x - self.x) / self.zoom, (y - self.y) / self.zoom)
    }

    pub fn between(self, to: Self, at: f32) -> Self {
        let between = |from: f32, to: f32| from + (to - from) * at;
        Self {
            x: between(self.x, to.x),
            y: between(self.y, to.y),
            zoom: between(self.zoom, to.zoom),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PANEL: Fits = Fits {
        its: (1280., 800.),
        room: (416., 700.),
    };

    fn is_near(one: Side, other: Side) -> bool {
        (one.0 - other.0).abs() < 0.01 && (one.1 - other.1).abs() < 0.01
    }

    #[test]
    fn a_page_in_a_narrow_panel_fills_it_where_the_agent_is() {
        assert!(PANEL.least() < 0.4);
        let view = PANEL.agent(Some((1000., 560.)));
        assert!((view.zoom - 0.875).abs() < 0.001);
        assert!(is_near(view.shows((1000., 560.)), (208., 490.)));
        let corner = PANEL.agent(Some((1280., 0.)));
        assert!(is_near(corner.shows((1280., 0.)), (416., 0.)));
        let phone = Fits {
            its: (402., 874.),
            ..PANEL
        };
        assert!(phone.is_whole(phone.agent(Some((400., 800.)))));
    }

    #[test]
    fn it_only_moves_once_the_agent_leaves_the_middle() {
        let view = PANEL.agent(Some((640., 400.)));
        assert_eq!(PANEL.follows(view, (700., 420.)), view);
        let far = PANEL.follows(view, (860., 420.));
        assert_eq!(far, PANEL.agent(Some((860., 420.))));
        let from_afar = PANEL.follows(PANEL.whole(), (640., 400.));
        assert_eq!(from_afar, view);
    }

    #[test]
    fn all_of_it_is_in_the_middle_and_never_blown_up() {
        let whole = PANEL.whole();
        assert!(is_near(whole.shows((640., 400.)), (208., 350.)));
        assert!(PANEL.is_whole(whole));
        let roomy = Fits {
            room: (2000., 1000.),
            ..PANEL
        };
        assert!((roomy.whole().zoom - 1.).abs() < f32::EPSILON);
    }

    #[test]
    fn whats_under_the_pointer_stays_there_as_it_zooms() {
        let view = PANEL.on((640., 400.), 1.);
        let near = PANEL.zoomed(view, by_wheel(100.), (100., 300.));
        assert!(near.zoom > view.zoom);
        assert!(is_near(view.finds((100., 300.)), near.finds((100., 300.))));
        let nearest = PANEL.zoomed(view, 100., (0., 0.));
        assert!((nearest.zoom - CLOSEST).abs() < f32::EPSILON);
        assert!(PANEL.is_whole(PANEL.zoomed(view, 0.01, (0., 0.))));
    }

    #[test]
    fn it_moves_up_to_the_edge_and_says_what_is_left() {
        let view = PANEL.on((640., 400.), 1.);
        let (moved, left) = PANEL.moved(view, (-20., -30.));
        assert!(is_near((moved.x, moved.y), (view.x - 20., view.y - 30.)));
        assert!(is_near(left, (0., 0.)));
        let (edge, left) = PANEL.moved(view, (0., -80.));
        assert!(is_near((edge.x, edge.y), (view.x, -100.)));
        assert!(is_near(left, (0., -30.)));
        let (_, left) = PANEL.moved(PANEL.whole(), (5., 5.));
        assert!(is_near(left, (5., 5.)));
    }

    #[test]
    fn a_page_that_just_fills_the_room_has_nowhere_to_go() {
        for high in [470., 480., 613.7, 700.3] {
            let fits = Fits {
                room: (400., high),
                ..PANEL
            };
            let view = fits.agent(None);
            assert_eq!(fits.moved(view, (0., -30.)), (view, (0., -30.)));
        }
    }

    #[test]
    fn it_knows_which_part_you_see() {
        let part = PANEL.sees(PANEL.on((640., 400.), 1.));
        assert!(is_near((part.x, part.y), (432., 50.)));
        assert!(is_near((part.width, part.height), (416., 700.)));
        let all = PANEL.sees(PANEL.whole());
        assert!(is_near((all.x, all.y), (0., 0.)));
        assert!(is_near((all.width, all.height), (1280., 800.)));
    }
}
