use crate::{
    mascot::{self, BORED_AFTER, Eyes},
    mascot_renderer::{MascotRenderer, SMALL, Sky},
    theme::look,
};
use gpui_kit::*;
use meh_client::day_night;
use std::time::{Duration, Instant};

pub const WIDTH: f32 = 172.;
const HEIGHT: f32 = 100.;
const RADIUS: f32 = 52.;
const STOPS_READING_AFTER: Duration = Duration::from_millis(1400);
const ASLEEP_AFTER: Duration = Duration::from_secs(25);
const SHUT_FOR: Duration = Duration::from_millis(130);
const SHUT: f32 = -1.5;

#[derive(Clone, Copy, PartialEq)]
struct Pose {
    eyes: Eyes,
    radii_above_edge: f32,
}

const BELOW_THE_EDGE: Pose = Pose {
    eyes: mascot::BORED,
    radii_above_edge: -1.7,
};
const BORED: Pose = Pose {
    eyes: mascot::BORED,
    radii_above_edge: 0.34,
};
const READING: Pose = Pose {
    eyes: Eyes {
        gaze: [-0.05, 0.045],
        lids_open: 0.05,
    },
    ..BORED
};
const ASLEEP: Pose = Pose {
    eyes: Eyes {
        gaze: [0., 0.02],
        lids_open: SHUT,
    },
    radii_above_edge: 0.22,
};

impl Pose {
    fn looking_at(from_center: [f32; 2]) -> Self {
        Self {
            eyes: Eyes::looking_at(from_center, RADIUS),
            ..BORED
        }
    }

    fn towards(self, target: Self, took: Duration) -> Option<Self> {
        let eyes = self.eyes.towards(target.eyes, took);
        let up = target.radii_above_edge - self.radii_above_edge;
        let is_rising = up.abs() > 0.002;
        if eyes.is_none() && !is_rising {
            return None;
        }
        Some(Self {
            eyes: eyes.unwrap_or(self.eyes),
            radii_above_edge: self.radii_above_edge + up * mascot::part_of_the_way(0.09, took),
        })
    }
}

pub struct MascotPeek {
    pose: Pose,
    target: Pose,
    is_shut: bool,
    last_moved: Option<Instant>,
    calming_down: Task<()>,
    _blinking: Task<()>,
    drawn: Option<MascotRenderer>,
}

impl MascotPeek {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut peek = Self {
            pose: BELOW_THE_EDGE,
            target: BORED,
            is_shut: false,
            last_moved: None,
            calming_down: Task::ready(()),
            _blinking: Self::blink_now_and_then(cx),
            drawn: None,
        };
        peek.attend(BORED, Duration::ZERO, cx);
        peek
    }

    pub fn read_along(&mut self, cx: &mut Context<Self>) {
        self.attend(READING, STOPS_READING_AFTER, cx);
    }

    fn follow(&mut self, pointer: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drawn) = &self.drawn else { return };
        let from_center = [
            f32::from(pointer.x) - drawn.center[0],
            f32::from(pointer.y) - drawn.center[1],
        ];
        self.attend(Pose::looking_at(from_center), BORED_AFTER, cx);
    }

    fn attend(&mut self, pose: Pose, lasting: Duration, cx: &mut Context<Self>) {
        self.turn_to(pose, cx);
        self.calming_down = cx.spawn(async move |peek, cx| {
            for (after, pose) in [(lasting, BORED), (ASLEEP_AFTER, ASLEEP)] {
                cx.background_executor().timer(after).await;
                let _ = peek.update(cx, |peek, cx| peek.turn_to(pose, cx));
            }
        });
    }

    fn turn_to(&mut self, pose: Pose, cx: &mut Context<Self>) {
        let pose = if cx.reduce_motion() { BORED } else { pose };
        if self.target != pose {
            self.target = pose;
            cx.notify();
        }
    }

    fn blink_now_and_then(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async |peek, cx| {
            loop {
                let wait = Duration::from_millis(3500 + meh_client::now_ms() % 5000);
                for (after, is_shut) in [(wait, true), (SHUT_FOR, false)] {
                    cx.background_executor().timer(after).await;
                    let blinked = peek.update(cx, |peek, cx| peek.blink(is_shut, cx));
                    if blinked.is_err() {
                        return;
                    }
                }
            }
        })
    }

    fn blink(&mut self, is_shut: bool, cx: &mut Context<Self>) {
        let is_shut = is_shut && self.target != ASLEEP && !cx.reduce_motion();
        if self.is_shut != is_shut {
            self.is_shut = is_shut;
            cx.notify();
        }
    }

    fn move_on(&mut self, now: Instant, hold_still: bool) -> bool {
        if hold_still {
            self.pose = self.target;
            return false;
        }
        let frame = Duration::from_millis(16);
        let took = self.last_moved.map_or(frame, |last| now - last);
        let next = self.pose.towards(self.target, took);
        self.last_moved = next.map(|_| now);
        self.pose = next.unwrap_or(self.pose);
        next.is_some()
    }

    fn draw(&mut self, sky: Sky, bounds: Bounds<Pixels>) -> Vec<(Path, Rgba)> {
        let is_moon = !day_night::is_day(meh_client::now_ms());
        let center = [
            f32::from(bounds.center().x),
            f32::from(bounds.bottom()) - self.pose.radii_above_edge * RADIUS,
        ];
        let kept = self
            .drawn
            .take()
            .filter(|drawn| drawn.center == center && drawn.is_moon == is_moon && drawn.sky == sky);
        let mut drawn =
            kept.unwrap_or_else(|| MascotRenderer::new(is_moon, sky, center, RADIUS, SMALL, None));
        let mut eyes = self.pose.eyes;
        if self.is_shut {
            eyes.lids_open = SHUT;
        }
        drawn.redraw_eyes(eyes);
        let all = drawn.paths();
        self.drawn = Some(drawn);
        all
    }
}

impl Render for MascotPeek {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.move_on(Instant::now(), cx.reduce_motion()) {
            window.request_animation_frame();
        }
        let look = look(cx);
        let sky = Sky {
            ground: look.ink,
            ink: look.text,
        };
        let (peek, watching) = (cx.entity(), cx.entity());
        div()
            .flex_none()
            .w(px(WIDTH))
            .h(px(HEIGHT))
            .overflow_hidden()
            .child(
                canvas(
                    move |bounds, _, cx| peek.update(cx, |peek, _| peek.draw(sky, bounds)),
                    move |_, drawn, window, _| {
                        for (path, colour) in drawn {
                            window.paint_path(path, colour);
                        }
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Bubble {
                                watching.update(cx, |peek, cx| peek.follow(event.position, cx));
                            }
                        });
                    },
                )
                .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn it_comes_over_the_edge_and_then_holds_still() {
        let frame = Duration::from_millis(16);
        let (mut pose, mut frames) = (BELOW_THE_EDGE, 0);
        while let Some(next) = pose.towards(BORED, frame) {
            assert!(next.radii_above_edge >= pose.radii_above_edge);
            (pose, frames) = (next, frames + 1);
            assert!(frames < 120, "it's up within two seconds");
        }
        assert!((pose.radii_above_edge - BORED.radii_above_edge).abs() < 0.003);
    }

    #[test]
    fn its_rays_fit_where_it_looks_out() {
        let reach = crate::mascot_renderer::LONG_RAY * RADIUS;
        assert!(reach * 2. <= WIDTH);
        assert!(reach + BORED.radii_above_edge * RADIUS <= HEIGHT);
    }
}
