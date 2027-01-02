use super::LocalDevice;
use crate::habitat::{HabitatLocation, HabitatQuery, is_external_spelling};
use meh_daemon_common::formatting::error_string;
use meh_link::{
    api::views::mark_of,
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::{
    folder::{Found, Look, Seen, Watched},
    id::ThreadId,
};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Mutex, time::Duration};
use tokio::time::Instant;

const EVERY: Duration = Duration::from_secs(1);
const REST_FOR_WORK: u32 = 20;
const ANSWERS_WITHIN: Duration = Duration::from_secs(25);
const REMEMBERED_FOR: Duration = Duration::from_secs(60 * 60);

#[derive(Default)]
pub(super) struct RecentLooks(Mutex<HashMap<(ThreadId, Look), LastLook>>);

struct LastLook {
    stamp: String,
    took: Duration,
    rests_from: Instant,
}

enum Claim {
    Looks,
    Rests,
    AlreadyChanged,
}

impl RecentLooks {
    async fn record(
        &self,
        thread: ThreadId,
        look: Look,
        looks: impl Future<Output = Result<Seen, String>>,
    ) -> Result<Seen, String> {
        let start = Instant::now();
        let seen = looks.await?;
        let last = LastLook {
            stamp: seen.stamp.clone(),
            took: start.elapsed(),
            rests_from: Instant::now(),
        };
        let mut all = self.0.lock().unwrap();
        all.retain(|_, last| last.rests_from.elapsed() < REMEMBERED_FOR);
        all.insert((thread, look), last);
        Ok(seen)
    }

    fn due(&self, thread: ThreadId, it: &Watched, among: u32, now: Instant) -> (Instant, Duration) {
        let all = self.0.lock().unwrap();
        let last = all.get(&(thread, it.look.clone()));
        match last.filter(|last| last.stamp == it.stamp) {
            Some(last) => (last.rests_from + rest(last.took, among), last.took),
            None => (now, Duration::ZERO),
        }
    }

    fn claim(&self, thread: ThreadId, it: &Watched, among: u32) -> Claim {
        let mut all = self.0.lock().unwrap();
        let Some(last) = all.get_mut(&(thread, it.look.clone())) else {
            return Claim::Looks;
        };
        if last.stamp != it.stamp {
            return Claim::AlreadyChanged;
        }
        let now = Instant::now();
        if last.rests_from + rest(last.took, among) > now {
            return Claim::Rests;
        }
        last.rests_from = now;
        Claim::Looks
    }

    async fn watch<F>(
        &self,
        thread: ThreadId,
        watched: Vec<Watched>,
        looks: impl Fn(Look) -> F,
    ) -> Result<bool, String>
    where
        F: Future<Output = Result<Seen, String>>,
    {
        let ends = Instant::now() + ANSWERS_WITHIN;
        let among = u32::try_from(watched.len()).unwrap_or(u32::MAX);
        let mut has_looked = false;
        loop {
            let now = Instant::now();
            let all = watched
                .iter()
                .map(|it| (self.due(thread, it, among, now), it));
            let Some(((due, takes), it)) = all.min_by_key(|((due, _), _)| *due) else {
                return Ok(false);
            };
            let is_first = due <= now && !has_looked;
            if !is_first && due.max(now) + takes > ends {
                tokio::time::sleep_until(ends).await;
                return Ok(false);
            }
            tokio::time::sleep_until(due).await;
            match self.claim(thread, it, among) {
                Claim::AlreadyChanged => return Ok(true),
                Claim::Rests => {}
                Claim::Looks => {
                    has_looked = true;
                    if looks(it.look.clone()).await?.stamp != it.stamp {
                        return Ok(true);
                    }
                }
            }
        }
    }
}

impl LocalDevice {
    pub async fn look_in_folder(&self, thread: ThreadId, look: Look) -> Result<Seen, String> {
        let looks = self.look_in_folder_now(thread, look.clone());
        self.0.recent_looks.record(thread, look, looks).await
    }

