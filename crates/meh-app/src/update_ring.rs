use crate::{
    look::look,
    motion,
    names::Named as _,
    ui::{self, Holes},
};
use gpui_kit::*;
use meh_client::devices::{Shows, Trials};
use std::{
    f32::consts::TAU,
    time::{Duration, Instant},
};

const SIZE: f32 = 16.;
const UNIT: f32 = SIZE / 24.;
const RADIUS: f32 = 10.;
const LINE: f32 = 2.;
const DASHES: f32 = 8.;
const DASH: f32 = 0.6;
const OPEN: f32 = 0.28;
const GROWS: f32 = 0.16;
const TURNS_IN: Duration = Duration::from_millis(1600);
const ARROW: [&[[f32; 2]]; 2] = [&[[-4., 0.], [0., -4.], [4., 0.]], &[[0., 4.], [0., -4.]]];
const TICK: [[f32; 2]; 3] = [[-4., 0.], [-1.5, 2.5], [4., -3.]];

#[derive(Clone, Copy, Debug, Default)]
pub struct Along {
    pub proven: f32,
    pub passed_at: Option<Instant>,
}

pub fn draw(shows: Shows, along: Along, id: impl Into<SharedString>, cx: &App) -> AnyElement {
    let look = look(cx);
    let id = id.into();
    let whole = |colour| Ring {
        colour,
        track: None,
        share: 1.,
        turned: 0.,
        size: 1.,
        inside: Inside::Arrow,
    };
    let going = |share, turns| {
        let ring = Ring {
            track: Some(look.raise_3),
            ..whole(look.quiet)
        };
        ring.follow(id.clone(), share, turns, cx)
    };
    match shows {
        Shows::Ready => whole(look.text).render(),
        Shows::Waiting => whole(look.faint).dashed(),
        Shows::Sending(percent) => going(f32::from(percent) / 100., false),
        Shows::Restarting => going(OPEN, true),
        Shows::Proving => going(OPEN + (1. - OPEN) * along.proven, true),
        Shows::Updated => whole(look.text).tick(id.clone(), along.passed_at, cx),
    }
}

pub fn still(
    ring: AnyElement,
    id: impl Into<ElementId>,
    words: impl Into<SharedString>,
    holes: &Holes,
) -> Stateful<Div> {
    let words = words.into();
    div()
        .id(id)
        .role(Role::Image)
        .named(words.clone())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(28.))
        .tooltip(ui::tip(words, holes))
        .child(ring)
}

#[derive(Clone, Copy)]
enum Inside {
    Arrow,
    Tick(f32),
}

#[derive(Clone, Copy)]
struct Ring {
    colour: Rgba,
    track: Option<Rgba>,
    share: f32,
    turned: f32,
    size: f32,
    inside: Inside,
}

impl Ring {
    fn render(self) -> AnyElement {
        self.canvas(false)
    }

    fn dashed(self) -> AnyElement {
        self.canvas(true)
    }

