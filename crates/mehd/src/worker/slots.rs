use meh_link::api::Line;
use meh_proto::id::ThreadId;
use tokio::sync::watch;

#[derive(Clone)]
pub struct Slots(watch::Sender<Room>);

#[derive(Debug)]
pub struct Room {
    most: u32,
    running: u32,
    is_closed: bool,
    is_over: bool,
    last: u64,
    line: Vec<InLine>,
}

#[derive(Debug)]
struct InLine {
    number: u64,
    thread: ThreadId,
}

pub struct Slot(Slots);

pub struct Place {
    slots: Slots,
    number: u64,
}

impl Room {
    fn has_room(&self) -> bool {
        !self.is_closed && !self.is_over && self.running < self.most
    }

    pub fn waits_for_room(&self) -> Option<Line> {
        let threads: Vec<_> = self.line.iter().map(|it| it.thread).collect();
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
            is_over: false,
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

    pub fn let_nobody_else_start(&self) {
        self.0.send_modify(|room| room.is_over = true);
    }

    pub fn take(&self) -> Option<Slot> {
        let is_taken = self.0.send_if_modified(|room| {
            let takes = room.has_room() && room.line.is_empty();
            room.running += u32::from(takes);
            takes
        });
        is_taken.then(|| Slot(self.clone()))
    }

    pub fn count(&self) -> Slot {
        self.0.send_modify(|room| room.running += 1);
        Slot(self.clone())
    }

    pub fn lets_keep(&self, gives_way: bool) -> bool {
        let room = self.0.borrow();
        let is_its = !gives_way || room.line.is_empty();
        is_its && !room.is_closed && room.running <= room.most
    }

    pub fn has_come_to(&self, thread: ThreadId) -> bool {
        let room = self.0.borrow();
        room.has_room() && room.line.first().is_some_and(|it| it.thread == thread)
    }

    pub fn line_up(&self, thread: ThreadId) -> Place {
        let mut number = 0;
        self.0.send_modify(|room| {
            room.last += 1;
            number = room.last;
            room.line.push(InLine { number, thread });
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
            let is_next = room.line.first().map(|it| it.number) == Some(self.number);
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
        let first = slots.take().unwrap();
        assert!(slots.take().is_none());
        let mut waits = [one, two, three].map(|it| Box::pin(slots.line_up(it).comes()));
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
        assert!(slots.take().is_none(), "nobody jumps the line");
        assert!(now(&mut waits[1]).is_some());
    }

    #[test]
    fn it_closes_only_once_nothing_runs_and_opens_again() {
        let slots = Slots::new(2);
        let running = slots.take();
        assert!(!slots.close());
        drop(running);
        assert!(slots.close());
        assert!(slots.take().is_none());
        slots.open();
        assert!(slots.take().is_some());
    }

    #[test]
    fn whats_given_back_at_the_end_goes_to_nobody() {
        let one = ThreadId::made_at(1);
        let slots = Slots::new(1);
        let first = slots.take();
        let mut waits = Box::pin(slots.line_up(one).comes());
        slots.let_nobody_else_start();
        drop(first);
        slots.open();
        assert!(now(&mut waits).is_none());
        assert!(slots.take().is_none());
        assert_eq!(line(&slots), Some((1, vec![one])));
    }

    #[test]
    fn a_counted_turn_holds_a_place_even_above_the_limit() {
        let one = ThreadId::made_at(1);
        let slots = Slots::new(1);
        let first = slots.take().unwrap();
        let mut waits = Box::pin(slots.line_up(one).comes());
        let extra = slots.count();
        assert!(!slots.lets_keep(false));
        assert!(!slots.close());
        drop(first);
        assert!(now(&mut waits).is_none(), "the extra turn fills the limit");
        assert!(!slots.close());
        assert!(slots.lets_keep(false));
        drop(extra);
        assert!(now(&mut waits).is_some());
    }
}
