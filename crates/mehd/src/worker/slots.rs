use meh_link::api::Line;
use meh_proto::id::ThreadId;
use std::collections::BTreeSet;
use tokio::sync::watch;

#[derive(Clone)]
pub struct Slots(watch::Sender<Room>);

#[derive(Debug)]
pub struct Room {
    most: u32,
    running: u32,
    is_closed: bool,
    puts_off: bool,
    last: u64,
    line: Vec<InLine>,
}

#[derive(Debug)]
struct InLine {
    number: u64,
    thread: ThreadId,
    starts_anyway: bool,
}

pub struct Slot(Slots);

pub struct Place {
    slots: Slots,
    number: u64,
}

impl Room {
    fn has_room(&self) -> bool {
        !self.is_closed && self.running < self.most
    }

    fn may_start(&self) -> impl Iterator<Item = &InLine> {
        let may = |it: &&InLine| it.starts_anyway || !self.puts_off;
        self.line.iter().filter(may)
    }

    pub fn put_off(&self) -> BTreeSet<ThreadId> {
        let waits = self.line.iter().filter(|it| !it.starts_anyway);
        waits.map(|it| it.thread).collect()
    }

    pub fn waits_for_room(&self) -> Option<Line> {
        let threads: Vec<_> = self.may_start().map(|it| it.thread).collect();
        let most = self.most;
        (!self.is_closed && !threads.is_empty()).then_some(Line { most, threads })
    }
}

impl Slots {
    pub fn new(most: u32) -> Self {
        Self(watch::Sender::new(Room {
            most: most.max(1),
            running: 0,
            is_closed: false,
            puts_off: false,
            last: 0,
            line: vec![],
        }))
    }

    pub fn room(&self) -> watch::Receiver<Room> {
        self.0.subscribe()
    }

    pub fn most(&self) -> u32 {
        self.0.borrow().most
    }

    pub fn set_most(&self, most: u32) {
        let most = most.max(1);
        self.0.send_if_modified(|room| {
            let is_new = room.most != most;
            room.most = most;
            is_new
        });
    }

    pub fn put_off(&self, is_on: bool) {
        self.0.send_modify(|room| room.puts_off = is_on);
    }

    pub fn puts_off(&self) -> bool {
        self.0.borrow().puts_off
    }

    pub fn close(&self) -> bool {
        self.0.send_if_modified(|room| {
            let closes = room.running == 0 && !room.is_closed;
            room.is_closed |= closes;
            closes
        })
    }

    pub fn open(&self) {
        self.0.send_modify(|room| room.is_closed = false);
    }

    pub fn take(&self, starts_anyway: bool) -> Option<Slot> {
        let is_taken = self.0.send_if_modified(|room| {
            let may_start = starts_anyway || !room.puts_off;
            let takes = may_start && room.has_room() && room.may_start().next().is_none();
            room.running += u32::from(takes);
            takes
        });
        is_taken.then(|| Slot(self.clone()))
    }

    pub fn count(&self) -> Slot {
        self.0.send_modify(|room| room.running += 1);
        Slot(self.clone())
    }

    pub fn lets_keep(&self) -> bool {
        let room = self.0.borrow();
        !room.is_closed && !room.puts_off && room.running <= room.most
    }

    pub fn has_come_to(&self, thread: ThreadId) -> bool {
        let room = self.0.borrow();
        room.has_room()
            && room
                .may_start()
                .next()
                .is_some_and(|it| it.thread == thread)
    }

    pub fn line_up(&self, thread: ThreadId, starts_anyway: bool) -> Place {
        let mut number = 0;
        self.0.send_modify(|room| {
            room.last += 1;
            number = room.last;
            room.line.push(InLine {
                number,
                thread,
                starts_anyway,
            });
        });
        let slots = self.clone();
        Place { slots, number }
    }
}

impl Place {
    pub async fn comes(self) -> Slot {
        let mut room = self.slots.room();
        loop {
            if let Some(slot) = self.take() {
                return slot;
            }
            let _ = room.changed().await;
        }
    }

