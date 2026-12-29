use meh_proto::id::ThreadId;
use meh_telemetry::event;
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

    fn opens(self) -> &'static str {
        match self {
            Self::App => "open app",
            Self::Thread => "open thread",
            Self::Panel => "open panel",
            Self::Page => "open page",
            Self::Block => "open block",
            Self::Search => "open search",
        }
    }
}

pub struct LoadTrace {
    span: Span,
    began: Instant,
    opens: &'static str,
    screen: &'static str,
    panel: String,
    is_first: bool,
    is_over: bool,
    slow: Duration,
    thread: Option<ThreadId>,
    was_here: Option<bool>,
}

impl LoadTrace {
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
        let (screen, opens) = (screen.name(), screen.opens());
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
            opens,
            screen,
            panel,
            is_first,
            is_over: false,
            slow,
            thread: None,
            was_here: None,
        }
    }

    pub fn of_thread(thread: ThreadId) -> Self {
        let mut opening = Self::of(Screen::Thread);
        opening.thread = Some(thread);
        opening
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

    pub fn was_here(&mut self, was_here: bool) {
        self.was_here = Some(was_here);
        self.span.record("meh.was_here", was_here);
    }

    pub fn has_events(&self, count: usize) {
        self.span.record("meh.events", count);
    }

    pub fn shown(mut self) {
        let took = self.began.elapsed();
        self.is_over(None);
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

    pub fn failed(mut self, why: &str) {
        self.is_over(Some(why));
    }

    pub fn unseen(mut self) {
        self.is_over = true;
        meh_telemetry::failed(&self.span, meh_telemetry::UNSEEN);
    }

    fn is_over(&mut self, error: Option<&str>) {
        self.is_over = true;
        if let Some(error) = error {
            meh_telemetry::failed(&self.span, error);
        }
        if !self.is_first {
            return;
        }
        let happened = event(self.opens)
            .took(self.began.elapsed())
            .with("meh.panel", self.panel.as_str())
            .with("meh.was_here", self.was_here)
            .with("error.type", error);
        match self.thread {
            Some(thread) => happened.in_thread(thread),
            None => happened,
        }
        .tell();
    }
}

impl Drop for LoadTrace {
    fn drop(&mut self) {
        if !self.is_over {
            self.is_over(Some(meh_telemetry::LEFT));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_telemetry::testing::{happenings, spans};

    #[test]
    fn what_opening_a_thread_took_is_one_trace_with_its_steps() {
        let spans = spans(false, || {
            let opening = LoadTrace::of(Screen::Thread);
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
    fn a_panel_says_which_it_is_and_whether_it_was_there() {
        let spans = spans(false, || {
            LoadTrace::of_panel("files", true).shown();
            LoadTrace::of_panel("files", false).shown();
        });
        let names: Vec<_> = spans.iter().map(|span| span.name.as_str()).collect();
        assert_eq!(names, ["open panel", "update panel"]);
        assert!(spans.iter().all(|span| span.data["meh.panel"] == "files"));
    }

    #[test]
    fn what_somebody_opened_is_told_once_and_an_update_isnt() {
        let thread = ThreadId::made_at(1);
        let told = happenings(|| {
            let mut opening = LoadTrace::of_thread(thread);
            opening.was_here(true);
            opening.shown();
            LoadTrace::of_panel("files", true).failed("refused");
            LoadTrace::of_panel("files", false).shown();
            drop(LoadTrace::of(Screen::Search));
        });
        let [opened, panel, left] = &told[..] else {
            panic!("{told:#?}");
        };
        assert_eq!(opened["event.name"], "open thread");
        assert_eq!(opened["meh.thread"], thread.to_string());
        assert_eq!(opened["meh.was_here"], true);
        assert_eq!(panel["meh.panel"], "files");
        assert_eq!(panel["error.type"], "refused");
        assert_eq!(left["event.name"], "open search");
        assert_eq!(left["error.type"], "left");
    }

    #[test]
    fn leaving_before_it_shows_is_not_a_slow_opening() {
        let spans = spans(false, || drop(LoadTrace::of(Screen::Thread)));
        assert_eq!(spans[0].data["error.type"], "left");
    }

    #[test]
    fn what_nobody_could_see_wasnt_opened() {
        let told = happenings(|| {
            let spans = spans(false, || LoadTrace::of_panel("files", true).unseen());
            assert_eq!(spans[0].data["error.type"], "unseen");
        });
        assert!(told.is_empty(), "{told:#?}");
    }
}
