use gpui_kit::Window;
use std::time::{Duration, Instant};
use tracing::{Span, field::Empty, info_span};

const SLOW: Duration = Duration::from_millis(500);
const SLOW_START: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    App,
    Thread,
    Panel,
    Page,
    Block,
    Search,
}

impl Screen {
    fn name(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Thread => "thread",
            Self::Panel => "panel",
            Self::Page => "page",
            Self::Block => "block",
            Self::Search => "search",
        }
    }
}

pub struct Opening {
    span: Span,
    began: Instant,
    screen: &'static str,
    panel: String,
    is_first: bool,
    is_over: bool,
    slow: Duration,
}

impl Opening {
    pub fn of(screen: Screen) -> Self {
        Self::start(screen, String::new(), true)
    }

    pub fn of_panel(panel: &str, is_first: bool) -> Self {
        Self::start(Screen::Panel, panel.to_owned(), is_first)
    }

    fn start(screen: Screen, panel: String, is_first: bool) -> Self {
        let slow = match screen {
            Screen::App => SLOW_START,
            _ => SLOW,
        };
        let screen = screen.name();
        let does = if is_first { "open" } else { "update" };
        let span = info_span!(
            "open",
            sentry.op = "ui.load",
            sentry.name = format!("{does} {screen}"),
            otel.status_code = Empty,
            "error.type" = Empty,
            meh.screen = screen,
            meh.panel = (!panel.is_empty()).then_some(panel.as_str()),
            meh.events = Empty,
            meh.was_here = Empty,
        );
        Self {
            span,
            began: Instant::now(),
            screen,
            panel,
            is_first,
            is_over: false,
            slow,
        }
    }

    pub fn within<T>(&self, work: impl FnOnce() -> T) -> T {
        self.span.in_scope(work)
    }

    pub fn step(&self, name: &'static str) -> Span {
        self.within(|| {
            info_span!(
                "step",
                sentry.op = "ui.load.step",
                sentry.name = name,
                meh.script_ms = Empty,
                meh.bytes = Empty,
            )
        })
    }

    pub fn was_here(&self, was_here: bool) {
        self.span.record("meh.was_here", was_here);
    }

    pub fn has_events(&self, count: usize) {
        self.span.record("meh.events", count);
    }

    pub fn shown(mut self) {
        self.is_over = true;
        let took = self.began.elapsed();
        self.within(|| {
            if self.is_first {
                let about = [
                    ("meh.screen", self.screen),
                    ("meh.panel", self.panel.as_str()),
                ];
                meh_telemetry::timed("meh.ui.open.duration", took, &about);
            }
            if took > self.slow {
                tracing::warn!(
                    meh.screen = self.screen,
                    meh.panel = self.panel,
                    meh.took_ms = took.as_millis(),
                    "slow to show"
                );
            }
        });
    }

    pub fn shown_once_drawn(self, window: &Window) {
        window.on_next_frame(|window, _| window.on_next_frame(|_, _| self.shown()));
    }

    pub fn failed(mut self, why: &str) {
        self.is_over = true;
        meh_telemetry::failed(&self.span, why);
    }
}

impl Drop for Opening {
    fn drop(&mut self) {
        if !self.is_over {
            meh_telemetry::failed(&self.span, "cancelled");
        }
    }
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
    fn what_opening_a_thread_took_is_one_trace_with_its_steps() {
        let spans = spans(false, || {
            let opening = Opening::of(Screen::Thread);
            opening.has_events(300);
            drop(opening.step("draw"));
            opening.shown();
        });
        let [open, draw] = &spans[..] else {
            panic!("{spans:#?}");
        };
        assert_eq!(
            (open.name.as_str(), draw.name.as_str()),
            ("open thread", "draw")
        );
        assert_eq!((draw.trace, draw.parent), (open.trace, Some(open.id)));
        assert_eq!(open.data["meh.events"], 300);
        assert!(!open.data.contains_key("error.type"), "{open:#?}");
    }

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

    #[test]
    fn a_panel_says_which_it_is_and_whether_it_was_there() {
        let spans = spans(false, || {
            Opening::of_panel("files", true).shown();
            Opening::of_panel("files", false).shown();
        });
        let names: Vec<_> = spans.iter().map(|span| span.name.as_str()).collect();
        assert_eq!(names, ["open panel", "update panel"]);
        assert!(spans.iter().all(|span| span.data["meh.panel"] == "files"));
    }

    #[test]
    fn leaving_before_it_shows_is_not_a_slow_opening() {
        let spans = spans(false, || drop(Opening::of(Screen::Thread)));
        assert_eq!(spans[0].data["error.type"], "cancelled");
    }
}
