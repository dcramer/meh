use super::{Keeps, Scene, moves::View, tools::picks_an_icon};
use crate::{
    look::{Look, MONO, SANS, look, mix},
    motion,
    names::Named as _,
    shell::{At, Shell},
    ui::{self, Ring as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::graph::{Asks, FILES_SHOWN, Is, Kind, Node, Size as Sized, Tick};
use meh_link::api::threads::AnswerQuestion;
use meh_proto::event::PlanStatus;

const WIDE: f32 = 258.;
const NARROW: f32 = 224.;
const SLACK: f32 = 0.97;
const AROUND: f32 = 10.;
const ASKED_SIDES: f32 = 14.;
const TILE: f32 = 30.;
const TILE_FAR: f32 = 42.;
const TILE_ICON: f32 = 0.5;
const BESIDE: f32 = 9.;
const MARK: f32 = 12.;
const FAR_MARK: f32 = 1.6;
const TITLE: Text = Text::new(13.5, 18., 2);
const FAR_TITLE: Text = Text::new(26., 30., 3);
const DETAIL: f32 = 16.;
const ASKED: Text = Text::new(13.5, 18., 4);
const FAR_ASKED: Text = Text::new(25., 30., 4);
const BODY: Text = Text::new(12., 17., 3);
const QUESTION: Text = Text::new(13., 18., 7);
const FILE: f32 = 17.;
const WELL: f32 = 7.;
const WELL_SIDES: f32 = 9.;
const ABOVE_A_PART: f32 = 9.;
const BAR: f32 = 4.;
pub const CHOICE: f32 = 25.;
const CHOICE_SIDES: f32 = 10.;
const BETWEEN_CHOICES: f32 = 6.;
const TICK: f32 = 19.;
const BETWEEN_TICKS: f32 = 3.;
const FOLD: f32 = 20.;
const STACKED: f32 = 5.;
const TINT: f32 = 0.2;
const NEEDS_YOU: f32 = 0.22;
const PICKED: f32 = 0.16;
const OVER: f32 = 0.05;
const ROUND: f32 = 12.;

struct Text {
    size: f32,
    line: f32,
    most: usize,
}

impl Text {
    const fn new(size: f32, line: f32, most: usize) -> Self {
        Self { size, line, most }
    }

    fn height(&self, words: &str, room: f32, weight: FontWeight, window: &Window) -> f32 {
        self.lines(words, room, weight, window) as f32 * self.line
    }

    fn lines(&self, words: &str, room: f32, weight: FontWeight, window: &Window) -> usize {
        let run = TextRun {
            len: words.len(),
            font: Font {
                weight,
                ..font(SANS)
            },
            color: black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let words = SharedString::from(words.to_owned());
        let system = window.text_system();
        let shaped = system.shape_text(words, px(self.size), &[run], Some(px(room * SLACK)), None);
        let lines = shaped.iter().flatten();
        let lines: usize = lines.map(|line| line.wrap_boundaries().len() + 1).sum();
        lines.clamp(1, self.most)
    }
}

fn wide(node: &Node) -> f32 {
    match node.kind {
        Kind::Asked | Kind::Done | Kind::Earlier => NARROW,
        _ => WIDE,
    }
}

fn has_mark(node: &Node) -> bool {
    !matches!(node.is, Is::Plain) && !matches!(node.kind, Kind::Asked | Kind::Done | Kind::Earlier)
}

fn room_for_a_title(node: &Node, is_far: bool) -> f32 {
    let tile = if is_far { TILE_FAR } else { TILE };
    let mark = if is_far { MARK * FAR_MARK } else { MARK };
    let pr = if node.pr.is_some() && !is_far {
        MARK + BESIDE
    } else {
        0.
    };
    let mark = if has_mark(node) { mark + BESIDE } else { 0. };
    wide(node) - 2. * AROUND - tile - BESIDE - mark - pr
}

fn has_well(node: &Node) -> bool {
    node.asks.is_none() && (!node.files.is_empty() || !node.body.is_empty())
}

fn in_rows(choices: &[String], room: f32, window: &Window) -> Vec<Vec<usize>> {
    let mut rows: Vec<Vec<usize>> = vec![];
    let mut left = 0.;
    for (at, choice) in choices.iter().enumerate() {
        let words = ui::width_of(choice, px(BODY.size), FontWeight::NORMAL, window);
        let width = (words / SLACK).ceil() + 2. * CHOICE_SIDES;
        match rows.last_mut().filter(|_| width <= left) {
            Some(row) => row.push(at),
            None => {
                rows.push(vec![at]);
                left = room;
            }
        }
        left -= width + BETWEEN_CHOICES;
    }
    rows
}

fn answers_height(asks: &Asks, room: f32, window: &Window) -> f32 {
    let rows = match asks.answered.is_some() || asks.choices.is_empty() {
        true => 1,
        false => in_rows(&asks.choices, room, window).len(),
    };
    rows as f32 * (CHOICE + BETWEEN_CHOICES) - BETWEEN_CHOICES
}

pub fn lines_of_title(node: &Node, is_far: bool, window: &Window) -> usize {
    let title = if is_far { FAR_TITLE } else { TITLE };
    let room = room_for_a_title(node, is_far);
    title.lines(&node.title, room, FontWeight::SEMIBOLD, window)
}

pub fn size(node: &Node, is_far: bool, window: &Window) -> Sized {
    let width = wide(node);
    let room = width - 2. * AROUND;
    if node.kind == Kind::Asked {
        let text = if is_far { FAR_ASKED } else { ASKED };
        let room = width - 2. * ASKED_SIDES;
        let height = text.height(&node.title, room, FontWeight::NORMAL, window);
        return Sized {
            width,
            height: height + 2. * AROUND,
        };
    }
    let bold = FontWeight::SEMIBOLD;
    let title_room = room_for_a_title(node, is_far);
    if is_far {
        let title = FAR_TITLE.height(&node.title, title_room, bold, window);
        return Sized {
            width,
            height: title.max(TILE_FAR) + 2. * AROUND,
        };
    }
    let title = TITLE.height(&node.title, title_room, bold, window);
    let detail = if says_detail(node) { DETAIL } else { 0. };
    let mut height = 2. * AROUND + TILE.max(title + detail);
    if let Some(asks) = &node.asks {
        let question = QUESTION.height(node.question(), room, FontWeight::NORMAL, window);
        height += 2. * ABOVE_A_PART + question + answers_height(asks, room, window);
    }
    if has_well(node) {
        height += ABOVE_A_PART + 2. * WELL + node.files.len().min(FILES_SHOWN) as f32 * FILE;
        if !node.body.is_empty() {
            let room = room - 2. * WELL_SIDES;
            height += BODY.height(&node.body, room, FontWeight::NORMAL, window);
        }
    }
    if !node.plan.is_empty() {
        height += ABOVE_A_PART + BAR;
    }
    if !node.ticks.is_empty() {
        let in_a_row = ((room + BETWEEN_TICKS) / (TICK + BETWEEN_TICKS)).floor() as usize;
        let rows = node.ticks.len().div_ceil(in_a_row) as f32;
        height += ABOVE_A_PART + rows * (TICK + BETWEEN_TICKS) - BETWEEN_TICKS;
    }
    Sized { width, height }
}

fn says_detail(node: &Node) -> bool {
    !node.detail.is_empty() && node.asks.is_none()
}

pub fn colour(kind: Kind, look: &Look) -> Rgba {
    let [_, _, green, yellow, blue, magenta, cyan, ..] = look.terminal;
    match kind {
        Kind::Thread => blue,
        Kind::Edits => yellow,
        Kind::Runs => green,
        Kind::Reads => cyan,
        Kind::Helper => magenta,
        _ => look.quiet,
    }
}

pub fn tile(kind: Kind, z: f32, is_far: bool, look: &Look) -> Div {
    let colour = colour(kind, look);
    let wide = if is_far { TILE_FAR } else { TILE } * z;
    let icon = ui::icon(picks_an_icon(kind));
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(wide))
        .rounded(px(8. * z))
        .bg(mix(look.raise, colour, TINT))
        .child(icon.size(px(wide * TILE_ICON)).text_color(colour))
}

pub fn mark(node: &Node, z: f32, look: &Look, cx: &App) -> AnyElement {
    let is = match (node.is, node.hides) {
        (Is::Asks, _) | (_, Is::Asks) => Is::Asks,
        (Is::Failed, _) | (_, Is::Failed) => Is::Failed,
        (is, _) => is,
    };
    let icon = |name, colour| ui::icon(name).size(px(MARK * z)).text_color(colour);
    let dot = |colour| ui::icon("dot").size(px(9. * z)).text_color(colour);
    let mark = match is {
        Is::Going => return motion::flash(icon("ring", look.text), cx).into_any_element(),
        Is::Asks => dot(look.needs_you),
        Is::Failed => dot(look.failed),
        Is::News => dot(look.news),
        Is::Waits => icon("ring-later", look.ring),
        Is::Done => icon("check", look.quiet),
        Is::Stopped => icon("circle-stop", look.quiet),
        Is::Plain => return div().into_any_element(),
    };
    mark.into_any_element()
}

pub fn plan_bar(node: &Node, z: f32, look: &Look) -> Div {
    let steps = node.plan.iter().map(|step| {
        div()
            .flex_1()
            .h(px(BAR * z))
            .rounded(px(2. * z))
            .bg(match step.status {
                PlanStatus::Done => look.quiet,
                PlanStatus::Doing => look.text,
                PlanStatus::Pending => mix(look.raise, look.quiet, 0.35),
            })
    });
    div().flex().gap(px(3. * z)).children(steps)
}

fn ground(node: &Node, is_picked: bool, look: &Look) -> Rgba {
    let own = match node.is {
        Is::Asks if node.asks.is_some() => mix(look.ink, look.needs_you, NEEDS_YOU),
        _ if node.kind == Kind::Asked => mix(look.ink, look.text, 0.14),
        _ => look.raise,
    };
    match is_picked {
        true => mix(own, look.text, PICKED),
        false => own,
    }
}

impl Shell {
    pub(super) fn render_node(
        &self,
        scene: &Scene,
        at: usize,
        view: View,
        key: &SharedString,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let (node, placed, is_far) = (&scene.nodes[at], scene.placed[at], scene.is_far);
        let z = view.zoom;
        let (left, top) = view.shows((placed.left, placed.top));
        let is_picked = self.canvas(key).picked.as_ref() == Some(&node.id);
        let ground = ground(node, is_picked, &look);
        let id = |what: &str| SharedString::from(format!("{what}-{key}-{}", node.id));
        let is_a_stack = matches!(node.kind, Kind::Done | Kind::Earlier);
        let sides = match node.kind {
            Kind::Asked => ASKED_SIDES,
            _ => AROUND,
        };
        let (wide, tall) = (placed.width * z, placed.height * z);
        let card = div()
            .id(id("card"))
            .absolute()
            .left(px(0.))
            .top(px(0.))
            .w(px(wide))
            .h(px(tall))
            .px(px(sides * z))
            .py(px(AROUND * z))
            .rounded(px(ROUND * z))
            .when(node.kind == Kind::Asked, |card| card.rounded_br(px(4. * z)))
            .bg(ground)
            .text_color(look.text);
        let card = match node.kind {
            Kind::Asked => {
                let text = if is_far { FAR_ASKED } else { ASKED };
                card.child(words(&node.title, &text, z))
            }
            _ => card
                .child(self.render_head(node, (is_far, scene.lines[at]), z, id("mark"), &look, cx))
                .children((!is_far).then(|| self.render_body(node, z, key, window, cx))),
        };
        let does_something =
            node.has_details() || node.kind == Kind::Earlier || node.open.is_some();
        let card = card.when(does_something, |card| {
            let over = mix(ground, look.text, OVER);
            self.opens(card.hover(|style| style.bg(over)), node, key, cx)
        });
        let fold = node.is_folded.filter(|_| node.above.is_some() && !is_far);
        let fold = fold.map(|is_folded| {
            self.render_fold(node, is_folded, z, id("fold"), key, cx)
                .left(px(wide - FOLD / 2. * z))
                .top(px((tall - FOLD * z) / 2.))
        });
        div()
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(wide))
            .h(px(tall))
            .children(is_a_stack.then(|| {
                div()
                    .absolute()
                    .left(px(7. * z))
                    .right(px(7. * z))
                    .bottom(px(-STACKED * z))
                    .h(px(ROUND * z))
                    .rounded_b(px((ROUND - 1.) * z))
                    .bg(mix(look.ink, look.raise, 0.6))
            }))
            .child(card)
            .children(fold)
            .into_any_element()
    }

    fn opens(
        &self,
        card: Stateful<Div>,
        node: &Node,
        key: &SharedString,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let look = look(cx);
        let (key, id, kind) = (key.clone(), node.id.clone(), node.kind);
        let (thread, open) = (node.thread, node.open.clone());
        let card = match thread {
            Some(thread) => card.on_mouse_down(
                MouseButton::Right,
                cx.listener(move |shell, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    shell.show_thread_menu(thread, event.position, window, cx);
                }),
            ),
            None => card,
        };
        card.role(Role::Button)
            .named(node.aloud())
            .tab_index(0)
            .cursor_pointer()
            .ring(look.focus)
            .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
                match (thread, &open) {
                    (Some(thread), _) if event.click_count() > 1 => {
                        shell.go(At::Thread(thread), window, cx);
                    }
                    (_, Some(open)) => shell.look_at(open.clone(), window, cx),
                    _ if kind == Kind::Earlier => shell.folds(&key, &id, false, cx),
                    _ => shell.picks_a_card(&key, Some(&id), cx),
                }
            }))
    }

    pub(super) fn folds(&mut self, key: &str, id: &str, is_folded: bool, cx: &mut Context<Self>) {
        if let Some(canvas) = self.canvas_mut(key) {
            canvas.folds.insert(id.to_owned(), is_folded);
            canvas.keeps = Keeps::Still;
            cx.notify();
        }
    }

    fn render_fold(
        &self,
        node: &Node,
        is_folded: bool,
        z: f32,
        id: SharedString,
        key: &SharedString,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let look = look(cx);
        let (icon, name) = match is_folded {
            true => ("chevron-right", format!("Show what came of {}", node.title)),
            false => ("chevron-left", format!("Hide what came of {}", node.title)),
        };
        let hides = match node.hides {
            Is::Asks => look.needs_you,
            Is::Failed => look.failed,
            Is::Going => look.text,
            _ => look.quiet,
        };
        let (key, whose) = (key.clone(), node.id.clone());
        div()
            .id(id)
            .role(Role::Button)
            .named(name)
            .aria_expanded(!is_folded)
            .tab_index(0)
            .absolute()
            .flex()
            .items_center()
            .justify_center()
            .size(px(FOLD * z))
            .rounded_full()
            .bg(look.raise_2)
            .cursor_pointer()
            .hover(|style| style.bg(look.raise_3))
            .ring(look.focus)
            .child(ui::icon(icon).size(px(13. * z)).text_color(hides))
            .on_click(cx.listener(move |shell, _, _, cx| {
                cx.stop_propagation();
                shell.folds(&key, &whose, !is_folded, cx);
            }))
    }

    fn render_head(
        &self,
        node: &Node,
        (is_far, lines): (bool, usize),
        z: f32,
        id: SharedString,
        look: &Look,
        cx: &App,
    ) -> Div {
        let title = Text {
            most: lines,
            ..if is_far { FAR_TITLE } else { TITLE }
        };
        let mark_size = if is_far { z * FAR_MARK } else { z };
        let is_quiet = matches!(node.kind, Kind::Done | Kind::Earlier);
        div()
            .flex()
            .gap(px(BESIDE * z))
            .items_start()
            .child(tile(node.kind, z, is_far, look))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(is_quiet || !says_detail(node), |it| {
                        it.min_h(px(if is_far { TILE_FAR } else { TILE } * z))
                            .flex()
                            .flex_col()
                            .justify_center()
                    })
                    .child(
                        words(&node.title, &title, z)
                            .font_weight(FontWeight::SEMIBOLD)
                            .when(is_quiet, |title| title.text_color(look.quiet)),
                    )
                    .children((!is_far && says_detail(node)).then(|| {
                        div()
                            .truncate()
                            .text_size(px(12. * z))
                            .line_height(px(DETAIL * z))
                            .text_color(look.quiet)
                            .child(node.detail.clone())
                    })),
            )
            .children(node.pr.as_ref().filter(|_| !is_far).map(|pr| {
                let icon = ui::pr(pr, look).size(px(MARK * z));
                div().mt(px(3. * z)).child(icon)
            }))
            .children(has_mark(node).then(|| {
                div()
                    .id(id)
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(MARK * mark_size))
                    .mt(px(3. * mark_size))
                    .child(mark(node, mark_size, look, cx))
            }))
    }

    fn render_body(
        &self,
        node: &Node,
        z: f32,
        key: &SharedString,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let look = look(cx);
        let room = wide(node) - 2. * AROUND;
        let asks = node.asks.as_ref();
        div()
            .children(asks.map(|asks| {
                let question = words(node.question(), &QUESTION, z).mt(px(ABOVE_A_PART * z));
                let answers = self.render_answers(asks, &node.id, (room, z), key, window, cx);
                div()
                    .child(question)
                    .child(answers.mt(px(ABOVE_A_PART * z)))
            }))
            .children(has_well(node).then(|| render_well(node, z, &look)))
            .children(
                (!node.plan.is_empty()).then(|| plan_bar(node, z, &look).mt(px(ABOVE_A_PART * z))),
            )
            .children((!node.ticks.is_empty()).then(|| {
                let ticks = node.ticks.iter();
                let ticks = ticks.map(|tick| self.render_tick(tick, z, key, cx));
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(BETWEEN_TICKS * z))
                    .mt(px(ABOVE_A_PART * z))
                    .children(ticks.collect::<Vec<_>>())
            }))
    }

    fn render_tick(
        &self,
        tick: &Tick,
        z: f32,
        key: &SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let thread = tick.thread;
        let (icon, colour) = match tick.is {
            Is::Stopped => ("circle-stop", look.quiet),
            Is::News => ("check", look.news),
            _ => ("check", look.quiet),
        };
        div()
            .id(SharedString::from(format!("tick-{key}-{thread}")))
            .role(Role::Button)
            .named(tick.title.clone())
            .tab_index(0)
            .flex()
            .items_center()
            .justify_center()
            .size(px(TICK * z))
            .rounded(px(5. * z))
            .cursor_pointer()
            .hover(|style| style.bg(look.raise_3))
            .ring(look.focus)
            .tooltip(ui::tip_in_list(tick.title.clone(), &self.holes))
            .child(ui::icon(icon).size(px(11. * z)).text_color(colour))
            .on_click(cx.listener(move |shell, _, window, cx| {
                cx.stop_propagation();
                shell.go(At::Thread(thread), window, cx);
            }))
            .into_any_element()
    }

    pub(super) fn render_answers(
        &self,
        asks: &Asks,
        id: &str,
        (room, z): (f32, f32),
        key: &SharedString,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let look = look(cx);
        let on = mix(look.ink, look.needs_you, NEEDS_YOU);
        let rows = div().flex().flex_col().gap(px(BETWEEN_CHOICES * z));
        if let Some(answer) = &asks.answered {
            return rows.child(
                words(answer, &Text::new(12., CHOICE, 1), z)
                    .truncate()
                    .text_color(look.quiet),
            );
        }
        let button = |name: String, at: usize| {
            div()
                .id(SharedString::from(format!("answer-{key}-{id}-{at}")))
                .role(Role::Button)
                .named(name.clone())
                .tab_index(0)
                .flex()
                .items_center()
                .h(px(CHOICE * z))
                .max_w_full()
                .px(px(CHOICE_SIDES * z))
                .rounded(px(7. * z))
                .bg(mix(on, look.text, 0.15))
                .text_size(px(BODY.size * z))
                .cursor_pointer()
                .hover(|style| style.bg(mix(on, look.text, 0.24)))
                .ring(look.focus)
                .child(div().truncate().child(name))
        };
        if asks.choices.is_empty() {
            let (key, id) = (key.clone(), id.to_owned());
            let write = button("Answer…".to_owned(), 0).on_click(cx.listener(
                move |shell, _, window, cx| {
                    cx.stop_propagation();
                    shell.picks_a_card(&key, Some(&id), cx);
                    shell.writes(&key, window, cx);
                },
            ));
            return rows.child(div().flex().child(write));
        }
        let thread = asks.thread;
        let mut lines = vec![];
        for row in in_rows(&asks.choices, room, window) {
            let mut line = div().flex().gap(px(BETWEEN_CHOICES * z));
            for at in row {
                let (answer, question) = (asks.choices[at].clone(), asks.question);
                let choice =
                    button(answer.clone(), at).on_click(cx.listener(move |shell, _, _, cx| {
                        cx.stop_propagation();
                        let answer = answer.clone();
                        shell.tell(
                            AnswerQuestion {
                                thread,
                                question,
                                answer,
                            },
                            cx,
                        );
                    }));
                line = line.child(choice);
            }
            lines.push(line);
        }
        rows.children(lines)
    }
}

