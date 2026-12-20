use super::{Canvas, FAR, Keeps};
use crate::{motion, shell::Shell};
use gpui_kit::*;
use meh_client::graph::{Is, Placed, goes_to};
use std::time::{Duration, Instant};

pub const LINE: f32 = 20.;
pub const STEP: f32 = 1.3;
const WHEEL: f32 = 300.;
const NEAREST: f32 = 1.5;
const FARTHEST: f32 = 0.2;
const EDGE: f32 = 16.;
const ABOVE: f32 = 44.;
const BELOW: f32 = 44.;
const JUST_FAR: f32 = FAR - 0.01;
const READABLE: f32 = 0.8;
const NUDGE: f32 = 80.;
const GLIDE: Duration = Duration::from_millis(260);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub x: f32,
    pub y: f32,
    pub zoom: f32,
}

impl Default for View {
    fn default() -> Self {
        let (x, y, zoom) = (EDGE, ABOVE, 1.);
        Self { x, y, zoom }
    }
}

pub struct Glide {
    from: View,
    to: View,
    began: Instant,
}

pub type Anchor = Option<(String, (f32, f32))>;

impl View {
    pub fn shows(&self, (x, y): (f32, f32)) -> (f32, f32) {
        (x * self.zoom + self.x, y * self.zoom + self.y)
    }

    pub fn sees(&self, room: Size<Pixels>) -> Placed {
        Placed {
            left: -self.x / self.zoom,
            top: -self.y / self.zoom,
            width: f32::from(room.width) / self.zoom,
            height: f32::from(room.height) / self.zoom,
        }
    }

    fn zoomed(self, by: f32, (x, y): (f32, f32)) -> Self {
        let zoom = (self.zoom * by).clamp(FARTHEST, NEAREST);
        let by = zoom / self.zoom;
        Self {
            x: x - (x - self.x) * by,
            y: y - (y - self.y) * by,
            zoom,
        }
    }

    fn with(all: Placed, room: Size<Pixels>, most: f32, least: f32) -> Self {
        let wide = f32::from(room.width) - 2. * EDGE;
        let tall = f32::from(room.height) - ABOVE - BELOW;
        let zoom = (wide / all.width.max(1.)).min(tall / all.height.max(1.));
        let zoom = zoom.clamp(least.min(most), most);
        let (left, top) = (all.left + all.width / 2., all.middle());
        Self {
            x: EDGE + wide / 2. - left * zoom,
            y: ABOVE + tall / 2. - top * zoom,
            zoom,
        }
    }

    fn between(self, to: Self, at: f32) -> Self {
        let between = |from: f32, to: f32| from + (to - from) * at;
        Self {
            x: between(self.x, to.x),
            y: between(self.y, to.y),
            zoom: between(self.zoom, to.zoom),
        }
    }
}

pub fn by_wheel(by: f32) -> f32 {
    (by / WHEEL).clamp(-0.5, 0.5).exp()
}

pub fn meet(a: &Placed, b: &Placed) -> bool {
    a.left <= b.right() && b.left <= a.right() && a.top <= b.bottom() && b.top <= a.bottom()
}

impl Canvas {
    pub fn anchor(&self, room: Size<Pixels>) -> Anchor {
        let middle = (f32::from(room.width) / 2., f32::from(room.height) / 2.);
        let far = |placed: &Placed| {
            let (x, y) = self.view.shows((placed.left, placed.middle()));
            (x - middle.0).hypot(y - middle.1)
        };
        let all = self.scene.nodes.iter().zip(&self.scene.placed);
        let picked = all
            .clone()
            .find(|(node, _)| Some(&node.id) == self.picked.as_ref());
        let nearest = all.min_by(|(_, a), (_, b)| far(a).total_cmp(&far(b)));
        let (node, placed) = picked.or(nearest)?;
        let at = self.view.shows((placed.left, placed.middle()));
        Some((node.id.clone(), at))
    }

    pub fn stays_with(&mut self, anchor: Anchor) {
        let Some((id, (x, y))) = anchor else {
            return;
        };
        let all = self.scene.nodes.iter().zip(&self.scene.placed);
        let Some((_, placed)) = all.into_iter().find(|(node, _)| node.id == id) else {
            return;
        };
        let now = self.view.shows((placed.left, placed.middle()));
        let (x, y) = (x - now.0, y - now.1);
        self.view.x += x;
        self.view.y += y;
        if let Some(glide) = &mut self.glide {
            for view in [&mut glide.from, &mut glide.to] {
                view.x += x;
                view.y += y;
            }
        }
    }