    fn take(&self) -> Option<Slot> {
        let is_taken = self.slots.0.send_if_modified(|room| {
            let is_next = room.may_start().next().map(|it| it.number) == Some(self.number);
            let takes = is_next && room.has_room();
            if takes {
                room.running += 1;
                room.line.retain(|it| it.number != self.number);
            }
            takes
        });
        is_taken.then(|| Slot(self.slots.clone()))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.slots.0.send_if_modified(|room| {
            let before = room.line.len();
            room.line.retain(|it| it.number != self.number);
            room.line.len() != before
        });
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.0.send_modify(|room| room.running -= 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        pin::Pin,
        task::{Context, Poll, Waker},
    };

    fn now(comes: &mut Pin<Box<impl Future<Output = Slot>>>) -> Option<Slot> {
        match comes.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(slot) => Some(slot),
            Poll::Pending => None,
        }
    }

    fn line(slots: &Slots) -> Option<(u32, Vec<ThreadId>)> {
        let line = slots.0.borrow().waits_for_room();
        line.map(|line| (line.most, line.threads))
    }

    #[test]
    fn a_higher_limit_starts_who_waits_and_a_lower_one_lets_the_others_finish() {
        let [one, two, three] = [1, 2, 3].map(ThreadId::made_at);
        let slots = Slots::new(1);
        let first = slots.take(false).unwrap();
        assert!(slots.take(false).is_none());
        let mut waits = [one, two, three].map(|it| Box::pin(slots.line_up(it, false).comes()));
        assert!([one, two, three].iter().all(|it| !slots.has_come_to(*it)));
        assert_eq!(line(&slots), Some((1, vec![one, two, three])));
        assert!(waits.iter_mut().all(|it| now(it).is_none()));

        slots.set_most(2);
        assert!(slots.has_come_to(one) && !slots.has_come_to(two));
        let second = now(&mut waits[0]).unwrap();
        assert!(now(&mut waits[1]).is_none());
        assert_eq!(line(&slots), Some((2, vec![two, three])));

        slots.set_most(1);
        drop(first);
        assert!(now(&mut waits[1]).is_none(), "one is enough");
        drop(second);
        assert!(now(&mut waits[2]).is_none(), "it's not next");
        assert!(slots.take(false).is_none(), "nobody jumps the line");
        assert!(now(&mut waits[1]).is_some());
    }

    #[test]
    fn who_an_update_puts_off_doesnt_wait_for_room() {
        let [one, two] = [1, 2].map(ThreadId::made_at);
        let slots = Slots::new(1);
        let _running = slots.take(false);
        slots.put_off(true);
        let _places = [slots.line_up(one, false), slots.line_up(two, true)];
        assert_eq!(line(&slots), Some((1, vec![two])));
        assert_eq!(slots.0.borrow().put_off(), [one].into());
        slots.put_off(false);
        assert_eq!(line(&slots), Some((1, vec![one, two])));
    }

    #[test]
    fn it_closes_only_once_nothing_runs_and_opens_again() {
        let slots = Slots::new(2);
        let running = slots.take(false);
        assert!(!slots.close());
        drop(running);
        assert!(slots.close());
        assert!(slots.take(false).is_none());
        slots.open();
        assert!(slots.take(false).is_some());
    }

    #[test]
    fn a_counted_turn_holds_a_place_even_above_the_limit() {
        let one = ThreadId::made_at(1);
        let slots = Slots::new(1);
        let first = slots.take(false).unwrap();
        let mut waits = Box::pin(slots.line_up(one, false).comes());
        let extra = slots.count();
        assert!(!slots.lets_keep());
        assert!(!slots.close());
        drop(first);
        assert!(now(&mut waits).is_none(), "the extra turn fills the limit");
        assert!(!slots.close());
        assert!(slots.lets_keep());
        drop(extra);
        assert!(now(&mut waits).is_some());
    }
}
