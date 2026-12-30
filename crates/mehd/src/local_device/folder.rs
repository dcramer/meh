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
use std::time::Duration;
use tokio::time::Instant;

const EVERY: Duration = Duration::from_secs(1);
const REST_FOR_WORK: u32 = 20;
const ANSWERS_WITHIN: Duration = Duration::from_secs(25);

impl LocalDevice {
    pub async fn look_in_folder(&self, thread: ThreadId, look: Look) -> Result<Seen, String> {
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
        let start = Instant::now();
        let mut all: Vec<_> = watched.into_iter().map(|it| (start, it)).collect();
        let among = u32::try_from(all.len()).unwrap_or(u32::MAX);
        while let Some((due, it)) = all.iter_mut().min_by_key(|(due, _)| *due) {
            if due.duration_since(start) > ANSWERS_WITHIN {
                break;
            }
            tokio::time::sleep_until(*due).await;
            let looked = Instant::now();
            if self.look_in_folder(thread, it.look.clone()).await?.stamp != it.stamp {
                return Ok(true);
            }
            *due = Instant::now() + rest(looked.elapsed(), among);
        }
        Ok(false)
    }
}

fn rest(took: Duration, among: u32) -> Duration {
    EVERY.max(took.saturating_mul(REST_FOR_WORK.saturating_mul(among)))
}

#[cfg(test)]
mod tests {
    use super::*;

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
