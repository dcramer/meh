use super::Keeps;
use super::{
    cards::{colour, mark, plan_bar, render_file, tile},
    tools::picks_an_icon,
};
use crate::{
    look::{Look, look, mix},
    names,
    shell::{At, Shell},
    ui,
};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    compose,
    corners::Bubble,
    drafts::Of,
    graph::{Is, Kind, Node},
    words,
};
use meh_link::api::threads::AnswerQuestion;
use meh_proto::{
    event::{PlanStatus, StepKind},
    gist,
    id::ThreadId,
    thread::Did,
};

const WIDE: f32 = 300.;
const EDGE: f32 = 8.;
const TIGHT: f32 = 460.;
const ROW: f32 = 26.;
const A_SECOND: u64 = 1000;
const A_MINUTE: u64 = 60 * A_SECOND;

fn kind_of(did: &Did) -> Kind {
    match did.kind {
        StepKind::Read | StepKind::Search => Kind::Reads,
        StepKind::Edit => Kind::Edits,
        StepKind::Run => Kind::Runs,
        StepKind::Other => Kind::Uses,
    }
}

fn long(did: &Did) -> String {
    let Some(to) = did.to_ms else {
        return "now".to_owned();
    };
    match to.saturating_sub(did.from_ms) {
        ms if ms < A_SECOND => String::new(),
        ms if ms < A_MINUTE => format!("{}s", ms / A_SECOND),
        ms => format!("{}m", ms / A_MINUTE),
    }
}

fn bubble(text: String, look: &Look) -> Div {
    let Bubble { corner, side, over } = Bubble::DESKTOP;
    div().mt(px(10.)).flex().justify_end().child(
        div()
            .max_w(relative(0.9))
            .px(px(side))
            .py(px(over))
            .rounded(px(corner))
            .bg(mix(look.raise_2, look.text, 0.12))
            .child(text),
    )
}

fn reply_to(thread: ThreadId) -> Of {
    let on = "graph".to_owned();
    Of::Field { thread, on }
}

impl Shell {
    fn room_for_details(&self, key: &str) -> f32 {
        let bounds = self.canvas(key).bounds.get();
        let room = bounds.map_or(WIDE, |bounds| f32::from(bounds.size.width));
        match room < TIGHT {
            true => room - 2. * EDGE,
            false => WIDE,
        }
    }

    pub(super) fn picks_a_card(&mut self, key: &str, id: Option<&str>, cx: &mut Context<Self>) {
        let taken = self.room_for_details(key) + EDGE;
        let Some(canvas) = self.canvas_mut(key) else {
            return;
        };
        canvas.picked = id
            .filter(|id| canvas.picked.as_deref() != Some(id))
            .map(str::to_owned);
        if let (Some(id), Some(bounds)) = (canvas.picked.clone(), canvas.bounds.get()) {
            canvas.keeps = Keeps::Still;
            canvas.brings_near(&id, bounds.size, taken);
        }
        cx.notify();
    }

    pub(super) fn writes(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let field = self.reply_field(key, window, cx);
        field.update(cx, |field, cx| field.focus(window, cx));
    }

