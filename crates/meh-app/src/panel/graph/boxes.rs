use super::{
    CHOICE_TINT, GAP, MARK, OVER_A_CHOICE, SMALL, asks_on, ground, pull_request, step_icon,
};
use crate::{
    look::{look, mix},
    names::Named as _,
    shell::{At, Shell},
    ui::{self, Ring as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::graph::{Card, Is, Placed};
use meh_proto::id::ThreadId;

pub const CHOICE: f32 = 24.;
pub const CHOICE_SIDES: f32 = 9.;
const SIDES: f32 = 10.;
const ABOVE: f32 = 6.;
const HEAD: f32 = 18.;
const TEXT: f32 = 18.;
const SMALL_TEXT: f32 = 16.;
const STEP: f32 = 17.;
const BETWEEN: f32 = 2.;
const BEFORE_CHOICES: f32 = 6.;
const BETWEEN_CHOICES: f32 = 5.;
const STEP_ICON: f32 = 12.;
const FOLD: f32 = 16.;
const TO_THREAD: f32 = 18.;
const OVER: f32 = 0.05;

#[derive(Debug, PartialEq)]
enum Part {
    Words(String, usize),
    Small(String, usize),
    Line(String),
    Strip,
    Steps,
    Choices(Vec<Vec<usize>>),
    Write,
}

impl Part {
    fn height(&self, card: &Card) -> f32 {
        match self {
            Self::Words(_, lines) => *lines as f32 * TEXT,
            Self::Small(_, lines) => *lines as f32 * SMALL_TEXT,
            Self::Line(_) => SMALL_TEXT,
            Self::Strip => STEP,
            Self::Steps => card.steps.len() as f32 * STEP,
            Self::Choices(rows) => {
                let gaps = rows.len().saturating_sub(1) as f32 * BETWEEN_CHOICES;
                rows.len() as f32 * CHOICE + gaps + BEFORE_CHOICES
            }
            Self::Write => CHOICE + BEFORE_CHOICES,
        }
    }
}

fn lines_of(words: &str, size: Pixels, room: f32, window: &Window) -> usize {
    let run = TextRun {
        len: words.len(),
        font: font(crate::look::SANS),
        color: black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let words = SharedString::from(words.to_owned());
    let system = window.text_system();
    let shaped = system.shape_text(words, size, &[run], Some(px(room)), None);
    let lines = shaped.iter().flatten();
    let lines = lines.map(|line| line.wrap_boundaries().len() + 1).sum();
    std::cmp::max(lines, 1)
}

fn parts(card: &Card, is_open: bool, width: f32, window: &Window) -> Vec<Part> {
    let room = width - 2. * SIDES;
    let mut parts = vec![];
    let small = |words: &str| {
        let lines = lines_of(words, SMALL, room, window);
        Part::Small(words.to_owned(), lines)
    };
    let text = card.asks_or_says(is_open);
    if !text.is_empty() {
        parts.push(match card.is {
            Is::Asks => {
                let lines = lines_of(text, ui::CONTROL, room, window);
                Part::Words(text.to_owned(), lines)
            }
            Is::Failed | Is::Waits => small(text),
            _ => Part::Line(text.to_owned()),
        });
    }
    let is_going = card.is == Is::Going;
    if !card.steps.is_empty() && (is_going || is_open) {
        parts.push(if is_open { Part::Steps } else { Part::Strip });
    }
    if let Some(asks) = &card.asks {
        parts.push(match &asks.answered {
            Some(answer) => Part::Line(answer.clone()),
            None if asks.choices.is_empty() => Part::Write,
            None => Part::Choices(in_rows(&asks.choices, room, window)),
        });
    }
    if is_open && !card.more.is_empty() {
        parts.push(small(&card.more));
    }
    if is_open && !card.when.is_empty() {
        parts.push(Part::Line(card.when.clone()));
    }
    parts
}

fn in_rows(choices: &[String], room: f32, window: &Window) -> Vec<Vec<usize>> {
    let mut rows: Vec<Vec<usize>> = vec![];
    let mut left = 0.;
    for (at, choice) in choices.iter().enumerate() {
        let words = ui::width_of(choice, SMALL, FontWeight::NORMAL, window);
        let width = words + 2. * CHOICE_SIDES;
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

fn above(card: &Card, parts: &[Part]) -> f32 {
    if card.is.is_a_line() && parts.is_empty() {
        3.
    } else {
        ABOVE
    }
}

pub fn height(card: &Card, is_open: bool, width: f32, window: &Window) -> f32 {
    let parts = parts(card, is_open, width, window);
    let its = parts.iter().map(|part| part.height(card) + BETWEEN);
    2. * above(card, &parts) + HEAD + its.sum::<f32>()
}

impl Shell {
    pub(super) fn render_box(
        &self,
        card: &Card,
        is_open: bool,
        placed: &Placed,
        key: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let id = |what: &str| SharedString::from(format!("{what}-{key}-{}", card.id));
        let parts = parts(card, is_open, placed.width, window);
        let above = above(card, &parts);
        let weight = match card.state.is_for_you() {
            true => FontWeight::SEMIBOLD,
            false => FontWeight::NORMAL,
        };
        let pr = pull_request(card.pr.as_ref(), &look);
        let shows_way = is_open || card.asks.is_some();
        let is_elsewhere = |thread: &ThreadId| self.at != At::Thread(*thread);
        let way = card.thread.filter(is_elsewhere).filter(|_| shows_way);
        let taken = [
            (true, MARK + GAP),
            (card.is_helper, STEP_ICON + GAP),
            (pr.is_some(), STEP_ICON + GAP),
            (way.is_some(), TO_THREAD + GAP),
            (placed.is_folded.is_some(), FOLD + GAP),
        ];
        let taken = taken.iter().filter(|(is, _)| *is);
        let taken: f32 = taken.map(|(_, wide)| wide).sum();
        let room = placed.width - 2. * SIDES;
        let is_cut = ui::width_of(&card.title, ui::CONTROL, weight, window) > room - taken;
        let whole = is_cut.then(|| ui::tip_in_list(card.title.clone(), &self.holes));
        let is_over = card.is.is_a_line() && card.state == meh_proto::thread::State::Quiet;
        let head = div()
            .flex()
            .items_center()
            .gap(px(GAP))
            .h(px(HEAD))
            .font_weight(weight)
            .text_size(ui::CONTROL)
            .line_height(px(HEAD))
            .when(is_over, |head| head.text_color(look.quiet))
            .child(self.card_mark(card, placed.hides, key, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(card.title.clone()),
            )
            .children(card.is_helper.then(|| {
                div()
                    .id(id("helper"))
                    .tooltip(ui::tip_in_list("Helper", &self.holes))
                    .child(ui::icon("bot").size(px(STEP_ICON)).text_color(look.faint))
            }))
            .children(pr)
            .children(way.map(|thread| self.goes_to(thread, id("way"), cx)))
            .children(
                placed
                    .is_folded
                    .map(|is_folded| self.render_fold(card, is_folded, key, id("fold"), cx)),
            );
        let body = parts.iter().map(|part| {
            div()
                .mt(px(BETWEEN))
                .h(px(part.height(card)))
                .child(self.render_part(part, card, &id("part"), cx))
        });
        let body: Vec<_> = body.collect();
        let ground = ground(card, &look);
        let line = div()
            .id(id("box"))
            .absolute()
            .left(px(placed.left))
            .top(px(placed.top))
            .w(px(placed.width))
            .h(px(placed.height))
            .px(px(SIDES))
            .py(px(above))
            .rounded(px(8.))
            .when_some(ground, |line, ground| line.bg(ground))
            .when(card.is != Is::Asks, |line| {
                let over = match ground {
                    Some(ground) => mix(ground, look.text, OVER),
                    None => look.hover,
                };
                line.hover(|style| style.bg(over))
            })
            .child(head)
            .children(body)
            .when_some(whole, |line, whole| line.tooltip(whole));
        self.opens_a_card(line, card, is_open, key, cx)
            .into_any_element()
    }

    fn render_fold(
        &self,
        card: &Card,
        is_folded: bool,
        key: &str,
        id: SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let (icon, name) = match is_folded {
            true => ("chevron-right", format!("Show what's below {}", card.title)),
            false => ("chevron-down", format!("Hide what's below {}", card.title)),
        };
        let (view, whose) = (key.to_owned(), card.id.clone());
        div()
            .id(id)
            .role(Role::Button)
            .named(name)
            .aria_expanded(!is_folded)
            .tab_index(0)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(FOLD))
            .rounded(px(4.))
            .hover(|style| style.bg(look.raise_2))
            .ring(look.focus)
            .child(ui::icon(icon).size(px(14.)).text_color(look.quiet))
            .on_click(cx.listener(move |shell, _, _, cx| {
                cx.stop_propagation();
                let folds = shell.folds.entry(view.clone()).or_default();
                folds.insert(whose.clone(), !is_folded);
                cx.notify();
            }))
            .into_any_element()
    }

    fn render_part(
        &self,
        part: &Part,
        card: &Card,
        id: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let small = || {
            div()
                .text_size(SMALL)
                .line_height(px(SMALL_TEXT))
                .text_color(look.quiet)
        };
        match part {
            Part::Words(words, _) => div()
                .text_size(ui::CONTROL)
                .line_height(px(TEXT))
                .child(words.clone())
                .into_any_element(),
            Part::Small(words, _) => small().child(words.clone()).into_any_element(),
            Part::Line(words) => small().truncate().child(words.clone()).into_any_element(),
            Part::Strip => {
                let last = card.steps.len() - 1;
                let icons = card.steps.iter().enumerate().map(|(at, did)| {
                    let colour = if at == last { look.text } else { look.faint };
                    let icon = ui::icon(step_icon(did.kind)).size(px(STEP_ICON));
                    icon.text_color(colour)
                });
                let what = card.steps[last].what.clone();
                small()
                    .flex()
                    .items_center()
                    .h(px(STEP))
                    .gap(px(5.))
                    .children(icons)
                    .child(div().flex_1().min_w_0().truncate().child(what))
                    .into_any_element()
            }
            Part::Steps => {
                let steps = card.steps.iter().enumerate().map(|(at, did)| {
                    let is_going = did.to_ms.is_none() && card.is == Is::Going;
                    let colour = if is_going { look.text } else { look.faint };
                    let icon = ui::icon(step_icon(did.kind)).size(px(STEP_ICON));
                    let what = SharedString::from(did.what.clone());
                    small()
                        .id(SharedString::from(format!("{id}-step-{at}")))
                        .flex()
                        .items_center()
                        .h(px(STEP))
                        .gap(px(6.))
                        .when(is_going, |step| step.text_color(look.text))
                        .child(icon.text_color(colour))
                        .child(div().flex_1().min_w_0().truncate().child(what.clone()))
                        .tooltip(ui::tip_in_list(what, &self.holes))
                });
                let steps: Vec<_> = steps.collect();
                div().children(steps).into_any_element()
            }
            Part::Choices(rows) => {
                let Some((thread, asks)) = card.thread.zip(card.asks.as_ref()) else {
                    return div().into_any_element();
                };
                let mut lines = vec![];
                for row in rows {
                    let mut line = div().flex().gap(px(BETWEEN_CHOICES));
                    for at in row {
                        let id = SharedString::from(format!("{id}-choice-{at}"));
                        let answer = &asks.choices[*at];
                        let whose = (thread, asks.question);
                        let choice = self.answers_with(whose, answer, id, asks_on(&look), cx);
                        line = line.child(choice.max_w_full());
                    }
                    lines.push(line);
                }
                div()
                    .flex()
                    .flex_col()
                    .gap(px(BETWEEN_CHOICES))
                    .pt(px(BEFORE_CHOICES))
                    .children(lines)
                    .into_any_element()
            }
            Part::Write => {
                let Some(thread) = card.thread else {
                    return div().into_any_element();
                };
                let answer = div()
                    .id(SharedString::from(format!("{id}-write")))
                    .role(Role::Button)
                    .named("Answer")
                    .tab_index(0)
                    .flex()
                    .items_center()
                    .h(px(CHOICE))
                    .px(px(CHOICE_SIDES))
                    .rounded(px(6.))
                    .bg(mix(asks_on(&look), look.text, CHOICE_TINT))
                    .text_size(SMALL)
                    .cursor_pointer()
                    .hover(|style| style.bg(mix(asks_on(&look), look.text, OVER_A_CHOICE)))
                    .ring(look.focus)
                    .child("Answer…")
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        cx.stop_propagation();
                        shell.go(At::Thread(thread), window, cx);
                    }));
                div()
                    .flex()
                    .pt(px(BEFORE_CHOICES))
                    .child(answer)
                    .into_any_element()
            }
        }
    }
}
