mod boxes;
mod timeline;

use crate::{
    look::{Look, look, mix},
    names::Named as _,
    shell::{At, Shell},
    ui::{self, Ring as _},
};
use gpui_kit::*;
use meh_client::{
    graph::{self, Card, Graph, Leads, Line, Placed, arrange, is_open},
    pull_request::Drawn,
};
use meh_link::api::threads::AnswerQuestion;
use meh_proto::{
    event::StepKind,
    id::{QuestionId, ThreadId},
    thread::State,
    ui::GraphBox,
};

const SMALL: Pixels = px(12.);
const MARK: f32 = 12.;
const GAP: f32 = 7.;
const BEND: f32 = 5.;
const THICK: f32 = 1.5;
const DASHES: [Pixels; 2] = [px(4.), px(4.)];
const BEYOND_THE_EDGE: f32 = 300.;
const SEEN_AT_ONCE: f32 = 0.7;
const TINT: f32 = 0.16;
const CHOICE_TINT: f32 = 0.14;
const OVER_A_CHOICE: f32 = 0.22;

impl Shell {
    pub(super) fn render_graph(
        &mut self,
        boxes: &[GraphBox],
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hub = self.hub.read(cx);
        self.showing.unsent = hub.outbox().not_sent();
        let answers = hub.answers();
        let cards = graph::cards(
            &hub.index,
            &self.showing,
            answers,
            boxes,
            meh_client::now_ms(),
        );
        let has_threads = cards.iter().any(|card| card.thread.is_some());
        let is_timeline = has_threads && self.kept.timeline;
        let switch = (has_threads && !matches!(self.at, At::Extension(..)))
            .then(|| self.graph_switch(cx).flex_none());
        if is_timeline {
            return self.render_timeline(&cards, key, switch, window, cx);
        }
        let map = self.render_map(&cards, key, window, cx);
        let switch = switch.map(|switch| div().flex().pb(px(4.)).child(switch));
        div()
            .flex()
            .flex_col()
            .children(switch)
            .child(map)
            .into_any_element()
    }

    pub fn page_switch(&self, cx: &mut Context<Self>) -> Option<Div> {
        self.is_a_graph_of_threads()
            .then(|| self.graph_switch(cx).occlude())
    }

    fn graph_switch(&self, cx: &mut Context<Self>) -> Div {
        let look = look(cx);
        let one = |id: &'static str, icon: &'static str, label: &'static str, is_timeline| {
            let is_on = self.kept.timeline == is_timeline;
            let colour = if is_on { look.text } else { look.faint };
            let drawn = ui::icon(icon).text_color(colour);
            let button = ui::icon_button_with(drawn, id, label, &self.holes, cx)
                .aria_selected(is_on)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.keep(cx, |kept| kept.timeline = is_timeline);
                }));
            if is_on { button.bg(look.raise) } else { button }
        };
        div()
            .flex()
            .gap(px(2.))
            .child(one("graph-map", "network", "Map", false))
            .child(one("graph-timeline", "chart-gantt", "Timeline", true))
    }

    fn render_map(
        &mut self,
        cards: &[Card],
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let room = self.room_in_view(window);
        let opens = self.opens.entry(key.to_owned()).or_default().clone();
        let folds = self.folds.entry(key.to_owned()).or_default().clone();
        let open: Vec<_> = (0..cards.len())
            .map(|at| is_open(cards, &opens, at))
            .collect();
        let tall = |at: usize, width: f32| boxes::height(&cards[at], open[at], width, window);
        let graph = arrange(cards, &folds, room, &tall);
        let (from, to) = self.what_is_in_view(key, &graph, cards, window);
        let is_near = |it: &&Placed| it.top + it.height >= from && it.top <= to;
        let near: Vec<_> = graph.boxes.iter().filter(is_near).collect();
        let near = near.into_iter().map(|it| {
            let card = &cards[it.at];
            self.render_box(card, open[it.at], it, key, window, cx)
        });
        let near: Vec<_> = near.collect();
        div()
            .relative()
            .w_full()
            .h(px(graph.height))
            .child(draw_lines(graph.lines, look(cx)))
            .children(near)
            .into_any_element()
    }

    fn what_is_in_view(
        &mut self,
        key: &str,
        graph: &Graph,
        cards: &[Card],
        window: &Window,
    ) -> (f32, f32) {
        if key.contains('.') {
            return (0., graph.height);
        }
        let room = f32::from(window.viewport_size().height);
        let scroll = self.scroll_in_view();
        if self.arrives_in_view() {
            let needs_you = |it: &&Placed| {
                let hides = it.hides.is_some_and(|(state, _)| state == State::NeedsYou);
                hides || cards[it.at].state == State::NeedsYou
            };
            let needs_you = graph.boxes.iter().filter(needs_you).map(|it| it.top);
            let first = needs_you.min_by(f32::total_cmp).unwrap_or_default();
            let is_below = first > room * SEEN_AT_ONCE;
            let down = if is_below { first - room / 3. } else { 0. };
            scroll.set_offset(point(px(0.), px(-down)));
        }
        let from = -f32::from(scroll.offset().y);
        (from - room, from + room + BEYOND_THE_EDGE)
    }

    fn opens_a_card(
        &self,
        line: Stateful<Div>,
        card: &Card,
        is_open: bool,
        key: &str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let look = look(cx);
        let (view, id, thread) = (key.to_owned(), card.id.clone(), card.thread);
        let (open, has_more) = (card.open.clone(), card.has_more());
        let line = match thread {
            Some(thread) => line.on_mouse_down(
                MouseButton::Right,
                cx.listener(move |shell, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    shell.show_thread_menu(thread, event.position, window, cx);
                }),
            ),
            None => line,
        };
        if thread.is_none() && open.is_none() && !has_more {
            return line;
        }
        line.role(Role::Button)
            .named(card.aloud())
            .aria_expanded(is_open)
            .tab_index(0)
            .cursor_pointer()
            .ring(look.focus)
            .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
                let is_twice = event.click_count() > 1;
                match (thread, &open) {
                    (Some(thread), _) if is_twice || !has_more => {
                        shell.go(At::Thread(thread), window, cx);
                    }
                    (None, Some(open)) => shell.look_at(open.clone(), window, cx),
                    _ => {
                        let opens = shell.opens.entry(view.clone()).or_default();
                        opens.insert(id.clone(), !is_open);
                        cx.notify();
                    }
                }
            }))
    }

    fn goes_to(
        &self,
        thread: ThreadId,
        id: impl Into<ElementId>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        ui::icon_button(id, "arrow-up-right", "Open the thread", &self.holes, cx)
            .size(px(18.))
            .on_click(cx.listener(move |shell, _, window, cx| {
                cx.stop_propagation();
                shell.go(At::Thread(thread), window, cx);
            }))
    }

    fn answers_with(
        &self,
        (thread, question): (ThreadId, QuestionId),
        answer: &str,
        id: impl Into<ElementId>,
        on: Rgba,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let look = look(cx);
        let text = answer.to_owned();
        div()
            .id(id.into())
            .role(Role::Button)
            .named(text.clone())
            .tab_index(0)
            .flex()
            .flex_none()
            .items_center()
            .h(px(boxes::CHOICE))
            .px(px(boxes::CHOICE_SIDES))
            .rounded(px(6.))
            .bg(mix(on, look.text, CHOICE_TINT))
            .text_size(SMALL)
            .cursor_pointer()
            .hover(|style| style.bg(mix(on, look.text, OVER_A_CHOICE)))
            .ring(look.focus)
            .child(div().truncate().child(text.clone()))
            .on_click(cx.listener(move |shell, _, _, cx| {
                cx.stop_propagation();
                let answer = text.clone();
                shell.tell(
                    AnswerQuestion {
                        thread,
                        question,
                        answer,
                    },
                    cx,
                );
            }))
    }

    fn card_mark(
        &self,
        card: &Card,
        hides: Option<(State, bool)>,
        key: &str,
        cx: &Context<Self>,
    ) -> Div {
        let look = look(cx);
        let own = (card.state, card.is_working);
        let both = [own].into_iter().chain(hides);
        let (state, is_working) = both
            .min_by_key(|(state, is_working)| (*state, !is_working))
            .unwrap_or(own);
        let quiet = |name, colour| {
            let icon = ui::icon(name).size(px(MARK)).text_color(colour);
            icon.into_any_element()
        };
        let mark = match (state, card.is) {
            (State::Quiet, graph::Is::Failed) => Some(quiet("x", look.failed)),
            (State::Quiet, graph::Is::Done) => Some(quiet("check", look.faint)),
            (State::Quiet, graph::Is::Stopped) => Some(quiet("circle-stop", look.faint)),
            (State::Quiet, _) => None,
            _ => {
                let id = SharedString::from(format!("mark-{key}-{}", card.id));
                let mark = ui::live_mark(state, is_working, id, &self.news, &look, cx);
                Some(mark)
            }
        };
        let place = div().flex().flex_none().items_center().justify_center();
        match mark {
            Some(mark) => place.w(px(MARK)).child(mark),
            None => place,
        }
    }
}

