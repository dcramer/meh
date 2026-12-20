use super::Unsent;
use meh_link::keys::replace_private;
use meh_proto::id::MessageId;
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const UNREADABLE_FOR: Duration = Duration::from_secs(7 * 24 * 60 * 60);

#[derive(Clone)]
pub struct Shelf(Option<PathBuf>);

fn is_past(file: &Path, how_long: Duration) -> bool {
    let written = fs::metadata(file).and_then(|about| about.modified());
    written.is_ok_and(|at| SystemTime::now().duration_since(at).unwrap_or_default() > how_long)
}

fn forget(file: &Path) {
    match fs::remove_file(file) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            tracing::warn!("exception.message" = %error, "couldn't delete an unsent message");
        }
        _ => {}
    }
}

impl Shelf {
    pub fn at(folder: PathBuf) -> Self {
        Self(Some(folder))
    }

    pub fn memory() -> Self {
        Self(None)
    }

    fn file(folder: &Path, id: MessageId) -> PathBuf {
        folder.join(format!("{id}.json"))
    }

    pub fn read(&self) -> Vec<Unsent> {
        let Some(folder) = &self.0 else {
            return vec![];
        };
        let mut all: Vec<Unsent> = vec![];
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let file = entry.path();
            if file.extension().is_some_and(|it| it == "new") {
                forget(&file);
                continue;
            }
            let read = fs::read(&file).map(|bytes| serde_json::from_slice::<Unsent>(&bytes));
            match read {
                Ok(Ok(unsent)) if Self::file(folder, unsent.id) == file => all.push(unsent),
                Ok(Ok(_)) => {}
                Ok(Err(error)) => {
                    tracing::warn!("exception.message" = %error, "couldn't read an unsent message");
                    if is_past(&file, UNREADABLE_FOR) {
                        forget(&file);
                    }
                }
                Err(error) => {
                    tracing::warn!("exception.message" = %error, "couldn't open an unsent message");
                }
            }
        }
        all.sort_by_key(|unsent| (unsent.id.created_ms(), unsent.at_ms, unsent.id));
        all
    }

    pub fn keep(&self, unsent: &Unsent) -> io::Result<()> {
        let Some(folder) = &self.0 else {
            return Ok(());
        };
        let mut make = fs::DirBuilder::new();
        make.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
        make.create(folder)?;
        replace_private(&Self::file(folder, unsent.id), &serde_json::to_vec(unsent)?)
    }

    pub fn forget(&self, id: MessageId) {
        if let Some(folder) = &self.0 {
            forget(&Self::file(folder, id));
        }
    }

    pub fn forget_all_but(&self, kept: &[Unsent]) {
        let Some(folder) = &self.0 else {
            return;
        };
        let kept: BTreeSet<_> = kept
            .iter()
            .map(|unsent| Self::file(folder, unsent.id))
            .collect();
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let file = entry.path();
            if !kept.contains(&file) {
                forget(&file);
            }
        }
    }
}
