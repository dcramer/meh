use super::LocalDevice;
use crate::habitat::{Question, is_external_spelling};
use meh_daemon_common::formatting::error_string;
use meh_link::rpc::{RpcErrorKind, RpcResult};
use meh_proto::{
    folder::{Found, Look, Seen, Watched},
    id::ThreadId,
};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use std::{fmt::Write as _, time::Duration};
use tokio::time::Instant;

const EVERY: Duration = Duration::from_secs(1);
const REST_FOR_WORK: u32 = 20;
const ANSWERS_WITHIN: Duration = Duration::from_secs(25);

impl LocalDevice {
    pub async fn look_in_folder(&self, thread: ThreadId, look: Look) -> Result<Seen, String> {
        let local = self.worker().local(thread).map_err(error_string)?;
        let found = match self.looks_elsewhere(thread, &look).await {
            Some(Err(why)) if local.removed && why.kind == RpcErrorKind::Gone => Found::Gone,
            Some(found) => found.map_or_else(|why| Found::Failed(why.words), Found::Answer),
            None if local.removed => Found::Gone,
            None => {
                let habitat = self.worker().habitat_of(thread, &local);
                let found = habitat.ask(Question::Folder(look)).await;
                found.map_or_else(|error| Found::Failed(error_string(error)), Found::Answer)
            }
        };
        Ok(Seen {
            stamp: stamp(&found),
            found,
        })
    }

    async fn looks_elsewhere(&self, thread: ThreadId, look: &Look) -> Option<RpcResult> {
        match look {
            Look::Find { link } => {
                let found = self.finds(thread, link).await;
                Some(found.map(|place| json!(place)))
            }
            Look::List { path } | Look::Read { path } if is_external_spelling(path) => {
                let is_listed = matches!(look, Look::List { .. });
                let read = self.reads_elsewhere(thread, path).await.transpose()?;
                Some(read.map(|file| match is_listed {
                    true => Value::Null,
                    false => json!(file),
                }))
            }
            Look::List { path } | Look::Read { path } | Look::Diff { path } => {
                let local = self.worker().local(thread).ok()?;
                if local.removed {
                    return None;
                }
                if matches!(local.lives_in, crate::habitat::LivesIn::Sandbox(_)) {
                    return None;
                }
                let habitat = self.worker().habitat_of(thread, &local);
                let is_list = matches!(look, Look::List { .. });
                let folder = habitat.runs_in();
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

fn stamp(found: &Found) -> String {
    let bytes = Sha256::digest(json!(found).to_string());
    bytes.iter().take(8).fold(String::new(), |mut stamp, byte| {
        let _ = write!(stamp, "{byte:02x}");
        stamp
    })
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
