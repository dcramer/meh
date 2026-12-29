pub mod viewport;

use meh_client::{
    formatting::sentence,
    link::{Following, Frames},
    live_sessions::LiveSessions,
    tabs::read_url,
};
use meh_link::{
    api::{AgentIsAt, Frame, InTurn, Input, OnScreen, Picture, screen::FollowScreen},
    client::ClientError,
};
use meh_proto::id::ThreadId;
use meh_screens::{view::Side, viewer::Viewer};
use meh_telemetry::blocking;
use std::{
    collections::{BTreeMap, HashMap},
    ops::ControlFlow,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Instant,
};
use tokio::{runtime::Handle, sync::watch, task::AbortHandle};

use viewport::Glass;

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
    run: AbortHandle,
}

impl Drop for Watched {
    fn drop(&mut self) {
        self.run.abort();
    }
}

struct Sees {
    which: Which,
    watching: u64,
    eye: Eye,
    glass: Arc<Mutex<Glass>>,
}

impl Sees {
    async fn shows(
        &self,
        frames: Frames,
        is_held: &mut watch::Receiver<bool>,
        redraws: &impl Fn(),
    ) -> ControlFlow<()> {
        let agent = frames.agent();
        tokio::select! {
            then = self.draws(frames, is_held) => then,
            () = self.follows(agent, redraws) => ControlFlow::Break(()),
        }
    }

    async fn draws(
        &self,
        mut frames: Frames,
        is_held: &mut watch::Receiver<bool>,
    ) -> ControlFlow<()> {
        loop {
            let next = tokio::select! {
                biased;
                _ = is_held.wait_for(|held| *held) => return ControlFlow::Continue(()),
                next = frames.next() => next,
            };
            let Some((frame, drawing)) = next else {
                return ControlFlow::Break(());
            };
            let is_late = frame.picture == Picture::Still && frames.has_more();
            if is_late {
                continue;
            }
            let (eye, watching) = (self.eye.clone(), self.watching);
            if blocking(move || eye(watching, &frame)).await.is_err() {
                return ControlFlow::Break(());
            }
            drawing.is_over();
        }
    }

    async fn follows(&self, mut agent: watch::Receiver<Option<AgentIsAt>>, redraws: &impl Fn()) {
        while agent.changed().await.is_ok() {
            let at = *agent.borrow_and_update();
            locked(&self.glass).agent_is(&self.which, at, Instant::now());
            redraws();
        }
        std::future::pending().await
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

    pub fn follow(&mut self, of: Option<(ThreadId, LiveSessions)>) {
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
        live: &LiveSessions,
        watching: u64,
        asked: FollowScreen,
        eye: Eye,
        redraws: impl Fn() + Send + Sync + 'static,
    ) {
        let which = (asked.thread, asked.by.clone(), asked.id.clone());
        let (live, glass) = (live.clone(), self.glass.clone());
        let mut is_held = self.glass().is_held();
        let sees = Sees {
            which: which.clone(),
            watching,
            eye,
            glass,
        };
        let watches = runtime.spawn(async move {
            while is_held.wait_for(|held| !held).await.is_ok() {
                let frames = live.screen(asked.clone());
                if sees.shows(frames, &mut is_held, &redraws).await.is_break() {
                    return;
                }
            }
        });
        let run = watches.abort_handle();
        self.watched.insert(watching, Watched { which, run });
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
    use meh_client::{
        client_state::{ClientState, Stores},
        mock::{Mock, Pacing, Scenario},
    };
    use meh_link::api::Pointed;
    use meh_testing::soon;
    use serde_json::{Value, json};
    use tokio::sync::mpsc;

    #[tokio::test]
    async fn a_view_held_still_for_a_note_isnt_sent_pictures_until_it_goes_on() {
        let mock = Mock::new(Scenario::Typical, Pacing::Instant);
        let (mut board, _) = ClientState::new(Stores::memory());
        board.link = Some(mock.link(Handle::current()));
        let live = board.live().unwrap();
        let mut screens = Screens::default();
        let (thread, its) = soon(async {
            for thread in mock.threads() {
                screens.follow(Some((thread, live.clone())));
                if let Some(its) = screens.news().await.1.unwrap().pop() {
                    return (thread, its);
                }
            }
            panic!("a thread has a screen");
        })
        .await;
        let which = (thread, its.by.clone(), its.id.clone());
        let its = OnScreen {
            points: true,
            ..its
        };
        screens.glass().has_open(thread, &[its]);
        let glass = screens.glass.clone();
        let does = |does: Value| {
            let does = serde_json::from_value(does).unwrap();
            let mut glass = locked(&glass);
            glass.does(does, Instant::now());
            glass.drawn(Instant::now());
        };
        does(json!({"do": "opens", "thread": thread, "by": which.1, "id": which.2}));
        does(json!({"do": "takes_room", "width": 480, "height": 900}));
        does(json!({"do": "shows", "width": 480, "height": 900}));
        does(json!({"do": "switches", "to": "annotate"}));

        let (shows, mut shown) = mpsc::unbounded_channel();
        let eye: Eye = Arc::new(move |_, _| shows.send(()).unwrap_or_default());
        let asked = FollowScreen {
            thread,
            by: which.1.clone(),
            id: which.2.clone(),
            takes_video: false,
            takes_agent: true,
            watch: None,
        };
        screens.watch(&Handle::current(), &live, 1, asked, eye, || {});
        soon(shown.recv()).await.unwrap();

        let tap = serde_json::from_value(json!({"do": "taps", "x": 9, "y": 9})).unwrap();
        let wants = screens.glass().does(tap, Instant::now());
        let [viewport::Wants::AsksAbout(at)] = wants[..] else {
            panic!("it asks one thing: {wants:?}");
        };
        let thing = Pointed {
            said: "button \"Buy\"".into(),
            ..Pointed::default()
        };
        screens.glass().found(&which, at, Some(thing), "");
        does(json!({"do": "goes"}));
        meh_testing::comes_to_rest().await;

        does(json!({"do": "closes"}));
        soon(shown.recv()).await.unwrap();
    }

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
