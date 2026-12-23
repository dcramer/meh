use crate::{
    habitat::delete,
    mcp::skills::Whole,
    packs::{Pack, Saved},
};
use meh_link::api::mismatches::{MOST_FILES, Was};
use std::{
    collections::{BTreeMap, BTreeSet},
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

    fn read<T>(&self, sum: &str, read: impl Fn(&[u8], &str) -> io::Result<T>) -> Saved<T> {
        let place = self.0.join(sum);
        let its = Saved::at(&place, |written| read(written, sum));
        if matches!(its, Saved::AsItWas(_)) {
            Self::is_used(&place);
        }
        its
    }

    pub fn pack(&self, sum: &str) -> Saved<Pack> {
        self.read(sum, Pack::read)
    }

    pub fn whole(&self, sum: &str) -> Saved<Whole> {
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

pub fn lay_out(
    folder: &Path,
    (name, sum): (&str, &str),
    files: &[File],
    differs: impl FnOnce(BTreeMap<String, Was>),
) -> io::Result<PathBuf> {
    let _alone = no_other_changes();
    let place = folder.join(format!("{name}-{sum:.SUM$}"));
    match is_laid(&place, files) {
        Laid::AsItWas => return Ok(place),
        Laid::Differs(its) if !its.is_empty() => differs(its),
        Laid::Differs(_) | Laid::Gone => {}
    }
    fs::create_dir_all(folder)?;
    let coming = folder.join(format!("{name}-{:x}.{COMING}", rand::random::<u64>()));
    let laid_out = write_all(&coming, files).and_then(|()| {
        if place.symlink_metadata().is_ok() {
            delete_one(&place)?;
        }
        fs::rename(&coming, &place)?;
        fs::set_permissions(&place, fs::Permissions::from_mode(ONLY_READ))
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

#[derive(Debug, PartialEq)]
enum Laid {
    AsItWas,
    Gone,
    Differs(BTreeMap<String, Was>),
}

fn is_laid(root: &Path, files: &[File]) -> Laid {
    let there = root.symlink_metadata();
    if there.is_err_and(|error| error.kind() == io::ErrorKind::NotFound) {
        return Laid::Gone;
    }
    let mut looks = Looks {
        root,
        files,
        folders: folders_of(files),
        is_right: true,
        differs: BTreeMap::new(),
    };
    looks.at_folders();
    looks.at_files();
    match looks.is_right && looks.differs.is_empty() {
        true => Laid::AsItWas,
        false => Laid::Differs(looks.differs),
    }
}

struct Looks<'a> {
    root: &'a Path,
    files: &'a [File<'a>],
    folders: BTreeSet<&'a Path>,
    is_right: bool,
    differs: BTreeMap<String, Was>,
}

impl Looks<'_> {
    fn differs(&mut self, path: &Path, was: Was) {
        self.is_right = false;
        if self.differs.len() <= MOST_FILES {
            self.differs
                .insert(path.to_string_lossy().into_owned(), was);
        }
    }

    fn at_folders(&mut self) {
        let mut there = BTreeSet::new();
        for folder in self.folders.clone() {
            let place = match folder.as_os_str().is_empty() {
                true => self.root.to_owned(),
                false => self.root.join(folder),
            };
            let is_in_one = folder.parent().is_none_or(|parent| there.contains(parent));
            let about = place.symlink_metadata().ok();
            let about = about.filter(|about| is_in_one && about.is_dir());
            let Some(about) = about else {
                self.is_right = false;
                continue;
            };
            there.insert(folder);
            self.is_right &= mode(&about) == ONLY_READ;
            self.at_whats_in(folder, &place);
        }
        self.folders = there;
    }

    fn at_whats_in(&mut self, folder: &Path, place: &Path) {
        let Ok(there) = fs::read_dir(place) else {
            self.is_right = false;
            return;
        };
        for one in there {
            let Ok(one) = one else {
                self.is_right = false;
                continue;
            };
            let path = folder.join(one.file_name());
            let is_a_file = self.files.iter().any(|file| Path::new(file.path) == path);
            if !is_a_file && !self.folders.contains(&*path) {
                self.differs(&path, Was::Added);
            }
        }
    }

    fn at_files(&mut self) {
        for file in self.files {
            let path = Path::new(file.path);
            let is_in_one = path
                .parent()
                .is_some_and(|parent| self.folders.contains(parent));
            let place = self.root.join(path);
            let about = place.symlink_metadata();
            match about {
                Ok(about) if is_in_one && about.is_file() => {
                    self.is_right &= mode(&about) == mode_of(file.runs);
                    match fs::read(&place) {
                        Ok(content) if content == file.content => {}
                        Ok(_) => self.differs(path, Was::Changed),
                        Err(_) => self.is_right = false,
                    }
                }
                Ok(_) if is_in_one => self.differs(path, Was::Changed),
                Err(error) if !is_not_there(&error) => self.is_right = false,
                _ => self.differs(path, Was::Missing),
            }
        }
    }
}

fn is_not_there(error: &io::Error) -> bool {
    use io::ErrorKind::{NotADirectory, NotFound};
    matches!(error.kind(), NotFound | NotADirectory)
}

fn mode(about: &fs::Metadata) -> u32 {
    about.permissions().mode() & 0o777
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::skills::tests::{REFUNDS, whole};

    const DAY: Duration = Duration::from_secs(24 * 60 * 60);

    #[test]
    fn what_an_agent_got_is_put_right_and_each_file_that_wasnt_is_told() {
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
        let sum = "a".repeat(64);
        let lays = || {
            let mut found = BTreeMap::new();
            let into = &folder.join("skills");
            let place = lay_out(into, ("refunds", &sum), &files, |its| found = its).unwrap();
            let found = found
                .into_iter()
                .map(|(path, was)| format!("{path} {was:?}"));
            (place, found.collect::<Vec<_>>())
        };
        let (place, found) = lays();
        assert!(found.is_empty(), "nothing was there");
        let run = place.join("more/run.sh");
        let mode = |at: &Path| at.metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&place.join("SKILL.md")), READ_NOT_RUN);
        for its in [&run, &place.join("more"), &place] {
            assert_eq!(mode(its), ONLY_READ);
        }
        let since = place.metadata().unwrap().modified().unwrap();
        assert_eq!(lays(), (place.clone(), vec![]));
        assert_eq!(
            place.metadata().unwrap().modified().unwrap(),
            since,
            "it's as it was"
        );

        let more = place.join("more");
        let writes = |at: &Path, what: &str| {
            fs::remove_file(at).unwrap();
            fs::write(at, what).unwrap();
        };
        let links = |to: &Path, at: &Path| std::os::unix::fs::symlink(to, at).unwrap();
        type Change<'a> = (&'a dyn Fn(), &'a [&'a str]);
        let changes: [Change; 13] = [
            (&|| fs::remove_file(&run).unwrap(), &["more/run.sh Missing"]),
            (&|| writes(&run, "rm -r /"), &["more/run.sh Changed"]),
            (&|| writes(&run, "#!/bin/sh"), &[]),
            (&|| {}, &[]),
            (
                &|| fs::write(more.join("json.py"), "planted").unwrap(),
                &["more/json.py Added"],
            ),
            (
                &|| fs::create_dir(place.join("others")).unwrap(),
                &["others Added"],
            ),
            (
                &|| links(Path::new("/etc"), &place.join("etc")),
                &["etc Added"],
            ),
            (
                &|| {
                    fs::remove_file(&run).unwrap();
                    links(Path::new("/nowhere"), &run);
                },
                &["more/run.sh Changed"],
            ),
            (
                &|| fs::remove_dir_all(&more).unwrap(),
                &["more/run.sh Missing"],
            ),
            (
                &|| {
                    let elsewhere = folder.join("elsewhere");
                    fs::rename(&more, &elsewhere).unwrap();
                    links(&elsewhere, &more);
                },
                &["more/run.sh Missing"],
            ),
            (
                &|| fs::set_permissions(&place, fs::Permissions::from_mode(0o000)).unwrap(),
                &[],
            ),
            (
                &|| {
                    let same = folder.join("same");
                    fs::rename(&place, &same).unwrap();
                    for its in [&same.join("more"), &same] {
                        fs::set_permissions(its, fs::Permissions::from_mode(ONLY_READ)).unwrap();
                    }
                    links(&same, &place);
                },
                &["SKILL.md Missing", "more/run.sh Missing"],
            ),
            (
                &|| {
                    fs::remove_dir_all(&place).unwrap();
                    fs::write(&place, "Else.").unwrap();
                },
                &["SKILL.md Missing", "more/run.sh Missing"],
            ),
        ];
        for (change, tells) in changes {
            for its in [&place, &more] {
                fs::set_permissions(its, fs::Permissions::from_mode(0o755)).unwrap();
            }
            change();
            assert_eq!(lays().1, tells);
            assert_eq!(fs::read_to_string(&run).unwrap(), "#!/bin/sh");
            let left = |at: &Path| fs::read_dir(at).unwrap().count();
            assert_eq!((left(&place), left(&more)), (2, 1));
            assert_eq!((mode(&place), mode(&more)), (ONLY_READ, ONLY_READ));
        }
        assert!(Path::new("/etc").exists());
        let beside = fs::read_dir(folder.join("skills")).unwrap().count();
        assert_eq!(beside, 1, "nothing half done is left");
        fs::remove_dir_all(&place).unwrap_or_else(|_| delete(&place).unwrap());
        assert!(lays().1.is_empty(), "it was tidied");
    }

    #[test]
    fn what_came_before_is_used_again_unless_it_was_changed_and_until_its_long_unused() {
        let folder = meh_testing::Folder::new();
        let place = folder.join("sentry");
        let kept = Kept::in_folder(place.clone()).unwrap();
        let (sum, its) = whole();
        assert_eq!(kept.whole(&sum), Saved::Lacks);
        assert!(kept.keep_whole("another", &its.written().unwrap()).is_err());
        kept.keep_whole(&sum, &its.written().unwrap()).unwrap();
        assert_eq!(kept.whole(&sum), Saved::AsItWas(its.clone()));
        write_whole(&place.join(&sum), b"Else.", READ_NOT_RUN).unwrap();
        assert_eq!(kept.whole(&sum), Saved::Differs);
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
        let last = kept.whole(&sum);
        assert_eq!(last, Saved::AsItWas(its), "what was used last stays");
    }
}
