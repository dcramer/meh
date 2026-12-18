use meh_link::api::{Index, Listed, StartThread};
use meh_proto::{
    content::Block,
    event::{Event, EventKind},
    gist,
    id::{DeviceId, MessageId, ThreadId},
    thread::{Need, Summary},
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
    id: Option<MessageId>,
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
        id: Option<MessageId>,
        content: Vec<Block>,
        at_ms: u64,
    ) -> &Message {
        self.last += 1;
        self.messages.push(Message {
            number: self.last,
            at_ms,
            queued: summary.now().is_in_a_turn()
                || summary.your_message_goes_out_at_ms().is_some()
                || summary.now().needs == Some(Need::SignIn),
            content,
            id,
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
        let EventKind::UserMessage { id, device, .. } = &event.kind else {
            return None;
        };
        if *device != Some(from) {
            return None;
        }
        let is_it = |message: &Message| message.thread == thread && message.after < event.seq;
        let same = |message: &Message| message.id == Some(*id);
        let at = self.messages.iter().position(same);
        let at = at.or_else(|| self.messages.iter().position(is_it))?;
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
pub struct Unconfirmed {
    messages: BTreeMap<ThreadId, (MessageId, Vec<Block>)>,
    start: Option<StartThread>,
}

fn says(content: &[Block], text: &str) -> bool {
    let said = content.iter().rev().find_map(|block| match block {
        Block::Text { text } => Some(text.as_str()),
        _ => None,
    });
    said.unwrap_or_default() == text.trim()
}

impl Unconfirmed {
    pub fn message(&mut self, thread: ThreadId, content: &[Block], now_ms: u64) -> MessageId {
        let tried = self.messages.remove(&thread);
        let same = tried.filter(|(_, tried)| tried == content);
        same.map_or_else(|| MessageId::made_at(now_ms), |(id, _)| id)
    }

    pub fn message_failed(&mut self, thread: ThreadId, id: MessageId, content: Vec<Block>) {
        self.messages.insert(thread, (id, content));
    }

    pub fn arrived(&mut self, thread: ThreadId, id: MessageId) -> Option<Vec<Block>> {
        self.messages.get(&thread).filter(|(its, _)| *its == id)?;
        self.messages.remove(&thread).map(|(_, content)| content)
    }

    pub fn start(&mut self, start: StartThread) -> StartThread {
        let mut again = start.clone();
        let tried = self.start.take();
        tried
            .filter(|tried| {
                again.id = tried.id;
                *tried == again
            })
            .unwrap_or(start)
    }

    pub fn start_failed(&mut self, start: StartThread) {
        self.start = Some(start);
    }

    pub fn started(&mut self, index: &Index) -> Option<StartThread> {
        let listed = index.threads.get(&self.start.as_ref()?.id)?;
        if is_starting(listed) {
            return None;
        }
        self.start.take()
    }

    pub fn thread_changed(&mut self, thread: ThreadId, text: &str) {
        let is_same = |(_, content): &(_, Vec<Block>)| says(content, text);
        if !self.messages.get(&thread).is_some_and(is_same) {
            self.messages.remove(&thread);
        }
    }

    pub fn start_changed(&mut self, text: &str) {
        self.start.take_if(|start| !says(&start.content, text));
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
            title: (start.title.clone()).unwrap_or_else(|| gist::title(&start.content)),
            profile: start.profile,
            choice: start.choice.clone(),
            parent: start.parent,
        },
    };
    let summary = Summary::start(&created).ok()?;
    Some(Listed {
        worker,
        project: start.project,
        summary: Summary {
            seq: 0,
            due: true,
            notes: start.notes.clone(),
            ..summary
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::State;
    use meh_link::shared::Where;
    use meh_proto::{
        event::ModelChoice,
        extension::Notes,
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
            sender: None,
            title: None,
            notes: Notes::new(),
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
                from: None,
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
        let first = sending.add(thread, &summary(4), None, vec![], 1).number;
        let second = sending.add(thread, &summary(4), None, vec![], 2).number;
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
    fn a_message_is_known_by_its_id_whatever_arrives_first() {
        let (thread, here) = (ThreadId::made_at(1), device(HERE));
        let mut sending = Sending::default();
        let id = MessageId::made_at(9);
        let first = sending.add(thread, &summary(4), None, vec![], 1).number;
        let second = sending.add(thread, &summary(4), Some(id), vec![], 2).number;
        let mut event = message(5, Some(here));
        if let EventKind::UserMessage { id: its, .. } = &mut event.kind {
            *its = id;
        }
        assert_eq!(sending.landed(thread, here, &event), Some(second));
        let other = message(6, Some(here));
        assert_eq!(sending.landed(thread, here, &other), Some(first));
    }

    #[test]
    fn only_the_same_message_sent_again_keeps_its_id() {
        let (thread, other) = (ThreadId::made_at(1), ThreadId::made_at(2));
        let said = |text: &str| vec![Block::text(text)];
        let id = MessageId::made_at(1);
        let failed = || {
            let mut unconfirmed = Unconfirmed::default();
            unconfirmed.message_failed(thread, id, said("go on"));
            unconfirmed
        };
        let mut unconfirmed = failed();
        assert_eq!(unconfirmed.message(thread, &said("go on"), 2), id);
        assert_ne!(
            unconfirmed.message(thread, &said("go on"), 2),
            id,
            "it went well, so saying it again is a new message"
        );
        assert_ne!(failed().message(thread, &said("go on!"), 2), id);
        assert_ne!(failed().message(other, &said("go on"), 2), id);

        let mut unconfirmed = failed();
        unconfirmed.thread_changed(thread, "go on ");
        assert_eq!(unconfirmed.message(thread, &said("go on"), 2), id);
        let mut unconfirmed = failed();
        unconfirmed.thread_changed(thread, "");
        assert_ne!(
            unconfirmed.message(thread, &said("go on"), 3),
            id,
            "typed again later, it's a new message"
        );

        let mut unconfirmed = failed();
        assert_eq!(unconfirmed.arrived(thread, MessageId::made_at(1)), None);
        assert_eq!(unconfirmed.arrived(thread, id), Some(said("go on")));
        assert_ne!(unconfirmed.message(thread, &said("go on"), 4), id);
    }

    #[test]
    fn only_the_same_thread_started_again_keeps_its_id() {
        let first = start("Fix the race");
        let id = first.id;
        let again = |on: Where| StartThread {
            id: ThreadId::made_at(2),
            on,
            ..first.clone()
        };
        let same = || again(first.on.clone());
        let failed = || {
            let mut unconfirmed = Unconfirmed::default();
            unconfirmed.start_failed(first.clone());
            unconfirmed
        };
        let mut unconfirmed = failed();
        assert_eq!(unconfirmed.start(same()).id, id);
        assert_ne!(unconfirmed.start(same()).id, id);
        let elsewhere = Where::Computer { id: device(3) };
        assert_ne!(failed().start(again(elsewhere)).id, id);

        let mut unconfirmed = failed();
        unconfirmed.start_changed("Fix the race");
        assert_eq!(unconfirmed.start(same()).id, id);
        let mut unconfirmed = failed();
        unconfirmed.start_changed("Fix the other race");
        assert_ne!(unconfirmed.start(same()).id, id);

        let mut unconfirmed = failed();
        let mut index = Index::default();
        assert_eq!(unconfirmed.started(&index), None);
        let mut shown = listed(&first, device(2), 5).unwrap();
        index.threads.insert(id, shown.clone());
        assert_eq!(unconfirmed.started(&index), None, "it's only shown early");
        shown.summary.seq = 2;
        index.threads.insert(id, shown);
        assert_eq!(unconfirmed.started(&index), Some(first.clone()));
        assert_eq!(unconfirmed.started(&index), None, "it's said once");
    }

    #[test]
    fn a_thread_shows_while_it_starts_and_gives_way_to_the_real_one() {
        let start = start("Fix the race. Then test it.");
        let shown = listed(&start, device(2), 5).unwrap();
        assert_eq!(shown.summary.title, "Fix the race");
        assert_eq!(State::of(&shown.summary), State::Working);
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
