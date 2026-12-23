use super::{
    Screen,
    things::{Contour, rounded},
};
use crate::{
    look::{Look, look, mix},
    motion,
};
use gpui_kit::*;
use meh_screens::view::Side;
use std::time::Instant;

pub const ROUND: Pixels = px(8.);
const DIMMED: f32 = 0.66;
const FADED: f32 = 0.25;
const RING: f32 = 13.;
const RIPPLE: f32 = 16.;
const POINTER: f32 = 22. / 24.;
const TIP: [f32; 2] = [2., 2.];
const ARROW: [[f32; 2]; 4] = [TIP, [9., 19.5], [11.7, 11.7], [19.5, 9.]];

pub struct Tones {
    pub light: Rgba,
    pub dark: Rgba,
}

pub fn tones(look: &Look) -> Tones {
    match look.dark {
        true => Tones {
            light: look.text,
            dark: look.deep,
        },
        false => Tones {
            light: look.ink,
            dark: look.text,
        },
    }
}

fn seen(colour: Rgba, by: f32) -> Rgba {
    Rgba {
        a: colour.a * by,
        ..colour
    }
}

fn fills(shapes: &[Contour], colour: Rgba, window: &mut Window) {
    let mut path = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions {
        fill_rule: FillRule::EvenOdd,
    }));
    for shape in shapes.iter().filter(|shape| shape.len() > 2) {
        path.add_polygon(shape, true);
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, colour);
    }
}

fn draws(shape: &Contour, width: f32, colour: Rgba, window: &mut Window) {
    if shape.len() < 2 {
        return;
    }
    let mut path = PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(StrokeOptions {
        line_width: width,
        line_join: LineJoin::Round,
        ..Default::default()
    }));
    path.add_polygon(shape, true);
    if let Ok(path) = path.build() {
        window.paint_path(path, colour);
    }
}

fn ring(at: Point<Pixels>, radius: f32, tones: &Tones, by: f32, window: &mut Window) {
    let around = |radius: f32, width: f32, colour: Rgba, window: &mut Window| {
        let side = px(radius * 2.);
        let bounds = Bounds::centered_at(at, size(side, side));
        let (clear, none) = (transparent_black(), BorderStyle::Solid);
        window.paint_quad(quad(bounds, px(radius), clear, px(width), colour, none));
    };
    around(radius + 1.5, 5., seen(tones.dark, 0.55 * by), window);
    around(radius, 2., seen(tones.light, by), window);
}

impl Screen {
    pub(super) fn takes_room(&mut self, room: Bounds<Pixels>, window: &Window) {
        let was = std::mem::replace(&mut self.sight.room, room);
        if was.size != room.size {
            self.settles_at_once();
            window.request_animation_frame();
        }
    }

    pub(super) fn paint(&self, window: &mut Window, cx: &App) {
        let (room, look) = (self.sight.room, look(cx));
        let ground = mix(
            look.ink,
            if look.dark { look.deep } else { look.rail },
            0.55,
        );
        window.paint_quad(fill(room, ground).corner_radii(ROUND));
        let Some((shown, view)) = self.shown.as_ref().zip(self.sight.view()) else {
            return;
        };
        let its = Bounds::new(
            room.origin + point(px(view.x), px(view.y)),
            shown.size.map(|side| side * view.zoom),
        );
        let seen_part = its.intersect(&room);
        let round = Corners::all(ROUND);
        let _ = window.paint_image(seen_part, its, round, shown.image.clone(), 0, false);
        let (now, pace, tones) = (Instant::now(), motion::pace(cx), tones(&look));
        if let Some(note) = &self.note {
            let mut shapes = vec![rounded(seen_part, ROUND.as_f32())];
            shapes.extend(note.holes(&self.sight));
            if shapes.len() > 1 {
                let dims = DIMMED * note.dims(now, pace);
                fills(&shapes, seen(tones.dark, dims), window);
            }
            let is_nested = note.things.len() > 1;
            for shape in note.things.iter().filter(|_| is_nested) {
                for shape in shape.contours(&self.sight) {
                    draws(&shape, 2., tones.light, window);
                }
            }
        }
        let chosen = self.note.iter().flat_map(|note| &note.things);
        let over = self.over.as_ref();
        if let Some(over) = over.filter(|over| !chosen.clone().any(|it| it == *over)) {
            for shape in over.contours(&self.sight) {
                draws(&shape, 5., seen(tones.dark, 0.5), window);
                draws(&shape, 2., tones.light, window);
            }
        }
        if !self.its.looks {
            self.paint_agent(now, pace, &tones, window);
        }
        if !self.is_observing {
            let (clear, solid) = (transparent_black(), BorderStyle::Solid);
            window.paint_quad(quad(room, ROUND, clear, px(2.), look.focus, solid));
        }
    }

    fn paint_agent(&self, now: Instant, pace: f32, tones: &Tones, window: &mut Window) {
        let Some((at, view)) = self.hand.shows(now, pace).zip(self.sight.view()) else {
            return;
        };
        let place = |at: Side| {
            let (x, y) = view.shows(at);
            self.sight.room.origin + point(px(x), px(y))
        };
        let is_yours = !self.is_observing || self.note.is_some();
        let by = if is_yours { FADED } else { 1. };
        if let Some((done, clicked)) = self.hand.ripple(now, pace).zip(self.hand.at()) {
            let radius = RIPPLE * (0.25 + done);
            ring(place(clicked), radius, tones, by * (1. - done), window);
        }
        let at = place(at);
        if self.its.touch {
            return ring(at, RING, tones, by, window);
        }
        let corner = |[x, y]: [f32; 2]| {
            let (x, y) = ((x - TIP[0]) * POINTER, (y - TIP[1]) * POINTER);
            at + point(px(x), px(y))
        };
        let arrow = ARROW.map(corner).to_vec();
        draws(&arrow, 5., seen(tones.dark, 0.3 * by), window);
        draws(&arrow, 3., seen(tones.light, by), window);
        fills(&[arrow], seen(tones.dark, by), window);
    }
}
