use crate::{theme::look, ui};
use gpui_kit::*;
use meh_client::link::{BoxFuture, Link};
use meh_link::{
    api::{Index, gateway_migration::BlockingThread},
    client::ClientError,
};
use meh_proto::id::ThreadId;
use std::{cell::RefCell, collections::BTreeSet, rc::Rc, time::Duration};

pub type BlockerQuery = Rc<dyn Fn(Link) -> BoxFuture<Result<Vec<BlockingThread>, ClientError>>>;

#[derive(Clone, Copy)]
pub struct StopTiming {
    pub every: Duration,
    pub give_up_after: Duration,
}

impl Default for StopTiming {
    fn default() -> Self {
        Self {
            every: Duration::from_millis(500),
            give_up_after: Duration::from_secs(30),
        }
    }
}

pub enum StopOutcome {
    Stopped {
        blockers: Vec<BlockingThread>,
        accepted: Vec<ThreadId>,
    },
    NewlyStarted {
        blockers: Vec<BlockingThread>,
        started: usize,
    },
    CheckFailed(ClientError),
    Failed(Box<StopFailure>),
}

pub struct StopFailure {
    pub stop_error: Option<(BlockingThread, ClientError)>,
    pub check_error: Option<ClientError>,
    pub blockers: Option<Vec<BlockingThread>>,
    pub accepted: Vec<ThreadId>,
    pub timed_out: Vec<BlockingThread>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StopState {
    Shown,
    Accepted,
}

struct StopEntry {
    listed: BlockingThread,
    state: StopState,
}

#[derive(Default)]
struct ThreadStopsData {
    current: Vec<StopEntry>,
    stopped: Vec<BlockingThread>,
    has_checked: bool,
    last_known: bool,
}

#[derive(Clone, Default)]
pub struct ThreadStops(Rc<RefCell<ThreadStopsData>>);

impl ThreadStops {
    pub fn mark_checked(&self) {
        let mut data = self.0.borrow_mut();
        data.has_checked = true;
        data.last_known = false;
    }

    pub fn mark_check_failed(&self) {
        self.0.borrow_mut().last_known = true;
    }

    pub fn has_checked(&self) -> bool {
        self.0.borrow().has_checked
    }

    pub fn count_new(&self, blockers: &[BlockingThread]) -> usize {
        let data = self.0.borrow();
        blockers
            .iter()
            .filter(|blocker| {
                !data
                    .current
                    .iter()
                    .any(|entry| entry.listed.thread == blocker.thread)
            })
            .count()
    }

    pub fn update(&self, blockers: &[BlockingThread], accepted: &[ThreadId]) {
        let accepted: BTreeSet<_> = accepted.iter().copied().collect();
        let mut data = self.0.borrow_mut();
        for entry in data.current.iter_mut() {
            if accepted.contains(&entry.listed.thread) {
                entry.state = StopState::Accepted;
            }
        }
        let ThreadStopsData {
            current, stopped, ..
        } = &mut *data;
        let mut next = Vec::with_capacity(current.len().max(blockers.len()));
        let mut seen = BTreeSet::new();
        let mut newly_stopped = vec![];
        for mut entry in current.drain(..) {
            let id = entry.listed.thread;
            if let Some(listed) = blockers.iter().find(|blocker| blocker.thread == id) {
                seen.insert(id);
                entry.listed = listed.clone();
                next.push(entry);
            } else if entry.state == StopState::Accepted {
                newly_stopped.push(entry.listed);
            }
        }
        for listed in newly_stopped {
            record_stopped(stopped, listed);
        }
        for listed in blockers {
            if !seen.contains(&listed.thread) {
                next.push(StopEntry {
                    listed: listed.clone(),
                    state: StopState::Shown,
                });
            }
        }
        *current = next;
    }

    pub fn remember_accepted(&self, accepted: &[ThreadId]) {
        let mut data = self.0.borrow_mut();
        for entry in data.current.iter_mut() {
            if accepted.contains(&entry.listed.thread) {
                entry.state = StopState::Accepted;
            }
        }
    }

    pub fn current(&self) -> Vec<BlockingThread> {
        let data = self.0.borrow();
        data.current
            .iter()
            .map(|entry| entry.listed.clone())
            .collect()
    }

    pub fn stopped(&self) -> Vec<BlockingThread> {
        self.0.borrow().stopped.clone()
    }