    async fn look_in_folder_now(&self, thread: ThreadId, look: Look) -> Result<Seen, String> {
        let local = self.worker().local(thread).map_err(error_string)?;
        let (found, mut extra_stamp) = match self.looks_elsewhere(thread, &look).await {
            Some(Err(why)) if local.removed && why.kind == RpcErrorKind::Gone => {
                (Found::Gone, None)
            }
            Some(Ok((answer, extra))) => (Found::Answer(answer), extra),
            Some(Err(why)) => (Found::Failed(why.words), None),
            None if local.removed => (Found::Gone, None),
            None => {
                let habitat = self.worker().habitat_of(thread, &local);
                let found = habitat.query(HabitatQuery::Folder(look.clone())).await;
                let found =
                    found.map_or_else(|error| Found::Failed(error_string(error)), Found::Answer);
                (found, None)
            }
        };
        if extra_stamp.is_none()
            && !local.removed
            && let Look::Read { path } = &look
            && let Found::Answer(value) = &found
            && value.get("text").is_none()
        {
            let habitat = self.worker().habitat_of(thread, &local);
            extra_stamp = habitat
                .query(HabitatQuery::FileStamp { path: path.clone() })
                .await
                .ok()
                .and_then(|value| value.as_str().map(str::to_owned));
        }
        let stamp = match extra_stamp {
            Some(extra) => mark_of(&(&found, extra)),
            None => mark_of(&found),
        };
        Ok(Seen { stamp, found })
    }

    async fn looks_elsewhere(
        &self,
        thread: ThreadId,
        look: &Look,
    ) -> Option<Result<(Value, Option<String>), RpcError>> {
        match look {
            Look::Find { link } => {
                let found = self.finds(thread, link).await;
                Some(found.map(|place| (json!(place), None)))
            }
            Look::List { path } | Look::Read { path } if is_external_spelling(path) => {
                let is_listed = matches!(look, Look::List { .. });
                let read = self.reads_elsewhere(thread, path).await.transpose()?;
                Some(read.map(|(file, stamp)| match is_listed {
                    true => (Value::Null, None),
                    false => (json!(file), stamp),
                }))
            }
            Look::List { path } | Look::Read { path } | Look::Diff { path } => {
                let local = self.worker().local(thread).ok()?;
                if local.removed {
                    return None;
                }
                if matches!(local.lives_in, HabitatLocation::Sandbox(_)) {
                    return None;
                }
                let habitat = self.worker().habitat_of(thread, &local);
                let is_list = matches!(look, Look::List { .. });
                let folder = habitat.work_dir();
                let local_device = self.clone();
                let rel = path.clone();
                let checked = meh_telemetry::blocking(move || {
                    local_device.check_in_folder_path(thread, &folder, &rel, is_list)
                })
                .await
                .map_err(error_string);
                match checked {
                    Ok(Ok(())) => None,
                    Ok(Err(why)) => Some(Err(why)),
                    Err(error) => Some(Err(error.into())),
                }
            }
            _ => None,
        }
    }

    pub async fn watch_folder(
        &self,
        thread: ThreadId,
        watched: Vec<Watched>,
    ) -> Result<bool, String> {
        let looks = |look| self.look_in_folder(thread, look);
        self.0.recent_looks.watch(thread, watched, looks).await
    }
}

