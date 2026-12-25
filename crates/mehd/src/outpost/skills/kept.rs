use crate::{
    habitat::delete,
    packs::{Saved, copy::Copy},
};
use meh_link::api::mismatches::{MOST_FILES, Was};
use similar::{ChangeTag, TextDiff};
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
const LARGEST_COMPARED: u64 = 256 * 1024;
const MOST_LINES: usize = 20;
const LONGEST_LINE: usize = 200;
const MOST_COMPARED: usize = 5;
const COMPARES_FOR: Duration = Duration::from_millis(200);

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

    pub fn copy(&self, sum: &str) -> Saved<Copy> {
        let place = self.0.join(sum);
        let its = Saved::at(&place, |written| Copy::read(written, sum));
        if matches!(its, Saved::AsItWas(_)) {
            Self::is_used(&place);
        }
        its
    }

    pub fn keep(&self, sum: &str, sent: &[u8]) -> io::Result<Copy> {
        let copy = Copy::read(sent, sum)?;
        let _alone = no_other_changes();
        write_whole(&self.0.join(sum), sent, READ_NOT_RUN)?;
        Ok(copy)
    }

    pub fn only(&self, given: &BTreeSet<String>, most: u64) -> io::Result<()> {
        let _alone = no_other_changes();
        let mut all = vec![];
        for one in fs::read_dir(&self.0)? {
            let one = one?;
            let about = one.metadata()?;
            let is_given = one
                .file_name()
                .to_str()
                .is_some_and(|it| given.contains(it));
            match is_given && about.is_file() {
                true => {
                    let age = about.modified()?.elapsed().unwrap_or_default();
                    all.push((age, about.len(), one.path()));
                }
                false => delete_one(&one.path())?,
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
    differs: impl FnOnce(Differing),
) -> io::Result<PathBuf> {
    let _alone = no_other_changes();
    let place = folder.join(format!("{name}-{sum:.SUM$}"));
    match is_laid(&place, files) {
        Laid::AsItWas => return Ok(place),
        Laid::Differs(its) if !its.files.is_empty() => differs(its),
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

#[derive(Default)]
pub struct Differing {
    pub files: BTreeMap<String, Was>,
    pub text: BTreeMap<String, Vec<String>>,
}

enum Laid {
    AsItWas,
    Gone,
    Differs(Differing),
}

fn changed_lines(before: &[u8], now: &[u8]) -> Option<Vec<String>> {
    let (before, now) = (std::str::from_utf8(before), std::str::from_utf8(now));
    let (before, now) = (before.ok()?, now.ok()?);
    if [before, now].iter().any(|text| text.contains('\0')) {
        return None;
    }
    let mut compares = TextDiff::configure();
    let compared = compares.timeout(COMPARES_FOR).diff_lines(before, now);
    let groups = compared.grouped_ops(1);
    let ops = groups.iter().flatten();
    let changes = ops.flat_map(|op| compared.iter_changes(op));
    let lines = changes.map(|change| {
        let mark = match change.tag() {
            ChangeTag::Delete => '-',
            ChangeTag::Insert => '+',
            ChangeTag::Equal => ' ',
        };
        let line = change.value().trim_end_matches(['\r', '\n']);
        let line: String = line.chars().take(LONGEST_LINE).collect();
        format!("{mark} {line}")
    });
    Some(lines.take(MOST_LINES).collect())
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
        differs: Differing::default(),
    };
    looks.at_folders();
    looks.at_files();
    match looks.is_right && looks.differs.files.is_empty() {
        true => Laid::AsItWas,
        false => Laid::Differs(looks.differs),
    }
}

struct Looks<'a> {
    root: &'a Path,
    files: &'a [File<'a>],
    folders: BTreeSet<&'a Path>,
    is_right: bool,
    differs: Differing,
}

impl Looks<'_> {
    fn differs(&mut self, path: &Path, was: Was) {
        self.is_right = false;
        let files = &mut self.differs.files;
        if files.len() <= MOST_FILES {
            files.insert(path.to_string_lossy().into_owned(), was);
        }
    }

    fn compares(&mut self, file: &File, now: &[u8]) {
        let is_small = [file.content, now]
            .iter()
            .all(|text| text.len() as u64 <= LARGEST_COMPARED);
        if is_small
            && self.differs.text.len() < MOST_COMPARED
            && let Some(lines) = changed_lines(file.content, now)
        {
            self.differs.text.insert(file.path.to_owned(), lines);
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
                    let is_as_long = about.len() == file.content.len() as u64;
                    if !is_as_long && about.len() > LARGEST_COMPARED {
                        self.differs(path, Was::Changed);
                        continue;
                    }
                    match fs::read(&place) {
                        Ok(content) if content == file.content => {}
                        Ok(content) => {
                            self.differs(path, Was::Changed);
                            self.compares(file, &content);
                        }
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
    use crate::{
        mcp::skills::tests::REFUNDS,
        packs::copy::{sum_of_all, tests::files},
    };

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
            let place = lay_out(into, ("refunds", &sum), &files, |its| found = its.files).unwrap();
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
    fn whats_changed_is_told_with_a_line_around_it_and_never_too_much() {
        let of = |before: &str, now: &str| changed_lines(before.as_bytes(), now.as_bytes());
        let before = "one\ntwo\nthree\nfour\nfive\nsix\nseven\n";
        let now = "one\n2\nthree\nfour\nfive\nsix\nseven\neight";
        let told = of(before, now).unwrap();
        let expected = ["  one", "- two", "+ 2", "  three", "  seven", "+ eight"];
        assert_eq!(told, expected);
        assert_eq!(changed_lines(b"a", &[0xff, 0xfe]), None, "it's no text");
        assert_eq!(of("a", "a\0b"), None);
        let long = "x".repeat(1000);
        let many = vec![long.as_str(); 1000].join("\n");
        let told = of("", &many).unwrap();
        assert_eq!(told.len(), MOST_LINES);
        assert!(told.iter().all(|line| line.len() == LONGEST_LINE + 2));
    }

    #[test]
    fn a_file_too_large_to_compare_is_only_named() {
        let folder = meh_testing::Folder::new();
        let sum = "a".repeat(64);
        let file = |content: &'static str| File {
            path: "SKILL.md",
            content: content.as_bytes(),
            runs: false,
        };
        let lays = || {
            let mut found = Differing::default();
            let place = lay_out(&folder, ("ship", &sum), &[file("Ship.\n")], |its| {
                found = its;
            });
            (place.unwrap().join("SKILL.md"), found)
        };
        let (sheet, _) = lays();
        let becomes = |content: &str| {
            fs::set_permissions(&sheet, fs::Permissions::from_mode(0o644)).unwrap();
            fs::write(&sheet, content).unwrap();
            lays().1
        };
        let small = becomes("Ship it.\n");
        assert_eq!(small.text["SKILL.md"], ["- Ship.", "+ Ship it."]);
        let large = becomes(&"x".repeat(LARGEST_COMPARED as usize + 1));
        assert_eq!(large.files["SKILL.md"], Was::Changed);
        assert!(large.text.is_empty());
    }

    #[test]
    fn a_copy_is_used_again_unless_it_was_changed_and_until_its_not_given_any_more() {
        let folder = meh_testing::Folder::new();
        let place = folder.join("copies");
        let kept = Kept::in_folder(place.clone()).unwrap();
        let copy = |sheet: &str| {
            let its = Copy::of(files(&[("SKILL.md", sheet, false)])).unwrap();
            (sum_of_all(&its.sums()), its)
        };
        let [(sum, its), (other, another)] = [copy(REFUNDS), copy("Else.")];
        let sent = its.written().unwrap();
        assert_eq!(kept.copy(&sum), Saved::Lacks);
        assert!(kept.keep(&other, &sent).is_err());
        assert_eq!(kept.keep(&sum, &sent).unwrap(), its);
        assert_eq!(kept.copy(&sum), Saved::AsItWas(its.clone()));
        write_whole(&place.join(&sum), b"Else.", READ_NOT_RUN).unwrap();
        assert_eq!(kept.copy(&sum), Saved::Differs);
        kept.keep(&sum, &sent).unwrap();

        kept.keep(&other, &another.written().unwrap()).unwrap();
        let both: BTreeSet<_> = [sum.clone(), other.clone()].into();
        kept.only(&both, u64::MAX).unwrap();
        assert_eq!(kept.copy(&other), Saved::AsItWas(another));
        let long_ago = SystemTime::now() - Duration::from_secs(60);
        let unused = fs::File::open(place.join(&other)).unwrap();
        unused.set_modified(long_ago).unwrap();
        kept.only(&both, sent.len() as u64).unwrap();
        assert_eq!(kept.copy(&other), Saved::Lacks, "there's only room for one");
        assert_eq!(kept.copy(&sum), Saved::AsItWas(its));
        kept.only(&BTreeSet::new(), u64::MAX).unwrap();
        assert_eq!(kept.copy(&sum), Saved::Lacks, "nobody may use it any more");
    }
}
