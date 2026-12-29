use meh_client::{
    file_download::{self, To, Went},
    files::Linked,
    link::Link,
};
use meh_link::client::ClientError;
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    io,
    path::{Path, PathBuf},
};
use tokio::{runtime::Handle, task::AbortHandle};

const MOST: usize = 3;

pub struct Savings {
    folder: PathBuf,
    last: u64,
    coming: Vec<Saving>,
    ready: Vec<Value>,
}

struct Saving {
    id: u64,
    linked: Linked,
    got: (u64, u64),
    task: AbortHandle,
}

#[derive(Serialize)]
struct Shown {
    id: u64,
    name: String,
    words: String,
    part: f32,
}

impl Drop for Saving {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn save(path: &Path) -> Value {
    let name = path.file_name().map(|name| name.to_string_lossy());
    json!({"heard": "save", "name": name, "path": path})
}

impl Savings {
    pub fn new(home: &Path) -> Self {
        let folder = home.join("saving");
        let _ = std::fs::remove_dir_all(&folder);
        Self {
            folder,
            last: 0,
            coming: Vec::new(),
            ready: Vec::new(),
        }
    }

    pub fn a_folder(&mut self) -> PathBuf {
        self.last += 1;
        self.folder.join(self.last.to_string())
    }

    pub fn starts(
        &mut self,
        runtime: &Handle,
        link: &Link,
        linked: Linked,
        tell: impl Fn(u64, Went) + Send + 'static,
    ) -> Result<(), String> {
        if self.coming.iter().any(|saving| saving.linked == linked) {
            return Ok(());
        }
        if self.coming.len() >= MOST {
            return Err(format!("{MOST} files are downloading. Wait for one first"));
        }
        let folder = self.a_folder();
        let id = self.last;
        let mut coming = link.save(linked.clone(), To::Folder(folder));
        let task = runtime.spawn(async move {
            loop {
                let went = coming.news.recv().await;
                let went = went.unwrap_or(Went::Failed(ClientError::Lost));
                let goes_on = matches!(went, Went::Got { .. });
                tell(id, went);
                if !goes_on {
                    return;
                }
            }
        });
        self.coming.push(Saving {
            id,
            linked,
            got: (0, 0),
            task: task.abort_handle(),
        });
        Ok(())
    }

    pub fn went(&mut self, id: u64, went: Went) -> Option<(String, ClientError)> {
        let at = self.coming.iter().position(|saving| saving.id == id)?;
        match went {
            Went::Got { bytes, of } => {
                self.coming[at].got = (bytes, of);
                None
            }
            Went::Saved(path) => {
                self.coming.remove(at);
                self.is_ready(&path);
                None
            }
            Went::Failed(error) => Some((self.coming.remove(at).linked.name(), error)),
        }
    }

    pub fn stops(&mut self, id: u64) {
        self.coming.retain(|saving| saving.id != id);
    }

    pub fn forgets(&mut self) {
        self.coming.clear();
        self.ready.clear();
        let _ = std::fs::remove_dir_all(&self.folder);
    }

    pub fn is_ready(&mut self, path: &Path) {
        self.ready.push(save(path));
    }

    pub fn hands_over(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.ready)
    }

    pub fn said(&self) -> Value {
        let shown = self.coming.iter().map(|saving| {
            let (got, of) = saving.got;
            Shown {
                id: saving.id,
                name: saving.linked.name(),
                words: file_download::so_far(got, of),
                part: file_download::part(got, of),
            }
        });
        json!({"heard": "savings", "savings": shown.collect::<Vec<_>>()})
    }
}

pub fn keeps(folder: PathBuf, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    file_download::write(&To::Folder(folder), name, bytes)
}
