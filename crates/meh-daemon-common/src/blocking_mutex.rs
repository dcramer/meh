use std::sync::{Mutex, MutexGuard};
use tokio::runtime::{Handle, RuntimeFlavor};

pub fn block_in_place<T>(work: impl FnOnce() -> T) -> T {
    let flavor = Handle::try_current().map(|handle| handle.runtime_flavor());
    if matches!(flavor, Ok(RuntimeFlavor::MultiThread)) {
        tokio::task::block_in_place(work)
    } else {
        work()
    }
}

pub struct BlockingMutex<T>(Mutex<T>);

impl<T> BlockingMutex<T> {
    pub fn new(value: T) -> Self {
        Self(Mutex::new(value))
    }

    pub fn with<R>(&self, work: impl FnOnce(&mut T) -> R) -> R {
        block_in_place(|| work(&mut self.0.lock().unwrap()))
    }

    pub fn lock(&self) -> MutexGuard<'_, T> {
        let free = self.0.try_lock().ok();
        free.unwrap_or_else(|| {
            let _waits = meh_telemetry::step("wait for a lock").entered();
            block_in_place(|| self.0.lock().unwrap())
        })
    }

    pub fn is_poisoned(&self) -> bool {
        self.0.is_poisoned()
    }
}

#[cfg(any(test, feature = "test"))]
pub mod tests {
    use meh_testing::pretend_it_takes;
    use rusqlite::Connection;
    use std::{path::Path, time::Duration};

    pub fn lock_database(database: &Path) -> Connection {
        let other = Connection::open(database).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        other
    }

    pub async fn runs_while_locked<F>(database: &Path, works: Vec<F>)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let other = lock_database(database);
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
