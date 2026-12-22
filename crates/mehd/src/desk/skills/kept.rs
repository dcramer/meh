use crate::{
    habitat::delete,
    mcp::skills::{File, Resource, Served},
    packs::Pack,
};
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
const MAY_BE_ADDED_TO: u32 = 0o755;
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

fn entry_at(place: &Path) -> Option<Served> {
    Served::read(serde_json::from_slice(&fs::read(place).ok()?).ok()?).ok()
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

    fn of(&self, is: &Resource) -> PathBuf {
        self.0.join(is.digest.trim_start_matches("sha256:"))
    }

    pub fn file(&self, is: &Resource) -> Option<Vec<u8>> {
        let place = self.of(is);
        let content = fs::read(&place).ok()?;
        is.check(&content).ok()?;
        Self::is_used(&place);
        Some(content)
    }

    pub fn keep(&self, is: &Resource, content: &[u8]) -> io::Result<()> {
        write_whole(&self.of(is), content, READ_NOT_RUN)
    }

    pub fn pack(&self, sum: &str) -> Option<Pack> {
        let place = self.0.join(sum);
        let pack = Pack::read(&fs::read(&place).ok()?, sum).ok()?;
        Self::is_used(&place);
        Some(pack)
    }

    pub fn keep_pack(&self, sum: &str, sent: &[u8]) -> io::Result<Pack> {
        let pack = Pack::read(sent, sum)?;
        write_whole(&self.0.join(sum), sent, READ_NOT_RUN)?;
        Ok(pack)
    }

    fn entry_of(&self, sum: &str) -> PathBuf {
        self.0.join(format!("{sum}.json"))
    }

    pub fn entry(&self, sum: &str) -> Option<Served> {
        let place = self.entry_of(sum);
        let its = entry_at(&place).filter(|its| its.sum().as_deref() == Some(sum))?;
        Self::is_used(&place);
        Some(its)
    }

    pub fn keep_entry(&self, its: &Served) -> io::Result<()> {
        let sum = its.sum().ok_or_else(|| io::Error::other("it has no sum"))?;
        let all = serde_json::to_vec(its)?;
        write_whole(&self.entry_of(&sum), &all, READ_NOT_RUN)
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

#[derive(Clone)]
pub struct Held {
    folder: PathBuf,
    name: String,
}

#[derive(Debug, Default, PartialEq)]
pub struct OnDisk {
    pub there: BTreeSet<String>,
    pub damaged: BTreeSet<String>,
}

impl Held {
    pub fn in_folder(folder: PathBuf, name: &str) -> Self {
        let name = name.to_owned();
        Self { folder, name }
    }

    fn its_entry(&self) -> PathBuf {
        self.folder.join(format!("{}.json", self.name))
    }

    pub fn entry(&self) -> Option<Served> {
        entry_at(&self.its_entry())
    }

    pub fn holds(&self, its: &Served) -> io::Result<()> {
        fs::create_dir_all(&self.folder)?;
        let all = serde_json::to_vec(its)?;
        write_whole(&self.its_entry(), &all, READ_NOT_RUN)
    }

    pub fn place(&self, its: &Served) -> PathBuf {
        let sum = its.sum().unwrap_or_default();
        self.folder.join(format!("{}-{:.SUM$}", self.name, sum))
    }

    pub fn put(&self, its: &Served, file: &File, content: &[u8], runs: bool) -> io::Result<()> {
        let _alone = no_other_changes();
        let root = self.place(its);
        let place = root.join(&file.path);
        let parents = place.ancestors().skip(1);
        let mut parents: Vec<_> = parents.take_while(|it| it.starts_with(&root)).collect();
        parents.reverse();
        for folder in &parents {
            fs::create_dir_all(folder)?;
            fs::set_permissions(folder, fs::Permissions::from_mode(MAY_BE_ADDED_TO))?;
        }
        let mode = match runs {
            true => ONLY_READ,
            false => READ_NOT_RUN,
        };
        let written = write_whole(&place, content, mode);
        for folder in &parents {
            fs::set_permissions(folder, fs::Permissions::from_mode(ONLY_READ))?;
        }
        written
    }

    pub fn checked(&self, its: &Served) -> io::Result<OnDisk> {
        let _alone = no_other_changes();
        let files = its.files().map_err(io::Error::other)?;
        let mut found = OnDisk::default();
        let root = self.place(its);
        if root.symlink_metadata().is_ok() {
            check(&root, &root, &files, &mut found)?;
        }
        Ok(found)
    }
}

fn check(root: &Path, folder: &Path, files: &[File], found: &mut OnDisk) -> io::Result<()> {
    if !folder.symlink_metadata()?.is_dir() {
        return delete_one(folder);
    }
    fs::set_permissions(folder, fs::Permissions::from_mode(MAY_BE_ADDED_TO))?;
    for one in fs::read_dir(folder)? {
        let one = one?;
        let (place, kind) = (one.path(), one.file_type()?);
        let path = place.strip_prefix(root).unwrap_or(&place).to_string_lossy();
        if kind.is_dir()
            && files
                .iter()
                .any(|file| Path::new(&file.path).starts_with(&*path))
        {
            check(root, &place, files, found)?;
            continue;
        }
        let file = files.iter().find(|file| file.path == path);
        let is_whole = |file: &&File| {
            let content = fs::read(&place).ok().filter(|_| kind.is_file());
            content.is_some_and(|content| file.is.check(&content).is_ok())
        };
        match file {
            Some(file) if is_whole(&file) => drop(found.there.insert(file.path.clone())),
            Some(file) => {
                found.damaged.insert(file.path.clone());
                delete_one(&place)?;
            }
            None => delete_one(&place)?,
        }
    }
    fs::set_permissions(folder, fs::Permissions::from_mode(ONLY_READ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::skills::tests::{REFUNDS, refunds};

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    fn skill() -> Served {
        Served::read(refunds("skill://refunds")).unwrap()
    }

    fn names(all: &BTreeSet<String>) -> Vec<&str> {
        all.iter().map(String::as_str).collect()
    }

    #[test]
    fn what_an_agent_got_is_put_right_and_nothing_else_stays_there() {
        let (folder, its) = (meh_testing::Folder::new(), skill());
        let held = Held::in_folder(folder.join("skills"), "refunds");
        assert_eq!(held.entry(), None);
        held.holds(&its).unwrap();
        assert_eq!(held.entry(), Some(its.clone()));
        assert_eq!(held.checked(&its).unwrap(), OnDisk::default());

        let files = its.files().unwrap();
        held.put(&its, &files[1], b"More.", false).unwrap();
        held.put(&its, &files[0], REFUNDS.as_bytes(), false)
            .unwrap();
        let place = held.place(&its);
        let more = place.join("more/a b.md");
        assert_eq!(fs::read_to_string(&more).unwrap(), "More.");
        for (at, wanted) in [(&place, ONLY_READ), (&more, READ_NOT_RUN)] {
            assert_eq!(at.metadata().unwrap().permissions().mode() & 0o777, wanted);
        }
        let found = held.checked(&its).unwrap();
        assert_eq!(names(&found.there), ["SKILL.md", "more/a b.md"]);

        for folder in [&place, &place.join("more")] {
            fs::set_permissions(folder, fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::remove_file(&more).unwrap();
        fs::write(&more, "Else.").unwrap();
        fs::write(place.join("more/json.py"), "planted").unwrap();
        fs::create_dir(place.join("others")).unwrap();
        std::os::unix::fs::symlink("/etc", place.join("etc")).unwrap();
        let found = held.checked(&its).unwrap();
        assert_eq!(names(&found.there), ["SKILL.md"]);
        assert_eq!(names(&found.damaged), ["more/a b.md"]);
        for gone in ["more/a b.md", "more/json.py", "others", "etc"] {
            assert!(place.join(gone).symlink_metadata().is_err(), "{gone}");
        }
        assert!(Path::new("/etc").exists());
        held.put(&its, &files[1], b"More.", false).unwrap();
        assert_eq!(fs::read_to_string(&more).unwrap(), "More.");
    }

    #[test]
    fn what_came_before_is_used_again_unless_it_was_changed_and_until_its_long_unused() {
        let (folder, its) = (meh_testing::Folder::new(), skill());
        let place = folder.join("sentry");
        let kept = Kept::in_folder(place.clone()).unwrap();
        let (sum, files) = (its.sum().unwrap(), its.files().unwrap());
        let more = files[1].is;
        assert!(kept.file(more).is_none() && kept.entry(&sum).is_none());
        kept.keep(more, b"More.").unwrap();
        kept.keep_entry(&its).unwrap();
        assert_eq!(kept.file(more).unwrap(), b"More.");
        assert_eq!(kept.entry(&sum), Some(its.clone()));

        write_whole(&kept.of(more), b"Else.", READ_NOT_RUN).unwrap();
        assert!(kept.file(more).is_none());
        fs::rename(kept.entry_of(&sum), kept.entry_of("another")).unwrap();
        assert!(kept.entry("another").is_none());

        let left = || fs::read_dir(&place).unwrap().count();
        let all = [place.clone()];
        forget_unused(&all, DAY, u64::MAX).unwrap();
        assert_eq!(left(), 2);
        let long_ago = SystemTime::now() - DAY * 2;
        let older = fs::File::open(kept.of(more)).unwrap();
        older.set_modified(long_ago).unwrap();
        forget_unused(&all, DAY, u64::MAX).unwrap();
        assert_eq!(left(), 1);
        kept.keep(more, b"More.").unwrap();
        let older = fs::File::open(kept.entry_of("another")).unwrap();
        older.set_modified(SystemTime::now() - DAY / 2).unwrap();
        forget_unused(&all, DAY, 10).unwrap();
        assert_eq!(left(), 1);
        assert!(kept.file(more).is_some(), "what was used last stays");
    }
}
