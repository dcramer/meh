use meh_client::here::Left;
use meh_link::keys::replace_private;
use meh_proto::id::ThreadId;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Kept {
    thread: Option<ThreadId>,
    is_covered: bool,
    left_ms: Option<u64>,
    used_ms: u64,
}

#[derive(Default)]
pub struct Last {
    file: Option<PathBuf>,
    kept: Kept,
}

pub fn file(home: &Path) -> PathBuf {
    home.join("last.json")
}

impl Last {
    pub fn load(file: PathBuf) -> Self {
        let kept = std::fs::read(&file).ok();
        let kept = kept.and_then(|bytes| serde_json::from_slice(&bytes).ok());
        Self {
            file: Some(file),
            kept: kept.unwrap_or_default(),
        }
    }

    pub fn left(&self) -> Option<Left> {
        let at_ms = self.kept.left_ms?;
        let used_ms = self.kept.used_ms;
        Some(Left { at_ms, used_ms })
    }

    pub fn thread(&self) -> Option<(ThreadId, bool)> {
        Some((self.kept.thread?, self.kept.is_covered))
    }

    pub fn is_used(&mut self, now_ms: u64) {
        self.kept.used_ms = now_ms;
    }

    pub fn leaves(&mut self, thread: Option<ThreadId>, is_covered: bool, now_ms: u64) {
        self.kept = Kept {
            thread: thread.or(self.kept.thread),
            is_covered,
            left_ms: Some(now_ms),
            used_ms: self.kept.used_ms,
        };
        let Some(file) = &self.file else { return };
        let kept = serde_json::to_vec(&self.kept).map_err(std::io::Error::other);
        if let Err(error) = kept.and_then(|kept| replace_private(file, &kept)) {
            meh_telemetry::report!(error, "couldn't keep which thread was open");
        }
    }

    pub fn forget(&mut self) {
        if let Some(file) = &self.file {
            let _ = std::fs::remove_file(file);
        }
        self.kept = Kept::default();
    }
}
