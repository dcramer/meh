use std::{
    collections::{VecDeque, vec_deque::Drain},
    time::Duration,
};
use tokio::time::Instant;

const MOST_PICTURES: usize = 32;
const MOST_BYTES: usize = 2 * 1024 * 1024;
const USUAL_OF_THE_LAST: Duration = Duration::from_secs(10);
const SPEED_OF_THE_LAST: Duration = Duration::from_secs(5);
const ARRIVED_IN_THE_LAST: Duration = Duration::from_millis(600);
const MOST_KEPT: usize = 1024;
const LEAST_LATE: Duration = Duration::from_millis(12);
const LATE_BY: f64 = 0.15;
const TRIES_AGAIN_AFTER: Duration = Duration::from_secs(1);
const TRIES_AGAIN_BY: Duration = Duration::from_secs(8);
const LEAVES_FREE: f64 = 0.8;
const HEAVIER_AFTER: Duration = Duration::from_secs(4);
const HEAVIER_BY: Duration = Duration::from_secs(60);
const ANYTHING_FITS: f64 = 8. * 1024. * 1024.;
pub const STALLS_AFTER: Duration = Duration::from_secs(10);
const SLOWEST: f64 = 16. * 1024.;

#[derive(Clone, Copy)]
pub struct BitrateStep {
    each: Duration,
    by: f64,
}

impl BitrateStep {
    pub const PICTURES: Self = Self {
        each: Duration::from_millis(500),
        by: 1.12,
    };
    pub const VIDEO: Self = Self {
        each: Duration::from_secs(2),
        by: 1.25,
    };
}

struct Out {
    number: u64,
    bytes: usize,
    sent: Instant,
    is_behind: bool,
    arrived_before: u64,
    last_arrived: Instant,
}

struct Took {
    at: Instant,
    bytes: usize,
    seconds: f64,
}

struct Tries {
    after: Duration,
    by: Duration,
    waits: Duration,
    again: Instant,
}

impl Tries {
    fn new(after: Duration, by: Duration, now: Instant) -> Self {
        Self {
            after,
            by,
            waits: after,
            again: now,
        }
    }

    fn was_wrong(&mut self, now: Instant) {
        if now > self.again + self.by {
            self.waits = self.after;
        }
        self.again = now + self.waits;
        self.waits = (self.waits * 2).min(self.by);
    }
}

pub struct FrameAck {
    pub number: u64,
    pub ago: Duration,
}

pub struct RateControl {
    out: VecDeque<Out>,
    room: usize,
    was_full: bool,
    judged: u64,
    got_less: u64,
    more: Tries,
    arrived: u64,
    last_arrived: Instant,
    lately: VecDeque<(Instant, u64)>,
    speeds: VecDeque<(Instant, f64)>,
    took: VecDeque<Took>,
    late: f64,
    fits: Option<f64>,
    heavier: Tries,
    steps: BitrateStep,
    got_heavier: bool,
    sent: u64,
    drawn: u64,
    most_late: f64,
}

pub struct StreamStats {
    pub sent: u64,
    pub drawn: u64,
    pub usual_ms: u64,
    pub late_ms: u64,
    pub most_late_ms: u64,
    pub kbit_s: u64,
    pub room_kb: usize,
}

fn forget<T>(all: &mut VecDeque<T>, before: Option<Instant>, at: impl Fn(&T) -> Instant) {
    while all.len() > MOST_KEPT || all.front().is_some_and(|it| before > Some(at(it))) {
        all.pop_front();
    }
}

impl RateControl {
    pub fn new(now: Instant, steps: BitrateStep) -> Self {
        Self {
            out: VecDeque::new(),
            room: 0,
            was_full: false,
            judged: 0,
            got_less: 0,
            more: Tries::new(TRIES_AGAIN_AFTER, TRIES_AGAIN_BY, now),
            arrived: 0,
            last_arrived: now,
            lately: VecDeque::new(),
            speeds: VecDeque::new(),
            took: VecDeque::new(),
            late: 0.,
            fits: None,
            heavier: Tries::new(HEAVIER_AFTER, HEAVIER_BY, now),
            steps,
            got_heavier: true,
            sent: 0,
            drawn: 0,
            most_late: 0.,
        }
    }

    fn bytes_out(&self) -> usize {
        self.out.iter().map(|out| out.bytes).sum()
    }

    pub fn has_room(&self, bytes: usize) -> bool {
        self.out.is_empty()
            || self.out.len() < MOST_PICTURES
                && self.bytes_out() + bytes <= self.room.min(MOST_BYTES)
    }

    pub fn sent(&mut self, number: u64, bytes: usize, now: Instant) {
        let is_behind = !self.out.is_empty();
        if !is_behind {
            self.last_arrived = now;
            self.was_idle(now);
        }
        self.out.push_back(Out {
            number,
            bytes,
            sent: now,
            is_behind,
            arrived_before: self.arrived,
            last_arrived: self.last_arrived,
        });
        if self.out.len() > MOST_KEPT {
            self.out.pop_front();
        }
        self.was_full |= !self.has_room(bytes);
        self.sent += 1;
    }

    fn was_idle(&mut self, until: Instant) {
        let Some((since, _)) = self.lately.back() else {
            return;
        };
        let idle = until.saturating_duration_since(*since);
        for (at, _) in &mut self.lately {
            *at += idle;
        }
    }