fn rest(took: Duration, among: u32) -> Duration {
    EVERY.max(took.saturating_mul(REST_FOR_WORK.saturating_mul(among)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: Duration = Duration::from_secs(60 * 60);

    struct SlowFolder {
        thread: ThreadId,
        recent: RecentLooks,
        takes: Duration,
        looked: Mutex<Vec<Look>>,
    }

    impl SlowFolder {
        fn new(takes: Duration) -> Self {
            Self {
                thread: ThreadId::made_at(1),
                recent: RecentLooks::default(),
                takes,
                looked: Mutex::default(),
            }
        }

        async fn look(&self, look: Look) -> Result<Seen, String> {
            self.looked.lock().unwrap().push(look.clone());
            let seen = async {
                meh_testing::pretend_it_takes(self.takes).await;
                Ok(Seen {
                    stamp: "found".to_owned(),
                    found: Found::Gone,
                })
            };
            self.recent.record(self.thread, look, seen).await
        }

        async fn watch(&self, looks: &[Look], shown: &str) -> Result<bool, String> {
            let watched = looks.iter().map(|look| Watched {
                look: look.clone(),
                stamp: shown.to_owned(),
            });
            let looks = |look| self.look(look);
            self.recent
                .watch(self.thread, watched.collect(), looks)
                .await
        }

        fn looked(&self, at: &Look) -> usize {
            let all = self.looked.lock().unwrap();
            all.iter().filter(|look| *look == at).count()
        }

        fn busy(&self, over: Duration) -> f64 {
            let times = self.looked.lock().unwrap().len();
            self.takes.as_secs_f64() * times as f64 / over.as_secs_f64()
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_folder_rests_across_calls_too() {
        let list = Look::List {
            path: String::new(),
        };
        for watched in [vec![Look::Changes], vec![Look::Changes, list]] {
            for takes in [100, 1_200, 2_000, 16_000, 30_000].map(Duration::from_millis) {
                let folder = SlowFolder::new(takes);
                let start = Instant::now();
                while start.elapsed() < HOUR {
                    let called = Instant::now();
                    assert_eq!(folder.watch(&watched, "found").await, Ok(false));
                    let answered = called.elapsed();
                    let latest = ANSWERS_WITHIN.max(takes * u32::try_from(watched.len()).unwrap());
                    assert!(answered < latest + EVERY, "{takes:?}: {answered:?}");
                }
                for look in &watched {
                    let times = folder.looked(look);
                    assert!(times > 2, "{takes:?}: looked at {look:?} {times} times");
                }
                let busy = folder.busy(start.elapsed());
                assert!(busy < 0.07, "{takes:?}: {busy}");
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_folder_rests_also_if_calls_overlap() {
        for takes in [2, 30].map(Duration::from_secs) {
            let folder = std::sync::Arc::new(SlowFolder::new(takes));
            folder.look(Look::Changes).await.unwrap();
            let start = Instant::now();
            let mut calls = tokio::task::JoinSet::new();
            while start.elapsed() < HOUR {
                let folder = folder.clone();
                calls.spawn(async move { folder.watch(&[Look::Changes], "found").await });
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            let busy = folder.busy(start.elapsed());
            assert!(busy < 0.07, "{takes:?}: {busy}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn what_another_look_found_since_it_was_shown_is_told_at_once() {
        for takes in [2, 30].map(Duration::from_secs) {
            let folder = SlowFolder::new(takes);
            folder.look(Look::Changes).await.unwrap();
            let start = Instant::now();
            assert_eq!(folder.watch(&[Look::Changes], "older").await, Ok(true));
            assert_eq!(start.elapsed(), Duration::ZERO);
            assert_eq!(folder.looked(&Look::Changes), 1);
        }
    }

    #[test]
    fn watching_much_takes_no_more_of_the_computer_than_watching_one() {
        let took = Duration::from_millis(100);
        for among in [1, 10, 200] {
            let busy = (took * among).as_secs_f64() / rest(took, among).as_secs_f64();
            assert!(busy <= 0.051, "{among}: {busy}");
        }
        assert_eq!(rest(Duration::from_micros(50), 200), EVERY);
    }

    #[test]
    fn file_stamp_changes_when_binary_file_is_overwritten_in_place() {
        let dir = meh_testing::TestDir::new();
        let path = dir.join("icon.png");
        let copy_path = dir.join("icon-copy.png");
        let first = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x01aaaa";
        let second = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x01bbbb";
        assert_eq!(first.len(), second.len());

        std::fs::write(&path, first).unwrap();
        std::fs::write(&copy_path, first).unwrap();
        let first_stamp = crate::habitat::file_stamp(&path, false).expect("stamp for binary file");
        let copy_a = crate::habitat::file_stamp(&path, true).expect("copy stamp a");
        let copy_b = crate::habitat::file_stamp(&copy_path, true).expect("copy stamp b");
        assert_eq!(
            copy_a, copy_b,
            "temp copies with identical bytes must share the same copy stamp"
        );

        std::fs::write(&path, second).unwrap();
        let second_stamp = crate::habitat::file_stamp(&path, false).expect("stamp after overwrite");
        let copy_c = crate::habitat::file_stamp(&path, true).expect("copy stamp after overwrite");
        assert_ne!(
            first_stamp, second_stamp,
            "same-size binary overwrite must produce a distinct watch stamp"
        );
        assert_ne!(
            copy_a, copy_c,
            "same-size binary overwrite must produce a distinct copy stamp"
        );
    }
}
