use crate::{now_ms, worker::Worker};
use meh_link::api;
use std::time::Duration;
use tokio::time::Instant;

pub const LASTS: Duration = Duration::from_secs(15 * 60);

pub struct Hold {
    worker: Worker,
    is_on: bool,
    until: Instant,
    until_ms: u64,
    running: usize,
}

impl Hold {
    pub fn new(worker: &Worker) -> Self {
        let mut hold = Self {
            worker: worker.clone(),
            is_on: false,
            until: Instant::now(),
            until_ms: 0,
            running: 0,
        };
        hold.take_turns();
        hold
    }

    pub fn take_turns(&mut self) {
        if Instant::now() < self.until {
            return;
        }
        self.until = Instant::now() + LASTS;
        self.until_ms = now_ms() + LASTS.as_millis() as u64;
        self.running = self.worker.busy_threads();
        let is_on = !self.is_on && !self.worker.has_run_in_the_background_for(LASTS);
        if is_on != self.is_on {
            self.is_on = is_on;
            self.worker.put_off_turns(is_on);
            tracing::info!(is_on, "holding new turns for an update");
        }
    }

    pub fn told(&self) -> Option<api::Hold> {
        self.is_on.then(|| api::Hold {
            until_ms: self.until_ms,
            running: self.running,
            threads: self.worker.in_line().borrow().clone(),
        })
    }

    pub fn until_it_restarts(self) {
        self.worker.put_off_turns(true);
        std::mem::forget(self);
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.worker.put_off_turns(false);
    }
}