fn step_icon(kind: StepKind) -> &'static str {
    match kind {
        StepKind::Read => "file-text",
        StepKind::Edit => "pencil",
        StepKind::Run => "terminal",
        StepKind::Search => "search",
        StepKind::Other => "wrench",
    }
}

fn pull_request(pr: Option<&Drawn>, look: &Look) -> Option<Svg> {
    pr.map(|pr| ui::pr(pr, look).size(SMALL))
}

fn draw_lines(lines: Vec<Line>, look: Look) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let seen = window.content_mask().bounds;
            let at = |(x, y): (f32, f32)| bounds.origin + point(px(x), px(y));
            for Line {
                from,
                to,
                is_across,
                leads,
            } in lines
            {
                let (top, bottom) = (at(from).y.min(at(to).y), at(from).y.max(at(to).y));
                if bottom < seen.top() || top > seen.bottom() {
                    continue;
                }
                let path = PathBuilder::stroke(px(THICK));
                let (mut path, colour) = match leads {
                    Leads::Nowhere => (path, look.branch),
                    Leads::ToWork => (path.dash_array(&DASHES), look.quiet),
                    Leads::ToAFailure => (path, look.failed),
                    Leads::ToYou => (path, look.needs_you),
                };
                path.move_to(at(from));
                if is_across {
                    let middle = f32::midpoint(from.0, to.0);
                    path.cubic_bezier_to(at(to), at((middle, from.1)), at((middle, to.1)));
                } else {
                    path.line_to(at((from.0, to.1 - BEND)));
                    path.curve_to(at((from.0 + BEND, to.1)), at((from.0, to.1)));
                    path.line_to(at(to));
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, colour);
                }
            }
        },
    )
    .absolute()
    .inset_0()
}

fn asks_on(look: &Look) -> Rgba {
    mix(look.ink, look.needs_you, TINT)
}

fn ground(card: &Card, look: &Look) -> Option<Rgba> {
    match card.is {
        graph::Is::Asks => Some(asks_on(look)),
        graph::Is::Failed if card.state == State::Failed => Some(mix(look.ink, look.failed, TINT)),
        is if is.is_a_line() || card.state == State::Quiet && card.is != graph::Is::Plain => None,
        _ => Some(look.raise),
    }
}
