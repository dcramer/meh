use crate::{
    mascot_renderer::{LARGE, LONG_RAY, MascotRenderer, Sky},
    theme::look,
};
use gpui_kit::*;
use meh_client::day_night;
use std::time::{Duration, Instant};

const ROOM_FOR_WORD_AND_BUTTON: Pixels = px(172.);
const WEBSITE_FRAMES_PER_SECOND: f32 = 60.;
pub const BORED_AFTER: Duration = Duration::from_millis(1600);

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

    pub fn towards(self, target: Self, took: Duration) -> Option<Self> {
        let [x, y] = [target.gaze[0] - self.gaze[0], target.gaze[1] - self.gaze[1]];
        let lids = target.lids_open - self.lids_open;
        if x.abs() + y.abs() + lids.abs() < 0.0015 {
            return None;
        }
        Some(Self {
            gaze: [
                self.gaze[0] + x * part_of_the_way(0.045, took),
                self.gaze[1] + y * part_of_the_way(0.045, took),
            ],
            lids_open: self.lids_open + lids * part_of_the_way(0.05, took),
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Stands {
    Alone,
    BesideQuestions,
}

pub struct Mascot {
    stands: Stands,
    is_day_shown: bool,
    clock_says_day: bool,
    eyes: Eyes,
    target: Eyes,
    last_moved: Option<Instant>,
    getting_bored: Task<()>,
    drawn: Option<MascotRenderer>,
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
            last_moved: None,
            getting_bored: Task::ready(()),
            drawn: None,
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
        let Some(drawn) = self.drawn.as_ref().filter(|_| !cx.reduce_motion()) else {
            return;
        };
        let from_center = [
            f32::from(pointer.x) - drawn.center[0],
            f32::from(pointer.y) - drawn.center[1],
        ];
        self.target = Eyes::looking_at(from_center, drawn.radius);
        self.getting_bored = cx.spawn(async |face, cx| {
            cx.background_executor().timer(BORED_AFTER).await;
            let _ = face.update(cx, |face, cx| {
                face.target = BORED;
                cx.notify();
            });
        });
        cx.notify();
    }

    fn move_eyes(&mut self, now: Instant, hold_still: bool) -> bool {
        if hold_still {
            self.target = self.eyes;
        }
        let frame = Duration::from_millis(16);
        let took = self.last_moved.map_or(frame, |last| now - last);
        let next = self.eyes.towards(self.target, took);
        self.last_moved = next.map(|_| now);
        self.eyes = next.unwrap_or(self.eyes);
        next.is_some()
    }

    fn draw(&mut self, sky: Sky, sky_bounds: Bounds<Pixels>) -> Vec<(Path, Rgba)> {
        let (center, radius) = self.center_and_radius(sky_bounds.size);
        let center = sky_bounds.origin + center;
        let center = [center.x, center.y].map(f32::from);
        let kept = self.drawn.take().filter(|drawn| {
            let same = drawn.center == center && drawn.radius == f32::from(radius);
            same && drawn.is_moon != self.is_day_shown && drawn.sky == sky
        });
        let mut drawn = kept.unwrap_or_else(|| {
            MascotRenderer::new(
                !self.is_day_shown,
                sky,
                center,
                radius.into(),
                LARGE,
                Some(sky_bounds),
            )
        });
        drawn.redraw_eyes(self.eyes);
        let all = drawn.paths();
        self.drawn = Some(drawn);
        all
    }
}

impl Render for Mascot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let clock_says_day = day_night::is_day(meh_client::now_ms());
        if std::mem::replace(&mut self.clock_says_day, clock_says_day) != clock_says_day {
            self.is_day_shown = clock_says_day;
        }
        if self.move_eyes(Instant::now(), cx.reduce_motion()) {
            window.request_animation_frame();
        }
        let sky = self.sky(cx);
        let (face, watching) = (cx.entity(), cx.entity());
        canvas(
            move |bounds, _, cx| face.update(cx, |face, _| face.draw(sky, bounds)),
            move |_, drawn, window, _| {
                for (path, colour) in drawn {
                    window.paint_path(path, colour);
                }
                window.on_mouse_event(move |event: &MouseMoveEvent, _, _, cx| {
                    watching.update(cx, |face, cx| face.follow(event.position, cx));
                });
            },
        )
        .size_full()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn eyes_get_where_they_look_and_then_hold_still() {
        let frame = Duration::from_millis(16);
        let (mut eyes, mut frames) = (AHEAD, 0);
        while let Some(next) = eyes.towards(BORED, frame) {
            (eyes, frames) = (next, frames + 1);
            assert!(frames < 600, "it never stops");
        }
        assert!((eyes.lids_open - BORED.lids_open).abs() < 0.002);
    }

    #[test]
    fn eyes_move_as_far_in_a_second_whatever_the_screen() {
        let after = |rate: u32| {
            let frame = Duration::from_secs(1) / rate;
            (0..rate).fold(AHEAD, |eyes, _| eyes.towards(BORED, frame).unwrap_or(eyes))
        };
        assert!((after(60).lids_open - after(144).lids_open).abs() < 0.002);
    }
}
