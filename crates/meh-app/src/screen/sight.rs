use gpui_kit::*;
use meh_link::api::Area;
use meh_screens::view::{Fits, Keeps, Side, View};
use std::time::{Duration, Instant};

pub const GLIDES_FOR: Duration = Duration::from_millis(600);
pub const STEPS_FOR: Duration = Duration::from_millis(260);
const REACHES_IN: Duration = Duration::from_millis(300);
const RIPPLES_FOR: Duration = Duration::from_millis(500);

struct Glide {
    from: View,
    to: View,
    began: Instant,
    lasts: Duration,
}

#[derive(Default)]
pub struct Sight {
    pub room: Bounds<Pixels>,
    pub its: Size<Pixels>,
    pub keeps: Keeps,
    view: Option<View>,
    glide: Option<Glide>,
}

fn eased(began: Instant, lasts: Duration, now: Instant) -> f32 {
    let since = now.saturating_duration_since(began);
    match since < lasts {
        true => 1. - (1. - since.as_secs_f32() / lasts.as_secs_f32()).powi(3),
        false => 1.,
    }
}

impl Sight {
    pub fn fits(&self) -> Option<Fits> {
        let sides = |size: Size<Pixels>| (size.width.as_f32(), size.height.as_f32());
        let fits = Fits {
            its: sides(self.its),
            room: sides(self.room.size),
        };
        fits.is_there().then_some(fits)
    }

    pub fn view(&self) -> Option<View> {
        self.view
    }

    pub fn aim(&self) -> Option<View> {
        let to = self.glide.as_ref().map(|glide| glide.to);
        to.or(self.view)
    }

    pub fn glides(&mut self, to: View, lasts: Duration) {
        let Some(from) = self.view.filter(|_| !lasts.is_zero()) else {
            return self.jumps(to);
        };
        if self.aim() != Some(to) {
            let began = Instant::now();
            self.glide = Some(Glide {
                from,
                to,
                began,
                lasts,
            });
        }
    }

    pub fn jumps(&mut self, to: View) {
        (self.view, self.glide) = (Some(to), None);
    }

    pub fn stops(&mut self) {
        self.glide = None;
    }

    pub fn sees(&self) -> Option<Area> {
        Some(self.fits()?.sees(self.view?))
    }

    pub fn goes_on(&mut self, now: Instant) -> bool {
        let Some(glide) = &self.glide else {
            return false;
        };
        let at = eased(glide.began, glide.lasts, now);
        self.view = Some(glide.from.between(glide.to, at));
        if at >= 1. {
            self.glide = None;
        }
        self.glide.is_some()
    }

    pub fn finds(&self, at: Point<Pixels>) -> Option<Side> {
        let place = self.nearest(at)?;
        let is_there = self.room.contains(&at) && self.view?.finds(self.within(at)) == place;
        is_there.then_some(place)
    }

    pub fn nearest(&self, at: Point<Pixels>) -> Option<Side> {
        let (x, y) = self.view?.finds(self.within(at));
        let (width, height) = self.fits()?.its;
        Some((x.clamp(0., width - 1.), y.clamp(0., height - 1.)))
    }

    pub fn within(&self, at: Point<Pixels>) -> Side {
        let at = at - self.room.origin;
        (at.x.as_f32(), at.y.as_f32())
    }
}

#[derive(Default)]
pub struct AgentsHand {
    from: Side,
    to: Option<Side>,
    clicks: u64,
    moved: Option<Instant>,
    clicked: Option<Instant>,
}

impl AgentsHand {
    pub fn at(&self) -> Option<Side> {
        self.to
    }

    pub fn is_now(&mut self, to: Side, clicks: u64, now: Instant, pace: f32) {
        let was = self.shows(now, pace);
        let is_first = self.to.is_none();
        if self.to != Some(to) {
            self.from = was.unwrap_or(to);
            self.moved = (!is_first).then_some(now);
        }
        if clicks > self.clicks && !is_first {
            self.clicked = Some(now + REACHES_IN.mul_f32(pace));
        }
        (self.to, self.clicks) = (Some(to), clicks);
    }

    pub fn shows(&self, now: Instant, pace: f32) -> Option<Side> {
        let to = self.to?;
        let Some(moved) = self.moved else {
            return Some(to);
        };
        let at = eased(moved, REACHES_IN.mul_f32(pace), now);
        let between = |from: f32, to: f32| from + (to - from) * at;
        Some((between(self.from.0, to.0), between(self.from.1, to.1)))
    }

    pub fn ripple(&self, now: Instant, pace: f32) -> Option<f32> {
        let since = now.checked_duration_since(self.clicked?)?;
        let lasts = RIPPLES_FOR.mul_f32(pace);
        (since < lasts).then(|| since.as_secs_f32() / lasts.as_secs_f32())
    }

    pub fn goes_on(&self, now: Instant, pace: f32) -> bool {
        let is_within = |began: Option<Instant>, lasts: Duration| {
            began.is_some_and(|began| now < began + lasts.mul_f32(pace))
        };
        is_within(self.moved, REACHES_IN) || is_within(self.clicked, RIPPLES_FOR)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn page_in_a_panel() -> Sight {
        Sight {
            room: Bounds::new(point(px(100.), px(50.)), size(px(640.), px(900.))),
            its: size(px(1280.), px(800.)),
            ..Sight::default()
        }
    }

    #[test]
    fn a_click_lands_where_it_was_made() {
        let mut sight = page_in_a_panel();
        assert_eq!(sight.finds(point(px(420.), px(500.))), None);
        let whole = sight.fits().unwrap().whole();
        sight.jumps(whole);
        let at = |x: f32, y: f32| sight.finds(point(px(x), px(y)));
        assert_eq!(at(420., 500.), Some((640., 400.)));
        assert_eq!(at(420., 60.), None);
        assert_eq!(at(20., 500.), None);
        let let_go = sight.nearest(point(px(420.), px(940.)));
        assert_eq!(let_go, Some((640., 799.)));
    }

    #[test]
    fn it_glides_there_and_stops() {
        let mut sight = page_in_a_panel();
        let fits = sight.fits().unwrap();
        sight.glides(fits.whole(), GLIDES_FOR);
        assert_eq!(sight.view(), Some(fits.whole()), "the first is at once");
        let to = fits.on((900., 300.), 1.);
        sight.glides(to, GLIDES_FOR);
        assert_eq!(sight.aim(), Some(to));
        let began = Instant::now();
        assert!(sight.goes_on(began + GLIDES_FOR / 2));
        assert_ne!(sight.view(), Some(to));
        assert!(!sight.goes_on(began + GLIDES_FOR * 2));
        assert_eq!(sight.view(), Some(to));
    }

    #[test]
    fn the_agents_hand_ripples_for_a_click_you_saw_and_not_for_old_ones() {
        let (mut hand, now) = (AgentsHand::default(), Instant::now());
        hand.is_now((10., 10.), 7, now, 1.);
        assert_eq!(hand.shows(now, 1.), Some((10., 10.)));
        assert!(!hand.goes_on(now, 1.));
        hand.is_now((110., 10.), 8, now, 1.);
        let half = hand.shows(now + REACHES_IN / 2, 1.).unwrap();
        assert!(half.0 > 10. && half.0 < 110.);
        assert_eq!(hand.ripple(now, 1.), None);
        assert!(hand.ripple(now + REACHES_IN * 2, 1.).is_some());
        assert!(!hand.goes_on(now + REACHES_IN + RIPPLES_FOR, 1.));
    }
}