    fn moves_to(&mut self, to: View) {
        let is_first = self.view == View::default() && self.glide.is_none();
        if is_first {
            self.view = to;
            return;
        }
        self.glide = Some(Glide {
            from: self.view,
            to,
            began: Instant::now(),
        });
    }

    fn goes_to_what_runs(&mut self, room: Size<Pixels>) {
        let ways = goes_to(&self.scene.nodes);
        let views = ways.iter().filter(|those| !those.is_empty()).map(|those| {
            let all = Placed::around(those.iter().map(|at| self.scene.placed[*at]));
            let all = all.expect("there's one at least");
            (those, View::with(all, room, 1., FARTHEST), all)
        });
        let views: Vec<_> = views.collect();
        let fits = views.iter().find(|(_, view, _)| view.zoom >= READABLE);
        let Some((those, _, all)) = fits.or(views.last()) else {
            return;
        };
        let mut to = View::with(*all, room, 1., READABLE);
        let first = those.iter().find(|at| {
            let node = &self.scene.nodes[**at];
            node.is == Is::Asks || node.hides == Is::Asks
        });
        let last = first.or(those.last()).map(|at| self.scene.placed[*at]);
        if let Some(last) = last {
            let wide = f32::from(room.width);
            let right = to.shows((last.right(), 0.)).0;
            let over = right - (wide - EDGE);
            to.x -= over.max(0.);
        }
        self.moves_to(to);
    }

    fn sees_it_all(&mut self, room: Size<Pixels>) {
        let near = View::with(self.scene.near, room, 1., FARTHEST);
        let all = Placed::around(self.scene.placed.iter().copied());
        match all.filter(|_| self.scene.is_far && near.zoom < FAR) {
            Some(far) => self.moves_to(View::with(far, room, JUST_FAR, FARTHEST)),
            None => self.moves_to(near),
        }
    }

    pub fn keeps(&mut self, room: Size<Pixels>, anchor: Anchor) {
        match self.keeps {
            Keeps::WhatRuns => self.goes_to_what_runs(room),
            Keeps::All => self.sees_it_all(room),
            Keeps::Still => self.stays_with(anchor),
        }
    }

    pub fn brings_near(&mut self, id: &str, room: Size<Pixels>, taken: f32) {
        let all = self.scene.nodes.iter().zip(&self.scene.placed);
        let Some((_, placed)) = all.into_iter().find(|(node, _)| node.id == id) else {
            return;
        };
        let (left, top) = self.view.shows((placed.left, placed.top));
        let (right, bottom) = self.view.shows((placed.right(), placed.bottom()));
        let wide = f32::from(room.width) - taken - EDGE;
        let tall = f32::from(room.height) - EDGE;
        let inside = |from: f32, to: f32, most: f32, least: f32| match () {
            () if from < least || to - from > most - least => least - from,
            () if to > most => most - to,
            () => 0.,
        };
        let to = View {
            x: self.view.x + inside(left, right, wide, EDGE),
            y: self.view.y + inside(top, bottom, tall, ABOVE),
            zoom: self.view.zoom,
        };
        if to != self.view {
            self.moves_to(to);
        }
    }
}

impl Shell {
    pub(super) fn glides(&mut self, key: &str, window: &Window, cx: &App) {
        let length = motion::paced(GLIDE, cx);
        let Some(canvas) = self.canvas_mut(key) else {
            return;
        };
        let Some(glide) = &canvas.glide else {
            return;
        };
        let at = match length.is_zero() {
            true => 1.,
            false => glide.began.elapsed().as_secs_f32() / length.as_secs_f32(),
        };
        canvas.view = glide.from.between(glide.to, motion::curve()(at.min(1.)));
        match at >= 1. {
            true => canvas.glide = None,
            false => window.request_animation_frame(),
        }
    }

