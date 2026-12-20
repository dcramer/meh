use crate::{
    code_boxes,
    hub::Status,
    look::look,
    motion,
    names::Named as _,
    setup::Step,
    shell::Shell,
    toasts,
    ui::{self, Ring as _},
};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    prelude::FluentBuilder as _,
    *,
};
use meh_link::api::members::Waiting;
use meh_proto::id::DeviceId;

pub const WRONG: &str = "That isn't it. Try again.";
pub const WHAT_IT_GETS: &str = "It can then run things on your devices.";

pub struct LettingIn {
    device: DeviceId,
    name: String,
    typed_wrong: u32,
    is_sent: bool,
    trouble: Option<String>,
    field: Entity<InputState>,
}

impl Shell {
    pub fn waiting_at_the_door<'a>(&self, cx: &'a App) -> &'a [Waiting] {
        let hub = self.hub.read(cx);
        match hub.status {
            Status::Online => &hub.board.index.waiting,
            _ => &[],
        }
    }

    pub fn follow_the_door(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_the_new_code(window, cx);
        let waiting = self.waiting_at_the_door(cx).to_vec();
        if let Some(letting) = &mut self.letting_in {
            match waiting.iter().find(|it| it.device == letting.device) {
                Some(its) if its.typed_wrong > letting.typed_wrong => {
                    letting.typed_wrong = its.typed_wrong;
                    (letting.is_sent, letting.trouble) = (false, Some(WRONG.into()));
                    code_boxes::clear(&letting.field, window, cx);
                }
                Some(_) => {}
                None if self.hub.read(cx).status == Status::Online => self.is_let_in(cx),
                None => {}
            }
        }
        let approving = self.hub.read(cx).approving;
        let its = waiting.into_iter().find(|it| Some(it.device) == approving);
        let is_new = |its: &Waiting| {
            let letting = self.letting_in.as_ref();
            letting.is_none_or(|letting| letting.device != its.device)
        };
        if let Some(its) = its.filter(is_new) {
            let field = cx.new(|cx| InputState::new(window, cx));
            cx.subscribe_in(&field, window, |shell, _, event, window, cx| {
                if let InputEvent::Change = event {
                    shell.typed_at_the_door(window, cx);
                }
            })
            .detach();
            if self.is_the_last_used(window, cx) {
                field.update(cx, |field, cx| field.focus(window, cx));
            }
            self.letting_in = Some(LettingIn {
                device: its.device,
                name: its.name,
                typed_wrong: its.typed_wrong,
                is_sent: false,
                trouble: None,
                field,
            });
        }
    }

    fn is_let_in(&mut self, cx: &mut Context<Self>) {
        let devices = &self.hub.read(cx).board.index.state.devices;
        let is_to_come = |it: &LettingIn| it.is_sent && !devices.contains_key(&it.device);
        let Some(letting) = self.letting_in.take_if(|it| !is_to_come(it)) else {
            return;
        };
        if letting.is_sent {
            self.done_unseen(format!("{} connected", letting.name), cx);
        }
    }

    fn typed_at_the_door(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let Some(letting) = self.letting_in.as_mut().filter(|it| !it.is_sent) else {
            return;
        };
        let Some(typed) = code_boxes::typed(&letting.field, window, cx) else {
            if !letting.field.read(cx).value().is_empty() {
                letting.trouble = None;
            }
            return;
        };
        let Ok(code) = typed else {
            letting.trouble = Some(WRONG.into());
            return code_boxes::clear(&letting.field, window, cx);
        };
        (letting.is_sent, letting.trouble) = (true, None);
        let device = letting.device;
        self.hub.update(cx, |hub, cx| hub.added_here(device, cx));
        let Some(link) = self.link(cx) else { return };
        let sent = link.accept_code(code.reveal().to_owned(), Some(device));
        self.ask_either(sent, window, cx, move |shell, accepted, window, cx| {
            let letting = shell.letting_in.as_mut();
            if let Err(why) = accepted
                && let Some(letting) = letting.filter(|it| it.device == device)
            {
                (letting.is_sent, letting.trouble) = (false, Some(why));
                code_boxes::clear(&letting.field, window, cx);
            }
        });
    }

    fn is_asked_for_a_code(&self) -> bool {
        let step = self.setup.as_ref().map(|setup| &setup.step);
        matches!(step, Some(Step::Computer(new)) if new.asks_for_a_code())
    }

    pub fn render_the_door(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.is_asked_for_a_code() {
            return vec![];
        }
        let waiting = self.waiting_at_the_door(cx).to_vec();
        waiting
            .into_iter()
            .map(|its| self.render_waiting(its, window, cx))
            .collect()
    }

    fn render_waiting(&self, its: Waiting, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let paper = look.other_way_round();
        let Waiting { device, name, .. } = its;
        let letting = self.letting_in.as_ref().filter(|it| it.device == device);
        let title = match letting {
            Some(_) => format!("Code on {name}"),
            None => format!("Let {name} in?"),
        };
        let button = |id: &'static str, words: &'static str, is_main: bool| {
            div()
                .id((id, device.as_u128() as u64))
                .role(Role::Button)
                .named(format!("{words}: {name}"))
                .tab_index(0)
                .flex()
                .items_center()
                .h(px(28.))
                .px(px(12.))
                .rounded(px(6.))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .ring(paper.focus)
                .map(|button| match is_main {
                    true => button.bg(look.ink).text_color(look.text),
                    false => button.bg(paper.raise_3).hover(|style| style.bg(paper.pick)),
                })
                .child(words)
        };
        let content = match letting {
            Some(letting) => {
                let boxes = code_boxes::render(&letting.field, &look, true, window, cx);
                let trouble = letting.trouble.clone();
                let trouble = trouble.map(|why| div().text_color(paper.failed).child(why));
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .when(letting.is_sent, |code| code.opacity(0.5))
                    .child(boxes)
                    .children(trouble)
            }
            None => {
                let gets = div().text_color(paper.quiet).child(WHAT_IT_GETS);
                let approve = button("approve", "Approve", true).on_click(cx.listener(
                    move |shell, _, _, cx| {
                        shell.hub.update(cx, |hub, cx| hub.approve(device, cx));
                    },
                ));
                let not_mine = button("not-mine", "Not mine", false).on_click(cx.listener(
                    move |shell, _, _, cx| {
                        shell.hub.update(cx, |hub, _| hub.turn_away(device));
                    },
                ));
                let buttons = div().flex().gap(px(6.)).child(approve).child(not_mine);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(gets)
                    .child(buttons)
            }
        };
        let not_now = letting.is_some().then(|| {
            div()
                .id("not-now")
                .role(Role::Button)
                .named("Close")
                .tab_index(0)
                .flex()
                .items_center()
                .justify_center()
                .size(px(22.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|style| style.bg(paper.raise_3))
                .ring(paper.focus)
                .child(ui::icon("x").size(px(14.)).text_color(paper.quiet))
                .on_click(cx.listener(|shell, _, window, cx| {
                    shell.letting_in = None;
                    shell.hub.update(cx, |hub, _| hub.approving = None);
                    shell.focus_main(window, cx);
                    cx.notify();
                }))
        });
        let head = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .children(not_now);
        let id = SharedString::from(format!("door-{device}"));
        let card = toasts::card(&look)
            .id(id.clone())
            .relative()
            .occlude()
            .role(Role::Alert)
            .flex_col()
            .items_start()
            .child(head)
            .child(content);
        div()
            .relative()
            .child(self.holes.record())
            .child(motion::arrive(card, id, motion::USUAL, cx))
            .into_any_element()
    }
}
