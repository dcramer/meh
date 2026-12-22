use meh_client::{
    link::{Following, Link},
    tabs::read_url,
};
use meh_link::api::{Frame, InTurn, Input, OnScreen, Picture, screen::FollowScreen};
use meh_proto::id::ThreadId;
use meh_screens::viewer::Viewer;
use meh_telemetry::blocking;
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};
use tokio::{runtime::Handle, task::AbortHandle};

pub type Eye = Arc<dyn Fn(u64, &Frame) + Send + Sync>;

pub type Which = (ThreadId, String, String);

fn as_meant(input: Input) -> Option<Input> {
    match input {
        Input::Go { to } => read_url(&to).map(|to| Input::Go { to }),
        input => Some(input),
    }
}

struct Watched(AbortHandle);

impl Drop for Watched {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Default)]
pub struct Screens {
    open: Option<(ThreadId, Following<Vec<OnScreen>>)>,
    watched: BTreeMap<u64, Watched>,
    viewers: HashMap<Which, Viewer>,
}

impl Screens {
    pub fn of(&self) -> Option<ThreadId> {
        self.open.as_ref().map(|(thread, _)| *thread)
    }

    pub fn follow(&mut self, of: Option<(ThreadId, &Link)>) {
        self.open = of.map(|(thread, link)| (thread, link.follow_screens(thread)));
        self.viewers.clear();
    }

    pub async fn news(&mut self) -> (ThreadId, Vec<OnScreen>) {
        if let Some((thread, following)) = &mut self.open
            && let Some(all) = following.news.recv().await
        {
            for its in &all {
                let which = (*thread, its.by.clone(), its.id.clone());
                self.viewers.entry(which).or_default().now_shows(its);
            }
            let is_open = |(_, by, id): &Which| all.iter().any(|it| (&it.by, &it.id) == (by, id));
            self.viewers.retain(|which, _| is_open(which));
            return (*thread, all);
        }
        std::future::pending().await
    }

    pub fn watch(
        &mut self,
        runtime: &Handle,
        link: &Link,
        watching: u64,
        asked: FollowScreen,
        eye: Eye,
    ) {
        let mut frames = link.follow_screen(asked);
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
        self.watched.insert(watching, Watched(sees.abort_handle()));
    }

    pub fn unwatch(&mut self, watching: u64) {
        self.watched.remove(&watching);
        self.stop_pointing();
    }

    pub fn looks_away(&mut self) {
        self.watched.clear();
        self.stop_pointing();
    }

    pub fn points(&mut self, which: Which, is_pointing: bool) {
        self.stop_pointing();
        self.viewers.entry(which).or_default().points(is_pointing);
    }

    pub fn pointing(&self) -> Option<&Which> {
        let mut all = self.viewers.iter();
        all.find_map(|(which, viewer)| viewer.is_pointing().then_some(which))
    }

    fn stop_pointing(&mut self) {
        self.viewers.values_mut().for_each(|it| it.points(false));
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
