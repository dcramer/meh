use crate::{
    landscape::{NewThreadHorizon, Scenery},
    mascot_renderer::{LARGE, LONG_RAY, MEDIUM, MascotRenderer, Sky},
    motion,
    theme::{look, mix},
};
use gpui_kit::*;
use meh_client::day_night;
use std::time::{Duration, Instant};

const ROOM_FOR_WORD_AND_BUTTON: Pixels = px(172.);
const WEBSITE_FRAMES_PER_SECOND: f32 = 60.;
const FRAME: Duration = Duration::from_millis(33);
const BLINK: Duration = Duration::from_millis(170);
const RISES_IN: Duration = Duration::from_millis(1400);
const EACH_FRAME: f32 = 0.045;
const CLOSE_ENOUGH: f32 = 0.004;
const EACH_FRAME_OF_A_BLINK: f32 = 0.33;
pub const BORED_AFTER: Duration = Duration::from_millis(1600);
const ASLEEP_AFTER: Duration = Duration::from_secs(45);

#[derive(Clone, Copy, PartialEq)]
pub struct Eyes {
    pub gaze: [f32; 2],
    pub lids_open: f32,
}

const AHEAD: Eyes = Eyes {
    gaze: [0., 0.01],
    lids_open: 0.,
};
pub const BORED: Eyes = Eyes {
    gaze: [0., 0.014],
    lids_open: -0.12,
};

const ASLEEP: Eyes = Eyes {
    gaze: [0., 0.02],
    lids_open: -1.5,
};

pub fn part_of_the_way(each_frame: f32, took: Duration) -> f32 {
    let frames = took.as_secs_f32().min(0.1) * WEBSITE_FRAMES_PER_SECOND;
    1. - (1. - each_frame).powf(frames)
}

impl Eyes {
    pub fn looking_at([x, y]: [f32; 2], radius: f32) -> Self {
        let far = x.hypot(y).max(1.);
        let much = (far / radius).min(1.) / far;
        Self {
            gaze: [x * much * 0.075, 0.012 + y * much * 0.03],
            lids_open: 0.32,
        }
    }

