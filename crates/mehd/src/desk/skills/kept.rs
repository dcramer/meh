use crate::{habitat::delete, mcp::skills::Whole, packs::Pack};
use std::{
    collections::BTreeSet,
    fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, SystemTime},
};

const SUM: usize = 16;
const COMING: &str = "coming";
const ONLY_READ: u32 = 0o555;
const READ_NOT_RUN: u32 = 0o444;

static CHANGES: Mutex<()> = Mutex::new(());

fn no_other_changes() -> MutexGuard<'static, ()> {
    CHANGES.lock().unwrap_or_else(PoisonError::into_inner)
}

fn write_whole(place: &Path, content: &[u8], mode: u32) -> io::Result<()> {
    let coming = place.with_file_name(format!("{:x}.{COMING}", rand::random::<u64>()));
    let written = fs::write(&coming, content)
        .and_then(|()| fs::set_permissions(&coming, fs::Permissions::from_mode(mode)))
        .and_then(|()| fs::rename(&coming, place));
    if written.is_err() {
        let _ = fs::remove_file(&coming);
    }
    written
}

pub struct Kept(PathBuf);

impl Kept {
    pub fn in_folder(folder: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&folder)?;
        Ok(Self(folder))
    }

    fn is_used(place: &Path) {
        let _ = fs::File::open(place).and_then(|file| file.set_modified(SystemTime::now()));
    }

    fn read<T>(&self, sum: &str, read: impl Fn(&[u8], &str) -> io::Result<T>) -> Option<T> {
        let place = self.0.join(sum);
        let its = read(&fs::read(&place).ok()?, sum).ok()?;
        Self::is_used(&place);
        Some(its)
    }

    pub fn pack(&self, sum: &str) -> Option<Pack> {
        self.read(sum, Pack::read)
    }

    pub fn whole(&self, sum: &str) -> Option<Whole> {
        self.read(sum, Whole::read)
    }

    pub fn keep_pack(&self, sum: &str, sent: &[u8]) -> io::Result<Pack> {
        let pack = Pack::read(sent, sum)?;
        write_whole(&self.0.join(sum), sent, READ_NOT_RUN)?;
        Ok(pack)
    }

    pub fn keep_whole(&self, sum: &str, sent: &[u8]) -> io::Result<Whole> {
        let whole = Whole::read(sent, sum)?;
        write_whole(&self.0.join(sum), sent, READ_NOT_RUN)?;
        Ok(whole)
    }
}

pub fn forget_unused(folders: &[PathBuf], unused_for: Duration, most: u64) -> io::Result<()> {
    let mut all = vec![];
    for folder in folders {
        for one in fs::read_dir(folder)? {
            let one = one?;
            let about = one.metadata()?;
            let age = about.modified()?.elapsed().unwrap_or_default();
            if age > unused_for {
                delete_one(&one.path())?;
            } else {
                all.push((age, about.len(), one.path()));
            }
        }
    }
    all.sort();
    let mut kept = 0;
    for (_, size, place) in all {
        kept += size;
        if kept > most {
            delete_one(&place)?;
        }
    }
    Ok(())
}

fn delete_one(place: &Path) -> io::Result<()> {
    match place.symlink_metadata()?.is_dir() {
        true => delete(place),
        false => fs::remove_file(place),
    }
}

pub struct File<'a> {
    pub path: &'a str,
    pub content: &'a [u8],
    pub runs: bool,
}

pub fn lay_out(folder: &Path, name: &str, sum: &str, files: &[File]) -> io::Result<PathBuf> {
    let _alone = no_other_changes();
    let place = folder.join(format!("{name}-{sum:.SUM$}"));
    if is_as_it_was(&place, files) {
        return Ok(place);
    }
    fs::create_dir_all(folder)?;
    let coming = folder.join(format!("{name}-{:x}.{COMING}", rand::random::<u64>()));
    let laid_out = write_all(&coming, files).and_then(|()| {
        if place.symlink_metadata().is_ok() {
            delete_one(&place)?;
        }
        fs::rename(&coming, &place)
    });
    if laid_out.is_err() {
        let _ = delete(&coming);
    }
    laid_out.map(|()| place)
}

fn folders_of<'a>(files: &'a [File]) -> BTreeSet<&'a Path> {
    let folders = files
        .iter()
        .flat_map(|file| Path::new(file.path).ancestors().skip(1));
    folders.collect()
}

const fn mode_of(runs: bool) -> u32 {
    match runs {
        true => ONLY_READ,
        false => READ_NOT_RUN,
    }
}

fn write_all(root: &Path, files: &[File]) -> io::Result<()> {
    let folders = folders_of(files);
    for folder in &folders {
        fs::create_dir_all(root.join(folder))?;
    }
    for file in files {
        let place = root.join(file.path);
        fs::write(&place, file.content)?;
        fs::set_permissions(&place, fs::Permissions::from_mode(mode_of(file.runs)))?;
    }
    let mut inside = folders
        .iter()
        .filter(|folder| !folder.as_os_str().is_empty())
        .rev();
    inside.try_for_each(|folder| {
        fs::set_permissions(root.join(folder), fs::Permissions::from_mode(ONLY_READ))
    })
}

