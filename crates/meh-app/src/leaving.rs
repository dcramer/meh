use crate::{
    hub::{Hub, hub},
    look::look,
    motion,
    names::Named as _,
    over::{Over, centred},
    shell::Shell,
    ui::{self, Weight},
};
use gpui_kit::*;
use meh_client::{builds::Percent, words};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leaving {
    Quit,
    RestartToUpdate,
}

impl Leaving {
    fn then(self) -> &'static str {
        match self {
            Self::Quit => "meh closes when that's done.",
            Self::RestartToUpdate => "meh restarts when that's done.",
        }
    }

    fn anyway(self) -> &'static str {
        match self {
            Self::Quit => "Close anyway",
            Self::RestartToUpdate => "Restart anyway",
        }
    }
}

pub fn quit(cx: &mut App) {
    let hub = hub(cx);
    let leaves = hub.update(cx, |hub, cx| hub.leave(Leaving::Quit, cx));
    if leaves {
        return;
    }
    match cx.active_window().or_else(|| cx.windows().first().copied()) {
        Some(window) => {
            let _ = window.update(cx, |_, window, _| window.activate_window());
        }
        None => Shell::open(None, cx),
    }
}

pub fn may_close(cx: &mut App) -> bool {
    let quits = cfg!(not(target_os = "macos")) && cx.windows().len() == 1;
    let hub = hub(cx);
    !quits || !hub.update(cx, |hub, cx| hub.wait_to_leave(Leaving::Quit, cx))
}

impl Hub {
    pub fn leave(&mut self, how: Leaving, cx: &mut Context<Self>) -> bool {
        let waits = self.wait_to_leave(how, cx);
        if !waits {
            self.leave_now(how, cx);
        }
        !waits
    }

    fn wait_to_leave(&mut self, how: Leaving, cx: &mut Context<Self>) -> bool {
        let waits = self.updates.builds.is_sending();
        if waits {
            self.leaving = Some(how);
            cx.notify();
        }
        waits
    }

    pub fn leave_if_done(&mut self, cx: &mut Context<Self>) {
        if !self.updates.builds.is_sending() {
            self.leave_anyway(cx);
        }
    }

    fn leave_anyway(&mut self, cx: &mut Context<Self>) {
        if let Some(how) = self.leaving.take() {
            self.leave_now(how, cx);
            cx.notify();
        }
    }

    fn leave_now(&mut self, how: Leaving, cx: &mut Context<Self>) {
        match how {
            Leaving::Quit => cx.quit(),
            Leaving::RestartToUpdate => self.restart_to_update(cx),
        }
    }

    pub fn stay(&mut self, cx: &mut Context<Self>) {
        self.leaving = None;
        self.send_builds(cx);
        cx.notify();
    }
}

impl Shell {
    pub fn show_leaving(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_leaving = self.hub.read(cx).leaving.is_some();
        let is_shown = matches!(self.over, Some(Over::Leaving { .. }));
        if is_leaving && !is_shown {
            self.let_go_of_page(cx);
            self.list_focus.focus(window, cx);
            let opened = self.next_opened();
            self.over = Some(Over::Leaving { opened });
        } else if is_shown && !is_leaving {
            self.over = None;
            self.focus_main(window, cx);
        }
    }

    pub fn render_leaving(&self, opened: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let look = look(cx);
        let hub = self.hub.read(cx);
        let how = hub.leaving?;
        let sending = hub.updates.builds.sending();
        let sending: Vec<_> = sending
            .map(|(id, percent)| (hub.device_name(id), percent))
            .collect();
        let what = match sending.as_slice() {
            [(name, _)] => name.clone(),
            many => words::count(many.len() as u64, "device"),
        };
        let title = format!("Still updating {what}");
        let bars = sending
            .into_iter()
            .enumerate()
            .map(|(at, (name, percent))| bar(at, name, percent, cx));
        let bars: Vec<_> = bars.collect();
        let stays = ui::button("stay", "Cancel", Weight::Plain, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.dismiss(window, cx)));
        let leaves = ui::button("leave", how.anyway(), Weight::Plain, cx).on_click(cx.listener(
            |shell, _, _, cx| {
                shell.hub.update(cx, Hub::leave_anyway);
            },
        ));
        let box_ = ui::popup(cx)
            .id("over")
            .key_context("List")
            .track_focus(&self.list_focus)
            .role(Role::Dialog)
            .w(px(400.))
            .p(px(18.))
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(div().text_color(look.quiet).child(how.then()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .pt(px(8.))
                    .children(bars),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .pt(px(8.))
                    .child(stays)
                    .child(leaves),
            );
        let box_ = ui::float(box_, ("leaving", opened), &self.holes, cx);
        Some(centred(px(160.), box_).into_any_element())
    }
}

fn bar(at: usize, name: String, percent: Percent, cx: &App) -> AnyElement {
    let look = look(cx);
    let says = format!("{percent}%");
    div()
        .id(("sending", at))
        .role(Role::ProgressIndicator)
        .named(format!("{name}, {says}"))
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .flex()
                .justify_between()
                .gap(px(12.))
                .child(div().min_w_0().truncate().child(name))
                .child(div().flex_none().text_color(look.quiet).child(says)),
        )
        .child(
            div()
                .h(px(6.))
                .rounded_full()
                .bg(look.raise_3)
                .child(motion::follow(
                    div().h_full().rounded_full().bg(look.quiet),
                    "level",
                    f32::from(percent) / 100.,
                    |level, share| level.w(relative(share)),
                    cx,
                )),
        )
        .into_any_element()
}
