use meh_link::keys::replace_private;
use meh_proto::id::ThreadId;
use std::{
    collections::BTreeSet,
    io,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub struct Folded {
    file: Option<PathBuf>,
    threads: BTreeSet<ThreadId>,
}

pub fn file(home: &Path) -> PathBuf {
    home.join("folded.json")
}

impl Folded {
    pub fn load(file: PathBuf) -> Self {
        let kept = std::fs::read(&file).ok();
        let kept = kept.and_then(|bytes| serde_json::from_slice(&bytes).ok());
        Self {
            file: Some(file),
            threads: kept.unwrap_or_default(),
        }
    }

    pub fn threads(&self) -> &BTreeSet<ThreadId> {
        &self.threads
    }

    pub fn turn(&mut self, thread: ThreadId) -> io::Result<()> {
        if !self.threads.remove(&thread) {
            self.threads.insert(thread);
        }
        match &self.file {
            Some(file) => replace_private(file, &serde_json::to_vec(&self.threads)?),
            None => Ok(()),
        }
    }

    pub fn forget(&mut self) {
        if let Some(file) = &self.file {
            let _ = std::fs::remove_file(file);
        }
        self.threads.clear();
    }
}
