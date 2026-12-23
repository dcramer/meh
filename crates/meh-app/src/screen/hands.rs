use super::{
    Asked, Holds, Screen,
    keys::{self, held},
    sight::STEPS_FOR,
};
use crate::motion;
use gpui_kit::*;
use meh_link::api::{Input, MouseIs};
use meh_screens::view::{Keeps, Side, by_wheel};
use std::time::{Duration, Instant};

const LINE: Pixels = px(20.);
const DRAGS_FROM: f32 = 4.;
const NUDGE: f32 = 60.;
const STEP: f32 = 1.25;
const WHEEL_FOR_A_PINCH: f32 = 667.;
const ZOOMS_FOR: Duration = Duration::from_millis(120);
const RESTS: Duration = Duration::from_millis(40);
const LOOKS_AGAIN: Duration = Duration::from_millis(300);
const LOOKS_NO_MORE: Duration = Duration::from_secs(3);
const TREMBLES: f32 = 12.;

struct Press {
    which: Option<MouseButton>,
    clicks: usize,
    held: Modifiers,
}

impl Screen {
    pub fn observes(&mut self, observes: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_observing == observes || (self.its.looks && !observes) {
            return;
        }
        self.closes_note(window, cx);
        self.is_over_nothing(cx);
        self.is_observing = observes;
        self.sight.stops();
        if !observes {
            self.focus.focus(window, cx);
        }
        self.settles(STEPS_FOR, cx);
        cx.notify();
    }

    fn shows_size(&self) -> Option<(u32, u32)> {
        let size = self.shown.as_ref()?.size;
        Some((size.width.as_f32() as u32, size.height.as_f32() as u32))
    }

    fn mouse(
        &mut self,
        is: MouseIs,
        (x, y): Side,
        press: Press,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = Input::Mouse {
            is,
            x,
            y,
            button: press.which.and_then(keys::button),
            clicks: press.clicks,
            held: held(press.held),
            on: self.shows_size(),
        };
        self.does(input, window, cx);
    }

    pub(super) fn is_pressed(
        &mut self,
        which: MouseButton,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.its.looks {
            cx.stop_propagation();
        } else {
            self.focus.focus(window, cx);
        }
        let Some(at) = self.sight.finds(event.position) else {
            if self.is_observing && self.sight.view().is_some() {
                self.closes_note(window, cx);
            }
            return;
        };
        if self.holds.is_some() {
            return;
        }
        self.touched = event.position;
        if self.is_observing {
            self.goes_live(window, cx);
        }
        self.holds = Some(match self.is_observing {
            true => Holds::View {
                which,
                from: event.position,
                last: event.position,
                is_moving: false,
                asked: Asked {
                    at,
                    clicks: event.click_count,
                    adds: event.modifiers.shift,
                },
            },
            false => Holds::Button(which),
        });
        if !self.is_observing {
            let press = Press {
                which: Some(which),
                clicks: event.click_count,
                held: event.modifiers,
            };
            self.mouse(MouseIs::Down, at, press, window, cx);
        }
        cx.notify();
    }

    pub(super) fn is_moved(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.holds.is_some() {
            return;
        }
        if self.is_observing {
            let went = event.position - self.touched;
            let trembles = went.x.as_f32().hypot(went.y.as_f32()) < TREMBLES;
            if self.is_still() && trembles {
                return;
            }
            self.goes_live(window, cx);
            self.rests_at = Some(event.position);
            self.moved = Instant::now();
            return self.hovers(window, cx);
        }
        if let Some(at) = self.sight.finds(event.position) {
            let press = Press {
                which: None,
                clicks: 0,
                held: event.modifiers,
            };
            self.mouse(MouseIs::Moved, at, press, window, cx);
        }
    }

