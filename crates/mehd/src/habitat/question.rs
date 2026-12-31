use super::{
    search,
    worktree::{self, Worktree},
};
use crate::{git::GitError, worker::WorkerError};
use meh_cards::{detect_image_mime, is_one};
use meh_daemon_common::formatting::error_string;
use meh_link::{api::views::mark_of, icons::sum_of};
use meh_proto::{
    cards::mime_of,
    content::MODEL,
    folder::{Entry, File, Look, Place},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::Read as _,
    os::unix::fs::MetadataExt as _,
    path::{Component, Path, PathBuf},
};

pub const MAX_INLINE_FILE_BYTES: u64 = 512 * 1024;

pub fn file_stamp(path: &Path, is_copy: bool) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    if is_copy {
        if meta.len() <= MAX_INLINE_FILE_BYTES
            && let Ok(bytes) = fs::read(path)
        {
            return Some(sum_of(&bytes));
        }
        return Some(mark_of(&meta.len()));
    }
    let meta_stamp = (
        meta.dev(),
        meta.ino(),
        meta.size(),
        meta.mtime(),
        meta.mtime_nsec(),
    );
    if meta.len() <= MAX_INLINE_FILE_BYTES
        && let Ok(bytes) = fs::read(path)
    {
        return Some(mark_of(&(meta_stamp, sum_of(&bytes))));
    }
    Some(mark_of(&meta_stamp))
}

fn file_stamp_in(root: &Path, path: &str) -> Result<Option<String>, String> {
    Ok(file_stamp(&existing_path(root, path)?, false))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "question", content = "about", rename_all = "snake_case")]
pub enum HabitatQuery {
    Folder(Look),
    FileStamp {
        path: String,
    },
    LastWorkedIn,
    IsUntouched,
    CommitAll {
        #[serde(rename = "why")]
        message: String,
    },
    CheckedOut,
    WorktreeState,
    #[serde(rename = "made_since")]
    CommitStats {
        #[serde(rename = "counted")]
        cursor: worktree::CommitStatsCursor,
        until_ms: Option<u64>,
    },
}

impl HabitatQuery {
    pub(super) fn answer(&self, tree: &Worktree) -> Result<Value, WorkerError> {
        Ok(match self {
            Self::Folder(look) => query_worktree(tree, look).map_err(WorkerError::Agent)?,
            Self::FileStamp { path } => {
                json!(file_stamp_in(&tree.path, path).map_err(WorkerError::Agent)?)
            }
            Self::LastWorkedIn => json!(worktree::last_worked_in_ms(tree)?),
            Self::IsUntouched => json!(is_untouched(tree)?),
            Self::CheckedOut => json!(worktree::commit_and_branch(tree)),
            Self::WorktreeState => json!(worktree::state(tree)?),
            Self::CommitAll { message } => json!(worktree::commit_all(tree, message)?),
            Self::CommitStats { cursor, until_ms } => {
                json!(worktree::compute_commit_stats(tree, cursor, *until_ms)?)
            }
        })
    }

    pub(super) fn answer_in_folder(&self, root: &Path) -> Result<Value, WorkerError> {
        Ok(match self {
            Self::Folder(look) => query_folder(root, look).map_err(WorkerError::Agent)?,
            Self::FileStamp { path } => {
                json!(file_stamp_in(root, path).map_err(WorkerError::Agent)?)
            }
            Self::LastWorkedIn => json!(0_u64),
            Self::IsUntouched => json!(false),
            Self::CheckedOut => json!(Option::<(String, Option<String>)>::None),
            Self::WorktreeState => json!(worktree::WorktreeState::default()),
            Self::CommitAll { .. } => json!(()),
            Self::CommitStats { .. } => json!(Option::<worktree::CommitStatsResult>::None),
        })
    }
}

fn is_untouched(tree: &Worktree) -> Result<bool, GitError> {
    Ok(worktree::changes(tree)?.is_empty() && !worktree::has_commits(tree)?)
}

