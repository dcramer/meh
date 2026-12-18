use gpui_kit::Window;
use meh_client::opening::{Opening, Screen};
use tracing::Span;

pub fn shown_once_drawn(opening: Opening, window: &Window) {
    window.on_next_frame(|window, _| window.on_next_frame(|_, _| opening.shown()));
}

pub struct Launching {
    opening: Opening,
    window: Option<Span>,
    connecting: Option<Span>,
}

impl Launching {
    pub fn start() -> Self {
        let opening = Opening::of(Screen::App);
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
            let mut launching = Launching::start();
            launching.connects(true);
            let launching = launching.connected().expect("nothing is drawn yet");
            assert!(launching.drawn().is_none());
            assert!(
                Launching::start().drawn().is_none(),
                "nothing to connect to"
            );
        });
        let names: Vec<_> = spans.iter().map(|span| span.name.as_str()).collect();
        let first = ["open app", "connect", "open window"];
        assert_eq!(names, [&first[..], &["open app", "open window"]].concat());
        assert_eq!(spans[0].data["meh.was_here"], true);
    }
}
