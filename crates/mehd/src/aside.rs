use std::sync::{Mutex, MutexGuard};
use tokio::{
    runtime::{Handle, RuntimeFlavor},
    task::block_in_place,
};

pub fn aside<T>(work: impl FnOnce() -> T) -> T {
    let flavor = Handle::try_current().map(|handle| handle.runtime_flavor());
    if matches!(flavor, Ok(RuntimeFlavor::MultiThread)) {
        block_in_place(work)
    } else {
        work()
    }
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
        free.unwrap_or_else(|| {
            let _waits = meh_telemetry::step("wait for a lock").entered();
            aside(|| self.0.lock().unwrap())
        })
    }

    pub fn is_poisoned(&self) -> bool {
        self.0.is_poisoned()
    }
}

#[cfg(test)]
pub mod tests {
    use meh_testing::pretend_it_takes;
    use rusqlite::Connection;
    use std::{path::Path, time::Duration};

    pub fn locked(database: &Path) -> Connection {
        let other = Connection::open(database).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        other
    }

    pub async fn goes_on_while_locked<F>(database: &Path, works: Vec<F>)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let other = locked(database);
        let works: Vec<_> = works.into_iter().map(tokio::spawn).collect();
        for _ in 0..10 {
            tokio::spawn(pretend_it_takes(Duration::from_millis(1)))
                .await
                .unwrap();
        }
        let have_waited = works.iter().all(|work| !work.is_finished());
        assert!(have_waited, "they held up everything else");
        other.execute_batch("ROLLBACK").unwrap();
        for work in works {
            work.await.unwrap();
        }
    }
}
