pub mod glass;

use meh_client::{link::Following, live::Live, tabs::read_url, words::sentence};
use meh_link::{
    api::{Frame, InTurn, Input, OnScreen, Picture, screen::FollowScreen},
    client::ClientError,
};
use meh_proto::id::ThreadId;
use meh_screens::{view::Side, viewer::Viewer};
use meh_telemetry::blocking;
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Instant,
};
use tokio::{runtime::Handle, task::AbortHandle};

use glass::Glass;

pub type Eye = Arc<dyn Fn(u64, &Frame) + Send + Sync>;

pub type Which = (ThreadId, String, String);

fn as_meant(input: Input) -> Option<Input> {
    match input {
        Input::Go { to } => read_url(&to).map(|to| Input::Go { to }),
        input => Some(input),
    }
}

type Heard = Result<Vec<OnScreen>, ClientError>;

struct Watched {
    which: Which,
    runs: [AbortHandle; 2],
}

impl Drop for Watched {
    fn drop(&mut self) {
        self.runs.iter().for_each(AbortHandle::abort);
    }
}

#[derive(Default)]
pub struct Screens {
    open: Option<(ThreadId, Following<Heard>)>,
    heard: Option<(ThreadId, Vec<OnScreen>)>,
    failed: Option<String>,
    watched: BTreeMap<u64, Watched>,
    viewers: HashMap<Which, Viewer>,
    glass: Arc<Mutex<Glass>>,
}

pub fn locked(glass: &Mutex<Glass>) -> MutexGuard<'_, Glass> {
    glass.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Screens {
    pub fn seen_through(glass: Arc<Mutex<Glass>>) -> Self {
        Self {
            glass,
            ..Self::default()
        }
    }

    pub fn glass(&self) -> MutexGuard<'_, Glass> {
        locked(&self.glass)
    }

    pub fn of(&self) -> Option<ThreadId> {
        self.open.as_ref().map(|(thread, _)| *thread)
    }

    pub fn follow(&mut self, of: Option<(ThreadId, Live)>) {
        self.open = of.map(|(thread, live)| (thread, live.screens(thread)));
        (self.heard, self.failed) = (None, None);
        self.viewers.clear();
    }

    pub fn on(&self, thread: ThreadId) -> Option<&[OnScreen]> {
        let heard = self.heard.as_ref().filter(|(of, _)| *of == thread);
        heard.map(|(_, all)| all.as_slice())
    }

    pub fn why_not(&self, thread: ThreadId) -> Option<&str> {
        let why = self.failed.as_deref();
        why.filter(|_| self.of() == Some(thread) && self.on(thread).is_none())
    }

    pub fn failed(&mut self, error: &ClientError) {
        self.failed = Some(sentence(&error.to_string()));
    }

    pub fn all_watched(&self) -> impl Iterator<Item = &Which> {
        self.watched.values().map(|its| &its.which)
    }

    pub fn watched(&self, thread: ThreadId) -> impl Iterator<Item = &Which> {
        self.all_watched().filter(move |(of, ..)| *of == thread)
    }

    pub async fn news(&mut self) -> (ThreadId, Heard) {
        if let Some((thread, following)) = &mut self.open
            && let Some(all) = following.news.recv().await
        {
            return (*thread, all);
        }
        std::future::pending().await
    }

    pub fn are(&mut self, thread: ThreadId, all: Vec<OnScreen>) {
        for its in &all {
            let which = (thread, its.by.clone(), its.id.clone());
            self.viewers.entry(which).or_default().now_shows(its);
        }
        let is_open = |(_, by, id): &Which| all.iter().any(|it| (&it.by, &it.id) == (by, id));
        self.viewers.retain(|which, _| is_open(which));
        self.heard = Some((thread, all));
    }

    pub fn watch(
        &mut self,
        runtime: &Handle,
        live: &Live,
        watching: u64,
        asked: FollowScreen,
        eye: Eye,
        redraws: impl Fn() + Send + 'static,
    ) {
        let which = (asked.thread, asked.by.clone(), asked.id.clone());
        let mut frames = live.screen(asked);
        let (mut agent, glass) = (frames.agent(), self.glass.clone());
        let pointed = which.clone();
        let sees = runtime.spawn(async move {
            while let Some(frame) = frames.next().await {
                let is_late = frame.picture == Picture::Still && frames.has_more();
                if is_late {
                    continue;
                }
                let eye = eye.clone();
                if blocking(move || eye(watching, &frame)).await.is_err() {
                    return;
                }
            }
        });
        let follows = runtime.spawn(async move {
            while agent.changed().await.is_ok() {
                let at = *agent.borrow_and_update();
                locked(&glass).agent_is(&pointed, at, Instant::now());
                redraws();
            }
        });
        let runs = [sees.abort_handle(), follows.abort_handle()];
        self.watched.insert(watching, Watched { which, runs });
    }

    pub fn unwatch(&mut self, watching: u64) {
        self.watched.remove(&watching);
    }

    pub fn looks_away(&mut self) {
        self.watched.clear();
    }

    pub fn asks_about(&mut self, which: &Which, (x, y): Side) -> Option<(InTurn, Vec<Input>)> {
        let viewer = self.viewers.entry(which.clone()).or_default();
        viewer.asks_about(x, y, 1);
        viewer.next_to_send()
    }

    pub fn uses(&mut self, which: &Which, inputs: Vec<Input>) -> Option<(InTurn, Vec<Input>)> {
        let viewer = self.viewers.entry(which.clone()).or_default();
        let inputs = inputs.into_iter().filter_map(as_meant);
        inputs.for_each(|input| viewer.does(input));
        viewer.next_to_send()
    }

    pub fn arrived(
        &mut self,
        which: &Which,
        in_turn: InTurn,
        is_there: bool,
    ) -> Option<(InTurn, Vec<Input>)> {
        let viewer = self.viewers.get_mut(which)?;
        viewer.arrived(in_turn, is_there);
        is_there.then(|| viewer.next_to_send())?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_address_is_read_as_the_desktop_reads_it() {
        let mut screens = Screens::default();
        let which = (ThreadId::made_at(1), "browser".into(), "a".into());
        let go = |to: &str| Input::Go { to: to.into() };
        assert_eq!(screens.uses(&which, vec![go("javascript:alert(1)")]), None);
        let sent = screens.uses(&which, vec![go("5173")]);
        assert_eq!(sent.unwrap().1, [go("http://localhost:5173/")]);
    }
}