    fn reply_field(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(field) = &self.canvas(key).reply {
            return field.clone();
        }
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("Reply"));
        let whose = key.to_owned();
        cx.subscribe_in(&field, window, move |shell, field, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                shell.replies(&whose, window, cx);
            }
            if matches!(event, InputEvent::Change) {
                shell.reply_changed(&whose, field, cx);
            }
        })
        .detach();
        if let Some(canvas) = self.canvas_mut(key) {
            canvas.reply = Some(field.clone());
        }
        field
    }

    fn reply_changed(&mut self, key: &str, field: &Entity<InputState>, cx: &mut Context<Self>) {
        let field = field.read(cx);
        let to = self.canvas(key).replies_to;
        let Some(of) = to.filter(|_| !field.is_composing()).map(reply_to) else {
            return;
        };
        let typed = field.value().to_string();
        let draft = self.hub.read(cx).drafts().text(&of);
        let text = compose::catches_up(draft, &self.canvas(key).shown, &typed);
        if text != typed {
            cx.notify();
        }
        if let Some(canvas) = self.canvas_mut(key) {
            canvas.shown = typed;
        }
        self.hub.update(cx, |hub, cx| hub.types(&of, &text, cx));
    }

    fn shows_reply(
        &mut self,
        key: &str,
        thread: ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let field = self.reply_field(key, window, cx);
        let is_another = self.canvas(key).replies_to != Some(thread);
        if field.read(cx).is_composing() && !is_another {
            return field;
        }
        let of = reply_to(thread);
        let text = self.hub.read(cx).drafts().text(&of).to_owned();
        if *field.read(cx).value() != *text {
            field.update(cx, |field, cx| field.set_value(text.clone(), window, cx));
        }
        if let Some(canvas) = self.canvas_mut(key) {
            (canvas.replies_to, canvas.shown) = (Some(thread), text);
        }
        field
    }

    fn replies(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let canvas = self.canvas(key);
        let node = canvas.picked().cloned();
        let field = canvas.reply.clone();
        let Some((node, field)) = node.zip(field) else {
            return;
        };
        let text = field.read(cx).value().trim().to_owned();
        let Some(thread) = node.thread.filter(|_| !text.is_empty()) else {
            return;
        };
        let of = reply_to(thread);
        let asks = node.asks.filter(|asks| asks.answered.is_none());
        match asks {
            Some(asks) => {
                let asked = AnswerQuestion {
                    thread,
                    question: asks.question,
                    answer: text,
                };
                self.hub
                    .update(cx, |hub, cx| hub.replies(asked, of.clone(), cx));
            }
            None => {
                let written = self.hub.read(cx).drafts().written(&of, &text, &[]);
                let Ok(written) = written else { return };
                let sent = gist::asked(&written.content);
                self.say_to(thread, written, cx);
                if let Some(canvas) = self.canvas_mut(key) {
                    canvas.sent = Some((thread, sent));
                }
            }
        }
        self.shows_reply(key, thread, window, cx);
        cx.notify();
    }

    pub(super) fn node_details(
        &mut self,
        key: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let node = self.canvas(key).picked()?.clone();
        let look = look(cx);
        let width = self.room_for_details(key);
        let field = node
            .thread
            .map(|thread| self.shows_reply(key, thread, window, cx));
        let took = node.took(meh_client::now_ms());
        let title = node.title.clone();
        let small = |id: &str, icon: &'static str, label: &'static str| {
            let id = SharedString::from(format!("{id}-{key}"));
            let button = ui::icon_button(id, icon, label, &self.holes, cx);
            button.size(px(24.))
        };
        let way = node.thread.map(|thread| {
            small("way", "arrow-up-right", "Open the thread").on_click(
                cx.listener(move |shell, _, window, cx| shell.go(At::Thread(thread), window, cx)),
            )
        });
        let shut =
            small("shut", "x", "Close (Esc)").on_click(self.on(key, cx, |shell, key, _, cx| {
                shell.picks_a_card(key, None, cx)
            }));
        let head = div()
            .flex()
            .flex_none()
            .items_start()
            .gap(px(9.))
            .child(tile(node.kind, 1., &look))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(14.))
                            .line_height(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(look.quiet)
                            .child(mark(&node, 0.9, &look, cx))
                            .child(took),
                    ),
            )
            .child(div().flex().children(way).child(shut));
        let body = match node.thread {
            Some(thread) => self.about_a_thread(&node, thread, width, key, window, cx),
            None => self.about_a_step(&node, key, cx),
        };
        let panel = div()
            .id(SharedString::from(format!("details-{key}")))
            .absolute()
            .top(px(EDGE))
            .right(px(EDGE))
            .bottom(px(EDGE))
            .w(px(width))
            .flex()
            .flex_col()
            .p(px(12.))
            .rounded(px(12.))
            .bg(look.raise_2)
            .occlude()
            .cursor(CursorStyle::Arrow)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(head)
            .child(
                div()
                    .id(SharedString::from(format!("about-{key}-{}", node.id)))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .child(body),
            )
            .children(field.map(|field| {
                div().flex_none().pt(px(10.)).child(names::field(
                    "Reply",
                    ui::input(&field).raised().aria_label("Reply"),
                ))
            }));
        Some(panel.into_any_element())
    }

    fn about_a_step(&self, node: &Node, key: &SharedString, cx: &App) -> Div {
        let look = look(cx);
        let part = || div().mt(px(10.));
        let files = node.files.iter().rev();
        let files = files.map(|file| {
            let name = file.path.clone();
            render_file(&name, file.added, file.removed, 1.1, &look)
        });
        let files: Vec<_> = files.collect();
        let earlier = (node.earlier > 0).then(|| {
            let steps = words::count(u64::from(node.earlier), "earlier step");
            div()
                .h(px(ROW))
                .line_height(px(ROW))
                .text_size(px(12.5))
                .text_color(look.quiet)
                .child(steps)
        });
        let steps = node.steps.iter().enumerate().map(|(at, did)| {
            let kind = kind_of(did);
            let words = did.about.clone().unwrap_or_else(|| did.what.clone());
            let is_failed = did.failed;
            let icon = ui::icon(picks_an_icon(kind)).size(px(13.));
            div()
                .id(SharedString::from(format!("did-{key}-{}-{at}", node.id)))
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(ROW))
                .text_size(px(12.5))
                .tooltip(ui::tip_in_list(did.what.clone(), &self.holes))
                .child(icon.text_color(match is_failed {
                    true => look.failed,
                    false => colour(kind, &look),
                }))
                .child(div().flex_1().min_w_0().truncate().child(words))
                .child(div().text_color(look.quiet).child(long(did)))
        });
        let steps: Vec<_> = steps.collect();
        let asked = Some(node.asked.clone()).filter(|text| !text.is_empty());
        div()
            .children(asked.map(|text| bubble(text, &look)))
            .when(!node.detail.is_empty() && node.steps.is_empty(), |it| {
                it.child(part().text_color(look.quiet).child(node.detail.clone()))
            })
            .when(!node.body.is_empty(), |it| {
                it.child(part().child(node.body.clone()))
            })
            .when(!files.is_empty(), |it| it.child(part().children(files)))
            .child(part().children(earlier).children(steps))
    }

    fn about_a_thread(
        &self,
        node: &Node,
        thread: ThreadId,
        width: f32,
        key: &SharedString,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let look = look(cx);
        let part = || div().mt(px(10.));
        let trail = self.graphs.trails.get(&thread);
        let asked = trail.and_then(|trail| trail.asks.last());
        let asked = asked.map(|ask| ask.text.clone());
        let asked = asked.filter(|text| !text.is_empty());
        let sent = self.canvas(key).sent.as_ref();
        let sent = sent.filter(|(to, text)| *to == thread && Some(text) != asked.as_ref());
        let sent = sent.map(|(_, text)| bubble(text.clone(), &look));
        let answer = trail.and_then(|trail| trail.answer.clone());
        let summary = self.hub.read(cx).index.threads.get(&thread);
        let said = summary.and_then(|listed| listed.summary.said.clone());
        let answer = answer.or(said).filter(|_| node.asks.is_none());
        let answers = node.asks.as_ref().map(|asks| {
            let room = (width - 24., 1.);
            let id = format!("details-{}", node.id);
            div().child(part().child(node.question().to_owned())).when(
                !asks.choices.is_empty() || asks.answered.is_some(),
                |it| {
                    let answers = self.render_answers(asks, &id, room, key, window, cx);
                    it.child(answers.mt(px(9.)))
                },
            )
        });
        let plan = node.plan.iter().map(|step| {
            div()
                .py(px(3.))
                .text_size(px(12.5))
                .text_color(match step.status {
                    PlanStatus::Doing => look.text,
                    _ => look.quiet,
                })
                .when(step.status == PlanStatus::Done, |it| it.line_through())
                .child(step.text.clone())
        });
        let plan: Vec<_> = plan.collect();
        let earlier = trail.map_or(0, |trail| trail.earlier);
        let earlier = (earlier > 0).then(|| words::count(u64::from(earlier), "earlier step"));
        let waits = (node.is == Is::Waits || node.is == Is::Failed) && !node.detail.is_empty();
        div()
            .when(!plan.is_empty(), |it| {
                it.child(plan_bar(node, 1., &look).mt(px(12.)))
                    .child(div().mt(px(6.)).children(plan))
            })
            .when(waits, |it| {
                it.child(part().text_color(look.quiet).child(node.detail.clone()))
            })
            .children(asked.map(|text| bubble(text, &look)))
            .children(answer.map(|answer| part().child(answer)))
            .children(earlier.map(|steps| part().text_color(look.quiet).child(steps)))
            .children(answers)
            .children(sent)
    }
}
