mod cards;
mod details;
mod moves;
mod time;
mod tools;

use crate::{
    Dismiss,
    look::{Look, look, mix},
    shell::{At, Shell},
    ui::Ring as _,
};
use cards::Card;
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::graph::{
    Arranged, Leads, Line, Node, Placed, Seen, Trails, arrange, moments, nodes, wants,
};
use meh_link::api::threads::ReadTrail;
use meh_proto::{id::ThreadId, ui::GraphBox};
use moves::{Glide, View};
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet, HashMap},
    rc::Rc,
    time::Duration,
};

const DOTS: f32 = 22.;
const DOTS_AT_LEAST: f32 = 14.;
const DOT: f32 = 1.4;
const GROUP: f32 = 0.025;
const ROUND: f32 = 16.;
const THICK: f32 = 1.6;
const THINNEST: f32 = 0.6;
const DASH: f32 = 5.;
const SHORTEST: f32 = 2.;
const NESTED: f32 = 460.;
const AT_ONCE: usize = 16;
const AT_MOST_EACH: Duration = Duration::from_secs(1);
const CANVASES: usize = 8;

#[derive(Default)]
pub struct Graphs {
    trails: Trails,
    asked: BTreeMap<ThreadId, (u64, bool)>,
    asking: BTreeSet<ThreadId>,
    canvases: BTreeMap<String, Canvas>,
}

struct Panning;

impl Render for Panning {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[derive(Default)]
struct Scene {
    nodes: Vec<Node>,
    cards: Vec<Card>,
    placed: Vec<Placed>,
    groups: Vec<Placed>,
    lines: Vec<Line>,
}

#[derive(Clone, Copy, PartialEq)]
enum Keeps {
    WhatRuns,
    All,
    Still,
}

struct Canvas {
    view: View,
    glide: Option<Glide>,
    keeps: Keeps,
    grabbed: Option<(Point<Pixels>, View)>,
    picked: Option<String>,
    only_what_runs: bool,
    at_ms: Option<u64>,
    scene: Rc<Scene>,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    reply: Option<Entity<InputState>>,
    sent: Option<(ThreadId, String)>,
    focus: FocusHandle,
}

impl Canvas {
    fn new(cx: &App) -> Self {
        Self {
            view: View::default(),
            glide: None,
            keeps: Keeps::WhatRuns,
            grabbed: None,
            picked: None,
            only_what_runs: false,
            at_ms: None,
            scene: Rc::default(),
            bounds: Rc::default(),
            reply: None,
            sent: None,
            focus: cx.focus_handle(),
        }
    }

    fn picked(&self) -> Option<&Node> {
        let picked = self.picked.as_ref()?;
        self.scene.nodes.iter().find(|node| node.id == *picked)
    }
}

impl Shell {
    pub(super) fn render_graph(
        &mut self,
        boxes: &[GraphBox],
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_nested = key.contains('.') || matches!(self.at, At::ExtensionSettings(_));
        let key: SharedString = match self.at {
            At::Thread(thread) => format!("{thread}:{key}").into(),
            _ => key.to_owned().into(),
        };
        self.has_canvas(&key, cx);
        self.brings_trails(boxes, &key, window, cx);
        let moments = self.with_seen(&key, cx, |seen| moments(seen, boxes));
        let now = self.with_seen(&key, cx, |seen| nodes(seen, boxes));
        self.lays_out(&key, now, window);
        self.glides(&key, window, cx);
        let area = self.render_canvas(&key, window, cx);
        let time = self.render_time(&key, moments, cx);
        div()
            .flex()
            .flex_col()
            .w_full()
            .map(|it| match is_nested {
                true => it.h(px(NESTED)),
                false => it.h_full(),
            })
            .child(area)
            .children(time)
            .into_any_element()
    }

    fn has_canvas(&mut self, key: &str, cx: &App) {
        let canvases = &mut self.graphs.canvases;
        if canvases.contains_key(key) {
            return;
        }
        while canvases.len() >= CANVASES {
            canvases.pop_first();
        }
        canvases.insert(key.to_owned(), Canvas::new(cx));
    }

    fn canvas(&self, key: &str) -> &Canvas {
        &self.graphs.canvases[key]
    }

    fn canvas_mut(&mut self, key: &str) -> Option<&mut Canvas> {
        self.graphs.canvases.get_mut(key)
    }