    fn up_to(&mut self, number: u64) -> Option<Drain<'_, Out>> {
        let at = self.out.iter().position(|out| out.number == number)?;
        Some(self.out.drain(..=at))
    }

    pub fn drew(&mut self, drawn: &FrameAck, now: Instant) -> bool {
        let (mut newest, mut bytes) = (None, 0);
        for out in self.up_to(drawn.number).into_iter().flatten() {
            bytes += out.bytes;
            newest = Some(out);
        }
        let Some(newest) = newest else {
            return false;
        };
        let at = now.checked_sub(drawn.ago).unwrap_or(now).max(newest.sent);
        self.arrived += bytes as u64;
        let since = at.saturating_duration_since(newest.last_arrived);
        let speed = (self.arrived - newest.arrived_before) as f64 / since.as_secs_f64().max(0.001);
        self.last_arrived = at;
        self.speeds.push_back((now, speed));
        self.lately.push_back((now, self.arrived));
        let took = Took {
            at: now,
            bytes: newest.bytes,
            seconds: (at - newest.sent).as_secs_f64(),
        };
        let seconds = took.seconds;
        self.took.push_back(took);
        forget(&mut self.speeds, now.checked_sub(SPEED_OF_THE_LAST), |it| {
            it.0
        });
        forget(&mut self.took, now.checked_sub(USUAL_OF_THE_LAST), |it| {
            it.at
        });
        let lately = now.checked_sub(ARRIVED_IN_THE_LAST);
        while self.lately.len() > 2 && self.lately.front().is_some_and(|it| lately > Some(it.0)) {
            self.lately.pop_front();
        }
        let usually = self.usually(newest.bytes);
        self.late = seconds - usually;
        self.most_late = self.most_late.max(self.late);
        self.drawn += 1;
        self.judges(&newest, usually, now);
        true
    }

    fn judges(&mut self, newest: &Out, usually: f64, now: Instant) {
        let slack = LEAST_LATE.as_secs_f64().max(usually * LATE_BY);
        let last = self.out.back().map_or(newest.number, |last| last.number);
        let is_late = newest.is_behind && self.late > slack * 2.;
        let is_quick = self.late < slack && newest.number > self.judged;
        if is_late {
            if newest.number <= self.got_less {
                return;
            }
            self.got_less = last;
            let less = newest.bytes.max(self.room / 4);
            self.room = self.room.saturating_sub(less).max(newest.bytes);
            self.more.was_wrong(now);
            let gets = self.gets(now).or(self.fits).unwrap_or(self.speed());
            self.fits = Some(gets * LEAVES_FREE);
            match std::mem::take(&mut self.got_heavier) {
                true => self.heavier.was_wrong(now),
                false => self.heavier.again = self.heavier.again.max(now + HEAVIER_AFTER),
            }
        } else if is_quick {
            if let Some(fits) = self.fits.filter(|_| now >= self.heavier.again) {
                self.heavier.again = now + self.steps.each;
                self.got_heavier = true;
                self.fits = Some(fits * self.steps.by).filter(|it| *it < ANYTHING_FITS);
            }
            if !self.was_full || now < self.more.again {
                return;
            }
            let held = self.bytes_out() + newest.bytes;
            self.room = (self.room.max(held) + newest.bytes).min(MOST_BYTES);
        } else {
            return;
        }
        self.was_full = false;
        self.judged = last;
    }

    fn speed(&self) -> f64 {
        self.speeds.iter().map(|it| it.1).fold(SLOWEST, f64::max)
    }

    fn usually(&self, bytes: usize) -> f64 {
        let speed = self.speed();
        let its = self
            .took
            .iter()
            .map(|it| it.seconds + bytes.saturating_sub(it.bytes) as f64 / speed);
        its.fold(f64::INFINITY, f64::min)
    }

    fn gets(&self, now: Instant) -> Option<f64> {
        let (since, before) = *self.lately.front()?;
        let seconds = now.saturating_duration_since(since).as_secs_f64();
        let is_enough = seconds > ARRIVED_IN_THE_LAST.as_secs_f64() / 3.;
        is_enough.then(|| (self.arrived - before) as f64 / seconds)
    }

    pub fn is_clear(&self) -> bool {
        self.out.is_empty()
    }

    pub fn is_out(&self, number: u64) -> bool {
        self.out.iter().any(|out| out.number == number)
    }

    pub fn waits_since(&self, number: u64, now: Instant) -> Duration {
        let mut since = self.out.iter().filter(|out| out.number > number);
        let bytes: usize = since.clone().map(|out| out.bytes).sum();
        let (Some(first), Some((_, speed))) = (since.next(), self.speeds.back()) else {
            return Duration::ZERO;
        };
        let needs = Duration::from_secs_f64(bytes as f64 / speed.max(SLOWEST));
        needs.min(now.saturating_duration_since(first.sent))
    }

    pub fn fits(&self) -> Option<f64> {
        self.fits
    }

    pub fn went(&self) -> StreamStats {
        let ms = |seconds: f64| (seconds * 1000.) as u64;
        let bytes = self.took.back().map_or(0, |last| last.bytes);
        StreamStats {
            sent: self.sent,
            drawn: self.drawn,
            usual_ms: ms(self.usually(bytes)),
            late_ms: ms(self.late),
            most_late_ms: ms(self.most_late),
            kbit_s: (self.speed() * 8. / 1000.) as u64,
            room_kb: self.room / 1024,
        }
    }

    pub fn stalls_at(&self) -> Option<Instant> {
        let first = self.out.front()?;
        let its = Duration::from_secs_f64(first.bytes as f64 / SLOWEST);
        Some(first.sent + STALLS_AFTER + its)
    }
}

#[cfg(test)]
mod tests;
