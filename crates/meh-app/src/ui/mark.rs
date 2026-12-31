use super::{Spots, icon, unread_color};
use crate::{
    motion::{self, News},
    theme::{AppTheme, mix},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::sidebar::{
    RING_DIAMETER, RING_REST_OPACITY, RING_REST_SCALE, RING_SIZE, RING_STROKE,
};
use meh_proto::thread::State;
use std::{rc::Rc, time::Duration};

pub const MARK: Pixels = px(RING_SIZE);

#[derive(Clone)]
pub struct RingGroup {
    pub items: Rc<Vec<ElementId>>,
    pub spots: Spots,
    pub container: &'static str,
}

pub enum RingWave {
    Group(ElementId, RingGroup),
    Turn(usize, usize),
}

pub fn mark(state: State, is_working: bool, look: &AppTheme, cx: &App) -> AnyElement {
    mark_with_wave(state, is_working, None, look, cx)
}

pub fn mark_in_turn(
    state: State,
    is_working: bool,
    turn: Option<(usize, usize)>,
    look: &AppTheme,
    cx: &App,
) -> AnyElement {
    mark_with_wave(
        state,
        is_working,
        turn.map(|(index, count)| RingWave::Turn(index, count)),
        look,
        cx,
    )
}

pub fn mark_in_group(
    state: State,
    is_working: bool,
    wave: Option<(ElementId, RingGroup)>,
    look: &AppTheme,
    cx: &App,
) -> AnyElement {
    mark_with_wave(
        state,
        is_working,
        wave.map(|(id, group)| RingWave::Group(id, group)),
        look,
        cx,
    )
}

fn mark_with_wave(
    state: State,
    is_working: bool,
    wave: Option<RingWave>,
    look: &AppTheme,
    cx: &App,
) -> AnyElement {
    let dot = |colour| {
        icon("dot")
            .size(px(8.))
            .text_color(colour)
            .into_any_element()
    };
    match state {
        State::NeedsYou => dot(look.needs_you),
        State::Failed => dot(look.failed),
        State::Unread => dot(look.news),
        State::Working => ring_mark(is_working, false, wave, look.ring, cx),
        State::Later => ring_mark(false, true, None, look.ring, cx),
        State::Quiet => div().into_any_element(),
    }
}

struct RingSpec {
    diameter: f32,
    stroke: f32,
    box_size: f32,
}

fn ring_mark(
    is_working: bool,
    is_dashed: bool,
    wave: Option<RingWave>,
    colour: Rgba,
    cx: &App,
) -> AnyElement {
    ring_mark_sized(
        is_working,
        is_dashed,
        wave,
        colour,
        RingSpec {
            diameter: RING_DIAMETER,
            stroke: RING_STROKE,
            box_size: 12.,
        },
        cx,
    )
}

fn ring_mark_sized(
    is_working: bool,
    is_dashed: bool,
    wave: Option<RingWave>,
    colour: Rgba,
    spec: RingSpec,
    cx: &App,
) -> AnyElement {
    let RingSpec {
        diameter,
        stroke,
        box_size,
    } = spec;
    let is_still = is_dashed || !is_working || cx.reduce_motion();
    if is_still {
        return still_ring(is_dashed, colour, diameter, stroke, box_size);
    }
    let place = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
        let turn = match &wave {
            Some(RingWave::Group(id, group)) => {
                group.spots.visible_ring(id, &group.items, group.container)
            }
            Some(RingWave::Turn(index, count)) => Some((*index, *count)),
            None => Some((0, 1)),
        };
        let mut ring = match turn {
            Some((index, count)) if count > 0 => {
                let ring = circle_svg(diameter, stroke, box_size).text_color(colour);
                motion::take_turns(ring, index, count, cx)
            }
            _ => still_ring(false, colour, diameter, stroke, box_size),
        };
        ring.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
        ring
    };
    canvas(place, |_, mut ring, window, cx| ring.paint(window, cx))
        .flex_none()
        .size(px(box_size))
        .into_any_element()
}