fn query_worktree(tree: &Worktree, look: &Look) -> Result<Value, String> {
    Ok(match look {
        Look::Changes => json!(worktree::changes(tree).map_err(error_string)?),
        Look::Diff { path } => {
            resolve_within_root(&tree.path, path)?;
            json!(worktree::diff(tree, path).map_err(error_string)?)
        }
        Look::List { path } => json!(entries(&existing_path(&tree.path, path)?)?),
        Look::Read { path } => json!(read_file(&existing_path(&tree.path, path)?)?),
        Look::Find { link } => json!(find(&tree.path, link)?),
        Look::Search { words } => json!(search::in_worktree(&tree.path, words)?),
        Look::Branch => json!(worktree::checked_out(tree).map_err(error_string)?),
    })
}

fn query_folder(root: &Path, look: &Look) -> Result<Value, String> {
    Ok(match look {
        Look::Changes => json!(Vec::<meh_proto::event::FileChange>::new()),
        Look::Diff { path } => {
            resolve_within_root(root, path)?;
            json!("")
        }
        Look::List { path } => json!(entries(&existing_path(root, path)?)?),
        Look::Read { path } => json!(read_file(&existing_path(root, path)?)?),
        Look::Find { link } => json!(find(root, link)?),
        Look::Search { words } => json!(search::in_folder(root, words)),
        Look::Branch => json!(Option::<String>::None),
    })
}

pub fn is_home_path(path: &str) -> bool {
    path == "~" || path.starts_with("~/") || path.starts_with("~\\")
}

pub fn is_external_spelling(path: &str) -> bool {
    Path::new(path).is_absolute()
        || is_home_path(path)
        || path == ".."
        || path.starts_with("../")
        || path.starts_with("..\\")
        || windows_to_wsl_path(path).is_some()
}

pub fn resolve_within_root(root: &Path, path: &str) -> Result<PathBuf, String> {
    let outside = || "that's outside this thread's folder".to_owned();
    if is_home_path(path) {
        return Err(outside());
    }
    let relative = Path::new(path);
    let is_plain = |part| matches!(part, Component::Normal(name) if name != ".git");
    if !relative.components().all(is_plain) {
        return Err(outside());
    }
    let root = root.canonicalize().map_err(error_string)?;
    let full = root.join(relative);
    let there = full.ancestors().find_map(|it| it.canonicalize().ok());
    if there.is_some_and(|it| it.starts_with(&root)) {
        Ok(full)
    } else {
        Err(outside())
    }
}

pub fn resolve_in_folder(root: &Path, link: &str) -> Result<Option<(String, Option<u32>)>, String> {
    let outside = || "that's outside this thread's folder".to_owned();
    if is_home_path(link) {
        return Ok(None);
    }
    let written = normalize_relative(root, link).ok();
    let is_there = |path: &String| root.join(path).exists();
    let (candidate, path, line) = match (strip_line_suffix(link), written) {
        (Some((candidate, line)), written) if !written.as_ref().is_some_and(is_there) => (
            candidate,
            normalize_relative(root, candidate).ok(),
            Some(line),
        ),
        (_, written) => (link, written, None),
    };
    let Some(path) = path else {
        if !is_external_spelling(candidate) || lexically_inside(root, candidate) {
            return Err(outside());
        }
        return Ok(None);
    };
    Ok(Some((path, line)))
}

fn find(root: &Path, link: &str) -> Result<Option<Place>, String> {
    let Some((path, line)) = resolve_in_folder(root, link)? else {
        return Ok(None);
    };
    let full = existing_path(root, &path)?;
    let saves = unpreviewable_file_size(&full);
    let mime = sniff_mime(&full);
    Ok(Some(Place {
        path,
        line,
        saves,
        mime,
    }))
}

fn lexically_inside(folder: &Path, path: &str) -> bool {
    let path = windows_to_wsl_path(path).unwrap_or_else(|| path.to_owned());
    let path = Path::new(&path);
    if !path.is_absolute() {
        return false;
    }
    let real = folder.canonicalize().ok();
    path.starts_with(folder) || real.as_deref().is_some_and(|root| path.starts_with(root))
}