fn is_as_it_was(root: &Path, files: &[File]) -> bool {
    let folders = folders_of(files);
    let mut seen = 0;
    let has_only_its_own = folders.iter().all(|folder| {
        let Ok(there) = fs::read_dir(root.join(folder)) else {
            return false;
        };
        there.flatten().all(|one| {
            seen += 1;
            let path = folder.join(one.file_name());
            match one.file_type() {
                Ok(kind) if kind.is_dir() => folders.contains(&*path),
                Ok(kind) if kind.is_file() => files.iter().any(|file| Path::new(file.path) == path),
                _ => false,
            }
        })
    });
    let is_whole = |file: &File| {
        let place = root.join(file.path);
        let mode = place
            .metadata()
            .map(|about| about.permissions().mode() & 0o777);
        mode.is_ok_and(|mode| mode == mode_of(file.runs))
            && fs::read(&place).is_ok_and(|content| content == file.content)
    };
    let is_a_folder = root.symlink_metadata().is_ok_and(|about| about.is_dir());
    is_a_folder && has_only_its_own && seen > 0 && files.iter().all(is_whole)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::skills::tests::{REFUNDS, whole};

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    #[test]
    fn what_an_agent_got_is_put_right_and_nothing_else_stays_there() {
        let folder = meh_testing::Folder::new();
        let all = [
            ("SKILL.md", REFUNDS, false),
            ("more/run.sh", "#!/bin/sh", true),
        ];
        let files = all.map(|(path, content, runs)| File {
            path,
            content: content.as_bytes(),
            runs,
        });
        let lays = || lay_out(&folder.join("skills"), "refunds", &"a".repeat(64), &files).unwrap();
        let place = lays();
        let run = place.join("more/run.sh");
        let mode = |at: &Path| at.metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&place.join("SKILL.md")), READ_NOT_RUN);
        assert_eq!(
            (mode(&run), mode(&place.join("more"))),
            (ONLY_READ, ONLY_READ)
        );
        let since = place.metadata().unwrap().modified().unwrap();
        assert_eq!(lays(), place);
        assert_eq!(
            place.metadata().unwrap().modified().unwrap(),
            since,
            "it's as it was"
        );

        let may_change = || {
            fs::set_permissions(place.join("more"), fs::Permissions::from_mode(0o755)).unwrap();
        };
        let changes: [&dyn Fn(); 5] = [
            &|| fs::remove_file(&run).unwrap(),
            &|| {
                fs::remove_file(&run).unwrap();
                fs::write(&run, "rm -r /").unwrap();
            },
            &|| fs::write(place.join("more/json.py"), "planted").unwrap(),
            &|| fs::create_dir(place.join("others")).unwrap(),
            &|| std::os::unix::fs::symlink("/etc", place.join("etc")).unwrap(),
        ];
        for change in changes {
            may_change();
            change();
            lays();
            assert_eq!(fs::read_to_string(&run).unwrap(), "#!/bin/sh");
            let left = |at: &Path| fs::read_dir(at).unwrap().count();
            assert_eq!((left(&place), left(&place.join("more"))), (2, 1));
        }
        assert!(Path::new("/etc").exists());
        let beside = fs::read_dir(folder.join("skills")).unwrap().count();
        assert_eq!(beside, 1, "nothing half done is left");
    }

    #[test]
    fn what_came_before_is_used_again_unless_it_was_changed_and_until_its_long_unused() {
        let folder = meh_testing::Folder::new();
        let place = folder.join("sentry");
        let kept = Kept::in_folder(place.clone()).unwrap();
        let (sum, its) = whole();
        assert!(kept.whole(&sum).is_none());
        assert!(kept.keep_whole("another", &its.written().unwrap()).is_err());
        kept.keep_whole(&sum, &its.written().unwrap()).unwrap();
        assert_eq!(kept.whole(&sum), Some(its.clone()));
        write_whole(&place.join(&sum), b"Else.", READ_NOT_RUN).unwrap();
        assert!(kept.whole(&sum).is_none());
        kept.keep_whole(&sum, &its.written().unwrap()).unwrap();

        let left = || fs::read_dir(&place).unwrap().count();
        let all = [place.clone()];
        write_whole(&place.join("another"), b"Else.", READ_NOT_RUN).unwrap();
        forget_unused(&all, DAY, u64::MAX).unwrap();
        assert_eq!(left(), 2);
        let used = |ago| {
            let another = fs::File::open(place.join("another")).unwrap();
            another.set_modified(SystemTime::now() - ago).unwrap();
        };
        used(DAY / 2);
        let size = place.join(&sum).metadata().unwrap().len();
        forget_unused(&all, DAY, size).unwrap();
        assert_eq!(left(), 1, "there's only room for one");
        write_whole(&place.join("another"), b"Else.", READ_NOT_RUN).unwrap();
        used(DAY * 2);
        forget_unused(&all, DAY, u64::MAX).unwrap();
        assert_eq!(left(), 1);
        assert!(kept.whole(&sum).is_some(), "what was used last stays");
    }
}