    pub fn towards(self, target: Self, each_frame: f32, took: Duration) -> Option<Self> {
        let [x, y] = [target.gaze[0] - self.gaze[0], target.gaze[1] - self.gaze[1]];
        let lids = target.lids_open - self.lids_open;
        if x.abs() + y.abs() + lids.abs() < CLOSE_ENOUGH {
            return None;
        }
        Some(Self {
            gaze: [
                self.gaze[0] + x * part_of_the_way(each_frame, took),
                self.gaze[1] + y * part_of_the_way(each_frame, took),
            ],
            lids_open: self.lids_open + lids * part_of_the_way(each_frame, took),
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Stands {
    Alone,
    BesideQuestions,
    OnHorizon,
}

pub struct Mascot {
    stands: Stands,
    is_day_shown: bool,
    clock_says_day: bool,
    eyes: Eyes,
    target: Eyes,
    blinks_back_to: Option<Eyes>,
    looked_at: Option<Point<Pixels>>,
    last_moved: Option<Instant>,
    has_risen: bool,
    rises_since: Option<Instant>,
    next_frame: Option<Task<()>>,
    falling_asleep: Option<Task<()>>,
    opening_again: Task<()>,
    drawn: Option<MascotRenderer>,
    scenery: Option<Scenery>,
}

impl Mascot {
    pub fn new() -> Self {
        let is_day_shown = day_night::is_day(meh_client::now_ms());
        Self {
            stands: Stands::Alone,
            is_day_shown,
            clock_says_day: is_day_shown,
            eyes: AHEAD,
            target: AHEAD,
            blinks_back_to: None,
            looked_at: None,
            last_moved: None,
            has_risen: false,
            rises_since: None,
            next_frame: None,
            falling_asleep: None,
            opening_again: Task::ready(()),
            drawn: None,
            scenery: None,
        }
    }

    pub fn on_horizon() -> Self {
        Self {
            stands: Stands::OnHorizon,
            eyes: BORED,
            target: BORED,
            ..Self::new()
        }
    }

    pub fn beside_questions() -> Self {
        Self {
            stands: Stands::BesideQuestions,
            ..Self::new()
        }
    }

    pub fn step_aside(&mut self, cx: &mut Context<Self>) {
        self.stands = Stands::BesideQuestions;
        cx.notify();
    }

    pub fn is_day(&self) -> bool {
        self.is_day_shown
    }

    pub fn sky(&self, cx: &App) -> Sky {
        let look = look(cx);
        if self.is_day_shown {
            look.sun
        } else {
            look.moon
        }
    }

    pub fn swap(&mut self, cx: &mut Context<Self>) {
        self.is_day_shown = !self.is_day_shown;
        cx.notify();
    }

    pub fn center_and_radius(&self, window: Size<Pixels>) -> (Point<Pixels>, Pixels) {
        if self.stands == Stands::BesideQuestions {
            let (of_width, of_height) = if self.is_day_shown {
                (0.42, 0.31)
            } else {
                (0.55, 0.4)
            };
            let radius = (window.width * of_width).min(window.height * of_height);
            return (point(window.width * 0.77, window.height / 2.), radius);
        }
        let room = window.height - ROOM_FOR_WORD_AND_BUTTON;
        let radius = if self.is_day_shown {
            (room * 0.33).min(window.width * 0.29)
        } else {
            (room * 0.44).min(window.width * 0.38)
        };
        (point(window.width / 2., px(16.) + room / 2.), radius)
    }

    pub fn reach_in_radii(&self) -> f32 {
        if self.is_day_shown { LONG_RAY } else { 1. }
    }

    fn follow(&mut self, pointer: Point<Pixels>, cx: &mut Context<Self>) {
        if self.look_at(pointer, cx) {
            self.wait_for_next_frame(cx);
        }
    }

    pub fn look_at_caret(&mut self, caret: Point<Pixels>, cx: &mut Context<Self>) {
        if self.looked_at != Some(caret) && self.look_at(caret, cx) {
            self.looked_at = Some(caret);
        }
    }

    fn look_at(&mut self, place: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let Some(drawn) = self.drawn.as_ref().filter(|_| !cx.reduce_motion()) else {
            return false;
        };
        let from_center = [
            f32::from(place.x) - drawn.center[0],
            f32::from(place.y) - drawn.center[1],
        ];
        let eyes = Eyes::looking_at(from_center, drawn.radius);
        match &mut self.blinks_back_to {
            Some(after) => *after = eyes,
            None => self.target = eyes,
        }
        self.fall_asleep_later(cx);
        true
    }

    fn fall_asleep_later(&mut self, cx: &mut Context<Self>) {
        let asleep_after = ASLEEP_AFTER - BORED_AFTER;
        self.falling_asleep = Some(cx.spawn(async move |face, cx| {
            for (wait, eyes) in [(BORED_AFTER, BORED), (asleep_after, ASLEEP)] {
                cx.background_executor().timer(wait).await;
                let _ = face.update(cx, |face, cx| {
                    face.target = eyes;
                    if face.drawn.is_some() {
                        face.wait_for_next_frame(cx);
                    }
                });
            }
        }));
    }

    pub fn blink(&mut self, cx: &mut Context<Self>) {
        if cx.reduce_motion() || self.blinks_back_to.is_some() {
            return;
        }
        let awake = if self.target == ASLEEP {
            BORED
        } else {
            self.target
        };
        self.blinks_back_to = Some(awake);
        self.target = Eyes {
            lids_open: ASLEEP.lids_open,
            ..self.eyes
        };
        self.opening_again = cx.spawn(async |face, cx| {
            cx.background_executor().timer(BLINK).await;
            let _ = face.update(cx, |face, cx| {
                if let Some(eyes) = face.blinks_back_to.take() {
                    face.target = eyes;
                }
                face.wait_for_next_frame(cx);
            });
        });
        self.fall_asleep_later(cx);
        self.wait_for_next_frame(cx);
    }

    fn click(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let on_face = self.drawn.as_ref().is_some_and(|drawn| {
            let [x, y] = drawn.center;
            (f32::from(at.x) - x).hypot(f32::from(at.y) - y) < drawn.radius
        });
        let in_sight = self.scenery.as_ref().is_none_or(|scenery| {
            let level = scenery.landscape.level();
            f32::from(at.y) < level
        });
        if on_face && in_sight && self.stands == Stands::OnHorizon {
            self.blink(cx);
        }
    }

    fn wait_for_next_frame(&mut self, cx: &mut Context<Self>) {
        if self.next_frame.is_some() {
            return;
        }
        self.next_frame = Some(cx.spawn(async |face, cx| {
            cx.background_executor().timer(FRAME).await;
            let _ = face.update(cx, |face, cx| {
                face.next_frame = None;
                cx.notify();
            });
        }));
    }

    fn move_eyes(&mut self, now: Instant, hold_still: bool) -> bool {
        if hold_still {
            self.target = self.eyes;
        }
        if self.drawn.is_none() {
            self.eyes = self.target;
        }
        let each_frame = if self.blinks_back_to.is_some() {
            EACH_FRAME_OF_A_BLINK
        } else {
            EACH_FRAME
        };
        let took = self.last_moved.map_or(FRAME, |last| now - last);
        let next = self.eyes.towards(self.target, each_frame, took);
        self.last_moved = next.map(|_| now);
        self.eyes = next.unwrap_or(self.eyes);
        next.is_some()
    }

    fn share_risen(&self, now: Instant) -> f32 {
        self.rises_since.map_or(1., |since| {
            let share = (now - since).as_secs_f32() / RISES_IN.as_secs_f32();
            1. - (1. - share.min(1.)).powi(3)
        })
    }

    fn paint(&mut self, sky: Sky, bounds: Bounds<Pixels>, window: &mut Window) {
        let (center, radius) = self.center_and_radius(bounds.size);
        let center = bounds.origin + center;
        let center = [center.x, center.y].map(|n| f32::from(n).round());
        let radius = f32::from(radius);
        let is_moon = !self.is_day_shown;
        let same = |drawn: &MascotRenderer| {
            let in_place = drawn.center == center && drawn.radius == radius;
            in_place && drawn.is_moon == is_moon && drawn.sky == sky
        };
        if let Some(mut before) = self.drawn.take_if(|drawn| !same(drawn)) {
            before.release(window);
        }
        let mut drawn = self.drawn.take().unwrap_or_else(|| {
            MascotRenderer::new(is_moon, sky, center, radius, LARGE, Some(bounds))
        });
        drawn.redraw_eyes(self.eyes);
        drawn.paint(window);
        self.drawn = Some(drawn);
    }

    fn paint_horizon(
        &mut self,
        bounds: Bounds<Pixels>,
        is_moon: bool,
        sky: Sky,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let viewport = window.viewport_size();
        let Some(horizon) = NewThreadHorizon::within(bounds, viewport, is_moon) else {
            if let Some(mut before) = self.drawn.take() {
                before.release(window);
            }
            return;
        };
        if !std::mem::replace(&mut self.has_risen, true) && !cx.reduce_motion() {
            self.rises_since = Some(Instant::now());
            self.wait_for_next_frame(cx);
        }
        let landscape = horizon.landscape(sky, [bounds.left(), bounds.right()].map(f32::from));
        let level = landscape.level();
        let below = level + horizon.reach() - horizon.center[1];
        let center = [
            horizon.center[0],
            horizon.center[1] + (below * (1. - self.share_risen(Instant::now()))).round(),
        ];
        let same = |drawn: &MascotRenderer| {
            drawn.radius == horizon.radius && drawn.is_moon == is_moon && drawn.sky == sky
        };
        if let Some(mut before) = self.drawn.take_if(|drawn| !same(drawn)) {
            before.release(window);
        }
        let mut drawn = self.drawn.take().unwrap_or_else(|| {
            MascotRenderer::new(is_moon, sky, center, horizon.radius, MEDIUM, None)
        });
        drawn.center = center;
        drawn.redraw_eyes(self.eyes);
        let scenery = Scenery::keep(&mut self.scenery, landscape, window);
        scenery.behind_light.paint_paths([0.; 2], window);
        let above = size(bounds.size.width, px(level) - bounds.top());
        let above = Bounds::new(bounds.origin, above);
        window.with_content_mask(Some(ContentMask { bounds: above }), |window| {
            drawn.paint(window);
        });
        scenery.before_light.paint_picture([0.; 2], window);
        self.drawn = Some(drawn);
    }

    fn render_horizon(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let sky = Sky {
            ground: look.ink,
            ink: mix(look.ink, look.text, 0.8),
        };
        let is_moon = look.dark;
        let face = cx.entity();
        canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                face.update(cx, |face, cx| {
                    face.paint_horizon(bounds, is_moon, sky, window, cx);
                });
                let clicked = face.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        face.update(cx, |face, cx| face.follow(event.position, cx));
                    }
                });
                window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        clicked.update(cx, |face, cx| face.click(event.position, cx));
                    }
                });
            },
        )
        .size_full()
        .into_any_element()
    }
}