pub fn sniff_mime(path: &Path) -> Option<String> {
    let mut head = [0_u8; 16];
    let read = fs::File::open(path)
        .and_then(|mut file| file.read(&mut head))
        .unwrap_or(0);
    sniff_mime_of(path, &head[..read])
}

pub fn sniff_mime_of(path: &Path, head: &[u8]) -> Option<String> {
    if let Some(mime) = detect_image_mime(head) {
        return Some(mime.to_owned());
    }
    if is_one(head) {
        return Some(MODEL.to_owned());
    }
    mime_of(&path.to_string_lossy()).map(str::to_owned)
}

pub fn unpreviewable_file_size(path: &Path) -> Option<u64> {
    let size = path.metadata().ok().filter(fs::Metadata::is_file)?.len();
    match read_file(path) {
        Ok(File::Text(_)) => None,
        _ => Some(size),
    }
}

pub fn strip_line_suffix(link: &str) -> Option<(&str, u32)> {
    link.match_indices([':', '#']).find_map(|(at, mark)| {
        let after = &link[at + 1..];
        let (after, more) = match mark {
            "#" => (after.strip_prefix('L')?, "LC-"),
            _ => (after, ":-"),
        };
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        let (line, rest) = after.split_at(digits);
        let is_a_line = rest.chars().all(|c| c.is_ascii_digit() || more.contains(c));
        let line = line.parse().ok().filter(|line| *line > 0)?;
        is_a_line.then_some((&link[..at], line))
    })
}

fn normalize_relative(folder: &Path, path: &str) -> Result<String, String> {
    let path = windows_to_wsl_path(path).unwrap_or_else(|| path.to_owned());
    let path = Path::new(&path);
    let root = folder.canonicalize().map_err(error_string)?;
    let relative = [folder, root.as_path()]
        .iter()
        .find_map(|root| path.strip_prefix(root).ok())
        .unwrap_or(path);
    let parts = relative.components().filter(|it| *it != Component::CurDir);
    let parts = parts.map(|it| it.as_os_str().to_string_lossy());
    let relative = parts.collect::<Vec<_>>().join("/");
    resolve_within_root(folder, &relative)?;
    Ok(relative)
}

