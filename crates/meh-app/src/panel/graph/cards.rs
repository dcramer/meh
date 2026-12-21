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
use meh_client::{
    graph::{Asks, FILES_SHOWN, Is, Kind, Node, Size as Sized},
    pull_request::Together,
};
use meh_link::api::threads::AnswerQuestion;
use meh_proto::event::PlanStatus;

const WIDE: f32 = 258.;
const NARROW: f32 = 224.;
const SLACK: f32 = 0.97;
const AROUND: f32 = 10.;
const TILE: f32 = 30.;
const TILE_ICON: f32 = 0.5;
const BESIDE: f32 = 9.;
const MARK: f32 = 12.;
const BEFORE_A_TOTAL: f32 = 4.;
const DIGIT: f32 = 8.;
const TITLE: Text = Text::new(13.5, 18., 2);
const DETAIL: Text = Text::new(12., 16., 1);
const BODY: Text = Text::new(12., 17., 3);
const QUESTION: Text = Text::new(13., 18., 7);
const FILE: Text = Text::new(11., 17., 1);
const AMOUNTS: f32 = 60.;
const QUIET: f32 = 0.45;
const QUIET_TILE: f32 = 0.6;
const WELL: f32 = 7.;
const WELL_SIDES: f32 = 9.;
const ABOVE_A_PART: f32 = 9.;
const BAR: f32 = 4.;
pub const CHOICE: f32 = 25.;
const CHOICE_SIDES: f32 = 10.;
const BETWEEN_CHOICES: f32 = 6.;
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

    fn run(&self, words: &str, family: &'static str, weight: FontWeight) -> TextRun {
        TextRun {
            len: words.len(),
            font: Font {
                weight,
                ..font(family)
            },
            color: black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        }
    }

    fn cut(&self, words: &str, room: f32, how: Face, window: &Window) -> SharedString {
        const REST: char = '…';
        let (family, weight) = how;
        let shape = |words: &str| {
            let run = self.run(words, family, weight);
            let words = SharedString::from(words.to_owned());
            let system = window.text_system();
            system.shape_line(words, px(self.size), &[run], None)
        };
        let line = shape(words);
        if f32::from(line.width) <= room {
            return words.to_owned().into();
        }
        let room = px(room) - shape(&REST.to_string()).width;
        let end = line.index_for_x(room).unwrap_or_default();
        format!("{}{REST}", words[..end].trim_end()).into()
    }

    fn lines(&self, words: &str, room: f32, weight: FontWeight, window: &Window) -> Lines {
        let run = self.run(words, SANS, weight);
        let room = room * SLACK;
        let whole = SharedString::from(words.to_owned());
        let system = window.text_system();
        let shaped = system.shape_text(whole, px(self.size), &[run], Some(px(room)), None);
        let mut lines: Lines = vec![];
        for one in shaped.iter().flatten() {
            let breaks = one.wrap_boundaries().iter().map(|at| {
                let runs = &one.unwrapped_layout.runs;
                runs[at.run_ix].glyphs[at.glyph_ix].index
            });
            let mut from = 0;
            for to in breaks.chain([one.text.len()]) {
                if lines.len() + 1 == self.most {
                    lines.push(self.cut(&one.text[from..], room, (SANS, weight), window));
                    return lines;
                }
                lines.push(one.text[from..to].trim_end().to_owned().into());
                from = to;
            }
        }
        lines
    }

    fn tall(&self, lines: &Lines) -> f32 {
        lines.len() as f32 * self.line
    }

    fn says(&self, lines: &Lines, z: f32) -> Div {
        let lines = lines.iter().map(|line| {
            div()
                .h(px(self.line * z))
                .whitespace_nowrap()
                .child(line.clone())
        });
        div()
            .text_size(px(self.size * z))
            .line_height(px(self.line * z))
            .children(lines)
    }
}