    fn canvas(self, is_dashed: bool) -> AnyElement {
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| self.paint(bounds.center(), is_dashed, window),
        )
        .flex_none()
        .size(px(SIZE))
        .into_any_element()
    }

    fn follow(self, id: SharedString, share: f32, turns: bool, cx: &App) -> AnyElement {
        let turning = Animation::new(motion::paced(TURNS_IN, cx)).repeat();
        let draw = move |place: Div, share: f32| {
            let ring = Self { share, ..self };
            if !turns {
                return place.child(ring.render());
            }
            let turned = move |place: Div, turned| place.child(Self { turned, ..ring }.render());
            place.child(div().with_animation("turning", turning, turned))
        };
        motion::follow(div().flex_none(), id, share, draw, cx)
    }

    fn tick(self, id: SharedString, passed_at: Option<Instant>, cx: &App) -> AnyElement {
        let all = Trials::SHOWN_FOR;
        let passed_at = passed_at.unwrap_or_else(Instant::now);
        let curve = motion::curve();
        let draw = move |place: Div, _: f32| {
            let gone = passed_at.elapsed();
            let drawn = share_of(gone, motion::SLOW);
            let leaves = share_of(all.saturating_sub(gone), motion::USUAL);
            let ring = Self {
                size: 1. + GROWS * (drawn * TAU / 2.).sin(),
                inside: Inside::Tick(curve(drawn)),
                ..self
            };
            place.opacity(leaves).child(ring.render())
        };
        if cx.reduce_motion() {
            let inside = Inside::Tick(1.);
            return Self { inside, ..self }.render();
        }
        let id = SharedString::from(format!("{id}-tick"));
        div()
            .flex_none()
            .with_animation(id, Animation::new(all), draw)
            .into_any_element()
    }

    fn paint(self, center: Point<Pixels>, is_dashed: bool, window: &mut Window) {
        let unit = UNIT * self.size;
        let at = |[x, y]: [f32; 2]| center + point(px(x * unit), px(y * unit));
        let line = |cap| {
            PathBuilder::stroke(px(LINE * unit)).with_style(PathStyle::Stroke(StrokeOptions {
                line_width: LINE * unit,
                line_cap: cap,
                line_join: LineJoin::Round,
                ..Default::default()
            }))
        };
        let mut keep = |path: PathBuilder, colour| {
            if let Ok(path) = path.build() {
                window.paint_path(path, colour);
            }
        };
        let arc = |mut path: PathBuilder, share: f32, turned: f32| {
            let on = |share: f32| {
                let (y, x) = ((share + turned - 0.25) * TAU).sin_cos();
                at([RADIUS * x, RADIUS * y])
            };
            let radius = px(RADIUS * unit);
            let radii = point(radius, radius);
            path.move_to(on(0.));
            for half in [share / 2., share] {
                path.arc_to(radii, px(0.), false, true, on(half));
            }
            path
        };
        if let Some(track) = self.track {
            keep(arc(line(LineCap::Butt), 1., 0.), track);
        }
        let share = self.share.clamp(0., 1.);
        if share > 0. {
            let mut path = line(LineCap::Butt);
            if is_dashed {
                let each = TAU * RADIUS * unit / DASHES;
                path = path.dash_array(&[px(each * DASH), px(each * (1. - DASH))]);
            }
            keep(arc(path, share, self.turned), self.colour);
        }
        let lines = match self.inside {
            Inside::Arrow => ARROW.map(<[_]>::to_vec).to_vec(),
            Inside::Tick(drawn) => vec![first_part(&TICK, drawn)],
        };
        for points in lines.into_iter().filter(|points| points.len() > 1) {
            let mut path = line(LineCap::Round);
            let points: Vec<_> = points.into_iter().map(at).collect();
            path.add_polygon(&points, false);
            keep(path, self.colour);
        }
    }
}

fn share_of(gone: Duration, length: Duration) -> f32 {
    (gone.as_secs_f32() / length.as_secs_f32()).min(1.)
}

fn first_part(line: &[[f32; 2]], share: f32) -> Vec<[f32; 2]> {
    let length = |[a, b]: [[f32; 2]; 2]| (b[0] - a[0]).hypot(b[1] - a[1]);
    let pieces = || line.array_windows().copied();
    let mut left = share * pieces().map(length).sum::<f32>();
    let mut part: Vec<_> = line.first().copied().into_iter().collect();
    for [a, b] in pieces() {
        let long = length([a, b]);
        if left <= 0. {
            break;
        }
        let along = (left / long).min(1.);
        part.push([a[0] + (b[0] - a[0]) * along, a[1] + (b[1] - a[1]) * along]);
        left -= long;
    }
    part
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn a_tick_is_drawn_from_its_start_to_its_end() {
        assert_eq!(first_part(&TICK, 0.), [TICK[0]]);
        let some = first_part(&TICK, 0.2);
        assert_eq!(some.len(), 2);
        assert!(some[1][0] < TICK[1][0], "it isn't at the corner yet");
        let most = first_part(&TICK, 0.6);
        assert_eq!((most.len(), most[1]), (3, TICK[1]));
        let end = first_part(&TICK, 1.)[2];
        assert!((end[0] - TICK[2][0]).abs() < 0.001);
    }
}