    fn with_seen<T>(&mut self, key: &str, cx: &App, look: impl FnOnce(&Seen) -> T) -> T {
        let hub = self.hub.read(cx);
        self.showing.unsent = hub.outbox().not_sent();
        let canvas = self.canvas(key);
        look(&Seen {
            index: &hub.index,
            showing: &self.showing,
            answers: hub.answers(),
            trails: &self.graphs.trails,
            only_what_runs: canvas.only_what_runs,
            at_ms: canvas.at_ms,
            now_ms: meh_client::now_ms(),
        })
    }

    fn brings_trails(
        &mut self,
        boxes: &[GraphBox],
        key: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else {
            return;
        };
        let picked = self.canvas(key).picked().and_then(|node| node.thread);
        let wants = self.with_seen(key, cx, |seen| wants(seen, boxes, picked));
        for thread in wants {
            let index = &self.hub.read(cx).index;
            let listed = &index.threads[&thread];
            let now = (listed.summary.seq, listed.status.is_away);
            let is_going = !listed.status.is_over();
            let graphs = &mut self.graphs;
            if graphs.asking.len() >= AT_ONCE {
                return;
            }
            if graphs.asked.get(&thread) == Some(&now) || !graphs.asking.insert(thread) {
                continue;
            }
            graphs.asked.insert(thread, now);
            let asked = link.ask(ReadTrail { thread });
            self.ask_either(asked, window, cx, move |shell, trail, window, cx| {
                if let Ok(trail) = trail {
                    shell.graphs.trails.insert(thread, trail);
                }
                let rest = if is_going {
                    AT_MOST_EACH
                } else {
                    Duration::ZERO
                };
                let rest = cx.background_executor().timer(rest);
                cx.spawn_in(window, async move |shell, cx| {
                    rest.await;
                    let _ = shell.update(cx, |shell, cx| {
                        shell.graphs.asking.remove(&thread);
                        cx.notify();
                    });
                })
                .detach();
            });
        }
    }

    fn lays_out(&mut self, key: &str, now: Vec<Node>, window: &Window) {
        let Some(canvas) = self.canvas_mut(key) else {
            return;
        };
        let Some(bounds) = canvas.bounds.get() else {
            return;
        };
        if canvas.scene.nodes == now {
            return;
        }
        let anchor = canvas.anchor(bounds.size);
        let before = canvas.scene.nodes.iter().zip(&canvas.scene.cards);
        let before: HashMap<_, _> = before
            .map(|(node, card)| (&node.id, (node, card)))
            .collect();
        let cards = now.iter().map(|node| {
            let same = before.get(&node.id).filter(|(was, _)| *was == node);
            same.map_or_else(|| Card::of(node, window), |(_, card)| (*card).clone())
        });
        let cards: Vec<_> = cards.collect();
        let sizes: Vec<_> = cards.iter().map(|card| card.size).collect();
        let Arranged {
            placed,
            groups,
            lines,
        } = arrange(&now, &sizes);
        canvas.scene = Rc::new(Scene {
            nodes: now,
            cards,
            placed,
            groups,
            lines,
        });
        canvas.keeps(bounds.size, anchor);
    }