type Face = (&'static str, FontWeight);
type Lines = Vec<SharedString>;

#[derive(Clone, Debug, Default)]
pub struct Card {
    pub size: Sized,
    title: Lines,
    detail: Lines,
    question: Lines,
    body: Lines,
    files: Lines,
}

fn wide(node: &Node) -> f32 {
    match node.kind {
        Kind::Thread | Kind::Plain => WIDE,
        _ => NARROW,
    }
}

fn has_mark(node: &Node) -> bool {
    node.is != Is::Plain
}

fn room_for_a_title(node: &Node) -> f32 {
    let mark = has_mark(node).then_some(MARK);
    let pr = node.pr.as_ref().map(|pr| MARK + room_for_a_total(pr));
    let beside: f32 = mark.into_iter().chain(pr).map(|its| its + BESIDE).sum();
    wide(node) - 2. * AROUND - TILE - BESIDE - beside
}

fn room_for_a_total(pr: &Together) -> f32 {
    match pr.has_several() {
        true => BEFORE_A_TOTAL + DIGIT * pr.words.len() as f32,
        false => 0.,
    }
}

fn has_well(node: &Node) -> bool {
    let has_something = !node.files.is_empty() || !node.body.is_empty();
    has_something && node.asks.is_none() && !node.is_quiet()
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

impl Card {
    pub fn of(node: &Node, window: &Window) -> Self {
        let (normal, bold) = (FontWeight::NORMAL, FontWeight::SEMIBOLD);
        let width = wide(node);
        let room = width - 2. * AROUND;
        let title_room = room_for_a_title(node);
        let mut card = Self {
            title: TITLE.lines(&node.title, title_room, bold, window),
            ..Self::default()
        };
        if says_detail(node) {
            card.detail = DETAIL.lines(node.line(), title_room, normal, window);
        }
        let head = TITLE.tall(&card.title) + DETAIL.tall(&card.detail);
        let mut height = 2. * AROUND + TILE.max(head);
        if let Some(asks) = &node.asks {
            card.question = QUESTION.lines(node.question(), room, normal, window);
            height += 2. * ABOVE_A_PART + QUESTION.tall(&card.question);
            height += answers_height(asks, room, window);
        }
        if has_well(node) {
            let room = room - 2. * WELL_SIDES;
            let files = node.files.iter().rev().take(FILES_SHOWN);
            let files = files.map(|file| {
                let name = file.path.rsplit(['/', '\\']).next();
                FILE.cut(
                    name.unwrap_or(&file.path),
                    room - AMOUNTS,
                    (MONO, normal),
                    window,
                )
            });
            card.files = files.collect();
            if !node.body.is_empty() {
                card.body = BODY.lines(&node.body, room, normal, window);
            }
            height += ABOVE_A_PART + 2. * WELL + FILE.tall(&card.files) + BODY.tall(&card.body);
        }
        if !node.plan.is_empty() {
            height += ABOVE_A_PART + BAR;
        }
        card.size = Sized { width, height };
        card
    }
}

fn says_detail(node: &Node) -> bool {
    !node.line().is_empty() && node.asks.is_none()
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

pub fn tile(kind: Kind, z: f32, look: &Look) -> Div {
    let colour = colour(kind, look);
    let wide = TILE * z;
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
    let icon = |name, colour| ui::icon(name).size(px(MARK * z)).text_color(colour);
    let dot = |colour| ui::icon("dot").size(px(9. * z)).text_color(colour);
    let mark = match node.is {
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
        _ if node.is_quiet() => mix(look.ink, look.raise, QUIET),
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
        let (node, its, placed) = (&scene.nodes[at], &scene.cards[at], scene.placed[at]);
        let z = view.zoom;
        let (left, top) = view.shows((placed.left, placed.top));
        let is_picked = self.canvas(key).picked.as_ref() == Some(&node.id);
        let ground = ground(node, is_picked, &look);
        let id = |what: &str| SharedString::from(format!("{what}-{key}-{}", node.id));
        let (wide, tall) = (placed.width * z, placed.height * z);
        let card = div()
            .id(id("card"))
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(wide))
            .h(px(tall))
            .px(px(AROUND * z))
            .py(px(AROUND * z))
            .rounded(px(ROUND * z))
            .bg(ground)
            .text_color(look.text)
            .child(self.render_head(node, its, z, id("mark"), &look, cx))
            .child(self.render_body(node, its, z, key, window, cx));
        let does_something = node.has_details() || node.open.is_some();
        let card = card.when(does_something, |card| {
            let over = mix(ground, look.text, OVER);
            self.opens(card.hover(|style| style.bg(over)), node, key, cx)
        });
        card.into_any_element()
    }

    fn opens(
        &self,
        card: Stateful<Div>,
        node: &Node,
        key: &SharedString,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let look = look(cx);
        let (key, id) = (key.clone(), node.id.clone());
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
                    (_, Some(open)) => shell.look_at(open.clone(), &None, window, cx),
                    _ => shell.picks_a_card(&key, Some(&id), cx),
                }
            }))
    }

    fn render_head(
        &self,
        node: &Node,
        its: &Card,
        z: f32,
        id: SharedString,
        look: &Look,
        cx: &App,
    ) -> Div {
        let is_quiet = node.is_quiet();
        let tile = tile(node.kind, z, look);
        div()
            .flex()
            .gap(px(BESIDE * z))
            .items_start()
            .child(tile.when(is_quiet, |tile| tile.opacity(QUIET_TILE)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(its.detail.is_empty(), |it| {
                        it.min_h(px(TILE * z)).flex().flex_col().justify_center()
                    })
                    .child(TITLE.says(&its.title, z).map(|title| match is_quiet {
                        true => title.text_color(look.quiet),
                        false => title.font_weight(FontWeight::SEMIBOLD),
                    }))
                    .child(DETAIL.says(&its.detail, z).text_color(look.quiet)),
            )
            .children(node.pr.as_ref().map(|pr| {
                let icon = ui::pr(pr.icon, pr.tone, look).size(px(MARK * z));
                let total = pr.has_several().then(|| {
                    div()
                        .w(px((room_for_a_total(pr) - BEFORE_A_TOTAL) * z))
                        .text_size(px(DETAIL.size * z))
                        .line_height(px(MARK * z))
                        .text_color(look.quiet)
                        .font_features(ui::even_digits())
                        .child(pr.words.clone())
                });
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(BEFORE_A_TOTAL * z))
                    .mt(px(3. * z))
                    .child(icon)
                    .children(total)
            }))
            .children(has_mark(node).then(|| {
                div()
                    .id(id)
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(MARK * z))
                    .mt(px(3. * z))
                    .child(mark(node, z, look, cx))
            }))
    }

    fn render_body(
        &self,
        node: &Node,
        its: &Card,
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
                let question = QUESTION.says(&its.question, z).mt(px(ABOVE_A_PART * z));
                let answers = self.render_answers(asks, &node.id, (room, z), key, window, cx);
                div()
                    .child(question)
                    .child(answers.mt(px(ABOVE_A_PART * z)))
            }))
            .children(has_well(node).then(|| render_well(node, its, z, &look)))
            .children(
                (!node.plan.is_empty()).then(|| plan_bar(node, z, &look).mt(px(ABOVE_A_PART * z))),
            )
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
                div()
                    .text_size(px(BODY.size * z))
                    .line_height(px(CHOICE * z))
                    .truncate()
                    .child(answer.clone())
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
                let key = key.clone();
                let choice =
                    button(answer.clone(), at).on_click(cx.listener(move |shell, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(canvas) = shell.canvas_mut(&key) {
                            canvas.keeps = Keeps::Still;
                        }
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

pub fn render_file(name: &str, added: u32, removed: u32, z: f32, look: &Look) -> Div {
    let amount = |sign: &str, many: u32, colour| {
        (many > 0).then(|| div().text_color(colour).child(format!("{sign}{many}")))
    };
    div()
        .flex()
        .gap(px(7. * z))
        .h(px(FILE.line * z))
        .font_family(MONO)
        .text_size(px(FILE.size * z))
        .line_height(px(FILE.line * z))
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

fn render_well(node: &Node, its: &Card, z: f32, look: &Look) -> Div {
    let files = node.files.iter().rev().zip(&its.files);
    let files = files.map(|(file, name)| render_file(name, file.added, file.removed, z, look));
    div()
        .mt(px(ABOVE_A_PART * z))
        .px(px(WELL_SIDES * z))
        .py(px(WELL * z))
        .rounded(px(8. * z))
        .bg(mix(look.raise, look.text, 0.06))
        .children(files)
        .child(BODY.says(&its.body, z))
}