fn words(text: &str, how: &Text, z: f32) -> Div {
    div()
        .text_size(px(how.size * z))
        .line_height(px(how.line * z))
        .max_h(px(how.line * z * how.most as f32))
        .overflow_hidden()
        .text_ellipsis()
        .line_clamp(how.most)
        .child(text.to_owned())
}

pub fn render_file(name: &str, added: u32, removed: u32, z: f32, look: &Look) -> Div {
    let amount = |sign: &str, many: u32, colour| {
        (many > 0).then(|| div().text_color(colour).child(format!("{sign}{many}")))
    };
    div()
        .flex()
        .gap(px(7. * z))
        .h(px(FILE * z))
        .font_family(MONO)
        .text_size(px(11. * z))
        .line_height(px(FILE * z))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(look.quiet)
                .child(name.to_owned()),
        )
        .children(amount("+", added, look.added))
        .children(amount("−", removed, look.removed))
}

fn render_well(node: &Node, z: f32, look: &Look) -> Div {
    let files = node.files.iter().rev().take(FILES_SHOWN);
    let files = files.map(|file| {
        let name = file.path.rsplit(['/', '\\']).next();
        render_file(
            name.unwrap_or(&file.path),
            file.added,
            file.removed,
            z,
            look,
        )
    });
    div()
        .mt(px(ABOVE_A_PART * z))
        .px(px(WELL_SIDES * z))
        .py(px(WELL * z))
        .rounded(px(8. * z))
        .bg(mix(look.raise, look.text, 0.06))
        .children(files)
        .children((!node.body.is_empty()).then(|| words(&node.body, &BODY, z)))
}
