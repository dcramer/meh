use crate::{
    link::BoxFuture,
    outbox::is_starting,
    query::{Gets, Query, Version},
};
use meh_link::{
    api::{
        Index,
        threads::{ListThings, ThingPage},
    },
    client::ClientError,
};
use meh_proto::{artifact::Artifact, event::Event, id::ThreadId};
use std::time::Duration;

pub(crate) const TYPING_RESTS: Duration = Duration::from_millis(120);

#[derive(Clone, Debug, PartialEq)]
pub struct ThreadArtifacts {
    pub thread: ThreadId,
    pub words: String,
    pub at_least: usize,
}

impl ThreadArtifacts {
    pub fn newest(thread: ThreadId) -> Self {
        Self {
            thread,
            words: String::new(),
            at_least: 0,
        }
    }

    fn asks(&self) -> ListThings {
        ListThings {
            words: self.words.clone(),
            ..ListThings::newest(self.thread)
        }
    }
}

impl Query for ThreadArtifacts {
    type Answer = ThingPage;

    const NAME: &'static str = "ThingsIn";

    fn key(&self) -> String {
        let part = if self.at_least == 0 { "newest" } else { "all" };
        format!("{} {part} {}", self.thread, self.words)
    }

    fn version(&self, index: &Index) -> Version {
        let its = index.threads.get(&self.thread);
        Version::newest_of(
            its.map(|it| (it.summary.last_shown, it.status.is_away, is_starting(it))),
        )
    }

    fn goes_with(&self) -> Option<ThreadId> {
        Some(self.thread)
    }

    fn has_enough(&self, page: &ThingPage) -> bool {
        page.next.is_none() || page.items.len() >= self.at_least
    }

    fn ask(&self, _: &Index, gets: Gets<ThingPage>) -> BoxFuture<Result<ThingPage, ClientError>> {
        let its = self.clone();
        Box::pin(async move {
            let had = gets.had();
            if had.is_none() && !its.words.is_empty() {
                tokio::time::sleep(TYPING_RESTS).await;
            }
            let mut all = match had.filter(|had| had.is_right) {
                Some(had) => ThingPage::clone(&had.answer),
                None => gets.ask(its.asks()).await?,
            };
            while !its.has_enough(&all) {
                let more = ListThings {
                    before: all.next,
                    ..its.asks()
                };
                let more = gets.ask(more).await?;
                all.items.extend(more.items);
                (all.total, all.next) = (more.total, more.next);
            }
            Ok(all)
        })
    }
}

pub(crate) fn in_events(events: &[Event]) -> Vec<Artifact> {
    let mut all: Vec<Artifact> = vec![];
    for thing in events.iter().flat_map(Artifact::all_in) {
        all.retain(|before| !thing.replaces(before));
        all.push(thing);
    }
    all.reverse();
    all
}
