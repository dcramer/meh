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
pub struct Shelf(PathBuf);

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
        Self(folder)
    }

    fn file(&self, id: MessageId) -> PathBuf {
        self.0.join(format!("{id}.json"))
    }

    pub fn read(&self) -> Vec<Unsent> {
        let mut all: Vec<Unsent> = vec![];
        for entry in fs::read_dir(&self.0).into_iter().flatten().flatten() {
            let file = entry.path();
            if file.extension().is_some_and(|it| it == "new") {
                forget(&file);
                continue;
            }
            let read = fs::read(&file).map(|bytes| serde_json::from_slice::<Unsent>(&bytes));
            match read {
                Ok(Ok(unsent)) if self.file(unsent.id) == file => all.push(unsent),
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
        let mut folder = fs::DirBuilder::new();
        folder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
        folder.create(&self.0)?;
        replace_private(&self.file(unsent.id), &serde_json::to_vec(unsent)?)
    }

    pub fn forget(&self, id: MessageId) {
        forget(&self.file(id));
    }

    pub fn forget_all_but(&self, kept: &[Unsent]) {
        let kept: BTreeSet<_> = kept.iter().map(|unsent| self.file(unsent.id)).collect();
        for entry in fs::read_dir(&self.0).into_iter().flatten().flatten() {
            let file = entry.path();
            if !kept.contains(&file) {
                forget(&file);
            }
        }
    }
}
