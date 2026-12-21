use super::Desk;
use crate::{
    habitat::{Question, read_file},
    words::say,
};
use meh_proto::{
    folder::{Found, Look, Seen, Watched},
    id::ThreadId,
};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::Instant;
use url::Url;

const EVERY: Duration = Duration::from_secs(1);
const REST_FOR_WORK: u32 = 20;
const ANSWERS_WITHIN: Duration = Duration::from_secs(25);

impl Desk {
    pub async fn look_in_folder(&self, thread: ThreadId, look: Look) -> Result<Seen, String> {
        let local = self.worker().local(thread).map_err(say)?;
        let found = if let Some(path) = self.linked(thread, &look)? {
            let is_listed = matches!(look, Look::List { .. });
            let found = meh_telemetry::blocking(move || linked_file(&path, is_listed));
            let found = found.await.map_err(say)?;
            found.map_or_else(Found::Failed, Found::Answer)
        } else if local.removed {
            Found::Gone
        } else {
            let habitat = self.worker().habitat_of(thread, &local);
            let found = habitat.ask(Question::Folder(look)).await;
            found.map_or_else(|error| Found::Failed(say(error)), Found::Answer)
        };
        Ok(Seen {
            stamp: stamp(&found),
            found,
        })
    }

    fn linked(&self, thread: ThreadId, look: &Look) -> Result<Option<PathBuf>, String> {
        let (Look::List { path } | Look::Read { path }) = look else {
            return Ok(None);
        };
        let Ok(uri) = Url::from_file_path(path) else {
            return Ok(None);
        };
        let has_it = self.worker().has_link(thread, uri.as_str()).map_err(say)?;
        Ok(has_it.then(|| path.into()))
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

fn stamp(found: &Found) -> String {
    let bytes = Sha256::digest(json!(found).to_string());
    bytes.iter().take(8).fold(String::new(), |mut stamp, byte| {
        let _ = write!(stamp, "{byte:02x}");
        stamp
    })
}

fn linked_file(path: &Path, is_listed: bool) -> Result<Value, String> {
    if !path.is_file() {
        return Err("that file is gone".to_owned());
    }
    match is_listed {
        true => Ok(Value::Null),
        false => Ok(json!(read_file(path)?)),
    }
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
}