    pub fn accepted(&self) -> Vec<BlockingThread> {
        let data = self.0.borrow();
        data.current
            .iter()
            .filter(|entry| entry.state == StopState::Accepted)
            .map(|entry| entry.listed.clone())
            .collect()
    }
}

fn record_stopped(stopped: &mut Vec<BlockingThread>, listed: BlockingThread) {
    if let Some(known) = stopped
        .iter_mut()
        .find(|known| known.thread == listed.thread)
    {
        *known = listed;
    } else {
        stopped.push(listed);
    }
}

pub struct StopThreads {
    pub notice: Option<String>,
    pub is_stopping: bool,
    pub stop_label: String,
    stops: ThreadStops,
    query: BlockerQuery,
    task: Option<Task<()>>,
    pub(crate) timing: StopTiming,
}

impl StopThreads {
    pub fn new(
        stops: ThreadStops,
        query: BlockerQuery,
        notice: Option<String>,
        stop_label: impl Into<String>,
    ) -> Self {
        Self {
            notice,
            is_stopping: false,
            stop_label: stop_label.into(),
            stops,
            query,
            task: None,
            timing: StopTiming::default(),
        }
    }

    pub fn stops(&self) -> ThreadStops {
        self.stops.clone()
    }

    pub fn query(&self) -> BlockerQuery {
        self.query.clone()
    }

    pub fn timing(&self) -> StopTiming {
        self.timing
    }

    pub fn set_task(&mut self, task: Option<Task<()>>) {
        self.task = task;
    }

    pub fn begin(&mut self) {
        self.is_stopping = true;
        self.notice = None;
    }

    pub fn threads(&self) -> Vec<BlockingThread> {
        self.stops.current()
    }

    pub fn heading(&self) -> Option<String> {
        heading_wording(self.threads().len(), self.stops.0.borrow().last_known)
    }

    pub fn section(&self, index: &Index, cx: &App) -> AnyElement {
        let mut content = div().flex().flex_col().gap(px(8.)).flex_none();
        if let Some(notice) = &self.notice {
            content = content.child(ui::quiet(notice.clone(), cx));
        }
        let threads = self.threads();
        if threads.is_empty() {
            content = content.child(ui::quiet("Nothing is running now.", cx));
        } else {
            let heading = self.heading().expect("threads are listed");
            let loss = match threads.len() {
                1 => "Stopping ends the turn. Files it changed stay as they are.",
                2 => "Stopping ends both turns. Files they changed stay as they are.",
                _ => "Stopping ends their turns. Files they changed stay as they are.",
            };
            let rows = threads.iter().map(|listed| row(listed, index, cx));
            content = content
                .child(
                    div()
                        .text_size(ui::text::CONTROL)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(heading),
                )
                .child(div().flex().flex_col().gap(px(4.)).children(rows))
                .child(ui::quiet(loss, cx));
        }
        content.into_any_element()
    }
}

fn heading_wording(count: usize, last_known: bool) -> Option<String> {
    match (count, last_known) {
        (0, _) => None,
        (1, true) => Some("1 thread was running at the last check.".to_owned()),
        (count, true) => Some(format!("{count} threads were running at the last check.")),
        (1, false) => Some("A thread is still running.".to_owned()),
        (count, false) => Some(format!("{count} threads are still running.")),
    }
}

pub fn check_failed_message(why: &str) -> String {
    format!("Couldn't check the threads. {}", ui::sentence(why))
}

pub fn is_lost_connection(error: &ClientError) -> bool {
    matches!(error, ClientError::Lost | ClientError::Unreachable { .. })
}

pub fn started_notice(count: usize) -> String {
    match count {
        1 => "Another thread started running.".to_owned(),
        count => format!("{count} more threads started running."),
    }
}

fn row(listed: &BlockingThread, index: &Index, cx: &App) -> AnyElement {
    let look = look(cx);
    let harness = index
        .threads
        .get(&listed.thread)
        .and_then(|thread| index.state.profiles.get(&thread.summary.profile))
        .map(|profile| profile.harness);
    let icon = match harness {
        Some(harness) => ui::agent(harness, &look).into_any_element(),
        None => ui::icon("message-square")
            .size(px(14.))
            .text_color(look.quiet)
            .into_any_element(),
    };
    let title = match listed.title.as_str() {
        "" => "Hidden thread",
        title => title,
    };
    let device = (!listed.device_name.is_empty()).then(|| {
        div()
            .flex_none()
            .text_color(look.quiet)
            .text_size(ui::text::CONTROL)
            .child(format!("on {}", listed.device_name))
    });
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .min_w_0()
        .child(icon)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(ui::text::CONTROL)
                .text_color(look.text)
                .child(title.to_owned()),
        )
        .children(device)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::heading_wording;

    #[test]
    fn heading_says_when_the_list_is_from_the_last_check() {
        assert_eq!(heading_wording(0, false), None);
        assert_eq!(
            heading_wording(1, false).as_deref(),
            Some("A thread is still running.")
        );
        assert_eq!(
            heading_wording(2, false).as_deref(),
            Some("2 threads are still running.")
        );
        assert_eq!(
            heading_wording(1, true).as_deref(),
            Some("1 thread was running at the last check.")
        );
        assert_eq!(
            heading_wording(2, true).as_deref(),
            Some("2 threads were running at the last check.")
        );
    }
}
