use crate::{
    look::look,
    motion,
    shell::Shell,
    ui::{self, Weight},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::time::Duration;

const MOST: usize = 3;
const LOOKS_EVERY: Duration = Duration::from_millis(200);
const STAYS_COPIED: Duration = Duration::from_millis(1600);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Failed,
    Unseen,
}

#[derive(Debug)]
struct Toast {
    id: usize,
    kind: Kind,
    words: SharedString,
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

impl Kind {
    fn time_to_read(self, words: &str) -> Duration {
        let letters = Duration::from_millis(60) * words.chars().count() as u32;
        let read = Duration::from_millis(1500) + letters;
        match self {
            Self::Unseen => read.clamp(Duration::from_secs(3), Duration::from_secs(10)),
            Self::Failed => (read * 2).clamp(Duration::from_secs(8), Duration::from_secs(20)),
        }
    }
}

impl Toasts {
    fn add(&mut self, kind: Kind, words: SharedString) {
        self.all.retain(|toast| toast.words != words);
        if self.all.len() == MOST {
            let least = self.all.iter().position(|toast| toast.kind == Kind::Unseen);
            self.all.remove(least.unwrap_or(0));
        }
        self.last += 1;
        self.all.push(Toast {
            id: self.last,
            kind,
            left: kind.time_to_read(&words),
            words,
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

impl Shell {
    pub fn failed(&mut self, words: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.show_toast(Kind::Failed, words.into(), cx);
    }

    pub fn mention(&mut self, words: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.show_toast(Kind::Unseen, words.into(), cx);
    }

    fn show_toast(&mut self, kind: Kind, words: SharedString, cx: &mut Context<Self>) {
        self.toasts.add(kind, words);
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

    pub fn render_toasts(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.toasts.all.is_empty() {
            return None;
        }
        let toasts = self.toasts.all.iter();
        let all = div()
            .id("toasts")
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .children(toasts.map(|toast| self.render_toast(toast, cx)))
            .on_hover(cx.listener(|shell, is_over: &bool, _, _| {
                shell.toasts.is_pointed_at = *is_over;
            }));
        let place = div()
            .absolute()
            .top(px(52.))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(all);
        Some(deferred(place).with_priority(20).into_any_element())
    }

    fn render_toast(&self, toast: &Toast, cx: &Context<Self>) -> AnyElement {
        let look = look(cx);
        let id = toast.id;
        let has_failed = toast.kind == Kind::Failed;
        let mark = has_failed.then(|| {
            let mark = ui::icon("x").size(px(14.)).text_color(look.failed);
            div().flex_none().mt(px(3.)).child(mark)
        });
        let close = has_failed.then(|| {
            ui::button(("close-toast", id), "Close", Weight::Quiet, cx)
                .flex_none()
                .h(px(20.))
                .text_color(look.quiet)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    let leaving = motion::paced(motion::QUICK, cx);
                    shell.toasts.close(id, leaving);
                    cx.notify();
                }))
        });
        let role = if has_failed {
            Role::Alert
        } else {
            Role::Status
        };
        let box_ = div()
            .id(("toast-box", id))
            .relative()
            .occlude()
            .flex()
            .items_start()
            .gap(px(9.))
            .max_w(px(560.))
            .px(px(14.))
            .py(px(9.))
            .rounded(px(10.))
            .bg(look.raise_3)
            .text_size(px(13.))
            .line_height(px(20.))
            .role(role)
            .children(mark)
            .child(div().min_w_0().child(toast.words.clone()))
            .children(close);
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
            toasts.add(*kind, (*words).into());
        }
        toasts
    }

    fn says(toasts: &Toasts) -> Vec<&str> {
        toasts.all.iter().map(|toast| &*toast.words).collect()
    }

    #[test]
    fn what_takes_longer_to_read_stays_longer_and_a_failure_longest() {
        let long = "studio is offline. Your message stays here until you send it.";
        let short = Kind::Unseen.time_to_read("Copied the link");
        assert_eq!(short, 3 * SECOND);
        assert!(Kind::Unseen.time_to_read(long) > short);
        assert!(Kind::Failed.time_to_read("No") >= 8 * SECOND);
        assert!(Kind::Failed.time_to_read(long) > Kind::Unseen.time_to_read(long));
    }

    #[test]
    fn it_leaves_once_there_was_time_to_read_it() {
        let mut toasts = toasts(&[(Kind::Unseen, "Copied the link")]);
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
        let mut toasts = toasts(&[
            (Kind::Failed, "a"),
            (Kind::Unseen, "b"),
            (Kind::Failed, "c"),
        ]);
        toasts.add(Kind::Failed, "a".into());
        assert_eq!(says(&toasts), ["b", "c", "a"]);
        toasts.add(Kind::Failed, "d".into());
        assert_eq!(says(&toasts), ["c", "a", "d"]);
        toasts.add(Kind::Unseen, "e".into());
        assert_eq!(says(&toasts), ["a", "d", "e"]);
    }
}