    fn render_canvas(
        &mut self,
        key: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let canvas = self.canvas(key);
        let (scene, view) = (canvas.scene.clone(), canvas.view);
        let (bounds, focus) = (canvas.bounds.clone(), canvas.focus.clone());
        let seen = bounds.get().map(|bounds| view.sees(bounds.size));
        let near = scene.placed.iter().enumerate();
        let near = near.filter(|(_, placed)| seen.is_some_and(|seen| moves::meet(&seen, placed)));
        let near: Vec<_> = near.map(|(at, _)| at).collect();
        let cards = near
            .into_iter()
            .map(|at| self.render_node(&scene, at, view, key, window, cx));
        let cards: Vec<_> = cards.collect();
        let shell = cx.weak_entity();
        let measured = canvas_of(bounds, key.clone(), shell);
        let ground = draw_ground(view, look);
        let lines = draw_lines(scene, view, look);
        let id = SharedString::from(format!("canvas-{key}"));
        let its = |key: &SharedString| key.clone();
        let (wheel, pinch, press, pan) = (its(key), its(key), its(key), its(key));
        let (closes, keys) = (its(key), its(key));
        div()
            .id(id)
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .rounded(px(8.))
            .track_focus(&focus)
            .ring(look.focus)
            .cursor(CursorStyle::OpenHand)
            .on_scroll(cx.listener(move |shell, event: &ScrollEvent, _, cx| {
                cx.stop_propagation();
                let by = f32::from(event.delta.pixel_delta(px(moves::LINE)).y);
                shell.zooms(&wheel, moves::by_wheel(by), Some(event.position), cx);
            }))
            .on_pinch(cx.listener(move |shell, event: &PinchEvent, _, cx| {
                cx.stop_propagation();
                shell.zooms(&pinch, 1. + event.delta, Some(event.position), cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |shell, event: &MouseDownEvent, window, cx| {
                    if let Some(canvas) = shell.canvas_mut(&press) {
                        canvas.grabbed = Some((event.position, canvas.view));
                        canvas.focus.clone().focus(window, cx);
                    }
                }),
            )
            .on_drag(Edgeless(its(key)), |_, _, _, cx| cx.new(|_| Panning))
            .on_drag_move(
                cx.listener(move |shell, event: &DragMoveEvent<Edgeless>, _, cx| {
                    if event.drag(cx).0 == pan {
                        shell.pans(&pan, event.event.position, cx);
                    }
                }),
            )
            .on_action(cx.listener(move |shell, _: &Dismiss, _, cx| {
                match shell.canvas(&closes).picked.is_some() {
                    true => shell.picks_a_card(&closes, None, cx),
                    false => cx.propagate(),
                }
            }))
            .on_key_down(cx.listener(move |shell, event: &KeyDownEvent, window, cx| {
                let is_typing = !shell.canvas(&keys).focus.is_focused(window);
                if !is_typing && shell.takes_key(&keys, &event.keystroke, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(measured)
            .child(ground)
            .child(lines)
            .children(cards)
            .children(self.render_tools(key, cx))
            .children(self.node_details(key, window, cx))
            .into_any_element()
    }
}

#[derive(Clone)]
struct Edgeless(SharedString);

fn canvas_of(
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    key: SharedString,
    shell: WeakEntity<Shell>,
) -> impl IntoElement {
    canvas(
        move |now, _, cx| {
            if bounds.replace(Some(now)).map(|it| it.size) != Some(now.size) {
                cx.defer(move |cx| {
                    let _ = shell.update(cx, |shell, cx| {
                        if let Some(canvas) = shell.canvas_mut(&key) {
                            canvas.keeps(now.size, None);
                        }
                        cx.notify();
                    });
                });
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0()
}

fn draw_ground(view: View, look: Look) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let mut apart = DOTS * view.zoom;
            while apart < DOTS_AT_LEAST {
                apart *= 2.;
            }
            let colour = mix(look.ink, look.text, 0.13);
            let first = |pan: f32| pan.rem_euclid(apart);
            let (wide, tall) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let mut top = first(view.y);
            while top < tall {
                let mut left = first(view.x);
                while left < wide {
                    let at = bounds.origin + point(px(left), px(top));
                    let dot = Bounds::new(at, size(px(DOT), px(DOT)));
                    window.paint_quad(fill(dot, colour).corner_radii(px(DOT / 2.)));
                    left += apart;
                }
                top += apart;
            }
        },
    )
    .absolute()
    .inset_0()
}

fn draw_lines(scene: Rc<Scene>, view: View, look: Look) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let at = |(x, y): (f32, f32)| {
                let (x, y) = view.shows((x, y));
                bounds.origin + point(px(x), px(y))
            };
            let thick = px((THICK * view.zoom).max(THINNEST));
            let dash = px((DASH * view.zoom).max(SHORTEST));
            for group in &scene.groups {
                let origin = at((group.left, group.top));
                let (wide, tall) = (group.width * view.zoom, group.height * view.zoom);
                let ground = Bounds::new(origin, size(px(wide), px(tall)));
                let colour = mix(look.ink, look.text, GROUP);
                window.paint_quad(fill(ground, colour).corner_radii(px(ROUND * view.zoom)));
            }
            for line in &scene.lines {
                let from = scene.placed[line.from];
                let from = at((from.right(), from.middle()));
                let to = at(line.to);
                let (top, bottom) = (from.y.min(to.y), from.y.max(to.y));
                let is_seen = bottom >= bounds.top()
                    && top <= bounds.bottom()
                    && to.x >= bounds.left()
                    && from.x <= bounds.right();
                if !is_seen {
                    continue;
                }
                let path = PathBuilder::stroke(thick);
                let (mut path, colour) = match line.leads {
                    Leads::Nowhere => (path, look.branch),
                    Leads::ToWork => (path.dash_array(&[dash, dash]), look.quiet),
                    Leads::ToAFailure => (path, look.failed),
                    Leads::ToYou => (path, look.needs_you),
                };
                let middle = from.x + (to.x - from.x) / 2.;
                path.move_to(from);
                path.cubic_bezier_to(to, point(middle, from.y), point(middle, to.y));
                if let Ok(path) = path.build() {
                    window.paint_path(path, colour);
                }
            }
        },
    )
    .absolute()
    .inset_0()
}
