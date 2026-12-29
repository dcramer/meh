use crate::habitat::delete;
use meh_daemon_common::packs::{Saved, copy::Copy};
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

const HASH_PREFIX_LEN: usize = 16;
const TEMP_SUFFIX: &str = "coming";
const READ_EXEC_MODE: u32 = 0o555;
const READ_ONLY_MODE: u32 = 0o444;
const MAX_DIFF_BYTES: u64 = 256 * 1024;
const MAX_DIFF_LINES: usize = 20;
const MAX_DIFF_LINE_CHARS: usize = 200;
const MAX_DIFFED_FILES: usize = 5;
const DIFF_TIMEOUT: Duration = Duration::from_millis(200);

static STORAGE_LOCK: Mutex<()> = Mutex::new(());

fn lock_storage() -> MutexGuard<'static, ()> {
    STORAGE_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

fn write_atomic(place: &Path, content: &[u8], mode: u32) -> io::Result<()> {
    let coming = place.with_file_name(format!("{:x}.{TEMP_SUFFIX}", rand::random::<u64>()));
    let written = fs::write(&coming, content)
        .and_then(|()| fs::set_permissions(&coming, fs::Permissions::from_mode(mode)))
        .and_then(|()| fs::rename(&coming, place));
    if written.is_err() {
        let _ = fs::remove_file(&coming);
    }
    written
}

pub struct SkillArchiveCache(PathBuf);

impl SkillArchiveCache {
    pub fn open(folder: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&folder)?;
        Ok(Self(folder))
    }

    fn touch_mtime(place: &Path) {
        let _ = fs::File::open(place).and_then(|file| file.set_modified(SystemTime::now()));
    }

    pub fn read(&self, sum: &str) -> Saved<Copy> {
        let place = self.0.join(sum);
        let its = Saved::at(&place, |written| Copy::read(written, sum));
        if matches!(its, Saved::AsItWas(_)) {
            Self::touch_mtime(&place);
        }
        its
    }

    pub fn store(&self, sum: &str, sent: &[u8]) -> io::Result<Copy> {
        let copy = Copy::read(sent, sum)?;
        let _alone = lock_storage();
        write_atomic(&self.0.join(sum), sent, READ_ONLY_MODE)?;
        Ok(copy)
    }

    pub fn prune(&self, given: &BTreeSet<String>, most: u64) -> io::Result<()> {
        let _alone = lock_storage();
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
                false => remove_path(&one.path())?,
            }
        }
        all.sort();
        let mut kept = 0;
        for (_, size, place) in all {
            kept += size;
            if kept > most {
                remove_path(&place)?;
            }
        }
        Ok(())
    }
}

fn remove_path(place: &Path) -> io::Result<()> {
    match place.symlink_metadata()?.is_dir() {
        true => delete(place),
        false => fs::remove_file(place),
    }
}

pub struct SkillFile<'a> {
    pub path: &'a str,
    pub content: &'a [u8],
    pub executable: bool,
}

pub fn materialize_skill_dir(
    folder: &Path,
    (name, sum): (&str, &str),
    files: &[SkillFile],
    differs: impl FnOnce(FileDiffs),
) -> io::Result<PathBuf> {
    let _alone = lock_storage();
    let place = folder.join(format!("{name}-{sum:.HASH_PREFIX_LEN$}"));
    match verify_skill_dir(&place, files) {
        DirCheck::Matches => return Ok(place),
        DirCheck::Differs(its) if !its.files.is_empty() => differs(its),
        DirCheck::Differs(_) | DirCheck::Missing => {}
    }
    fs::create_dir_all(folder)?;
    let coming = folder.join(format!("{name}-{:x}.{TEMP_SUFFIX}", rand::random::<u64>()));
    let materialized = write_skill_tree(&coming, files).and_then(|()| {
        if place.symlink_metadata().is_ok() {
            remove_path(&place)?;
        }
        fs::rename(&coming, &place)?;
        fs::set_permissions(&place, fs::Permissions::from_mode(READ_EXEC_MODE))
    });
    if materialized.is_err() {
        let _ = delete(&coming);
    }
    materialized.map(|()| place)
}

fn parent_dirs<'a>(files: &'a [SkillFile]) -> BTreeSet<&'a Path> {
    let folders = files
        .iter()
        .flat_map(|file| Path::new(file.path).ancestors().skip(1));
    folders.collect()
}

const fn file_mode(executable: bool) -> u32 {
    match executable {
        true => READ_EXEC_MODE,
        false => READ_ONLY_MODE,
    }
}

fn write_skill_tree(root: &Path, files: &[SkillFile]) -> io::Result<()> {
    let folders = parent_dirs(files);
    for folder in &folders {
        fs::create_dir_all(root.join(folder))?;
    }
    for file in files {
        let place = root.join(file.path);
        fs::write(&place, file.content)?;
        fs::set_permissions(
            &place,
            fs::Permissions::from_mode(file_mode(file.executable)),
        )?;
    }
    let mut inside = folders
        .iter()
        .filter(|folder| !folder.as_os_str().is_empty())
        .rev();
    inside.try_for_each(|folder| {
        fs::set_permissions(
            root.join(folder),
            fs::Permissions::from_mode(READ_EXEC_MODE),
        )
    })
}

