use crate::worker::Worker;
use std::time::Duration;
use tokio::time::Instant;

pub const LASTS: Duration = Duration::from_secs(15 * 60);

pub struct Hold {
    worker: Worker,
    is_on: bool,
    until: Instant,
}

impl Hold {
    pub fn new(worker: &Worker) -> Self {
        let mut hold = Self {
            worker: worker.clone(),
            is_on: false,
            until: Instant::now(),
        };
        hold.take_turns();
        hold
    }

    pub fn take_turns(&mut self) {
        if Instant::now() < self.until {
            return;
        }
        self.until = Instant::now() + LASTS;
        let is_on = !self.is_on && !self.worker.has_run_in_the_background_for(LASTS);
        if is_on != self.is_on {
            self.is_on = is_on;
            self.worker.put_off_turns(is_on);
            tracing::info!(is_on, "holding new turns for an update");
        }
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
