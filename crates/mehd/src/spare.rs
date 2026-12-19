use rand::Rng;
use std::{
    fs::File,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

const SIZE: u64 = 8 * 1024 * 1024;
const PROBE: usize = 256 * 1024;

pub struct Spare(PathBuf);

impl Spare {
    pub fn beside(database: &Path) -> Self {
        Self(database.with_file_name("spare"))
    }

    pub fn give_up(&self) -> bool {
        let given = std::fs::remove_file(&self.0).is_ok();
        if given {
            tracing::warn!("the disk is full, so mehd gave up the space it kept for that");
        }
        given
    }

    pub fn make_room(&self) {
        let probe = self.0.with_extension("probe");
        let tried = write(&probe, PROBE as u64);
        let _ = std::fs::remove_file(&probe);
        if tried.is_err_and(|error| is_full(&error)) {
            self.give_up();
        }
    }

    pub fn keep(&self) -> std::io::Result<()> {
        if self.0.exists() {
            return Ok(());
        }
        let new = self.0.with_extension("new");
        let kept = write(&new, 2 * SIZE)
            .and_then(|file| file.set_len(SIZE).and_then(|()| file.sync_all()))
            .and_then(|()| std::fs::rename(&new, &self.0));
        if kept.is_err() {
            let _ = std::fs::remove_file(&new);
        }
        match kept {
            Err(error) if is_full(&error) => Ok(()),
            kept => kept,
        }
    }
}

fn is_full(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded
    )
}

pub fn why_not_written(error: &std::io::Error) -> String {
    match is_full(error) {
        true => "the disk is full".to_owned(),
        false => error.to_string(),
    }
}

pub fn has_room(folder: &Path, size: u64) -> std::io::Result<()> {
    let disk = rustix::fs::statvfs(folder)?;
    let free = disk.f_bavail.saturating_mul(disk.f_frsize);
    match free >= size.saturating_add(SIZE) {
        true => Ok(()),
        false => Err(ErrorKind::StorageFull.into()),
    }
}

fn write(path: &Path, size: u64) -> std::io::Result<File> {
    let mut file = File::create(path)?;
    let mut noise = vec![0; PROBE];
    let mut left = size;
    while left > 0 {
        rand::rng().fill_bytes(&mut noise);
        let next = left.min(PROBE as u64);
        file.write_all(&noise[..next as usize])?;
        left -= next;
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::id::ThreadId;

    #[test]
    fn what_doesnt_fit_is_known_before_its_written() {
        let folder = std::env::temp_dir();
        has_room(&folder, 0).unwrap();
        let error = has_room(&folder, u64::MAX).unwrap_err();
        assert_eq!(why_not_written(&error), "the disk is full");
        assert!(has_room(&folder.join("not there"), 0).is_err());
    }

    #[test]
    fn it_can_be_given_up_once_and_kept_again() {
        let dir = std::env::temp_dir().join(format!("meh-spare-{}", ThreadId::made_at(1)));
        std::fs::create_dir_all(&dir).unwrap();
        let spare = Spare::beside(&dir.join("threads.db"));
        assert!(!spare.give_up(), "there's none yet");
        spare.keep().unwrap();
        assert_eq!(std::fs::metadata(dir.join("spare")).unwrap().len(), SIZE);
        spare.make_room();
        assert!(dir.join("spare").exists(), "there's room without it");
        assert!(spare.give_up());
        assert!(!spare.give_up());
        spare.keep().unwrap();
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().collect();
        assert_eq!(left.len(), 1, "{left:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
