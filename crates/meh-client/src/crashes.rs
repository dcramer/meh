use std::time::Duration;
use tokio::time::Instant;

pub const MAX_CRASHES: usize = 3;
pub const CRASH_WINDOW: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct Crashes(Vec<Instant>);

impl Crashes {
    pub fn add(&mut self) {
        self.0.retain(|at| at.elapsed() < CRASH_WINDOW);
        self.0.push(Instant::now());
    }

    pub fn are_too_many(&self) -> bool {
        self.0.len() >= MAX_CRASHES
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}
