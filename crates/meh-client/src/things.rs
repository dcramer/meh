use crate::{
    board::Board,
    known::{Seen, Slot, Version},
    link::Link,
    outbox::is_starting,
};
use meh_link::{
    api::threads::{ListThings, ThingPage},
    client::ClientError,
};
use meh_proto::{event::Event, id::ThreadId, thing::Thing};

impl Board {
    pub fn wants_things(&mut self, thread: ThreadId) {
        let listed = self.index.threads.get(&thread);
        let listed = listed.filter(|it| !is_starting(it));
        let now = listed.map(|it| (it.summary.last_shown, it.status.is_away));
        if let Some(version) = now.map(Version::exactly) {
            self.wants(ListThings::newest(thread), version);
        }
    }

    pub fn things(&self, thread: ThreadId) -> Seen<ThingPage> {
        self.seen(&Slot::of(&ListThings::newest(thread)))
    }
}

pub async fn list(
    link: Link,
    asked: ListThings,
    at_least: usize,
) -> Result<ThingPage, ClientError> {
    let mut all = link.ask(asked.clone()).await?;
    while let Some(before) = all.next.filter(|_| all.items.len() < at_least) {
        let more = ListThings {
            before: Some(before),
            ..asked.clone()
        };
        let more = link.ask(more).await?;
        all.items.extend(more.items);
        all.next = more.next;
    }
    Ok(all)
}

pub(crate) fn in_events(events: &[Event]) -> Vec<Thing> {
    let mut all: Vec<Thing> = vec![];
    for thing in events.iter().flat_map(Thing::all_in) {
        all.retain(|before| !thing.replaces(before));
        all.push(thing);
    }
    all.reverse();
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::{Mock, Pacing, Scenario};
    use meh_proto::{
        content::{Block, Data},
        event::EventKind,
    };
    use tokio::runtime::Handle;

    #[tokio::test]
    async fn as_much_is_listed_as_was_there_and_the_rest_waits() {
        let mock = Mock::new(Scenario::Typical, Pacing::Instant);
        let link = mock.link(Handle::current());
        let index = link.index().await.unwrap();
        let (&thread, _) = index.threads.iter().next().unwrap();
        let picture = |at: usize| Block::Image {
            mime: "image/png".into(),
            data: Data::Text(String::new()),
            name: Some(format!("{at}.png")),
            size: None,
        };
        let shown = EventKind::Shown {
            content: (0..7).map(picture).collect(),
            by: "show".into(),
        };
        mock.append_event(thread, shown);
        let asked = ListThings {
            words: ".png".into(),
            limit: Some(2),
            ..ListThings::newest(thread)
        };
        let page = list(link.clone(), asked.clone(), 3).await.unwrap();
        let titles: Vec<_> = page
            .items
            .iter()
            .map(|it| it.title.clone().unwrap())
            .collect();
        assert_eq!(titles, ["6.png", "5.png", "4.png", "3.png"]);
        let rest = ListThings {
            before: page.next,
            ..asked
        };
        let rest = list(link, rest, usize::MAX).await.unwrap();
        assert_eq!((rest.items.len(), rest.next), (3, None));
    }
}
