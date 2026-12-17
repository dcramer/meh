use crate::words::say;
use std::sync::{Mutex, MutexGuard};
use tokio::{
    runtime::{Handle, RuntimeFlavor},
    task::{block_in_place, spawn_blocking},
};
use tracing::Span;

pub fn aside<T>(work: impl FnOnce() -> T) -> T {
    let flavor = Handle::try_current().map(|handle| handle.runtime_flavor());
    if matches!(flavor, Ok(RuntimeFlavor::MultiThread)) {
        block_in_place(work)
    } else {
        work()
    }
}

pub async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let span = Span::current();
    let work = spawn_blocking(move || span.in_scope(work));
    work.await.map_err(say)
}

pub struct Aside<T>(Mutex<T>);

impl<T> Aside<T> {
    pub fn new(held: T) -> Self {
        Self(Mutex::new(held))
    }

    pub fn with<R>(&self, work: impl FnOnce(&mut T) -> R) -> R {
        aside(|| work(&mut self.0.lock().unwrap()))
    }

    pub fn lock(&self) -> MutexGuard<'_, T> {
        let free = self.0.try_lock().ok();
        free.unwrap_or_else(|| aside(|| self.0.lock().unwrap()))
    }

    pub fn is_poisoned(&self) -> bool {
        self.0.is_poisoned()
    }
}

#[cfg(test)]
pub mod tests {
    use rusqlite::Connection;
    use std::{
        path::Path,
        time::{Duration, Instant},
    };
    use tokio::time::sleep;

    pub async fn goes_on_while_locked<F>(database: &Path, works: Vec<F>)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let other = Connection::open(database).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        let works: Vec<_> = works.into_iter().map(tokio::spawn).collect();
        std::thread::sleep(Duration::from_millis(100));
        let started = Instant::now();
        let ticks = tokio::spawn(async {
            for _ in 0..10 {
                sleep(Duration::from_millis(1)).await;
            }
        });
        ticks.await.unwrap();
        let took = started.elapsed();
        assert!(took < Duration::from_secs(1), "held up for {took:?}");
        assert!(works.iter().all(|work| !work.is_finished()));
        other.execute_batch("ROLLBACK").unwrap();
        for work in works {
            work.await.unwrap();
        }
    }
}