    pub(super) fn drags(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let to = event.position;
        let holding = |which, clicks| Press {
            which: Some(which),
            clicks,
            held: event.modifiers,
        };
        let Some(holds) = &mut self.holds else {
            return;
        };
        let (which, begins, by, asked) = match holds {
            Holds::Map => return self.goes_on_the_map(to, false, cx),
            Holds::Button(which) => {
                let which = *which;
                if let Some(at) = self.sight.nearest(to) {
                    self.mouse(MouseIs::Moved, at, holding(which, 0), window, cx);
                }
                return;
            }
            Holds::View {
                which,
                from,
                last,
                is_moving,
                asked,
            } => {
                let went = to - *from;
                let is_far = went.x.as_f32().hypot(went.y.as_f32()) > DRAGS_FROM;
                if !*is_moving && !is_far {
                    return;
                }
                let begins = !std::mem::replace(is_moving, true);
                let by = to - std::mem::replace(last, to);
                (*which, begins, by, *asked)
            }
        };
        self.is_over_nothing(cx);
        if !self.its.looks {
            self.moves_by((by.x.as_f32(), by.y.as_f32()), cx);
            return;
        }
        if self.note.is_some() {
            return;
        }
        if begins {
            self.stays(cx);
            self.mouse(MouseIs::Down, asked.at, holding(which, 1), window, cx);
        }
        if let Some(at) = self.sight.nearest(to) {
            self.mouse(MouseIs::Moved, at, holding(which, 0), window, cx);
        }
    }

    pub(super) fn lets_go(
        &mut self,
        which: MouseButton,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_its = |holds: &mut Holds| match holds {
            Holds::Map => which == MouseButton::Left,
            Holds::Button(its) | Holds::View { which: its, .. } => *its == which,
        };
        let Some(holds) = self.holds.take_if(is_its) else {
            return;
        };
        cx.notify();
        let is_dragged = match holds {
            Holds::Map => return,
            Holds::Button(_) => true,
            Holds::View {
                is_moving, asked, ..
            } => {
                if !is_moving && which == MouseButton::Left {
                    self.asks_about(asked, window, cx);
                }
                is_moving && self.its.looks
            }
        };
        if let Some(at) = self.sight.nearest(event.position).filter(|_| is_dragged) {
            let press = Press {
                which: Some(which),
                clicks: event.click_count,
                held: event.modifiers,
            };
            self.mouse(MouseIs::Up, at, press, window, cx);
        }
    }

    fn asks_about(&mut self, asked: Asked, window: &mut Window, cx: &mut Context<Self>) {
        if !self.its.points && !self.its.looks {
            return;
        }
        let comes_closer = self.its.looks && asked.clicks > 1;
        if comes_closer {
            self.closes_note(window, cx);
        }
        self.asked = (!comes_closer).then_some(asked);
        let (x, y) = asked.at;
        let clicks = if comes_closer { asked.clicks } else { 1 };
        self.viewer.asks_about(x, y, clicks);
        self.send(window, cx);
    }

