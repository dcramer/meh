use meh_extensions::ResourceRead;
use std::{
    collections::HashMap,
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::Instant;

const KEPT_FOR: Duration = Duration::from_secs(30);
pub const LOOKED_AT_AGAIN_AFTER: Duration = Duration::from_secs(60);

type Entry = Arc<tokio::sync::Mutex<Option<(Instant, ResourceRead)>>>;

#[derive(Clone, Default)]
pub struct ResourceCache(Arc<Mutex<HashMap<(String, String), Entry>>>);

fn is_in_use(entry: &Entry) -> bool {
    let Ok(held) = entry.try_lock() else {
        return true;
    };
    let is_fresh = held.as_ref().is_some_and(|(at, _)| at.elapsed() < KEPT_FOR);
    is_fresh || Arc::strong_count(entry) > 1
}

impl ResourceCache {
    fn entry(&self, from: &str, uri: &str) -> Entry {
        let mut all = self.0.lock().unwrap();
        all.retain(|_, entry| is_in_use(entry));
        all.entry((from.to_owned(), uri.to_owned()))
            .or_default()
            .clone()
    }

    pub async fn read<F>(&self, from: &str, uri: &str, reads: impl FnOnce() -> F) -> ResourceRead
    where
        F: Future<Output = ResourceRead>,
    {
        let entry = self.entry(from, uri);
        let mut held = entry.lock().await;
        if let Some((at, read)) = held.as_ref()
            && at.elapsed() < KEPT_FOR
        {
            return read.clone();
        }
        let read = reads().await;
        *held = Some((Instant::now(), read.clone()));
        read
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test(start_paused = true)]
    async fn many_looks_ask_once_and_an_old_answer_is_asked_for_again() {
        let (cache, asked) = (ResourceCache::default(), AtomicUsize::new(0));
        let look = |from: &'static str| {
            cache.read(from, "acme://a", || async {
                tokio::time::sleep(Duration::from_secs(1)).await;
                ResourceRead::Data(json!(asked.fetch_add(1, Ordering::Relaxed)))
            })
        };
        let (one, two, other) = tokio::join!(look("a"), look("a"), look("b"));
        assert_eq!(one, two);
        assert_ne!(
            one, other,
            "another sign-in never gets what the first one read"
        );
        assert_eq!(look("a").await, one);
        tokio::time::sleep(KEPT_FOR).await;
        assert_ne!(look("a").await, one);
        assert_eq!(asked.load(Ordering::Relaxed), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn a_look_that_left_doesnt_leave_the_next_one_waiting() {
        let cache = ResourceCache::default();
        let never = cache.read("a", "acme://a", std::future::pending);
        assert!(
            tokio::time::timeout(Duration::from_secs(1), never)
                .await
                .is_err()
        );
        let read = || async { ResourceRead::Data(json!(1)) };
        assert_eq!(
            cache.read("a", "acme://a", read).await,
            ResourceRead::Data(json!(1))
        );
    }
}