pub fn windows_to_wsl_path(path: &str) -> Option<String> {
    let of_a_drive = |path: &str| {
        let (drive, rest) = path.split_once(':')?;
        let is_a_drive = drive.len() == 1 && drive.bytes().all(|it| it.is_ascii_alphabetic());
        let is_full = is_a_drive && rest.starts_with(['\\', '/']);
        is_full.then(|| format!("/mnt/{}{rest}", drive.to_ascii_lowercase()))
    };
    let of_a_system = |path: &str| {
        let shares = [r"\\wsl.localhost\", r"\\wsl$\"];
        let share = shares.iter().find(|share| {
            let start = path.get(..share.len());
            start.is_some_and(|start| start.eq_ignore_ascii_case(share))
        })?;
        let (_, rest) = path[share.len()..].split_once('\\')?;
        Some(format!("/{rest}"))
    };
    let path = of_a_drive(path).or_else(|| of_a_system(path))?;
    Some(path.replace('\\', "/"))
}

fn existing_path(root: &Path, path: &str) -> Result<PathBuf, String> {
    let full = resolve_within_root(root, path)?;
    if full.exists() {
        Ok(full)
    } else {
        Err(format!("{path} isn't there"))
    }
}

fn entries(folder: &Path) -> Result<Option<Vec<Entry>>, String> {
    if folder.is_file() {
        return Ok(None);
    }
    let all = fs::read_dir(folder).map_err(error_string)?.flatten();
    let mut all: Vec<_> = all
        .filter(|entry| entry.file_name() != ".git")
        .map(|entry| Entry {
            name: entry.file_name().to_string_lossy().into_owned(),
            folder: entry.path().is_dir(),
        })
        .collect();
    all.sort();
    Ok(Some(all))
}

pub fn read_file(path: &Path) -> Result<File, String> {
    if path.metadata().map_err(error_string)?.len() > MAX_INLINE_FILE_BYTES {
        return Ok(File::TooBig(true));
    }
    Ok(bytes_to_file(fs::read(path).map_err(error_string)?))
}

fn bytes_to_file(bytes: Vec<u8>) -> File {
    if bytes.len() as u64 > MAX_INLINE_FILE_BYTES {
        return File::TooBig(true);
    }
    String::from_utf8(bytes).map_or(File::NotText(true), File::Text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(path: &str) -> Look {
        Look::Read { path: path.into() }
    }

    #[test]
    fn nothing_outside_the_folder_can_be_seen() {
        let dir = meh_testing::TestDir::new();
        fs::create_dir_all(dir.join("tree/.git")).unwrap();
        fs::create_dir_all(dir.join("away")).unwrap();
        for file in ["secret", "away/secret", "tree/.git/config"] {
            fs::write(dir.join(file), "s").unwrap();
        }
        fs::write(dir.join("tree/ok.txt"), "fine").unwrap();
        for (to, link) in [("secret", "tree/link"), ("away", "tree/links")] {
            std::os::unix::fs::symlink(dir.join(to), dir.join(link)).unwrap();
        }
        let tree = Worktree {
            path: dir.join("tree"),
            ..Worktree::default()
        };
        assert_eq!(
            query_worktree(&tree, &read("ok.txt")),
            Ok(json!({"text": "fine"}))
        );
        let paths = [
            "../secret",
            "/etc/passwd",
            "//etc/passwd",
            "link",
            "links/secret",
            "links/none",
            "ok.txt/../../secret",
            ".git/config",
        ];
        for path in paths {
            let path = path.to_owned();
            let relative = path.trim_start_matches('/');
            let mut links = vec![path.clone(), format!("{path}:4")];
            if relative == path {
                links.push(format!("./{path}:4"));
                links.push(format!("{}/{path}#L4", tree.path.display()));
            }
            let looks = [
                Look::Diff { path: path.clone() },
                Look::List { path: path.clone() },
                Look::Read { path },
            ];
            for link in links {
                let is_external =
                    is_external_spelling(&link) && !lexically_inside(&tree.path, &link);
                match is_external {
                    true => assert_eq!(find(&tree.path, &link), Ok(None), "{link}"),
                    false => {
                        let why = find(&tree.path, &link).unwrap_err();
                        assert!(why.starts_with("that's outside"), "{link}: {why}");
                    }
                }
            }
            for look in looks {
                let why = query_worktree(&tree, &look).unwrap_err();
                assert!(why.starts_with("that's outside"), "{look:?}: {why}");
            }
        }
        for home_link in ["~/.local/share/report.md", "~/report.md:4", "~\\report.md"] {
            assert_eq!(find(&tree.path, home_link), Ok(None), "{home_link}");
            let why = query_worktree(&tree, &read(home_link)).unwrap_err();
            assert!(why.starts_with("that's outside"), "{home_link}: {why}");
        }
    }

    #[test]
    fn a_link_finds_its_file_and_line_however_it_is_written() {
        let dir = meh_testing::TestDir::new();
        fs::create_dir_all(dir.join("tree/src")).unwrap();
        for file in ["tree/src/a.rs", "tree/odd:41"] {
            fs::write(dir.join(file), "").unwrap();
        }
        std::os::unix::fs::symlink(dir.join("tree"), dir.join("also")).unwrap();
        let tree = Worktree {
            path: dir.join("also"),
            ..Worktree::default()
        };
        let found = |link: &str| {
            let place = find(&tree.path, link).unwrap().unwrap();
            (place.path, place.line)
        };
        let a = |line| ("src/a.rs".to_owned(), line);
        let ways = [
            ("", None),
            (":41", Some(41)),
            (":41:7", Some(41)),
            (":10-20", Some(10)),
            ("#L10", Some(10)),
            ("#L10-L20", Some(10)),
            ("#L10C3-L20C1", Some(10)),
        ];
        let really = dir.canonicalize().unwrap().join("tree");
        for (written, line) in ways {
            let starts = ["", "./"].map(str::to_owned).into_iter();
            let full = [&tree.path, &really].map(|root| format!("{}/", root.display()));
            for start in starts.chain(full) {
                let link = format!("{start}src/a.rs{written}");
                assert_eq!(found(&link), a(line), "{link}");
            }
            let shares = [r"\\wsl.localhost\Ubuntu", r"\\WSL$\Ubuntu"];
            for share in shares {
                let path = tree.path.display().to_string().replace('/', r"\");
                let link = format!(r"{share}{path}\src\a.rs{written}");
                assert_eq!(found(&link), a(line), "{link}");
            }
        }
        assert_eq!(found("odd:41"), ("odd:41".to_owned(), None));
        for (link, path) in [("gone.rs:4", "gone.rs"), ("src/a.rs:0", "src/a.rs:0")] {
            let why = format!("{path} isn't there");
            assert_eq!(find(&tree.path, link), Err(why), "{link}");
        }
        assert_eq!(found("./"), (String::new(), None));
    }

    #[test]
    fn a_windows_path_is_where_wsl_has_it() {
        let ways = [
            (r"C:\work\api\a.rs:4", Some("/mnt/c/work/api/a.rs:4")),
            ("d:/work/a.rs", Some("/mnt/d/work/a.rs")),
            (r"\\wsl$\Debian\home\me\a.rs", Some("/home/me/a.rs")),
            (r"\\server\share\a.rs", None),
            ("C:a.rs", None),
            ("src/a.rs:4", None),
        ];
        for (path, there) in ways {
            assert_eq!(windows_to_wsl_path(path).as_deref(), there, "{path}");
        }
        let tree = Worktree {
            path: std::env::temp_dir(),
            ..Worktree::default()
        };
        assert_eq!(find(&tree.path, r"C:\work\a.rs:4"), Ok(None));
    }

    #[test]
    fn a_folder_lists_what_it_holds_and_a_file_has_nothing_to_list() {
        let dir = meh_testing::TestDir::new();
        fs::create_dir_all(dir.join("src/.git")).unwrap();
        fs::write(dir.join("a.bin"), [0xff, 0xfe]).unwrap();
        let tree = Worktree {
            path: dir.clone(),
            ..Worktree::default()
        };
        let list = |path: &str| query_worktree(&tree, &Look::List { path: path.into() });
        let all = json!([{"name": "a.bin", "folder": false}, {"name": "src", "folder": true}]);
        assert_eq!(list(""), Ok(all));
        assert_eq!(list("src"), Ok(json!([])));
        assert_eq!(list("a.bin"), Ok(Value::Null));
        let search = Look::Search { words: "a".into() };
        assert_eq!(query_folder(&dir, &search), Ok(json!(["a.bin"])));
        assert_eq!(
            query_worktree(&tree, &read("a.bin")),
            Ok(json!({"not_text": true}))
        );
        assert_eq!(
            query_worktree(&tree, &read("gone")),
            Err("gone isn't there".into())
        );
    }

    #[test]
    fn sniff_mime_uses_magic_bytes_before_file_endings() {
        let dir = meh_testing::TestDir::new();
        let glb = dir.join("model.bin");
        fs::write(&glb, b"glTF\x02\x00\x00\x00").unwrap();
        assert_eq!(sniff_mime(&glb).as_deref(), Some(MODEL));
        let jpeg = dir.join("shot.png");
        fs::write(&jpeg, b"\xff\xd8\xff\xe0\x00\x10JFIF").unwrap();
        assert_eq!(sniff_mime(&jpeg).as_deref(), Some("image/jpeg"));
        let svg = dir.join("logo.svg");
        fs::write(&svg, b"<svg/>").unwrap();
        assert_eq!(sniff_mime(&svg).as_deref(), Some("image/svg+xml"));
        let unknown = dir.join("archive.zip");
        fs::write(&unknown, b"PK\x03\x04").unwrap();
        assert_eq!(sniff_mime(&unknown), None);
    }
}