fn still_ring(
    is_dashed: bool,
    colour: Rgba,
    diameter: f32,
    stroke: f32,
    box_size: f32,
) -> AnyElement {
    let (scale, opacity) = match is_dashed {
        true => (1., 0.7),
        false => (RING_REST_SCALE, RING_REST_OPACITY),
    };
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let radius = px((diameter / 2.) * scale);
            let center = bounds.center();
            let top = center - point(px(0.), radius);
            let bottom = center + point(px(0.), radius);
            let radii = point(radius, radius);
            let mut path =
                PathBuilder::stroke(px(stroke)).with_style(PathStyle::Stroke(StrokeOptions {
                    line_width: stroke,
                    line_cap: LineCap::Butt,
                    line_join: LineJoin::Round,
                    ..Default::default()
                }));
            if is_dashed {
                path = path.dash_array(&[px(1.7), px(1.8)]);
            }
            path.move_to(top);
            path.arc_to(radii, px(0.), false, true, bottom);
            path.arc_to(radii, px(0.), false, true, top);
            if let Ok(path) = path.build() {
                window.paint_path(path, colour.opacity(opacity));
            }
        },
    )
    .flex_none()
    .size(px(box_size))
    .into_any_element()
}

fn line_svg(shape: &str, stroke: f32, size: f32) -> Svg {
    let drawing = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {size} {size}" fill="none" stroke="black" stroke-width="{stroke}" stroke-linecap="round">{shape}</svg>"#
    );
    svg().data(drawing.as_bytes()).size(px(size)).flex_none()
}

