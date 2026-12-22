use super::{
    offers::Take,
    runs_on::{IN_A_DIALOG, mark},
};
use crate::{
    look::look,
    names::{self, Named as _},
    over::{centred, scroll_bar},
    panel::{Permissions, Wants},
    shell::{At, Shell},
    ui::{self, Weight, sentence},
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::{
    connectors,
    extensions::{
        devices::{Lacks, OnceAdded, lacks, once_added, works_somewhere},
        name_of,
        setting_up::{Begins, sets_up},
    },
};
use meh_link::{
    api::{
        extensions::{Check, CheckExtension, ExtensionOn, OfferedExtension, SettingUp, SetupIs},
        todos::What,
    },
    shared::Whose,
};
use meh_proto::{extension::ExtensionId, id::DeviceId};
use std::time::Duration;

const WIDTH: Pixels = px(480.);
const HEIGHT: Pixels = px(364.);
const TOP: Pixels = px(160.);
const AROUND: Pixels = px(16.);
const TALL_ROW: Pixels = px(58.);
const LOOKS_AGAIN: Duration = Duration::from_secs(5);
const LOOKS_AT_LEAST: Duration = Duration::from_secs(60);
const SLOWS_DOWN_BY: u32 = 20;

pub struct Dialog {
    opened: usize,
    id: ExtensionId,
    step: Step,
    trouble: Option<String>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _looks: Option<Task<()>>,
}

enum Step {
    Add {
        offer: Box<OfferedExtension>,
        wants: Box<Wants>,
        is_adding: bool,
    },
    SetUp,
    Fix {
        device: DeviceId,
        is_within: bool,
    },
}

impl Dialog {
    fn shows(&mut self, step: Step) {
        self.step = step;
        self.trouble = None;
        self._looks = None;
        self.scroll = ScrollHandle::new();
    }

    fn fixes(&self) -> Option<(ExtensionId, DeviceId)> {
        match self.step {
            Step::Fix { device, .. } => Some((self.id, device)),
            Step::Add { .. } | Step::SetUp => None,
        }
    }
}

enum Foot {
    Add { is_adding: bool },
    Later,
    Done,
}

fn two_lines(
    lead: AnyElement,
    name: impl Into<SharedString>,
    about: impl Into<SharedString>,
    cx: &App,
) -> Div {
    let about = about.into();
    let words = div()
        .flex_1()
        .min_w_0()
        .child(div().font_weight(FontWeight::MEDIUM).child(name.into()))
        .children((!about.is_empty()).then(|| ui::quiet(about, cx)));
    let lead = div()
        .flex()
        .flex_none()
        .w(px(20.))
        .justify_center()
        .child(lead);
    div()
        .w_full()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(16.))
        .min_h(TALL_ROW)
        .py(px(6.))
        .child(lead)
        .child(words)
}

fn quiet_icon(name: &str, cx: &App) -> AnyElement {
    let icon = ui::icon(name).text_color(look(cx).quiet);
    icon.into_any_element()
}

fn words(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let text = ui::quiet(text, cx).line_height(relative(1.5));
    text.flex_none().pb(px(10.)).into_any_element()
}

impl Shell {
    fn open_extension_dialog(
        &mut self,
        id: ExtensionId,
        step: Step,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.let_go_of_page(cx);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        self.fields.extensions.dialog = Some(Dialog {
            opened: self.next_opened(),
            id,
            step,
            trouble: None,
            focus,
            scroll: ScrollHandle::new(),
            _looks: None,
        });
        self.follow_extension_dialog(window, cx);
        cx.notify();
    }

    pub(super) fn ask_to_add(
        &mut self,
        offer: OfferedExtension,
        wants: Wants,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok(id) = offer.extension.parse() else {
            return;
        };
        let step = Step::Add {
            offer: Box::new(offer),
            wants: Box::new(wants),
            is_adding: false,
        };
        self.open_extension_dialog(id, step, window, cx);
    }

    pub fn set_up_extension(
        &mut self,
        id: ExtensionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_extension_dialog(id, Step::SetUp, window, cx);
    }

    pub fn fix_in_dialog(
        &mut self,
        id: ExtensionId,
        device: DeviceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match &mut self.fields.extensions.dialog {
            Some(dialog) => {
                let is_within = true;
                dialog.shows(Step::Fix { device, is_within });
                dialog.focus.clone().focus(window, cx);
                self.follow_extension_dialog(window, cx);
                cx.notify();
            }
            None => {
                let is_within = false;
                let step = Step::Fix { device, is_within };
                self.open_extension_dialog(id, step, window, cx);
            }
        }
    }

