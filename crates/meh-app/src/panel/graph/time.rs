use super::Keeps;
use crate::{look::look, shell::Shell};
use gpui_kit::*;
use meh_client::{graph::Moments, words};
use std::{cell::Cell, rc::Rc};

const TALL: f32 = 34.;
const LANE: f32 = 3.6;
const BAR: f32 = 3.;
const THINNEST: f32 = 2.;
const HANDLE: f32 = 10.;
const LABEL: f32 = 46.;

#[derive(Clone)]
struct Scrubbing(SharedString);

struct Nothing;

impl Render for Nothing {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl Shell {
    pub(super) fn render_time(
        &self,
        key: &SharedString,
        moments: Moments,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if moments.bars.is_empty() {
            return None;
        }
        let look = look(cx);
        let moments = Rc::new(moments);
        let at_ms = self.canvas(key).at_ms;
        let part = at_ms.map_or(1., |at| moments.part(at));
        let bounds: Rc<Cell<Bounds<Pixels>>> = Rc::default();
        let bars = {
            let (moments, bounds) = (moments.clone(), bounds.clone());
            canvas(
                move |now, _, _| bounds.set(now),
                move |bounds, (), window, _| {
                    let wide = f32::from(bounds.size.width) - HANDLE;
                    for bar in &moments.bars {
                        let left = HANDLE / 2. + bar.from * wide;
                        let long = ((bar.to - bar.from) * wide).max(THINNEST);
                        let top = 3. + bar.lane as f32 * LANE;
                        let at = bounds.origin + point(px(left), px(top));
                        let line = Bounds::new(at, size(px(long), px(BAR)));
                        let colour = match (bar.asks, bar.is_going) {
                            (true, _) => look.needs_you,
                            (_, true) => look.quiet,
                            _ => look.branch,
                        };
                        window.paint_quad(fill(line, colour).corner_radii(px(1.5)));
                    }
                    let x = HANDLE / 2. + part * wide;
                    let line = Bounds::new(
                        bounds.origin + point(px(x - 1.), px(0.)),
                        size(px(2.), bounds.size.height),
                    );
                    window.paint_quad(fill(line, look.text).corner_radii(px(1.)));
                    let middle = f32::from(bounds.size.height) / 2.;
                    let knob = bounds.origin + point(px(x - HANDLE / 2.), px(middle - HANDLE / 2.));
                    let knob = Bounds::new(knob, size(px(HANDLE), px(HANDLE)));
                    window.paint_quad(fill(knob, look.text).corner_radii(px(HANDLE / 2.)));
                },
            )
            .absolute()
            .inset_0()
        };
        let at = {
            let moments = moments.clone();
            move |position: Point<Pixels>| {
                let bounds = bounds.get();
                let wide = f32::from(bounds.size.width) - HANDLE;
                let left = f32::from(position.x - bounds.left()) - HANDLE / 2.;
                moments.at(left / wide.max(1.))
            }
        };
        let (pressed, dragged) = (at.clone(), at);
        let (press, drag) = (key.clone(), key.clone());
        let label = at_ms.map(|at_ms| {
            let label = div()
                .absolute()
                .top(px((TALL - 18.) / 2.))
                .w(px(LABEL))
                .text_size(px(12.))
                .line_height(px(18.))
                .text_center()
                .rounded(px(5.))
                .bg(look.raise_2)
                .text_color(look.quiet)
                .child(words::clock(at_ms));
            match part > 0.5 {
                true => label.right(relative(1. - part)).mr(px(HANDLE)),
                false => label.left(relative(part)).ml(px(HANDLE + 4.)),
            }
        });
        let strip = div()
            .id(SharedString::from(format!("time-{key}")))
            .relative()
            .flex_none()
            .w_full()
            .h(px(TALL))
            .mt(px(8.))
            .cursor(CursorStyle::ResizeLeftRight)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |shell, event: &MouseDownEvent, _, cx| {
                    shell.shows_when(&press, pressed(event.position), cx);
                }),
            )
            .on_drag(Scrubbing(key.clone()), |_, _, _, cx| cx.new(|_| Nothing))
            .on_drag_move(
                cx.listener(move |shell, event: &DragMoveEvent<Scrubbing>, _, cx| {
                    if event.drag(cx).0 == drag {
                        shell.shows_when(&drag, dragged(event.event.position), cx);
                    }
                }),
            )
            .child(bars)
            .children(label);
        Some(strip.into_any_element())
    }

    fn shows_when(&mut self, key: &str, at_ms: Option<u64>, cx: &mut Context<Self>) {
        if let Some(canvas) = self.canvas_mut(key)
            && canvas.at_ms != at_ms
        {
            canvas.at_ms = at_ms;
            canvas.keeps = Keeps::WhatRuns;
            cx.notify();
        }
    }
}
