use crate::{
    mode::Mode,
    view::{Fits, Keeps, Side, View},
};
use meh_link::api::{Area, OnScreen};
use std::time::{Duration, Instant};

pub const GLIDES_FOR: Duration = Duration::from_millis(600);
pub const STEPS_FOR: Duration = Duration::from_millis(260);
pub const WHEEL_FOR_A_PINCH: f32 = 667.;
const REACHES_IN: Duration = Duration::from_millis(300);
const RIPPLES_FOR: Duration = Duration::from_millis(500);

struct Glide {
    from: View,
    to: View,
    began: Instant,
    lasts: Duration,
}

#[derive(Default)]
pub struct Viewport {
    pub its: Side,
    pub room: Side,
    pub keeps: Keeps,
    view: Option<View>,
    glide: Option<Glide>,
}

pub fn eased(began: Instant, lasts: Duration, now: Instant) -> f32 {
    let since = now.saturating_duration_since(began);
    match since < lasts {
        true => 1. - (1. - since.as_secs_f32() / lasts.as_secs_f32()).powi(3),
        false => 1.,
    }
}

impl Viewport {
    pub fn fits(&self) -> Option<Fits> {
        let fits = Fits {
            its: self.its,
            room: self.room,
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
        if at >= 1. {
            self.jumps(glide.to);
            return false;
        }
        self.view = Some(glide.from.between(glide.to, at));
        true
    }

    pub fn belongs_at(&self, its: &OnScreen, mode: Mode, agent: Option<Side>) -> Option<View> {
        let (fits, aim) = (self.fits()?, self.aim());
        let middle = (fits.its.0 / 2., fits.its.1 / 2.);
        Some(match (self.keeps, aim, agent) {
            (Keeps::All, ..) => fits.whole(),
            (Keeps::Still, Some(view), _) => fits.held(view),
            (Keeps::Agent, Some(view), _) if mode == Mode::Interact => fits.held(view),
            _ if its.touch => fits.whole(),
            _ if its.looks => fits.on(middle, fits.near()),
            (Keeps::Agent, Some(view), Some(at)) => fits.follows(view, at),
            (_, _, at) => fits.agent(at),
        })
    }

    pub fn moves(&mut self, by: Side) -> Side {
        let Some((fits, view)) = self.fits().zip(self.view) else {
            return by;
        };
        let (to, left) = fits.moved(view, by);
        if to != view {
            self.keeps = Keeps::Still;
            self.jumps(to);
        }
        left
    }

    pub fn scrolls(&mut self, mode: Mode, by: Side) -> Option<Side> {
        let left = self.moves(by);
        let zoom = self.view?.zoom;
        let goes_on = mode == Mode::Interact && left != (0., 0.);
        goes_on.then_some((-left.0 / zoom, -left.1 / zoom))
    }

    pub fn zooms(&mut self, by: f32, at: Option<Side>, lasts: Duration) -> bool {
        let Some((fits, view)) = self.fits().zip(self.aim()) else {
            return false;
        };
        let middle = (fits.room.0 / 2., fits.room.1 / 2.);
        let to = fits.zoomed(view, by, at.unwrap_or(middle));
        if to == view {
            return false;
        }
        self.keeps = Keeps::Still;
        self.glides(to, lasts);
        true
    }

    pub fn goes_on_the_map(&mut self, (x, y): Side, lasts: Duration) {
        let Some((fits, view)) = self.fits().zip(self.aim()) else {
            return;
        };
        self.keeps = Keeps::Still;
        let place = (x * fits.its.0, y * fits.its.1);
        self.glides(fits.on(place, view.zoom.max(fits.near())), lasts);
    }

    pub fn finds(&self, at: Side) -> Option<Side> {
        let place = self.nearest(at)?;
        let is_in = |at: f32, room: f32| (0. ..room).contains(&at);
        let is_there = is_in(at.0, self.room.0) && is_in(at.1, self.room.1);
        (is_there && self.view?.finds(at) == place).then_some(place)
    }

    pub fn nearest(&self, at: Side) -> Option<Side> {
        let (x, y) = self.view?.finds(at);
        let (width, height) = self.fits()?.its;
        Some((x.clamp(0., width - 1.), y.clamp(0., height - 1.)))
    }
}

pub fn is_with_the_agent(its: &OnScreen) -> bool {
    let mut buttons = its.buttons.iter();
    let follows = buttons.find(|button| Some(&button.id) == its.follow.as_ref());
    its.looks && follows.is_some_and(|button| button.on)
}

pub fn can_follow(its: &OnScreen) -> bool {
    !its.looks || its.follow.is_some()
}

pub fn is_following(its: &OnScreen, keeps: Keeps) -> bool {
    match its.follow.is_some() {
        true => is_with_the_agent(its),
        false => keeps == Keeps::Agent,
    }
}

pub fn sees_it_all(its: &OnScreen, keeps: Keeps) -> bool {
    keeps == Keeps::All && !is_with_the_agent(its)
}

pub fn button_for(its: &OnScreen, keeps: Keeps) -> Option<String> {
    match keeps {
        Keeps::Agent => its.follow.clone().filter(|_| !is_with_the_agent(its)),
        Keeps::All => its.whole.clone(),
        Keeps::Still => None,
    }
}

pub fn is_below(its: &OnScreen, button: &str) -> bool {
    [&its.follow, &its.whole].contains(&&Some(button.to_owned()))
}

#[derive(Default)]
pub struct AgentCursor {
    from: Side,
    to: Option<Side>,
    clicks: u64,
    moved: Option<Instant>,
    clicked: Option<Instant>,
}

impl AgentCursor {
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
        (since < lasts).then_some(since.as_secs_f32() / lasts.as_secs_f32())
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

