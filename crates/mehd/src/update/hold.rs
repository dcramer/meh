use crate::worker::Worker;
use meh_link::api;

pub struct Hold {
    worker: Worker,
    until_ms: u64,
    running: usize,
}

impl Hold {
    pub fn new(worker: &Worker, until_ms: u64) -> Self {
        worker.put_off_turns(true);
        tracing::info!("holding new turns for an update");
        Self {
            worker: worker.clone(),
            until_ms,
            running: worker.busy_threads(),
        }
    }

    pub fn told(&self) -> api::Hold {
        api::Hold {
            until_ms: self.until_ms,
            running: self.running,
            threads: self.worker.in_line().borrow().clone(),
            can_start_anyway: true,
        }
    }

    pub fn until_it_restarts(self) {
        std::mem::forget(self);
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.worker.put_off_turns(false);
        tracing::info!("new turns start again");
    }
}