impl Render for Mascot {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let clock_says_day = day_night::is_day(meh_client::now_ms());
        if std::mem::replace(&mut self.clock_says_day, clock_says_day) != clock_says_day {
            self.is_day_shown = clock_says_day;
        }
        let now = Instant::now();
        self.rises_since = self
            .rises_since
            .filter(|since| now - *since < motion::paced(RISES_IN, cx));
        let eyes_move = self.move_eyes(now, cx.reduce_motion());
        if eyes_move || self.rises_since.is_some() {
            self.wait_for_next_frame(cx);
        }
        if self.falling_asleep.is_none() && !cx.reduce_motion() {
            self.fall_asleep_later(cx);
        }
        if self.stands == Stands::OnHorizon {
            return self.render_horizon(cx);
        }
        let sky = self.sky(cx);
        let face = cx.entity();
        canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                face.update(cx, |face, _| face.paint(sky, bounds, window));
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        face.update(cx, |face, cx| face.follow(event.position, cx));
                    }
                });
            },
        )
        .size_full()
        .into_any_element()
    }
}

#[cfg(all(test, target_os = "linux"))]
mod window_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn eyes_get_where_they_look_and_then_hold_still() {
        let frame = Duration::from_millis(16);
        let (mut eyes, mut frames) = (AHEAD, 0);
        while let Some(next) = eyes.towards(BORED, EACH_FRAME, frame) {
            (eyes, frames) = (next, frames + 1);
            assert!(frames < 600, "it never stops");
        }
        assert!((eyes.lids_open - BORED.lids_open).abs() < CLOSE_ENOUGH);
    }

    #[test]
    fn eyes_move_as_far_in_a_second_whatever_the_screen() {
        let after = |rate: u32| {
            let frame = Duration::from_secs(1) / rate;
            (0..rate).fold(AHEAD, |eyes, _| {
                eyes.towards(BORED, EACH_FRAME, frame).unwrap_or(eyes)
            })
        };
        assert!((after(60).lids_open - after(144).lids_open).abs() < 0.002);
    }
}