#[derive(Default)]
pub struct FileDiffs {
    pub files: BTreeMap<String, Was>,
    pub text: BTreeMap<String, Vec<String>>,
}

enum DirCheck {
    Matches,
    Missing,
    Differs(FileDiffs),
}

fn diff_preview_lines(before: &[u8], now: &[u8]) -> Option<Vec<String>> {
    let (before, now) = (std::str::from_utf8(before), std::str::from_utf8(now));
    let (before, now) = (before.ok()?, now.ok()?);
    if [before, now].iter().any(|text| text.contains('\0')) {
        return None;
    }
    let mut compares = TextDiff::configure();
    let compared = compares.timeout(DIFF_TIMEOUT).diff_lines(before, now);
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
        let line: String = line.chars().take(MAX_DIFF_LINE_CHARS).collect();
        format!("{mark} {line}")
    });
    Some(lines.take(MAX_DIFF_LINES).collect())
}

fn verify_skill_dir(root: &Path, files: &[SkillFile]) -> DirCheck {
    let there = root.symlink_metadata();
    if there.is_err_and(|error| error.kind() == io::ErrorKind::NotFound) {
        return DirCheck::Missing;
    }
    let mut verifier = DirVerifier {
        root,
        files,
        folders: parent_dirs(files),
        is_right: true,
        differs: FileDiffs::default(),
    };
    verifier.check_dirs();
    verifier.check_files();
    match verifier.is_right && verifier.differs.files.is_empty() {
        true => DirCheck::Matches,
        false => DirCheck::Differs(verifier.differs),
    }
}

struct DirVerifier<'a> {
    root: &'a Path,
    files: &'a [SkillFile<'a>],
    folders: BTreeSet<&'a Path>,
    is_right: bool,
    differs: FileDiffs,
}

impl DirVerifier<'_> {
    fn record_diff(&mut self, path: &Path, was: Was) {
        self.is_right = false;
        let files = &mut self.differs.files;
        if files.len() <= MOST_FILES {
            files.insert(path.to_string_lossy().into_owned(), was);
        }
    }

    fn record_text_diff(&mut self, file: &SkillFile, now: &[u8]) {
        let is_small = [file.content, now]
            .iter()
            .all(|text| text.len() as u64 <= MAX_DIFF_BYTES);
        if is_small
            && self.differs.text.len() < MAX_DIFFED_FILES
            && let Some(lines) = diff_preview_lines(file.content, now)
        {
            self.differs.text.insert(file.path.to_owned(), lines);
        }
    }

    fn check_dirs(&mut self) {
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
            self.is_right &= permission_bits(&about) == READ_EXEC_MODE;
            self.check_extra_entries(folder, &place);
        }
        self.folders = there;
    }

    fn check_extra_entries(&mut self, folder: &Path, place: &Path) {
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
                self.record_diff(&path, Was::Added);
            }
        }
    }

    fn check_files(&mut self) {
        for file in self.files {
            let path = Path::new(file.path);
            let is_in_one = path
                .parent()
                .is_some_and(|parent| self.folders.contains(parent));
            let place = self.root.join(path);
            let about = place.symlink_metadata();
            match about {
                Ok(about) if is_in_one && about.is_file() => {
                    self.is_right &= permission_bits(&about) == file_mode(file.executable);
                    let is_as_long = about.len() == file.content.len() as u64;
                    if !is_as_long && about.len() > MAX_DIFF_BYTES {
                        self.record_diff(path, Was::Changed);
                        continue;
                    }
                    match fs::read(&place) {
                        Ok(content) if content == file.content => {}
                        Ok(content) => {
                            self.record_diff(path, Was::Changed);
                            self.record_text_diff(file, &content);
                        }
                        Err(_) => self.is_right = false,
                    }
                }
                Ok(_) if is_in_one => self.record_diff(path, Was::Changed),
                Err(error) if !is_not_found_error(&error) => self.is_right = false,
                _ => self.record_diff(path, Was::Missing),
            }
        }
    }
}

fn is_not_found_error(error: &io::Error) -> bool {
    use io::ErrorKind::{NotADirectory, NotFound};
    matches!(error.kind(), NotFound | NotADirectory)
}