    pub(super) fn zooms(
        &mut self,
        key: &str,
        by: f32,
        at: Option<Point<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        let Some(canvas) = self.canvas_mut(key) else {
            return;
        };
        let Some(bounds) = canvas.bounds.get() else {
            return;
        };
        let at = at.unwrap_or_else(|| bounds.center()) - bounds.origin;
        canvas.view = canvas.view.zoomed(by, (f32::from(at.x), f32::from(at.y)));
        (canvas.glide, canvas.keeps) = (None, Keeps::Still);
        cx.notify();
    }

    pub(super) fn pans(&mut self, key: &str, to: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(canvas) = self.canvas_mut(key) else {
            return;
        };
        let Some((from, view)) = canvas.grabbed else {
            return;
        };
        let by = to - from;
        canvas.view.x = view.x + f32::from(by.x);
        canvas.view.y = view.y + f32::from(by.y);
        (canvas.glide, canvas.keeps) = (None, Keeps::Still);
        cx.notify();
    }

    pub(super) fn goes_to_what_runs(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(canvas) = self.canvas_mut(key) {
            canvas.keeps = Keeps::WhatRuns;
            canvas.at_ms = None;
            if let Some(bounds) = canvas.bounds.get() {
                canvas.goes_to_what_runs(bounds.size);
            }
            cx.notify();
        }
    }

    pub(super) fn sees_it_all(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(canvas) = self.canvas_mut(key) {
            canvas.keeps = Keeps::All;
            if let Some(bounds) = canvas.bounds.get() {
                canvas.sees_it_all(bounds.size);
            }
            cx.notify();
        }
    }

    pub(super) fn takes_key(
        &mut self,
        key: &str,
        pressed: &Keystroke,
        cx: &mut Context<Self>,
    ) -> bool {
        let modifiers = pressed.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform {
            return false;
        }
        let nudge = |shell: &mut Self, x: f32, y: f32, cx: &mut Context<Self>| {
            if let Some(canvas) = shell.canvas_mut(key) {
                canvas.view.x += x;
                canvas.view.y += y;
                (canvas.glide, canvas.keeps) = (None, Keeps::Still);
                cx.notify();
            }
        };
        match pressed.key.as_str() {
            "j" => self.goes_to_what_runs(key, cx),
            "0" => self.sees_it_all(key, cx),
            "+" | "=" => self.zooms(key, STEP, None, cx),
            "-" => self.zooms(key, 1. / STEP, None, cx),
            "left" => nudge(self, NUDGE, 0., cx),
            "right" => nudge(self, -NUDGE, 0., cx),
            "up" => nudge(self, 0., NUDGE, cx),
            "down" => nudge(self, 0., -NUDGE, cx),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{FARTHEST, NEAREST, View, by_wheel};
    use gpui_kit::{Pixels, Size, px, size};
    use meh_client::graph::Placed;

    const ROOM: Size<Pixels> = size(px(600.), px(400.));

    #[test]
    fn whats_under_the_pointer_stays_there_as_it_zooms() {
        let view = View {
            x: 40.,
            y: -20.,
            zoom: 0.8,
        };
        let under = |view: &View| ((200. - view.x) / view.zoom, (100. - view.y) / view.zoom);
        let near = view.zoomed(by_wheel(60.), (200., 100.));
        assert!(near.zoom > view.zoom);
        let (before, after) = (under(&view), under(&near));
        assert!((before.0 - after.0).abs() < 0.01 && (before.1 - after.1).abs() < 0.01);
        assert!((view.zoomed(100., (0., 0.)).zoom - NEAREST).abs() < f32::EPSILON);
        assert!(by_wheel(-60.) < 1. && by_wheel(10_000.) < 2.);
    }

    #[test]
    fn everything_fits_and_a_small_graph_isnt_blown_up() {
        let all = Placed {
            left: 0.,
            top: -500.,
            width: 2000.,
            height: 1000.,
        };
        let view = View::with(all, ROOM, 1., FARTHEST);
        let seen = view.sees(ROOM);
        assert!(seen.left <= all.left && seen.right() >= all.right());
        assert!(seen.top <= all.top && seen.bottom() >= all.bottom());
        let small = Placed {
            width: 100.,
            height: 50.,
            ..all
        };
        assert!((View::with(small, ROOM, 1., FARTHEST).zoom - 1.).abs() < f32::EPSILON);
    }
}
