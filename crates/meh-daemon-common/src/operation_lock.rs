use std::sync::LazyLock;
use tokio::sync::watch;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Operation {
    None,
    Transfer,
    Update,
    Restart,
}

static CURRENT: LazyLock<watch::Sender<Operation>> =
    LazyLock::new(|| watch::Sender::new(Operation::None));

pub struct OperationLock(Operation);

impl OperationLock {
    fn try_acquire(operation: Operation) -> Option<Self> {
        let is_acquired = CURRENT.send_if_modified(|current| {
            let is_free = *current == Operation::None;
            if is_free {
                *current = operation;
            }
            is_free
        });
        is_acquired.then(|| Self(operation))
    }

    pub fn try_transfer(device: &str) -> Result<Self, String> {
        Self::try_acquire(Operation::Transfer).ok_or_else(|| {
            let why = match *CURRENT.borrow() {
                Operation::Update => "is updating",
                Operation::Restart => "is about to start again",
                Operation::Transfer | Operation::None => "is busy with another move",
            };
            format!("{device} {why}. Try again in a few minutes")
        })
    }

    pub async fn wait_for_update() -> Self {
        let mut current = CURRENT.subscribe();
        loop {
            if let Some(lock) = Self::try_acquire(Operation::Update) {
                return lock;
            }
            let _ = current
                .wait_for(|current| *current == Operation::None)
                .await;
        }
    }

    pub fn keep_until_restart(self) {
        mark_restarting();
    }
}

impl Drop for OperationLock {
    fn drop(&mut self) {
        CURRENT.send_if_modified(|current| {
            let is_its = *current == self.0;
            if is_its {
                *current = Operation::None;
            }
            is_its
        });
    }
}

pub fn mark_restarting() {
    CURRENT.send_replace(Operation::Restart);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::time::timeout;

    #[tokio::test(start_paused = true)]
    async fn a_refused_transfer_leaves_the_lock_of_the_one_running() {
        let first = OperationLock::try_transfer("atlas").unwrap();
        for _ in 0..2 {
            let refused = OperationLock::try_transfer("atlas").err().unwrap();
            assert!(refused.contains("busy with another move"));
        }
        let mut update = std::pin::pin!(OperationLock::wait_for_update());
        let early = timeout(Duration::from_secs(1), &mut update).await;
        assert!(early.is_err(), "an update began during a transfer");
        drop(first);
        update.await;
    }
}
