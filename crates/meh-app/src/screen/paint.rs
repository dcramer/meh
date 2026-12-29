use super::{Screen, viewport::sides};
use crate::{
    motion,
    theme::{AppTheme, look, mix},
};
use gpui_kit::*;
use meh_link::api::Area;
use meh_screens::{
    annotation::{Contour, DIMMED, rounded},
    cursor::{FADED, RING, arrow, ripples},
    mode::Mode,
    view::Side,
};
use std::time::Instant;

pub const ROUND: Pixels = px(8.);

pub struct Tones {
    pub light: Rgba,
    pub dark: Rgba,
}

pub fn tones(look: &AppTheme) -> Tones {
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

type Outline = Vec<Point<Pixels>>;

fn fills(shapes: &[Outline], colour: Rgba, window: &mut Window) {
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

fn draws(shape: &Outline, width: f32, colour: Rgba, window: &mut Window) {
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
        self.sight.from = room.origin;
        let was = std::mem::replace(&mut self.sight.room, sides(room.size));
        if was != self.sight.room {
            self.settles_at_once();
            window.request_animation_frame();
        }
    }

    pub(super) fn paint(&self, window: &mut Window, cx: &App) {
        let (room, look) = (self.sight.space(), look(cx));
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
        let placed = |all: Vec<Contour>| {
            let place = |its: Contour| its.into_iter().map(|at| self.sight.place(at)).collect();
            all.into_iter().map(place).collect::<Vec<Outline>>()
        };
        if let Some(note) = &self.note {
            let (x, y) = self.sight.within(seen_part.origin);
            let (width, height) = sides(seen_part.size);
            let edge = Area {
                x,
                y,
                width,
                height,
            };
            let mut shapes = vec![rounded(edge, ROUND.as_f32())];
            shapes.extend(note.holes(view));
            let shapes = placed(shapes);
            if shapes.len() > 1 {
                let dims = DIMMED * note.dims(now, pace);
                fills(&shapes, seen(tones.dark, dims), window);
            }
            for shape in placed(note.lines(view)) {
                draws(&shape, 2., tones.light, window);
            }
        }
        let chosen = self.note.iter().flat_map(|note| &note.things);
        let over = self.over.as_ref();
        if let Some(over) = over.filter(|over| !chosen.clone().any(|it| it == *over)) {
            for shape in placed(over.contours(view)) {
                draws(&shape, 5., seen(tones.dark, 0.5), window);
                draws(&shape, 2., tones.light, window);
            }
        }
        if !self.its.looks {
            self.paint_agent(now, pace, &tones, window);
        }
        if self.mode == Mode::Interact {
            let (clear, solid) = (transparent_black(), BorderStyle::Solid);
            window.paint_quad(quad(room, ROUND, clear, px(2.), look.focus, solid));
        }
    }

    fn paint_agent(&self, now: Instant, pace: f32, tones: &Tones, window: &mut Window) {
        let Some((at, view)) = self.hand.shows(now, pace).zip(self.sight.view()) else {
            return;
        };
        let place = |at: Side| self.sight.place(view.shows(at));
        let is_yours = self.mode == Mode::Interact || self.note.is_some();
        let by = if is_yours { FADED } else { 1. };
        if let Some((done, clicked)) = self.hand.ripple(now, pace).zip(self.hand.at()) {
            ring(
                place(clicked),
                ripples(done),
                tones,
                by * (1. - done),
                window,
            );
        }
        if self.its.touch {
            return ring(place(at), RING, tones, by, window);
        }
        let corners = arrow(view.shows(at)).into_iter();
        let arrow = corners.map(|at| self.sight.place(at)).collect();
        draws(&arrow, 5., seen(tones.dark, 0.3 * by), window);
        draws(&arrow, 3., seen(tones.light, by), window);
        fills(&[arrow], seen(tones.dark, by), window);
    }
}
