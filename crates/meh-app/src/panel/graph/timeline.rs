use super::{GAP, MARK, SMALL, pull_request, step_icon};
use crate::{
    look::{Look, look, mix},
    shell::{At, Shell},
    ui,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::graph::{Bar, Card, Is, TimelineLine as Line, Tone, timeline};

const LINE: f32 = 24.;
const AXIS: f32 = 24.;
const AXIS_WITH_SWITCH: f32 = 32.;
const BETWEEN_FAMILIES: f32 = 8.;
const INDENT: f32 = 16.;
const SIDES: f32 = 6.;
const THICK: f32 = 8.;
const THIN: f32 = 2.;
const WORKS: f32 = 0.6;
const LEAST: f32 = 3.;
const FAILED: f32 = 4.;
const NAMES: f32 = 0.36;
const WIDEST_NAMES: f32 = 300.;
const NARROW: f32 = 520.;
const A_TICK: f32 = 90.;
const ROOM_FOR_WORDS: f32 = 80.;
const WIDEST_WORDS: f32 = 560.;

struct Place {
    names: f32,
    bars: f32,
    is_narrow: bool,
}

impl Shell {
    pub(super) fn render_timeline(
        &mut self,
        cards: &[Card],
        key: &str,
        switch: Option<Div>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let room = self.room_in_view(window);
        let is_narrow = room < NARROW;
        let names = (room * if is_narrow { 0.42 } else { NAMES }).min(WIDEST_NAMES);
        let bars = room - names - 2. * SIDES;
        let opens = self.opens.entry(key.to_owned()).or_default().clone();
        let most = (bars / A_TICK).floor().max(1.) as usize;
        let its = timeline(cards, &opens, meh_client::now_ms(), most);
        let label = || {
            div()
                .absolute()
                .whitespace_nowrap()
                .text_size(SMALL)
                .text_color(look.faint)
        };
        let fits = |at: f32| (1. - at) * bars > A_TICK;
        let ticks = its.ticks.iter().filter(|(at, _)| fits(*at));
        let ticks = ticks.map(|(at, words)| label().left(px(at * bars)).child(words.clone()));
        let now = label().right_0().child("now");
        let down = if key.contains('.') {
            0.
        } else {
            (-f32::from(self.scroll_in_view().offset().y)).max(0.)
        };
        let tall = if switch.is_some() {
            AXIS_WITH_SWITCH
        } else {
            AXIS
        };
        let axis = div()
            .absolute()
            .top(px(down))
            .left_0()
            .right_0()
            .flex()
            .items_center()
            .h(px(tall))
            .pb(px(tall - AXIS.max(tall - 4.)))
            .px(px(SIDES))
            .bg(look.ink)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .w(px(names + SIDES))
                    .ml(px(-SIDES))
                    .children(switch),
            )
            .child(
                div()
                    .relative()
                    .w(px(bars))
                    .h(px(18.))
                    .children(ticks)
                    .child(now),
            );
        let marks: Vec<_> = its.ticks.iter().map(|(at, _)| at * bars).collect();
        let grid = marks.iter().map(|at| {
            div()
                .absolute()
                .top(px(tall))
                .bottom_0()
                .left(px(SIDES + names + at))
                .w(px(1.))
                .bg(mix(look.ink, look.line, 0.5))
        });
        let place = Place {
            names,
            bars,
            is_narrow,
        };
        let mut lines = vec![];
        for line in &its.lines {
            let card = &cards[line.card];
            lines.push(self.render_in_time(line, card, key, &place, cx));
        }
        div()
            .relative()
            .flex()
            .flex_col()
            .pt(px(tall))
            .children(grid)
            .children(lines)
            .child(axis)
            .into_any_element()
    }

    fn render_in_time(
        &self,
        line: &Line,
        card: &Card,
        key: &str,
        place: &Place,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Place {
            names,
            bars,
            is_narrow,
        } = *place;
        let look = look(cx);
        let id = |what: &str| SharedString::from(format!("{what}-{key}-{}", card.id));
        let left = line.depth as f32 * INDENT;
        let drawn = div()
            .relative()
            .flex_none()
            .w(px(bars))
            .h(px(LINE))
            .children(line.bars.iter().map(|bar| draw_bar(*bar, bars, &look)));
        let row = |name: Div| {
            div()
                .flex()
                .items_center()
                .h(px(LINE))
                .px(px(SIDES))
                .child(name.flex_none().w(px(names)).pl(px(left)).pr(px(GAP)))
        };
        if let Some(did) = line.step.map(|step| &card.steps[step]) {
            let name = div()
                .flex()
                .items_center()
                .gap(px(GAP))
                .text_size(SMALL)
                .text_color(look.quiet)
                .child(
                    ui::icon(step_icon(did.kind))
                        .size(px(MARK))
                        .text_color(look.faint),
                )
                .child(div().flex_1().min_w_0().truncate().child(did.what.clone()));
            let id = id(&format!("did-{}", did.id));
            return row(name)
                .id(id)
                .child(drawn)
                .tooltip(ui::tip_in_list(did.what.clone(), &self.holes))
                .into_any_element();
        }
        let is_over = card.is.is_a_line() && !card.state.is_for_you();
        let name = div()
            .flex()
            .items_center()
            .gap(px(GAP))
            .text_size(ui::CONTROL)
            .when(card.state.is_for_you(), |name| {
                name.font_weight(FontWeight::SEMIBOLD)
            })
            .when(is_over, |name| name.text_color(look.quiet))
            .child(self.card_mark(card, None, key, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(card.title.clone()),
            )
            .children(
                card.is_helper
                    .then(|| ui::icon("bot").size(px(MARK)).text_color(look.faint)),
            )
            .children(pull_request(card.pr.as_ref(), &look));
        let says = match card.is {
            Is::News | Is::Done => &card.more,
            Is::Failed => &card.text,
            _ => "",
        };
        let ends = line.bars.last().map_or(0., |bar| bar.to * bars) + 8.;
        let has_room = !is_narrow && !says.is_empty() && bars - ends > ROOM_FOR_WORDS;
        let says = has_room.then(|| {
            div()
                .absolute()
                .left(px(ends))
                .right_0()
                .top(px(4.))
                .truncate()
                .text_size(SMALL)
                .line_height(px(16.))
                .text_color(look.quiet)
                .child(says.to_owned())
        });
        let whole = [
            card.title.as_str(),
            card.asks_or_says(true),
            &card.more,
            &card.when,
        ];
        let whole = whole.into_iter().filter(|it| !it.is_empty());
        let whole = whole.collect::<Vec<_>>().join("\n");
        let head = row(name)
            .id(id("line"))
            .rounded(px(6.))
            .hover(|style| style.bg(look.hover))
            .child(drawn.children(says))
            .when(!line.is_open, |head| {
                head.tooltip(ui::tip_in_list(whole, &self.holes))
            });
        let head = self.opens_a_card(head, card, line.is_open, key, cx);
        let more = line
            .is_open
            .then(|| self.render_details_in_time(card, left, &id("more"), cx));
        div()
            .flex()
            .flex_col()
            .when(line.begins_a_family, |it| it.pt(px(BETWEEN_FAMILIES)))
            .child(head)
            .children(more)
            .into_any_element()
    }

    fn render_details_in_time(
        &self,
        card: &Card,
        left: f32,
        id: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let asks = card.is == Is::Asks;
        let words = [card.asks_or_says(true), &card.more].into_iter();
        let words = words.filter(|it| !it.is_empty()).map(|it| {
            div()
                .text_size(if asks { ui::CONTROL } else { SMALL })
                .when(!asks, |it| it.text_color(look.quiet))
                .child(it.to_owned())
        });
        let mut choices = vec![];
        if let Some((thread, asks)) = card.thread.zip(card.asks.as_ref()) {
            match &asks.answered {
                Some(answer) => choices.push(ui::quiet(answer.clone(), cx).into_any_element()),
                None => {
                    for (at, answer) in asks.choices.iter().enumerate() {
                        let id = SharedString::from(format!("{id}-{at}"));
                        let whose = (thread, asks.question);
                        let choice = self.answers_with(whose, answer, id, look.ink, cx);
                        choices.push(choice.max_w_full().into_any_element());
                    }
                }
            }
        }
        let has_choices = !choices.is_empty();
        let way = card
            .thread
            .filter(|thread| self.at != At::Thread(*thread))
            .map(|thread| self.goes_to(thread, SharedString::from(format!("{id}-way")), cx));
        div()
            .ml(px(SIDES + left + MARK + GAP))
            .max_w(px(WIDEST_WORDS))
            .bg(look.ink)
            .flex()
            .flex_col()
            .gap(px(4.))
            .pt(px(2.))
            .pb(px(8.))
            .children(words)
            .when(has_choices, |it| {
                it.child(div().flex().flex_wrap().gap(px(5.)).children(choices))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_size(SMALL)
                    .text_color(look.faint)
                    .child(card.when.clone())
                    .children(way),
            )
            .into_any_element()
    }
}

fn draw_bar(bar: Bar, room: f32, look: &Look) -> Div {
    let faded = |colour| mix(look.ink, colour, 0.45);
    let (colour, thick) = match bar.tone {
        Tone::Worked => (look.branch, THICK),
        Tone::Works => (mix(look.branch, look.quiet, WORKS), THICK),
        Tone::Asked => (faded(look.needs_you), THICK),
        Tone::Asks => (look.needs_you, THICK),
        Tone::Waits => (look.branch, THIN),
        Tone::Failed => (look.failed, THICK),
    };
    let (left, right) = (bar.from * room, bar.to * room);
    let (left, wide) = match bar.tone {
        Tone::Failed => (left, FAILED),
        _ => (left, (right - left).max(LEAST)),
    };
    div()
        .absolute()
        .left(px(left))
        .top(px((LINE - thick) / 2.))
        .w(px(wide))
        .h(px(thick))
        .rounded(px(thick / 3.))
        .bg(colour)
}
