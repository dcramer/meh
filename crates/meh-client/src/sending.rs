use meh_link::api::{Index, Listed, StartThread};
use meh_proto::{
    content::Block,
    event::{Event, EventKind},
    gist,
    id::{DeviceId, ThreadId},
    thread::Summary,
};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Message {
    pub number: u64,
    pub at_ms: u64,
    pub queued: bool,
    pub content: Vec<Block>,
    #[serde(skip)]
    thread: ThreadId,
    #[serde(skip)]
    after: u64,
}

#[derive(Default)]
pub struct Sending {
    last: u64,
    messages: Vec<Message>,
}

impl Sending {
    pub fn add(
        &mut self,
        thread: ThreadId,
        summary: &Summary,
        content: Vec<Block>,
        at_ms: u64,
    ) -> &Message {
        self.last += 1;
        self.messages.push(Message {
            number: self.last,
            at_ms,
            queued: summary.running
                || (summary.paused_until_ms.is_some() && !summary.goes_on_when_told())
                || summary.sign_in.is_some(),
            content,
            thread,
            after: summary.seq,
        });
        &self.messages[self.messages.len() - 1]
    }

    pub fn to(&self, thread: ThreadId) -> Vec<&Message> {
        let all = self.messages.iter();
        all.filter(|message| message.thread == thread).collect()
    }

    pub fn landed(&mut self, thread: ThreadId, from: DeviceId, event: &Event) -> Option<u64> {
        let EventKind::UserMessage { device, .. } = &event.kind else {
            return None;
        };
        if *device != Some(from) {
            return None;
        }
        let is_it = |message: &Message| message.thread == thread && message.after < event.seq;
        let at = self.messages.iter().position(is_it)?;
        Some(self.messages.remove(at).number)
    }

    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    pub fn forget(&mut self, number: u64) {
        self.messages.retain(|message| message.number != number);
    }

    pub fn forget_thread(&mut self, thread: ThreadId) {
        self.messages.retain(|message| message.thread != thread);
    }
}

#[derive(Default)]
pub struct Starting(BTreeMap<ThreadId, Listed>);

pub fn is_starting(listed: &Listed) -> bool {
    listed.summary.seq == 0
}

impl Starting {
    pub fn add(&mut self, index: &mut Index, start: &StartThread, listed: Listed) {
        self.0.insert(start.id, listed);
        self.show(index);
    }

    pub fn show(&mut self, index: &mut Index) {
        self.0.retain(|id, listed| {
            let known = index.threads.entry(*id).or_insert_with(|| listed.clone());
            is_starting(known)
        });
    }

    pub fn failed(&mut self, index: &mut Index, thread: ThreadId) -> bool {
        self.0.remove(&thread);
        let failed = index.threads.get(&thread).is_none_or(is_starting);
        if failed {
            index.threads.remove(&thread);
        }
        failed
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

pub fn listed(start: &StartThread, worker: DeviceId, now_ms: u64) -> Option<Listed> {
    let created = Event {
        seq: 1,
        at_ms: now_ms,
        kind: EventKind::Created {
            title: gist::title(&start.content),
            profile: start.profile,
            choice: start.choice.clone(),
            parent: start.parent,
        },
    };
    let summary = Summary::start(&created).ok()?;
    Some(Listed {
        worker,
        project: start.project,
        summary: Summary { seq: 0, ..summary },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::shared::Where;
    use meh_proto::{
        event::ModelChoice,
        id::{MessageId, ProfileId, ProjectId},
    };

    const HERE: u64 = 1;

    fn device(n: u64) -> DeviceId {
        DeviceId::made_at(n)
    }

    fn start(text: &str) -> StartThread {
        StartThread {
            id: ThreadId::made_at(1),
            on: Where::Computer { id: device(2) },
            project: ProjectId::made_at(1),
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "opus".into(),
                effort: None,
            },
            content: vec![Block::text(text)],
            parent: None,
            title: None,
        }
    }

    fn message(seq: u64, device: Option<DeviceId>) -> Event {
        Event {
            seq,
            at_ms: seq,
            kind: EventKind::UserMessage {
                id: MessageId::made_at(seq),
                content: vec![Block::text("hi")],
                device,
                queued: false,
            },
        }
    }

    fn summary(seq: u64) -> Summary {
        let listed = listed(&start("hi"), device(2), 1).unwrap();
        Summary {
            seq,
            ..listed.summary
        }
    }

    #[test]
    fn a_message_is_on_its_way_until_the_log_has_it() {
        let (thread, other) = (ThreadId::made_at(1), ThreadId::made_at(2));
        let here = device(HERE);
        let mut sending = Sending::default();
        let first = sending.add(thread, &summary(4), vec![], 1).number;
        let second = sending.add(thread, &summary(4), vec![], 2).number;
        assert_eq!(sending.landed(thread, here, &message(4, Some(here))), None);
        assert_eq!(sending.landed(thread, here, &message(5, None)), None);
        let elsewhere = message(6, Some(device(9)));
        assert_eq!(sending.landed(thread, here, &elsewhere), None);
        assert_eq!(sending.landed(other, here, &message(7, Some(here))), None);
        assert_eq!(
            sending.landed(thread, here, &message(7, Some(here))),
            Some(first)
        );
        assert_eq!(sending.to(thread).len(), 1);
        sending.forget(second);
        assert!(sending.to(thread).is_empty());
    }

    #[test]
    fn a_thread_shows_while_it_starts_and_gives_way_to_the_real_one() {
        let start = start("Fix the race. Then test it.");
        let shown = listed(&start, device(2), 5).unwrap();
        assert_eq!(shown.summary.title, "Fix the race");
        let (mut index, mut starting) = (Index::default(), Starting::default());
        starting.add(&mut index, &start, shown.clone());
        assert!(is_starting(&index.threads[&start.id]));

        index = Index::default();
        starting.show(&mut index);
        assert!(is_starting(&index.threads[&start.id]));

        let mut real = shown;
        real.summary.seq = 2;
        index.threads.insert(start.id, real);
        starting.show(&mut index);
        assert!(!starting.failed(&mut index, start.id));
        assert!(index.threads.contains_key(&start.id));
        index.threads.clear();
        starting.show(&mut index);
        assert!(index.threads.is_empty());
    }

    #[test]
    fn a_thread_that_never_started_goes_away() {
        let start = start("hi");
        let (mut index, mut starting) = (Index::default(), Starting::default());
        let shown = listed(&start, device(2), 5).unwrap();
        starting.add(&mut index, &start, shown);
        assert!(starting.failed(&mut index, start.id));
        starting.show(&mut index);
        assert!(index.threads.is_empty());
    }
}
