use meh_client::{
    inputs::Inputs,
    link::{Following, Link},
    tabs::read_url,
};
use meh_link::api::{Frame, Input, OnScreen, Picture, screen::FollowScreen};
use meh_proto::id::ThreadId;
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
    inputs: HashMap<Which, Inputs>,
}

impl Screens {
    pub fn of(&self) -> Option<ThreadId> {
        self.open.as_ref().map(|(thread, _)| *thread)
    }

    pub fn follow(&mut self, of: Option<(ThreadId, &Link)>) {
        self.open = of.map(|(thread, link)| (thread, link.follow_screens(thread)));
        self.inputs.clear();
    }

    pub async fn news(&mut self) -> (ThreadId, Vec<OnScreen>) {
        if let Some((thread, following)) = &mut self.open
            && let Some(all) = following.news.recv().await
        {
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
                let is_late = frame.picture == Picture::Jpeg && frames.has_more();
                if !is_late {
                    eye(watching, &frame);
                }
            }
        });
        self.watched.insert(watching, Watched(sees.abort_handle()));
    }

    pub fn unwatch(&mut self, watching: u64) {
        self.watched.remove(&watching);
    }

    pub fn looks_away(&mut self) {
        self.watched.clear();
    }

    pub fn uses(&mut self, which: &Which, inputs: Vec<Input>) -> Option<Vec<Input>> {
        let waiting = self.inputs.entry(which.clone()).or_default();
        let inputs = inputs.into_iter().filter_map(as_meant);
        inputs.for_each(|input| waiting.add(input));
        waiting.next_to_send()
    }

    pub fn arrived(&mut self, which: &Which, is_there: bool) -> Option<Vec<Input>> {
        let waiting = self.inputs.get_mut(which)?;
        waiting.arrived(is_there);
        waiting.next_to_send()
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
        assert_eq!(sent, Some(vec![go("http://localhost:5173/")]));
    }
}