    fn page_in_a_panel() -> Viewport {
        Viewport {
            room: (640., 900.),
            its: (1280., 800.),
            ..Viewport::default()
        }
    }

    #[test]
    fn a_click_lands_where_it_was_made() {
        let mut sight = page_in_a_panel();
        assert_eq!(sight.finds((320., 450.)), None);
        let whole = sight.fits().unwrap().whole();
        sight.jumps(whole);
        assert_eq!(sight.finds((320., 450.)), Some((640., 400.)));
        assert_eq!(sight.finds((320., 10.)), None);
        assert_eq!(sight.finds((-80., 450.)), None);
        assert_eq!(sight.nearest((320., 890.)), Some((640., 799.)));
    }

    #[test]
    fn a_phone_is_shown_whole_however_little_room_there_is() {
        let phone = OnScreen {
            touch: true,
            ..OnScreen::default()
        };
        for its in [(411., 923.), (923., 411.), (800., 1280.)] {
            let mut sight = Viewport {
                room: (433., 420.),
                its,
                ..Viewport::default()
            };
            let whole = sight.fits().unwrap().whole();
            for mode in [Mode::Observe, Mode::Interact] {
                assert_eq!(sight.belongs_at(&phone, mode, None), Some(whole));
            }
            sight.jumps(whole);
            let agent = Some((200., 380.));
            let follows = sight.belongs_at(&phone, Mode::Observe, agent);
            assert_eq!(follows, Some(whole));
            assert!(sight.zooms(2., None, Duration::ZERO));
            assert_eq!(
                sight.belongs_at(&phone, Mode::Observe, agent),
                sight.view(),
                "it stays as you zoomed it"
            );
        }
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
    fn it_still_follows_after_a_glide_and_a_drag_that_moves_nothing() {
        for high in [585.14, 613.7, 700.3, 811.9] {
            let mut sight = page_in_a_panel();
            sight.room = (399.24, high);
            sight.jumps(sight.fits().unwrap().whole());
            sight.glides(
                sight.fits().unwrap().agent(Some((641.3, 402.7))),
                GLIDES_FOR,
            );
            sight.goes_on(Instant::now() + GLIDES_FOR * 2);
            assert_eq!(sight.moves((0., -30.)), (0., -30.));
            assert_eq!(sight.keeps, Keeps::Agent, "{high}");
        }
    }

    #[test]
    fn moving_it_yourself_stops_following_unless_nothing_moved() {
        let mut sight = page_in_a_panel();
        sight.jumps(sight.fits().unwrap().whole());
        assert_eq!(sight.moves((5., 5.)), (5., 5.));
        assert_eq!(sight.keeps, Keeps::Agent);
        assert!(sight.zooms(2., None, Duration::ZERO));
        assert_eq!(sight.keeps, Keeps::Still);
        sight.goes_on_the_map((0., 0.), Duration::ZERO);
        assert_eq!(sight.finds((0., 50.)), Some((0., 0.)));
    }

    #[test]
    fn scrolling_moves_the_picture_and_then_the_page_but_only_while_you_interact() {
        let mut sight = page_in_a_panel();
        sight.jumps(sight.fits().unwrap().whole());
        for mode in [Mode::Observe, Mode::Annotate] {
            assert_eq!(sight.scrolls(mode, (0., -30.)), None);
        }
        let page = sight.scrolls(Mode::Interact, (0., -30.));
        assert_eq!(page, Some((0., 60.)), "as far as your fingers went");

        sight.jumps(sight.fits().unwrap().on((640., 400.), 2.));
        let top = sight.view().unwrap().y;
        assert_eq!(sight.scrolls(Mode::Interact, (0., -300.)), None);
        assert_eq!(sight.view().unwrap().y, top - 300.);
        let page = sight.scrolls(Mode::Interact, (0., -100.));
        assert_eq!(page, Some((0., 25.)), "only what the picture left");
    }

    #[test]
    fn the_agents_hand_ripples_for_a_click_you_saw_and_not_for_old_ones() {
        let (mut hand, now) = (AgentCursor::default(), Instant::now());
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