fn circle_svg(diameter: f32, stroke: f32, size: f32) -> Svg {
    let (middle, radius) = (size / 2., diameter / 2.);
    let circle = format!(r#"<circle cx="{middle}" cy="{middle}" r="{radius}"/>"#);
    line_svg(&circle, stroke, size)
}

fn corner_spinner(is_live: bool, colour: Rgba, cx: &App) -> AnyElement {
    const SIZE: f32 = 9.;
    const RADIUS: f32 = 3.25;
    const STROKE: f32 = 1.5;
    const ARC: f32 = 1.85;
    const TURN: Duration = Duration::from_millis(1050);
    let track = circle_svg(RADIUS * 2., STROKE, SIZE);
    if !is_live || cx.reduce_motion() {
        return track.text_color(colour.opacity(0.65)).into_any_element();
    }
    let middle = SIZE / 2.;
    let (x, y) = (middle + RADIUS * ARC.sin(), middle - RADIUS * ARC.cos());
    let top = middle - RADIUS;
    let arc = format!(r#"<path d="M{middle} {top}A{RADIUS} {RADIUS} 0 0 1 {x} {y}"/>"#);
    let arc = line_svg(&arc, STROKE, SIZE).text_color(colour);
    div()
        .relative()
        .flex_none()
        .size(px(SIZE))
        .child(track.absolute().text_color(colour.opacity(0.24)))
        .child(motion::turn_in(arc.absolute(), motion::paced(TURN, cx)))
        .into_any_element()
}

pub struct CornerBadge<'a> {
    pub state: State,
    pub is_live: bool,
    pub id: SharedString,
    pub news: Option<&'a News>,
    pub ground: Rgba,
    pub hover: Option<(SharedString, Rgba)>,
}

fn corner_mark(
    state: State,
    is_live: bool,
    id: impl Into<SharedString>,
    news: Option<&News>,
    look: &AppTheme,
    cx: &App,
) -> Option<AnyElement> {
    let dot = |colour| {
        div()
            .size(px(7.))
            .rounded_full()
            .bg(colour)
            .into_any_element()
    };
    let mark = match state {
        State::NeedsYou => dot(look.needs_you),
        State::Failed => dot(look.failed),
        State::Unread => dot(look.news),
        State::Working => corner_spinner(is_live, look.text, cx),
        State::Later => ring_mark_sized(
            false,
            true,
            None,
            look.quiet,
            RingSpec {
                diameter: 6.5,
                stroke: 1.4,
                box_size: 9.,
            },
            cx,
        ),
        State::Quiet => return None,
    };
    Some(
        match news.and_then(|news| news.of(id, state, motion::SLOW, cx)) {
            Some(news) if state == State::NeedsYou => {
                motion::ripple(mark, look.needs_you, news, cx)
            }
            _ => mark,
        },
    )
}

fn solid_hover_ground(base: Rgba, hover: Rgba) -> Rgba {
    if hover.a < 1. {
        mix(base, Rgba { a: base.a, ..hover }, hover.a)
    } else {
        hover
    }
}

pub fn tile_with_corner_mark(
    tile: impl IntoElement,
    size: Pixels,
    badge: CornerBadge<'_>,
    look: &AppTheme,
    cx: &App,
) -> Div {
    let badge_el =
        corner_mark(badge.state, badge.is_live, badge.id, badge.news, look, cx).map(|mark| {
            let is_ring = matches!(badge.state, State::Working | State::Later);
            let (badge_size, offset) = if is_ring {
                (px(11.), px(-4.))
            } else {
                (px(10.), px(-3.5))
            };
            div()
                .absolute()
                .right(offset)
                .bottom(offset)
                .size(badge_size)
                .rounded_full()
                .bg(badge.ground)
                .when_some(badge.hover, |el, (group, hover_ground)| {
                    let solid = solid_hover_ground(badge.ground, hover_ground);
                    el.group_hover(group, move |style| style.bg(solid))
                })
                .flex()
                .items_center()
                .justify_center()
                .child(mark)
        });
    div()
        .relative()
        .flex_none()
        .size(size)
        .child(tile)
        .children(badge_el)
}

pub fn icon_with_dot(
    name: &'static str,
    size: Pixels,
    colour: Rgba,
    unread: Option<meh_proto::ui::PageUnread>,
    (ground, hover): (Rgba, Option<(SharedString, Rgba)>),
    look: &AppTheme,
) -> AnyElement {
    let glyph = icon(name).size(size).text_color(colour);
    let Some(unread) = unread else {
        return glyph.into_any_element();
    };
    div()
        .relative()
        .size(size)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(glyph)
        .child(
            div()
                .absolute()
                .top(px(-2.))
                .right(px(-2.))
                .size(px(9.))
                .rounded_full()
                .border(px(1.5))
                .border_color(ground)
                .when_some(hover, |dot, (group, hover)| {
                    dot.group_hover(group, move |style| style.border_color(hover))
                })
                .bg(unread_color(unread, look)),
        )
        .into_any_element()
}

pub fn live_mark(
    state: State,
    is_working: bool,
    id: impl Into<SharedString>,
    news: &News,
    look: &AppTheme,
    cx: &App,
) -> AnyElement {
    live_mark_in_group(state, is_working, id, None, news, look, cx)
}

pub fn live_mark_in_group(
    state: State,
    is_working: bool,
    id: impl Into<SharedString>,
    wave: Option<(ElementId, RingGroup)>,
    news: &News,
    look: &AppTheme,
    cx: &App,
) -> AnyElement {
    let mark = mark_in_group(state, is_working, wave, look, cx);
    match news.of(id, state, motion::SLOW, cx) {
        Some(news) if state == State::NeedsYou => motion::ripple(mark, look.needs_you, news, cx),
        _ => mark,
    }
}

pub fn spinner(look: &AppTheme) -> AnyElement {
    turning(icon("loader-circle").size(px(13.)), look.quiet)
}

pub fn turning(icon: Svg, colour: Rgba) -> AnyElement {
    motion::turn(icon.text_color(colour)).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn solid_hover_ground_composites_translucent_hover_opaquely() {
        let base = Rgba {
            r: 0.1,
            g: 0.2,
            b: 0.3,
            a: 1.0,
        };
        let translucent = Rgba {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 0.14,
        };
        let composited = solid_hover_ground(base, translucent);
        assert!((composited.a - 1.0).abs() < 1e-6);
        assert!((composited.r - (0.1 + 0.9 * 0.14)).abs() < 1e-6);
        assert!((composited.g - (0.2 + 0.8 * 0.14)).abs() < 1e-6);
        assert!((composited.b - (0.3 + 0.7 * 0.14)).abs() < 1e-6);

        let opaque = Rgba {
            r: 0.4,
            g: 0.5,
            b: 0.6,
            a: 1.0,
        };
        assert_eq!(solid_hover_ground(base, opaque), opaque);
    }
}
