use super::Worker;
use crate::{
    log_error,
    store::{MadeSmall, StoreError},
};
use std::time::{Duration, Instant};
use tokio::time::sleep;

const REST: Duration = Duration::from_millis(100);
const LATER: Duration = Duration::from_secs(60);
const AFTER_A_PROBLEM: Duration = Duration::from_secs(10 * 60);

type Result<T> = std::result::Result<T, StoreError>;

#[derive(Debug, PartialEq)]
pub(super) enum Did {
    Some,
    Nothing,
}

impl Worker {
    pub async fn keep_output_apart(self) {
        while !self.has_settled().await {
            sleep(AFTER_A_PROBLEM).await;
        }
        loop {
            if !self.shared.store.with(|store| store.keeps_output_well()) {
                sleep(AFTER_A_PROBLEM).await;
                let again = self.with_store(|store| {
                    store.tries_output_again();
                    Ok(())
                });
                log_error("couldn't try to keep output apart again", again.await);
                continue;
            }
            let rest = match self.keep_some_output_apart().await {
                Ok(Did::Some) => REST,
                Ok(Did::Nothing) => LATER,
                Err(error) => {
                    meh_telemetry::report!(error, "couldn't tidy up what steps printed");
                    AFTER_A_PROBLEM
                }
            };
            sleep(rest).await;
        }
    }

    async fn has_settled(&self) -> bool {
        let settled = self.settle_output().await;
        log_error("couldn't keep output apart yet", settled) == Some(true)
    }

    pub(super) async fn settle_output(&self) -> Result<bool> {
        const AT_ONCE: usize = 50;
        if !self.with_store(|store| store.settles()).await? {
            return Ok(false);
        }
        if !self.shared.store.with(|store| store.keeps_output_well()) {
            return Ok(true);
        }
        let threads = self
            .with_store(|store| {
                store.forget_whats_damaged();
                store.forget_what_has_no_thread()?;
                store.threads_with_output()
            })
            .await?;
        for some in threads.chunks(AT_ONCE) {
            let some = some.to_vec();
            self.with_store(move |store| store.forget_what_has_no_event(&some))
                .await?;
            sleep(REST).await;
        }
        Ok(true)
    }

    pub(super) async fn keep_some_output_apart(&self) -> Result<Did> {
        if self
            .with_store(|store| store.forget_some_of_deleted())
            .await?
        {
            return Ok(Did::Some);
        }
        if self.expire_some_output().await? {
            return Ok(Did::Some);
        }
        if self.with_store(|store| store.give_room_back()).await? {
            return Ok(Did::Some);
        }
        if let Some(piece) = self.with_store(|store| store.next_to_move()).await? {
            let ready = in_the_background(move || piece.pack()).await?;
            self.with_store(move |store| store.moves(&ready)).await?;
            return Ok(Did::Some);
        }
        if let Some(small) = self.with_store(|store| store.could_be_smaller()).await? {
            self.make_smaller(small).await?;
        }
        let shared = self.shared.clone();
        in_the_background(move || {
            let has = |thread, blob| shared.store.with(|store| store.has_blob(blob, thread));
            shared
                .media
                .tidy(|thread, blob| has(thread, blob).unwrap_or(true));
            Ok(())
        })
        .await?;
        Ok(Did::Nothing)
    }

    async fn expire_some_output(&self) -> Result<bool> {
        let next = self.with_store(|store| store.next_thread_for_output_cleanup(Instant::now()));
        let Some(thread) = next.await? else {
            return Ok(false);
        };
        let expired = self
            .with_store(move |store| store.expire_output_batch(thread))
            .await;
        let expired = log_error("couldn't let go of what a thread printed", expired);
        if expired != Some(true) {
            self.with_store(move |store| {
                store.remove_from_cleanup_queue(thread);
                Ok(())
            })
            .await?;
        }
        Ok(true)
    }

    async fn make_smaller(&self, small: MadeSmall) -> Result<()> {
        self.with_store(|store| store.waits_for_long(true)).await?;
        let made = in_the_background(move || small.make()).await;
        self.with_store(|store| store.waits_for_long(false)).await?;
        made?;
        self.with_store(|store| store.is_small()).await
    }

    async fn with_store<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut crate::store::Store) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let shared = self.shared.clone();
        in_the_background(move || shared.store.with(work)).await
    }
}

async fn in_the_background<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    let done = meh_telemetry::blocking(work).await;
    done.unwrap_or_else(|error| Err(StoreError::Output(error.into())))
}