    pub(super) fn hovers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.rests_at.and_then(|at| self.sight.finds(at));
        let Some((x, y)) = at.filter(|_| self.is_observing) else {
            return self.is_over_nothing(cx);
        };
        self.viewer.is_over(x, y);
        self.looked = Instant::now();
        if self.takes_a_breath.is_none() {
            self.send(window, cx);
        }
    }

    pub(super) fn looks_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_due = self.looked.elapsed() >= LOOKS_AGAIN && self.moved.elapsed() < LOOKS_NO_MORE;
        if is_due && self.rests_at.is_some() && self.holds.is_none() && self.note.is_none() {
            self.hovers(window, cx);
        }
    }

    pub(super) fn breathes(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.takes_a_breath = Some(cx.spawn_in(window, async move |screen, cx| {
            cx.background_executor().timer(RESTS).await;
            let _ = screen.update_in(cx, |screen, window, cx| {
                screen.takes_a_breath = None;
                screen.send(window, cx);
            });
        }));
    }

    pub(super) fn is_over_nothing(&mut self, cx: &mut Context<Self>) {
        self.rests_at = None;
        self.viewer.is_over_nothing();
        if self.over.take().is_some() {
            cx.notify();
        }
    }

    fn stays(&mut self, cx: &mut Context<Self>) {
        if self.sight.keeps != Keeps::Still {
            self.sight.keeps = Keeps::Still;
            cx.notify();
        }
    }

    fn moves_by(&mut self, by: Side, cx: &mut Context<Self>) -> Side {
        let Some((fits, view)) = self.sight.fits().zip(self.sight.view()) else {
            return by;
        };
        let (to, left) = fits.moved(view, by);
        if to != view {
            self.stays(cx);
            self.sight.jumps(to);
            cx.notify();
        }
        left
    }

    fn zooms(&mut self, by: f32, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let Some((fits, view)) = self.sight.fits().zip(self.sight.aim()) else {
            return;
        };
        let middle = (fits.room.0 / 2., fits.room.1 / 2.);
        let at = at.map_or(middle, |at| self.sight.within(at));
        let to = fits.zoomed(view, by, at);
        if to != view {
            self.is_over_nothing(cx);
            self.stays(cx);
            self.sight.glides(to, motion::paced(ZOOMS_FOR, cx));
            cx.notify();
        }
    }

    pub(super) fn goes_on_the_map(
        &mut self,
        at: Point<Pixels>,
        glides: bool,
        cx: &mut Context<Self>,
    ) {
        let (map, fits, aim) = (self.map, self.sight.fits(), self.sight.aim());
        let Some((fits, view)) = fits.zip(aim).filter(|_| !map.is_empty()) else {
            return;
        };
        let at = at - map.origin;
        let place = (
            at.x / map.size.width * fits.its.0,
            at.y / map.size.height * fits.its.1,
        );
        self.stays(cx);
        let to = fits.on(place, view.zoom.max(fits.near()));
        match glides {
            true => self.sight.glides(to, motion::paced(STEPS_FOR, cx)),
            false => self.sight.jumps(to),
        }
        cx.notify();
    }

    pub(super) fn scrolled(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        let by = event.delta.pixel_delta(LINE);
        let by = (by.x.as_f32(), by.y.as_f32());
        if self.its.looks {
            return self.turns_the_wheel(event.position, by, event.modifiers, window, cx);
        }
        if self.is_observing {
            return self.zooms(by_wheel(by.1), Some(event.position), cx);
        }
        let left = match event.modifiers.control {
            true => by,
            false => self.moves_by(by, cx),
        };
        if left != (0., 0.) {
            self.turns_the_wheel(event.position, left, event.modifiers, window, cx);
        }
    }

    fn turns_the_wheel(
        &mut self,
        at: Point<Pixels>,
        (dx, dy): Side,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((x, y)) = self.sight.finds(at).filter(|_| self.note.is_none()) else {
            return;
        };
        let input = Input::Wheel {
            x,
            y,
            dx: -dx,
            dy: -dy,
            held: held(modifiers),
            on: self.shows_size(),
        };
        self.does(input, window, cx);
    }

    pub(super) fn pinched(
        &mut self,
        event: &PinchEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        let by = (1. + event.delta).max(0.1);
        if self.its.looks {
            let wheel = (0., by.ln() * WHEEL_FOR_A_PINCH);
            return self.turns_the_wheel(event.position, wheel, event.modifiers, window, cx);
        }
        self.zooms(by, Some(event.position), cx);
    }

    pub(super) fn escapes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_moved = self.is_observing && self.sight.keeps != Keeps::All && !self.its.looks;
        if self.note.is_some() {
            self.closes_note(window, cx);
        } else if is_moved {
            self.keeps(Keeps::All, window, cx);
        } else {
            cx.propagate();
        }
    }

    pub(super) fn key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.focus.is_focused(window) {
            return;
        }
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if self.is_observing {
            let is_plain = !modifiers.control && !modifiers.alt && !modifiers.platform;
            if is_plain && !self.its.looks && self.takes_key(&keystroke.key, window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        cx.stop_propagation();
        let is_plain = modifiers.secondary(cx) && modifiers.number_of_modifiers() == 1;
        let input = match keystroke.key.as_str() {
            "c" if is_plain => Input::Copy { cut: false },
            "x" if is_plain => Input::Copy { cut: true },
            "v" if modifiers.secondary(cx) => {
                let its = cx.read_from_clipboard().and_then(|item| item.text());
                let Some(text) = its else { return };
                Input::Text { text }
            }
            _ => keys::pressed(keystroke),
        };
        self.does(input, window, cx);
    }

    fn takes_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match key {
            "0" => self.keeps(Keeps::All, window, cx),
            "+" | "=" => self.zooms(STEP, None, cx),
            "-" => self.zooms(1. / STEP, None, cx),
            "left" => drop(self.moves_by((NUDGE, 0.), cx)),
            "right" => drop(self.moves_by((-NUDGE, 0.), cx)),
            "up" => drop(self.moves_by((0., NUDGE), cx)),
            "down" => drop(self.moves_by((0., -NUDGE), cx)),
            _ => return false,
        }
        true
    }
}
