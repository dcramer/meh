use crate::{
    motion,
    overlays::Then,
    shell::Shell,
    theme::{AppTheme, look},
    ui::{self, Ring as _, Weight},
    ui_inspector::Named as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::theme::Colours;
pub use meh_client::toasts::MOST;
use meh_client::toasts::{Kind, Toast as ClientToast, Toasts as ClientToasts, Words};
use std::time::Duration;

const LOOKS_EVERY: Duration = Duration::from_millis(200);
const STAYS_COPIED: Duration = Duration::from_millis(1600);

#[derive(Clone)]
struct Offer {
    label: &'static str,
    does: Then,
}

type Toast = ClientToast<Offer>;

#[derive(Default)]
pub struct Toasts {
    queue: ClientToasts<Offer>,
    counts: Option<Task<()>>,
    copied: Option<(SharedString, Task<()>)>,
}

impl Toasts {
    pub fn is_front(&self) -> bool {
        self.queue.is_front
    }

    pub fn set_front(&mut self, is_front: bool) {
        self.queue.is_front = is_front;
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn clear_for_test(&mut self) {
        let is_front = self.queue.is_front;
        self.queue = ClientToasts::default();
        self.queue.is_front = is_front;
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn has_what_for_test(&self, what: &str) -> bool {
        let expected = Words::of(what).what;
        self.queue.all().iter().any(|t| t.words.what == expected)
    }
}

pub const CORNER: Pixels = ui::corner::POPUP;

pub fn close_button(
    paper: &Colours<Rgba>,
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
) -> Stateful<Div> {
    let ground = paper.raise_3;
    div()
        .id(id)
        .role(Role::Button)
        .named(name)
        .tab_index(0)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(22.))
        .rounded(ui::corner::CONTROL)
        .cursor_pointer()
        .hover(move |style| style.bg(ground))
        .ring(paper.focus)
        .child(ui::icon("x").size(px(14.)).text_color(paper.quiet))
}

pub fn card(look: &AppTheme) -> Div {
    div()
        .flex()
        .items_start()
        .gap(px(10.))
        .max_w(px(360.))
        .pl(px(12.))
        .pr(px(14.))
        .py(px(11.))
        .rounded(CORNER)
        .bg(look.text)
        .text_color(look.ink)
        .text_size(ui::text::CONTROL)
        .line_height(px(20.))
}

impl Shell {
    pub fn failed(&mut self, what: impl Into<SharedString>, why: &str, cx: &mut Context<Self>) {
        self.failed_for_now(what, why, None, cx);
    }

    pub fn failed_for_now(
        &mut self,
        what: impl Into<SharedString>,
        why: &str,
        again: Option<Then>,
        cx: &mut Context<Self>,
    ) {
        let words = Words::failed(&what.into(), why);
        let offers = again.map(|does| Offer {
            label: "Try again",
            does,
        });
        self.show_toast(Kind::Failed, words, offers, cx);
    }

    pub fn cant(&mut self, words: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.show_toast(Kind::Cant, Words::of(&words.into()), None, cx);
    }

    pub fn done_unseen(&mut self, words: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.show_toast(Kind::Done, Words::of(&words.into()), None, cx);
    }

    pub fn done_and_shows(
        &mut self,
        what: String,
        more: Option<String>,
        does: Then,
        cx: &mut Context<Self>,
    ) {
        self.done_with_action(what, more, "Show", does, cx);
    }

    pub fn done_with_action(
        &mut self,
        what: String,
        more: Option<String>,
        label: &'static str,
        does: Then,
        cx: &mut Context<Self>,
    ) {
        let words = Words { what, more };
        let offers = Some(Offer { label, does });
        self.show_toast(Kind::Done, words, offers, cx);
    }

    fn show_toast(
        &mut self,
        kind: Kind,
        words: Words,
        offers: Option<Offer>,
        cx: &mut Context<Self>,
    ) {
        self.toasts.queue.add(kind, words, offers);
        cx.notify();
        if self.toasts.counts.is_some() {
            return;
        }
        self.toasts.counts = Some(cx.spawn(async move |shell, cx| {
            loop {
                cx.background_executor().timer(LOOKS_EVERY).await;
                let goes_on = shell.update(cx, |shell, cx| {
                    let leaving = motion::paced(motion::QUICK, cx);
                    if shell.toasts.queue.pass(LOOKS_EVERY, leaving) {
                        cx.notify();
                    }
                    if shell.toasts.queue.is_empty() {
                        shell.toasts.counts = None;
                    }
                    !shell.toasts.queue.is_empty()
                });
                if !goes_on.unwrap_or(false) {
                    return;
                }
            }
        }));
    }

    pub fn render_toasts(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at_the_door = self.render_the_door(window, cx);
        if self.toasts.queue.is_empty() && self.savings.is_empty() && at_the_door.is_empty() {
            return None;
        }
        let toasts = self.toasts.queue.all().iter();
        let all = div()
            .id("toasts")
            .flex()
            .flex_col()
            .items_end()
            .gap(px(8.))
            .children(at_the_door)
            .children(self.render_savings(cx))
            .children(toasts.map(|toast| self.render_toast(toast, cx)))
            .on_hover(cx.listener(|shell, is_over: &bool, _, _| {
                shell.toasts.queue.is_pointed_at = *is_over;
            }));
        let place = div().absolute().top(px(60.)).right(px(20.)).child(all);
        Some(deferred(place).with_priority(20).into_any_element())
    }

    fn render_toast(&self, toast: &Toast, cx: &Context<Self>) -> AnyElement {
        let look = look(cx);
        let paper = look.other_way_round();
        let id = toast.id;
        let has_failed = toast.kind == Kind::Failed;
        let close = move |shell: &mut Self, cx: &mut Context<Self>| {
            shell
                .toasts
                .queue
                .close(id, motion::paced(motion::QUICK, cx));
            cx.notify();
        };
        let leave = has_failed.then(|| {
            close_button(&paper, ("close-toast", id), "Close")
                .mr(px(-4.))
                .on_click(cx.listener(move |shell, _, _, cx| close(shell, cx)))
        });
        let offers = toast.offers.clone().map(|Offer { label, does }| {
            ui::button_on(&paper, ("offers", id), label, label, Weight::Plain)
                .mt(px(8.))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    close(shell, cx);
                    does(shell, window, cx);
                }))
        });
        let colour = match toast.kind {
            Kind::Failed => paper.failed,
            Kind::Cant => paper.quiet,
            Kind::Done => look.ink,
        };
        let mark = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(18.))
            .mt(px(1.))
            .rounded_full()
            .bg(colour)
            .child(
                ui::icon(toast.kind.icon())
                    .size(px(12.))
                    .text_color(look.text),
            );
        let role = if has_failed {
            Role::Alert
        } else {
            Role::Status
        };
        let words = div()
            .flex()
            .flex_col()
            .items_start()
            .min_w_0()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(toast.words.what.clone()),
            )
            .children(toast.words.more.clone().map(|more| {
                let more = div().child(more);
                more.text_color(paper.quiet)
            }))
            .children(offers);
        let box_ = card(&look)
            .id(("toast-box", id))
            .relative()
            .occlude()
            .role(role)
            .child(mark)
            .child(words)
            .children(leave);
        let box_ = if toast.leaving {
            motion::leave(box_, ("toast-leaves", id), cx)
        } else {
            motion::arrive(box_, ("toast", id), motion::USUAL, cx)
        };
        div()
            .relative()
            .child(self.holes.record())
            .child(box_)
            .into_any_element()
    }

    pub fn copy(&mut self, button: impl Into<SharedString>, text: String, cx: &mut Context<Self>) {
        #[expect(clippy::disallowed_methods, reason = "this is what shows it")]
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let over = cx.spawn(async move |shell, cx| {
            cx.background_executor().timer(STAYS_COPIED).await;
            let _ = shell.update(cx, |shell, cx| {
                shell.toasts.copied = None;
                cx.notify();
            });
        });
        self.toasts.copied = Some((button.into(), over));
        cx.notify();
    }

    pub fn copy_icon(
        &self,
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        text: String,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = id.into();
        let copied = self.toasts.copied.as_ref();
        let is_copied = copied.is_some_and(|(button, _)| *button == id);
        let icon = if is_copied { "check" } else { "copy" };
        ui::icon_button(id.clone(), icon, name, &self.holes, cx)
            .size(px(24.))
            .on_click(cx.listener(move |shell, _, _, cx| shell.copy(id.clone(), text.clone(), cx)))
    }

    pub fn copy_button(
        &self,
        id: impl Into<SharedString>,
        words: &'static str,
        cx: &App,
    ) -> Stateful<Div> {
        let id = id.into();
        let copied = self.toasts.copied.as_ref();
        let is_copied = copied.is_some_and(|(button, _)| *button == id);
        let done = div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .text_color(look(cx).text)
            .child("Copied");
        ui::button(id, words, Weight::Plain, cx)
            .relative()
            .min_w(px(68.))
            .justify_center()
            .when(is_copied, |button| {
                button
                    .aria_label("Copied")
                    .text_color(transparent_black())
                    .child(done)
            })
    }
}
