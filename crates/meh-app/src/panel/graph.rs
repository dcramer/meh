use crate::{
    look::look,
    names::Named as _,
    shell::{At, Shell},
    ui::{self, Ring as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    graph::{Graph, Its, Line, Placed, arrange},
    sidebar::{self, Row},
};
use meh_proto::{thread::State, ui::GraphBox};

const INSIDE: f32 = 10.;
const FOLD: f32 = 16.;
const SMALL: Pixels = px(12.);
const BEND: f32 = 5.;
const THICK: f32 = 1.5;
const BEYOND_THE_EDGE: f32 = 300.;
const SEEN_AT_ONCE: f32 = 0.7;

struct Shown {
    title: String,
    detail: String,
    row: Option<Row>,
}

impl Shown {
    fn of(it: &GraphBox, row: Option<Row>) -> Self {
        let (title, says) = match &row {
            Some(row) => (row.title.clone(), row.detail.clone()),
            None => (it.title.clone(), String::new()),
        };
        let detail = match it.detail.is_empty() {
            true => says,
            false => it.detail.clone(),
        };
        Self { title, detail, row }
    }

    fn its(&self) -> Its {
        let row = self.row.as_ref();
        Its {
            state: row.map_or(State::Quiet, |row| row.state),
            is_working: row.is_some_and(|row| row.is_working),
            has_detail: !self.detail.is_empty(),
        }
    }

    fn aloud(&self) -> String {
        let says = self.row.as_ref().map_or("", |row| row.says);
        let parts = [self.title.as_str(), says].into_iter();
        let parts = parts.filter(|part| !part.is_empty());
        parts.collect::<Vec<_>>().join(", ")
    }
}

impl Shell {
    pub(super) fn render_graph(
        &mut self,
        boxes: &[GraphBox],
        key: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hub = self.hub.read(cx);
        self.showing.unsent = hub.outbox().not_sent();
        let shown = boxes.iter().map(|it| {
            let thread = it.thread;
            let row = thread.and_then(|id| sidebar::in_a_box(&hub.index, &self.showing, id));
            Shown::of(it, row)
        });
        let shown: Vec<_> = shown.collect();
        let its: Vec<_> = shown.iter().map(Shown::its).collect();
        let room = self.room_in_view(window);
        let folds = self.folds.entry(key.to_owned()).or_default();
        let graph = arrange(boxes, &its, folds, room);
        let (from, to) = self.what_is_in_view(key, &graph, &its, window);
        let is_near = |it: &&Placed| it.top + it.height >= from && it.top <= to;
        let near: Vec<_> = graph.boxes.iter().filter(is_near).collect();
        let near = near.into_iter().map(|it| {
            let (is, shown) = (&boxes[it.at], &shown[it.at]);
            self.render_box(is, shown, it, key, window, cx)
        });
        let near: Vec<_> = near.collect();
        div()
            .relative()
            .w_full()
            .h(px(graph.height))
            .child(draw_lines(graph.lines, look(cx).branch))
            .children(near)
            .into_any_element()
    }

    fn what_is_in_view(
        &mut self,
        key: &str,
        graph: &Graph,
        its: &[Its],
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
                hides || its[it.at].state == State::NeedsYou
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

    fn render_box(
        &self,
        it: &GraphBox,
        shown: &Shown,
        placed: &Placed,
        key: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let id = |what: &str| SharedString::from(format!("{what}-{key}-{}", placed.id));
        let own = shown.row.as_ref().map(|row| (row.state, row.is_working));
        let both = own.into_iter().chain(placed.hides);
        let mark = both.min_by_key(|(state, is_working)| (*state, !is_working));
        let mark = mark.filter(|(state, _)| *state != State::Quiet);
        let mark = mark.map(|(state, is_working)| {
            let mark = ui::live_mark(state, is_working, id("mark"), &self.news, &look, cx);
            div().flex_none().child(mark)
        });
        let pr = shown.row.as_ref().and_then(|row| row.pr.as_ref());
        let pr = pr.map(|pr| ui::pr(pr, &look).size(SMALL));
        let is_for_you = own.is_some_and(|(state, _)| state.is_for_you());
        let weight = match is_for_you {
            true => FontWeight::SEMIBOLD,
            false => FontWeight::NORMAL,
        };
        let taken = [mark.is_some(), pr.is_some()].into_iter().filter(|is| *is);
        let taken = taken.count() as f32 * 18.;
        let folds = if placed.is_folded.is_some() { FOLD } else { 0. };
        let room = placed.width - 2. * INSIDE - folds;
        let is_cut = ui::width_of(&shown.title, ui::CONTROL, weight, window) > room - taken
            || ui::width_of(&shown.detail, SMALL, FontWeight::NORMAL, window) > room;
        let whole = [shown.title.as_str(), &shown.detail].into_iter();
        let whole = whole.filter(|it| !it.is_empty()).collect::<Vec<_>>();
        let whole = is_cut.then(|| ui::tip_in_list(whole.join("\n"), &self.holes));
        let head = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .font_weight(weight)
            .text_size(ui::CONTROL)
            .line_height(px(18.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(shown.title.clone()),
            )
            .children(pr)
            .children(mark);
        let detail = (!shown.detail.is_empty()).then(|| {
            div()
                .truncate()
                .text_size(SMALL)
                .line_height(px(16.))
                .text_color(look.quiet)
                .child(shown.detail.clone())
        });
        let fold = placed.is_folded.map(|is_folded| {
            let (icon, name) = match is_folded {
                true => (
                    "chevron-right",
                    format!("Show what's below {}", shown.title),
                ),
                false => ("chevron-down", format!("Hide what's below {}", shown.title)),
            };
            let (view, whose) = (key.to_owned(), placed.id.clone());
            div()
                .id(id("fold"))
                .role(Role::Button)
                .named(name)
                .aria_expanded(!is_folded)
                .tab_index(0)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .h_full()
                .w(px(INSIDE + FOLD))
                .rounded(px(8.))
                .text_color(look.quiet)
                .hover(|style| style.text_color(look.text))
                .ring(look.focus)
                .child(ui::icon(icon).size(px(14.)).text_color(look.quiet))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    cx.stop_propagation();
                    let folds = shell.folds.entry(view.clone()).or_default();
                    folds.insert(whose.clone(), !is_folded);
                    cx.notify();
                }))
        });
        let has_fold = fold.is_some();
        let line = div()
            .id(id("box"))
            .absolute()
            .left(px(placed.left))
            .top(px(placed.top))
            .w(px(placed.width))
            .h(px(placed.height))
            .flex()
            .items_center()
            .rounded(px(8.))
            .bg(look.raise)
            .pr(px(INSIDE))
            .when(!has_fold, |line| line.pl(px(INSIDE)))
            .children(fold)
            .child(div().flex_1().min_w_0().child(head).children(detail))
            .when_some(whole, |line, whole| line.tooltip(whole));
        let opens = |line: Stateful<Div>, role| {
            line.role(role)
                .named(shown.aloud())
                .tab_index(0)
                .cursor_pointer()
                .hover(|style| style.bg(look.raise_2))
                .ring(look.focus)
        };
        let thread = it.thread.filter(|_| shown.row.is_some());
        match (thread, it.open.clone()) {
            (Some(thread), _) => opens(line, Role::Link)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.go(At::Thread(thread), window, cx);
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |shell, event: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        shell.show_thread_menu(thread, event.position, window, cx);
                    }),
                )
                .into_any_element(),
            (None, Some(open)) => opens(line, Role::Button)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.look_at(open.clone(), window, cx);
                }))
                .into_any_element(),
            (None, None) => line.into_any_element(),
        }
    }
}

fn draw_lines(lines: Vec<Line>, colour: Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let seen = window.content_mask().bounds;
            let at = |(x, y): (f32, f32)| bounds.origin + point(px(x), px(y));
            for line in lines {
                let (Line::Across { from, to } | Line::Down { from, to }) = line;
                let (top, bottom) = (at(from).y.min(at(to).y), at(from).y.max(at(to).y));
                if bottom < seen.top() || top > seen.bottom() {
                    continue;
                }
                let mut path = PathBuilder::stroke(px(THICK));
                path.move_to(at(from));
                match line {
                    Line::Across { .. } => {
                        let middle = f32::midpoint(from.0, to.0);
                        path.cubic_bezier_to(at(to), at((middle, from.1)), at((middle, to.1)));
                    }
                    Line::Down { .. } => {
                        path.line_to(at((from.0, to.1 - BEND)));
                        path.curve_to(at((from.0 + BEND, to.1)), at((from.0, to.1)));
                        path.line_to(at(to));
                    }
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
