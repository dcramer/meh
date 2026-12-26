use crate::{
    look::{Look, look},
    motion,
    names::Named as _,
    over::Then,
    shell::Shell,
    ui::{self, Ring as _, Weight, sentence},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::time::Duration;

pub const MOST: usize = 3;
const LOOKS_EVERY: Duration = Duration::from_millis(200);
const STAYS_COPIED: Duration = Duration::from_millis(1600);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Failed,
    Cant,
    Done,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Words {
    what: SharedString,
    more: Option<SharedString>,
}

#[derive(Clone)]
struct Offer {
    label: &'static str,
    does: Then,
}

struct Toast {
    id: usize,
    kind: Kind,
    words: Words,
    offers: Option<Offer>,
    left: Duration,
    leaving: bool,
}

#[derive(Default)]
pub struct Toasts {
    last: usize,
    all: Vec<Toast>,
    pub is_front: bool,
    is_pointed_at: bool,
    counts: Option<Task<()>>,
    copied: Option<(SharedString, Task<()>)>,
}

#[cfg(all(test, target_os = "linux"))]
impl Toasts {
    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }
}

impl Words {
    fn failed(what: &str, why: &str) -> Self {
        Self {
            what: what.trim_end_matches('.').to_owned().into(),
            more: Some(sentence(why).into()),
        }
    }

    fn of(all: &str) -> Self {
        let (what, more) = match all.split_once(". ") {
            Some((what, more)) => (what, Some(more.to_owned().into())),
            None => (all.trim_end_matches('.'), None),
        };
        Self {
            what: what.to_owned().into(),
            more,
        }
    }

    fn letters(&self) -> usize {
        let more = self.more.as_ref().map_or(0, |more| more.chars().count());
        self.what.chars().count() + more
    }
}

impl Kind {
    fn time_to_read(self, words: &Words) -> Duration {
        let letters = Duration::from_millis(60) * words.letters() as u32;
        let read = Duration::from_millis(1500) + letters;
        match self {
            Self::Cant | Self::Done => read.clamp(Duration::from_secs(3), Duration::from_secs(10)),
            Self::Failed => (read * 2).clamp(Duration::from_secs(8), Duration::from_secs(20)),
        }
    }
}

impl Toasts {
    fn add(&mut self, kind: Kind, words: Words, offers: Option<Offer>) {
        self.all.retain(|toast| toast.words != words);
        if self.all.len() == MOST {
            let least = self.all.iter().position(|toast| toast.kind != Kind::Failed);
            self.all.remove(least.unwrap_or(0));
        }
        self.last += 1;
        self.all.push(Toast {
            id: self.last,
            kind,
            left: kind.time_to_read(&words),
            words,
            offers,
            leaving: false,
        });
    }

    fn pass(&mut self, time: Duration, leaving: Duration) {
        let is_seen = self.is_front && !self.is_pointed_at;
        for toast in &mut self.all {
            if toast.leaving || is_seen {
                toast.left = toast.left.saturating_sub(time);
            }
        }
        self.all
            .retain(|toast| !(toast.leaving && toast.left.is_zero()));
        for toast in &mut self.all {
            if !toast.leaving && toast.left.is_zero() {
                (toast.leaving, toast.left) = (true, leaving);
            }
        }
    }

    fn close(&mut self, id: usize, leaving: Duration) {
        for toast in self.all.iter_mut().filter(|toast| toast.id == id) {
            (toast.leaving, toast.left) = (true, leaving);
        }
        self.is_pointed_at = false;
    }
}

pub const CORNER: Pixels = px(10.);

