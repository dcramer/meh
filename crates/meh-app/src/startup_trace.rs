use gpui_kit::{App, Window};
use meh_client::load_trace::{LoadTrace, Screen};
use std::{cell::Cell, rc::Rc, time::Duration};
use tracing::Span;

const DRAWS_WITHIN: Duration = Duration::from_secs(5);

pub fn shown_once_drawn(opening: LoadTrace, window: &Window, cx: &App) {
    let waits = Rc::new(Cell::new(Some(opening)));
    let hidden = waits.clone();
    window.on_next_frame(move |window, _| {
        window.on_next_frame(move |_, _| {
            if let Some(opening) = waits.take() {
                opening.shown();
            }
        });
    });
    let drawn_by_now = cx.background_executor().timer(DRAWS_WITHIN);
    cx.spawn(async move |_| {
        drawn_by_now.await;
        if let Some(opening) = hidden.take() {
            opening.unseen();
        }
    })
    .detach();
}

pub struct StartupTrace {
    opening: LoadTrace,
    window: Option<Span>,
    connecting: Option<Span>,
}

impl StartupTrace {
    pub fn start() -> Self {
        let opening = LoadTrace::of(Screen::App);
        Self {
            window: Some(opening.step("open window")),
            connecting: None,
            opening,
        }
    }

    pub fn connects(&mut self, was_here: bool) {
        self.opening.was_here(was_here);
        self.connecting = Some(self.opening.step("connect"));
    }

    pub fn drawn(mut self) -> Option<Self> {
        self.window = None;
        self.unless_done()
    }

    pub fn connected(mut self) -> Option<Self> {
        self.connecting = None;
        self.unless_done()
    }

    pub fn couldnt_connect(self, why: &str) {
        self.opening.failed(why);
    }

    fn unless_done(self) -> Option<Self> {
        if self.window.is_some() || self.connecting.is_some() {
            return Some(self);
        }
        self.opening.shown();
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_telemetry::testing::spans;
    use std::prelude::v1::test;

    #[test]
    fn starting_lasts_until_the_window_is_drawn_and_shows_whats_new() {
        let spans = spans(false, || {
            let mut launching = StartupTrace::start();
            launching.connects(true);
            let launching = launching.connected().expect("nothing is drawn yet");
            assert!(launching.drawn().is_none());
            assert!(
                StartupTrace::start().drawn().is_none(),
                "nothing to connect to"
            );
        });
        let names: Vec<_> = spans.iter().map(|span| span.name.as_str()).collect();
        let first = ["open app", "connect", "open window"];
        assert_eq!(names, [&first[..], &["open app", "open window"]].concat());
        assert_eq!(spans[0].data["meh.was_here"], true);
    }
}