    pub fn close_extension_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let was_open = self.fields.extensions.dialog.take().is_some();
        if was_open {
            self.focus_main(window, cx);
            cx.notify();
        }
        was_open
    }

    pub fn focus_extension_dialog(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let dialog = self.fields.extensions.dialog.as_ref();
        dialog.inspect(|it| it.focus.focus(window, cx)).is_some()
    }

    fn leave_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &mut self.fields.extensions.dialog {
            Some(dialog)
                if matches!(
                    dialog.step,
                    Step::Fix {
                        is_within: true,
                        ..
                    }
                ) =>
            {
                dialog.shows(Step::SetUp);
                dialog.focus.clone().focus(window, cx);
                cx.notify();
            }
            _ => drop(self.close_extension_dialog(window, cx)),
        }
    }

    fn leaves_for_later(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = self.fields.extensions.dialog.as_ref();
        let extension = dialog.map(|dialog| dialog.id);
        self.leave_step(window, cx);
        let is_closed = self.fields.extensions.dialog.is_none();
        let works = |id: &ExtensionId| works_somewhere(&self.hub.read(cx).index, *id);
        if let Some(extension) = extension.filter(|id| is_closed && !works(id)) {
            let whats = vec![What::Extension { extension }];
            self.hub.update(cx, |hub, cx| hub.put_off(whats, cx));
        }
    }

    pub fn couldnt_add_in_dialog(
        &mut self,
        extension: &str,
        why: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let dialog = self.fields.extensions.dialog.as_mut();
        let waits = |it: &&mut Dialog| {
            it.id.as_str() == extension
                && matches!(
                    it.step,
                    Step::Add {
                        is_adding: true,
                        ..
                    }
                )
        };
        let Some(dialog) = dialog.filter(waits) else {
            return false;
        };
        if let Step::Add { is_adding, .. } = &mut dialog.step {
            *is_adding = false;
        }
        dialog.trouble = Some(sentence(why));
        cx.notify();
        true
    }

    pub fn follow_extension_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = &self.hub.read(cx).index;
        let Some(dialog) = &mut self.fields.extensions.dialog else {
            return;
        };
        let id = dialog.id;
        let is_there = index.state.extensions.contains_key(id.as_str());
        let is_on = index.state.has_on(id.as_str());
        let state = index.extension(id.as_str());
        match dialog.step {
            Step::Add {
                is_adding: false, ..
            } => {}
            Step::Add { .. } if !is_there => {}
            Step::Add { .. } => match once_added(index, id) {
                OnceAdded::SetsUp => dialog.shows(Step::SetUp),
                OnceAdded::Waits => {}
                OnceAdded::IsDone => drop(self.close_extension_dialog(window, cx)),
            },
            _ if !is_there => drop(self.close_extension_dialog(window, cx)),
            Step::SetUp => {}
            Step::Fix { device, .. } if !is_on || !state.on.contains_key(&device) => {
                self.leave_step(window, cx);
            }
            Step::Fix { device, .. } => match state.is_on(device) {
                ExtensionOn::Lacks { .. } => self.keeps_looking(cx),
                ExtensionOn::Ready { but: None }
                    if matches!(
                        dialog.step,
                        Step::Fix {
                            is_within: true,
                            ..
                        }
                    ) =>
                {
                    self.leave_step(window, cx);
                }
                ExtensionOn::NotChosen | ExtensionOn::CantRun { .. } => {
                    self.leave_step(window, cx);
                }
                _ => {}
            },
        }
    }

    fn keeps_looking(&mut self, cx: &mut Context<Self>) {
        let dialog = self.fields.extensions.dialog.as_mut();
        let Some(dialog) = dialog.filter(|it| it._looks.is_none()) else {
            return;
        };
        dialog._looks = Some(cx.spawn(async move |shell, cx| {
            let timer = cx.background_executor().clone();
            let since = timer.now();
            loop {
                let so_far = timer.now().duration_since(since) / SLOWS_DOWN_BY;
                timer.timer(so_far.clamp(LOOKS_AGAIN, LOOKS_AT_LEAST)).await;
                let Ok(()) = shell.update(cx, |shell, cx| shell.looks_again(cx)) else {
                    return;
                };
            }
        }));
    }

    fn looks_again(&self, cx: &mut Context<Self>) {
        let dialog = self.fields.extensions.dialog.as_ref();
        let Some((id, device)) = dialog.and_then(Dialog::fixes) else {
            return;
        };
        let index = &self.hub.read(cx).index;
        let state = index.extension(id.as_str());
        let is_idle = state.on.get(&device).is_some_and(|its| {
            let has_stopped = |it: SettingUp| it.is == SetupIs::Stopped;
            let nobody_is_at_it = its.setting_up.is_none_or(has_stopped);
            its.is.lacks().is_some() && its.check != Check::Running && nobody_is_at_it
        });
        if !is_idle || !self.is_online(device, cx) {
            return;
        }
        let Some(link) = self.link(cx) else { return };
        let extension = id.to_string();
        let asked = link.ask(CheckExtension { device, extension });
        cx.spawn(async move |_, _| drop(asked.await)).detach();
    }

    fn adds_it(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.fields.extensions.dialog else {
            return;
        };
        let Step::Add {
            offer, is_adding, ..
        } = &mut dialog.step
        else {
            return;
        };
        if std::mem::replace(is_adding, true) {
            return;
        }
        let offer = (**offer).clone();
        dialog.trouble = None;
        self.take_offers(vec![offer], Take::Add, cx);
    }

    fn starts_an_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = self.fields.extensions.dialog.as_ref();
        let Some((id, device)) = dialog.and_then(Dialog::fixes) else {
            return;
        };
        let index = &self.hub.read(cx).index;
        match sets_up(index, id, device, meh_client::now_ms()) {
            Begins::Starts(start) => {
                self.page.update(cx, |page, cx| {
                    page.with_board(cx, |conversation, board| {
                        conversation.start(board, *start);
                    });
                });
                self.leave_step(window, cx);
            }
            Begins::SignsIn(profile) => {
                self.close_extension_dialog(window, cx);
                self.sign_in_on(device, profile, window, cx);
            }
            Begins::NoProfile => {
                self.close_extension_dialog(window, cx);
                self.add_profile_on(device, window, cx);
            }
            Begins::Cant(why) => {
                if let Some(dialog) = &mut self.fields.extensions.dialog {
                    dialog.trouble = Some(sentence(&why));
                }
            }
        }
        cx.notify();
    }

    fn foot_of(&self, dialog: &Dialog, cx: &App) -> Foot {
        let index = &self.hub.read(cx).index;
        let is_done = match &dialog.step {
            Step::Add { is_adding, .. } => {
                let is_adding = *is_adding;
                return Foot::Add { is_adding };
            }
            Step::SetUp => works_somewhere(index, dialog.id),
            Step::Fix { device, .. } => {
                *index.extension(dialog.id.as_str()).is_on(*device) == ExtensionOn::READY
            }
        };
        match is_done {
            true => Foot::Done,
            false => Foot::Later,
        }
    }

    pub fn render_extension_dialog(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let dialog = self.fields.extensions.dialog.as_ref()?;
        let title = match &dialog.step {
            Step::Add { offer, .. } => format!("Add {}?", offer.name),
            Step::SetUp => {
                let name = name_of(&self.hub.read(cx).index.state, dialog.id);
                format!("Set up {name}")
            }
            Step::Fix { device, .. } => {
                format!("Set up {}", self.hub.read(cx).device_name(*device))
            }
        };
        let is_experimental = matches!(&dialog.step, Step::Add { offer, .. } if offer.experimental);
        let is_within = matches!(
            dialog.step,
            Step::Fix {
                is_within: true,
                ..
            }
        );
        let back = is_within.then(|| {
            ui::icon_button("step-back", "arrow-left", "Back", &self.holes, cx)
                .ml(px(-6.))
                .on_click(cx.listener(|shell, _, window, cx| shell.leave_step(window, cx)))
        });
        let body = match &dialog.step {
            Step::Add { offer, wants, .. } => vec![
                words(format!("{}.", offer.about), cx),
                Permissions::of((**wants).clone()).render(cx),
            ],
            Step::SetUp => self.render_set_up(dialog.id, cx),
            Step::Fix { device, .. } => self.render_fix(dialog.id, *device, cx),
        };
        let foot = self.foot_of(dialog, cx);
        let is_adding = matches!(foot, Foot::Add { is_adding: true });
        let cancel = matches!(foot, Foot::Add { .. }).then(|| {
            let words = if is_adding { "Close" } else { "Cancel" };
            ui::button("leave", words, Weight::Plain, cx).on_click(cx.listener(
                |shell, _, window, cx| {
                    shell.close_extension_dialog(window, cx);
                },
            ))
        });
        let last = match foot {
            Foot::Add { is_adding } => ui::button("agree", "Add", Weight::Main, cx)
                .when(is_adding, |button| button.opacity(0.5))
                .children(names::off(is_adding))
                .children(ui::working(is_adding, Weight::Main, cx))
                .on_click(cx.listener(|shell, _, _, cx| shell.adds_it(cx))),
            Foot::Later => ui::button("leave", "Later", Weight::Plain, cx)
                .on_click(cx.listener(|shell, _, window, cx| shell.leaves_for_later(window, cx))),
            Foot::Done => ui::button("leave", "Done", Weight::Main, cx)
                .on_click(cx.listener(|shell, _, window, cx| shell.leave_step(window, cx))),
        };
        let size = window.viewport_size();
        let height = HEIGHT.min(size.height - AROUND * 2.);
        let top = TOP.min((size.height - height) / 2.);
        let gutter = px(14.);
        let scroll = &dialog.scroll;
        let body = div()
            .id("dialog-body")
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .right(-gutter)
            .pr(gutter)
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(scroll)
            .children(body);
        let body = div().relative().flex_1().min_h_0().child(body).child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .right(-gutter)
                .w(px(5.))
                .child(scroll_bar(scroll)),
        );
        let box_ = ui::popup(cx)
            .id("extension-dialog")
            .role(Role::Dialog)
            .aria_label(title.clone())
            .track_focus(&dialog.focus)
            .w(WIDTH.min(size.width - AROUND * 2.))
            .h(height)
            .p(px(18.))
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .min_h(px(28.))
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .children(back)
                    .child(div().min_w_0().truncate().child(title))
                    .children(is_experimental.then(|| {
                        let mark = ui::experimental(cx);
                        mark.font_weight(FontWeight::NORMAL)
                    })),
            )
            .child(body)
            .children(
                dialog
                    .trouble
                    .as_ref()
                    .or(self.fields.extensions.trouble.as_ref())
                    .map(|why| ui::trouble_line(why, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .gap(px(8.))
                    .pt(px(6.))
                    .children(cancel)
                    .child(last),
            )
            .on_key_down(cx.listener(|shell, event: &KeyDownEvent, window, cx| {
                let enter = event.keystroke.key == "enter" && !event.keystroke.modifiers.modified();
                let dialog = shell.fields.extensions.dialog.as_ref();
                if !enter || !dialog.is_some_and(|it| it.focus.is_focused(window)) {
                    return;
                }
                cx.stop_propagation();
                match dialog.map(|dialog| shell.foot_of(dialog, cx)) {
                    Some(Foot::Add { .. }) => shell.adds_it(cx),
                    Some(Foot::Done) => shell.leave_step(window, cx),
                    Some(Foot::Later) | None => {}
                }
            }))
            .on_mouse_down_out(cx.listener(|shell, _, window, cx| {
                if shell.over.is_none() {
                    shell.close_extension_dialog(window, cx);
                }
            }));
        let box_ = ui::float(box_, ("extension-dialog", dialog.opened), &self.holes, cx);
        let element = ui::shade(cx).child(centred(top, box_));
        Some(deferred(element).with_priority(5).into_any_element())
    }

    fn render_set_up(&self, id: ExtensionId, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut all: Vec<_> = self.sign_in_line(id, cx).into_iter().collect();
        let Some(its) = self.where_it_runs(id, cx) else {
            return all;
        };
        let title = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .min_h(px(36.))
            .child(div().font_weight(FontWeight::MEDIUM).child("Runs on"))
            .child(self.select_where(id, &its, "set-up-runs-on", cx));
        all.push(title.into_any_element());
        let rows = self.device_rows(id, &its, IN_A_DIALOG, cx).into_iter();
        let plain = |row: Stateful<Div>| {
            let row = row.flex_none().bg(transparent_black()).px(px(0.));
            row.into_any_element()
        };
        all.extend(rows.map(plain));
        all
    }

    fn sign_in_line(&self, id: ExtensionId, cx: &mut Context<Self>) -> Option<AnyElement> {
        let index = &self.hub.read(cx).index;
        let account = index.state.extensions.get(id.as_str())?.account()?;
        let whose = Whose::from(id);
        let its = connectors::row_of(index, whose)?;
        let host = account.signs_in_at().to_owned();
        if let Some(words) = self.fields.connectors.how_far_it_is(whose) {
            let ring = ui::spinner(&look(cx));
            let cancel = ui::button("cancel-sign-in", "Cancel", Weight::Plain, cx)
                .on_click(cx.listener(move |shell, _, _, cx| shell.stop_waiting_for(whose, cx)));
            let line = two_lines(ring, words, "", cx).child(cancel);
            return Some(line.into_any_element());
        }
        let line = match its.wants_sign_in {
            None => {
                let words = format!("Signed in to {host}");
                two_lines(quiet_icon("check", cx), words, "", cx)
            }
            Some(_) => {
                let words = format!("Sign in to {host}");
                let sign_in = ui::button("sign-in", "Sign in", Weight::Main, cx)
                    .named(words.clone())
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.sign_in_to_connector(whose, window, cx);
                    }));
                let lead = quiet_icon("log-in", cx);
                two_lines(lead, words, "Opens your browser", cx).child(sign_in)
            }
        };
        Some(line.into_any_element())
    }

    fn render_fix(
        &self,
        id: ExtensionId,
        device: DeviceId,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let hub = self.hub.read(cx);
        let name = hub.device_name(device);
        let state = hub.index.extension(id.as_str());
        let ring = |cx: &App| ui::spinner(&look(cx));
        let status = |lead: AnyElement, text: String, cx: &App| {
            let line = div().flex().flex_none().items_center().gap(px(7.));
            let line = line.min_h(px(36.)).child(lead);
            line.child(ui::quiet(text, cx)).into_any_element()
        };
        let Some(its) = lacks(&hub.index, id, device) else {
            return vec![match state.is_on(device) {
                ExtensionOn::Ready { .. } => {
                    status(quiet_icon("check", cx), format!("{name} is ready"), cx)
                }
                _ => status(ring(cx), format!("Checking {name}"), cx),
            }];
        };
        let mut all = vec![words(its.about.clone(), cx)];
        if let Some(command) = &its.fix.command {
            all.push(self.command_box(command.clone(), cx));
        }
        all.extend(self.agent_line(&its, &name, cx));
        if let Some(yourself) = &its.fix.yourself {
            let about = format!("{yourself}. meh notices once it's there");
            let lead = quiet_icon("terminal", cx);
            all.push(two_lines(lead, "Do it yourself", about, cx).into_any_element());
        }
        let waits = !its.works && (its.fix.setup.is_none() || its.fix.command.is_some());
        if !self.is_online(device, cx) {
            all.push(ui::quiet(format!("{name} is offline"), cx).into_any_element());
        } else if let Some(why) = &its.couldnt_check {
            let line = status(ring(cx), format!("Couldn't check: {why}"), cx);
            all.push(line);
        } else if waits {
            all.push(status(ring(cx), format!("Waiting for {name}"), cx));
        }
        all
    }

    fn agent_line(&self, its: &Lacks, name: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let icon = || quiet_icon("message-square", cx);
        let line = match &its.at_it {
            Some((thread, says)) => {
                let thread = *thread;
                let lead = mark(says.mark, cx).unwrap_or_else(icon);
                let about = format!("In a thread on {name}");
                let open = ui::button("open-agent", "Open", Weight::Main, cx);
                let open = open.on_click(cx.listener(move |shell, _, window, cx| {
                    shell.go(At::Thread(thread), window, cx);
                }));
                two_lines(lead, says.words.clone(), about, cx).child(open)
            }
            None => {
                its.fix.setup.as_ref()?;
                let about = format!("In a thread on {name}. It asks before it installs");
                let line = two_lines(icon(), "Let an agent do it", about, cx);
                let start = ui::button("start-agent", "Start", Weight::Main, cx);
                line.child(start.on_click(cx.listener(|shell, _, window, cx| {
                    shell.starts_an_agent(window, cx);
                })))
            }
        };
        Some(line.into_any_element())
    }
}