pub fn card(look: &Look) -> Div {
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
        .text_size(ui::CONTROL)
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
        let words = Words {
            what: what.into(),
            more: more.map(Into::into),
        };
        let offers = Some(Offer {
            label: "Show",
            does,
        });
        self.show_toast(Kind::Done, words, offers, cx);
    }

    fn show_toast(
        &mut self,
        kind: Kind,
        words: Words,
        offers: Option<Offer>,
        cx: &mut Context<Self>,
    ) {
        self.toasts.add(kind, words, offers);
        cx.notify();
        if self.toasts.counts.is_some() {
            return;
        }
        self.toasts.counts = Some(cx.spawn(async move |shell, cx| {
            loop {
                cx.background_executor().timer(LOOKS_EVERY).await;
                let goes_on = shell.update(cx, |shell, cx| {
                    let leaving = motion::paced(motion::QUICK, cx);
                    let is = |toasts: &Toasts| {
                        let all = toasts.all.iter();
                        all.map(|toast| toast.leaving).collect::<Vec<_>>()
                    };
                    let before = is(&shell.toasts);
                    shell.toasts.pass(LOOKS_EVERY, leaving);
                    if before != is(&shell.toasts) {
                        cx.notify();
                    }
                    if shell.toasts.all.is_empty() {
                        shell.toasts.counts = None;
                    }
                    !shell.toasts.all.is_empty()
                });
                if !goes_on.unwrap_or(false) {
                    return;
                }
            }
        }));
    }

    pub fn render_toasts(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at_the_door = self.render_the_door(window, cx);
        if self.toasts.all.is_empty() && self.savings.is_empty() && at_the_door.is_empty() {
            return None;
        }
        let toasts = self.toasts.all.iter();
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
                shell.toasts.is_pointed_at = *is_over;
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
            shell.toasts.close(id, motion::paced(motion::QUICK, cx));
            cx.notify();
        };
        let leave = has_failed.then(|| {
            div()
                .id(("close-toast", id))
                .role(Role::Button)
                .named("Close")
                .tab_index(0)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(22.))
                .mr(px(-4.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|style| style.bg(paper.raise_3))
                .ring(paper.focus)
                .child(ui::icon("x").size(px(14.)).text_color(paper.quiet))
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
        let (icon, colour) = match toast.kind {
            Kind::Failed => ("x", paper.failed),
            Kind::Cant => ("minus", paper.quiet),
            Kind::Done => ("check", look.ink),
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
            .child(ui::icon(icon).size(px(12.)).text_color(look.text));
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    const SECOND: Duration = Duration::from_secs(1);

    fn toasts(all: &[(Kind, &'static str)]) -> Toasts {
        let mut toasts = Toasts {
            is_front: true,
            ..Toasts::default()
        };
        for (kind, words) in all {
            toasts.add(*kind, Words::of(words), None);
        }
        toasts
    }

    fn says(toasts: &Toasts) -> Vec<&str> {
        toasts.all.iter().map(|toast| &*toast.words.what).collect()
    }

    #[test]
    fn what_takes_longer_to_read_stays_longer_and_a_failure_longest() {
        let long = Words::of("studio is offline. Your message is still here, so try again later.");
        let short = Kind::Done.time_to_read(&Words::of("Copied the link"));
        assert_eq!(short, 3 * SECOND);
        assert!(Kind::Done.time_to_read(&long) > short);
        assert!(Kind::Failed.time_to_read(&Words::of("No")) >= 8 * SECOND);
        assert!(Kind::Failed.time_to_read(&long) > Kind::Done.time_to_read(&long));
    }

    #[test]
    fn what_happened_stands_above_why() {
        let words = Words::failed("Couldn't archive “a”", "can't reach atlas");
        assert_eq!(&*words.what, "Couldn't archive “a”");
        assert_eq!(words.more.as_deref(), Some("Can't reach atlas."));
        let words = Words::of("studio is offline. Your message stays here.");
        assert_eq!(&*words.what, "studio is offline");
        assert_eq!(words.more.as_deref(), Some("Your message stays here."));
        assert_eq!(Words::of("Copied the link").more, None);
    }

    #[test]
    fn it_leaves_once_there_was_time_to_read_it() {
        let mut toasts = toasts(&[(Kind::Done, "Copied the link")]);
        toasts.pass(2 * SECOND, SECOND);
        assert!(!toasts.all[0].leaving);
        toasts.pass(SECOND, SECOND);
        assert!(toasts.all[0].leaving);
        toasts.pass(SECOND, SECOND);
        assert!(toasts.all.is_empty());
    }

    #[test]
    fn time_stands_still_while_nobody_sees_it_or_you_point_at_it() {
        let mut toasts = toasts(&[(Kind::Failed, "Couldn't archive “a”.")]);
        toasts.is_front = false;
        toasts.pass(60 * SECOND, SECOND);
        (toasts.is_front, toasts.is_pointed_at) = (true, true);
        toasts.pass(60 * SECOND, SECOND);
        assert!(!toasts.all[0].leaving);
        let id = toasts.all[0].id;
        toasts.close(id, SECOND);
        toasts.pass(SECOND, SECOND);
        assert!(toasts.all.is_empty());
    }

    #[test]
    fn the_same_again_isnt_said_twice_and_failures_are_the_last_to_make_room() {
        let mut toasts = toasts(&[(Kind::Failed, "a"), (Kind::Done, "b"), (Kind::Failed, "c")]);
        toasts.add(Kind::Failed, Words::of("a"), None);
        assert_eq!(says(&toasts), ["b", "c", "a"]);
        toasts.add(Kind::Failed, Words::of("d"), None);
        assert_eq!(says(&toasts), ["c", "a", "d"]);
        toasts.add(Kind::Done, Words::of("e"), None);
        assert_eq!(says(&toasts), ["a", "d", "e"]);
    }
}