fn permission_bits(about: &fs::Metadata) -> u32 {
    about.permissions().mode() & 0o777
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_daemon_common::{
        mcp::skills::tests::REFUNDS,
        packs::copy::{sum_of_all, tests::files},
    };

    #[test]
    fn materialized_skill_is_repaired_and_mismatches_are_reported() {
        let folder = meh_testing::TestDir::new();
        let all = [
            ("SKILL.md", REFUNDS, false),
            ("more/run.sh", "#!/bin/sh", true),
        ];
        let files = all.map(|(path, content, executable)| SkillFile {
            path,
            content: content.as_bytes(),
            executable,
        });
        let sum = "a".repeat(64);
        let lays = || {
            let mut found = BTreeMap::new();
            let into = &folder.join("skills");
            let place =
                materialize_skill_dir(into, ("refunds", &sum), &files, |its| found = its.files)
                    .unwrap();
            let found = found
                .into_iter()
                .map(|(path, was)| format!("{path} {was:?}"));
            (place, found.collect::<Vec<_>>())
        };
        let (place, found) = lays();
        assert!(found.is_empty(), "nothing was there");
        let run = place.join("more/run.sh");
        let mode = |at: &Path| at.metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&place.join("SKILL.md")), READ_ONLY_MODE);
        for its in [&run, &place.join("more"), &place] {
            assert_eq!(mode(its), READ_EXEC_MODE);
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
                        fs::set_permissions(its, fs::Permissions::from_mode(READ_EXEC_MODE))
                            .unwrap();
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
            assert_eq!(
                (mode(&place), mode(&more)),
                (READ_EXEC_MODE, READ_EXEC_MODE)
            );
        }
        assert!(Path::new("/etc").exists());
        let beside = fs::read_dir(folder.join("skills")).unwrap().count();
        assert_eq!(beside, 1, "nothing half done is left");
        fs::remove_dir_all(&place).unwrap_or_else(|_| delete(&place).unwrap());
        assert!(lays().1.is_empty(), "it was tidied");
    }

    #[test]
    fn diff_includes_context_and_respects_line_limits() {
        let of = |before: &str, now: &str| diff_preview_lines(before.as_bytes(), now.as_bytes());
        let before = "one\ntwo\nthree\nfour\nfive\nsix\nseven\n";
        let now = "one\n2\nthree\nfour\nfive\nsix\nseven\neight";
        let told = of(before, now).unwrap();
        let expected = ["  one", "- two", "+ 2", "  three", "  seven", "+ eight"];
        assert_eq!(told, expected);
        assert_eq!(
            diff_preview_lines(b"a", &[0xff, 0xfe]),
            None,
            "it's no text"
        );
        assert_eq!(of("a", "a\0b"), None);
        let long = "x".repeat(1000);
        let many = vec![long.as_str(); 1000].join("\n");
        let told = of("", &many).unwrap();
        assert_eq!(told.len(), MAX_DIFF_LINES);
        assert!(
            told.iter()
                .all(|line| line.len() == MAX_DIFF_LINE_CHARS + 2)
        );
    }

    #[test]
    fn oversized_changed_file_omits_line_diff() {
        let folder = meh_testing::TestDir::new();
        let sum = "a".repeat(64);
        let file = |content: &'static str| SkillFile {
            path: "SKILL.md",
            content: content.as_bytes(),
            executable: false,
        };
        let lays = || {
            let mut found = FileDiffs::default();
            let place = materialize_skill_dir(&folder, ("ship", &sum), &[file("Ship.\n")], |its| {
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
        let large = becomes(&"x".repeat(MAX_DIFF_BYTES as usize + 1));
        assert_eq!(large.files["SKILL.md"], Was::Changed);
        assert!(large.text.is_empty());
    }

    #[test]
    fn archive_cache_reuses_valid_entries_and_prunes_by_size_and_allowlist() {
        let folder = meh_testing::TestDir::new();
        let place = folder.join("copies");
        let cache = SkillArchiveCache::open(place.clone()).unwrap();
        let copy = |sheet: &str| {
            let its = Copy::of(files(&[("SKILL.md", sheet, false)])).unwrap();
            (sum_of_all(&its.sums()), its)
        };
        let [(sum, its), (other, another)] = [copy(REFUNDS), copy("Else.")];
        let sent = its.written().unwrap();
        assert_eq!(cache.read(&sum), Saved::Lacks);
        assert!(cache.store(&other, &sent).is_err());
        assert_eq!(cache.store(&sum, &sent).unwrap(), its);
        assert_eq!(cache.read(&sum), Saved::AsItWas(its.clone()));
        write_atomic(&place.join(&sum), b"Else.", READ_ONLY_MODE).unwrap();
        assert_eq!(cache.read(&sum), Saved::Differs);
        cache.store(&sum, &sent).unwrap();

        cache.store(&other, &another.written().unwrap()).unwrap();
        let both: BTreeSet<_> = [sum.clone(), other.clone()].into();
        cache.prune(&both, u64::MAX).unwrap();
        assert_eq!(cache.read(&other), Saved::AsItWas(another));
        let long_ago = SystemTime::now() - Duration::from_secs(60);
        let unused = fs::File::open(place.join(&other)).unwrap();
        unused.set_modified(long_ago).unwrap();
        cache.prune(&both, sent.len() as u64).unwrap();
        assert_eq!(
            cache.read(&other),
            Saved::Lacks,
            "there's only room for one"
        );
        assert_eq!(cache.read(&sum), Saved::AsItWas(its));
        cache.prune(&BTreeSet::new(), u64::MAX).unwrap();
        assert_eq!(cache.read(&sum), Saved::Lacks, "nobody may use it any more");
    }
}
