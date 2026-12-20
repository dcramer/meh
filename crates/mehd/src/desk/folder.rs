use super::Desk;
use crate::{
    words::say,
    worktree::{self, Worktree},
};
use meh_proto::{
    folder::{Entry, File, Found, Look, Place, Seen, Watched},
    id::ThreadId,
};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use std::{
    fmt::Write as _,
    fs,
    path::{Component, Path, PathBuf},
    time::Duration,
};
use tokio::time::Instant;
use url::Url;

const LARGEST: u64 = 512 * 1024;
const EVERY: Duration = Duration::from_secs(1);
const REST_FOR_WORK: u32 = 20;
const ANSWERS_WITHIN: Duration = Duration::from_secs(25);

impl Desk {
    pub async fn look_in_folder(&self, thread: ThreadId, look: Look) -> Result<Seen, String> {
        let local = self.worker().local(thread).map_err(say)?;
        let found = if let Some(path) = self.linked(thread, &look)? {
            let is_listed = matches!(look, Look::List { .. });
            let found = meh_telemetry::blocking(move || linked_file(&path, is_listed));
            let found = found.await.map_err(say)?;
            found.map_or_else(Found::Failed, Found::Answer)
        } else if local.removed {
            Found::Gone
        } else {
            let found = meh_telemetry::blocking(move || answer(&local.worktree, &look));
            found
                .await
                .map_err(say)?
                .map_or_else(Found::Failed, Found::Answer)
        };
        Ok(Seen {
            stamp: stamp(&found),
            found,
        })
    }

    fn linked(&self, thread: ThreadId, look: &Look) -> Result<Option<PathBuf>, String> {
        let (Look::List { path } | Look::Read { path }) = look else {
            return Ok(None);
        };
        let Ok(uri) = Url::from_file_path(path) else {
            return Ok(None);
        };
        let has_it = self.worker().has_link(thread, uri.as_str()).map_err(say)?;
        Ok(has_it.then(|| path.into()))
    }

    pub async fn watch_folder(
        &self,
        thread: ThreadId,
        watched: Vec<Watched>,
    ) -> Result<bool, String> {
        let start = Instant::now();
        let mut all: Vec<_> = watched.into_iter().map(|it| (start, it)).collect();
        let among = u32::try_from(all.len()).unwrap_or(u32::MAX);
        while let Some((due, it)) = all.iter_mut().min_by_key(|(due, _)| *due) {
            if due.duration_since(start) > ANSWERS_WITHIN {
                break;
            }
            tokio::time::sleep_until(*due).await;
            let looked = Instant::now();
            if self.look_in_folder(thread, it.look.clone()).await?.stamp != it.stamp {
                return Ok(true);
            }
            *due = Instant::now() + rest(looked.elapsed(), among);
        }
        Ok(false)
    }
}

fn rest(took: Duration, among: u32) -> Duration {
    EVERY.max(took.saturating_mul(REST_FOR_WORK.saturating_mul(among)))
}

fn stamp(found: &Found) -> String {
    let bytes = Sha256::digest(json!(found).to_string());
    bytes.iter().take(8).fold(String::new(), |mut stamp, byte| {
        let _ = write!(stamp, "{byte:02x}");
        stamp
    })
}

fn linked_file(path: &Path, is_listed: bool) -> Result<Value, String> {
    if !path.is_file() {
        return Err("that file is gone".to_owned());
    }
    match is_listed {
        true => Ok(Value::Null),
        false => Ok(json!(file(path)?)),
    }
}

fn answer(tree: &Worktree, look: &Look) -> Result<Value, String> {
    Ok(match look {
        Look::Changes => json!(worktree::changes(tree).map_err(say)?),
        Look::Diff { path } => {
            within(tree, path)?;
            json!(worktree::diff(tree, path).map_err(say)?)
        }
        Look::List { path } => json!(entries(&there(tree, path)?)?),
        Look::Read { path } => json!(file(&there(tree, path)?)?),
        Look::Find { link } => json!(find(tree, link)?),
        Look::Branch => json!(worktree::checked_out(tree).map_err(say)?),
    })
}

pub fn within(tree: &Worktree, path: &str) -> Result<PathBuf, String> {
    let outside = || "that's outside this thread's folder".to_owned();
    let relative = Path::new(path);
    let is_plain = |part| matches!(part, Component::Normal(name) if name != ".git");
    if !relative.components().all(is_plain) {
        return Err(outside());
    }
    let root = tree.path.canonicalize().map_err(say)?;
    let full = root.join(relative);
    let there = full.ancestors().find_map(|it| it.canonicalize().ok());
    if there.is_some_and(|it| it.starts_with(&root)) {
        Ok(full)
    } else {
        Err(outside())
    }
}

fn find(tree: &Worktree, link: &str) -> Result<Place, String> {
    let written = inside(tree, link);
    if let Ok(path) = &written
        && tree.path.join(path).exists()
    {
        let path = path.clone();
        return Ok(Place { path, line: None });
    }
    let (path, line) = match without_line(link) {
        Some((path, line)) => (inside(tree, path)?, Some(line)),
        None => (written?, None),
    };
    Ok(Place { path, line })
}

fn without_line(link: &str) -> Option<(&str, u32)> {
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

fn inside(tree: &Worktree, path: &str) -> Result<String, String> {
    let path = in_wsl(path).unwrap_or_else(|| path.to_owned());
    let path = Path::new(&path);
    let root = tree.path.canonicalize().map_err(say)?;
    let relative = [&tree.path, &root]
        .iter()
        .find_map(|root| path.strip_prefix(root).ok())
        .unwrap_or(path);
    let parts = relative.components().filter(|it| *it != Component::CurDir);
    let parts = parts.map(|it| it.as_os_str().to_string_lossy());
    let relative = parts.collect::<Vec<_>>().join("/");
    within(tree, &relative)?;
    Ok(relative)
}

fn in_wsl(path: &str) -> Option<String> {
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

fn there(tree: &Worktree, path: &str) -> Result<PathBuf, String> {
    let full = within(tree, path)?;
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
    let all = fs::read_dir(folder).map_err(say)?.flatten();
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

fn file(path: &Path) -> Result<File, String> {
    if path.metadata().map_err(say)?.len() > LARGEST {
        return Ok(File::TooBig(true));
    }
    let text = String::from_utf8(fs::read(path).map_err(say)?);
    Ok(text.map_or(File::NotText(true), File::Text))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(path: &str) -> Look {
        Look::Read { path: path.into() }
    }

    #[test]
    fn watching_much_takes_no_more_of_the_computer_than_watching_one() {
        let took = Duration::from_millis(100);
        for among in [1, 10, 200] {
            let busy = (took * among).as_secs_f64() / rest(took, among).as_secs_f64();
            assert!(busy <= 0.051, "{among}: {busy}");
        }
        assert_eq!(rest(Duration::from_micros(50), 200), EVERY);
    }

    #[test]
    fn nothing_outside_the_folder_can_be_seen() {
        let dir = meh_testing::Folder::new();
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
        assert_eq!(answer(&tree, &read("ok.txt")), Ok(json!({"text": "fine"})));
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
            let looks = looks.into_iter();
            let looks = looks.chain(links.into_iter().map(|link| Look::Find { link }));
            for look in looks {
                let why = answer(&tree, &look).unwrap_err();
                assert!(why.starts_with("that's outside"), "{look:?}: {why}");
            }
        }
    }

    #[test]
    fn a_link_finds_its_file_and_line_however_it_is_written() {
        let dir = meh_testing::Folder::new();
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
            let place = find(&tree, link).unwrap();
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
        assert_eq!(found("gone.rs:4"), ("gone.rs".to_owned(), Some(4)));
        assert_eq!(found("src/a.rs:0"), ("src/a.rs:0".to_owned(), None));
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
            assert_eq!(in_wsl(path).as_deref(), there, "{path}");
        }
        let tree = Worktree {
            path: std::env::temp_dir(),
            ..Worktree::default()
        };
        assert!(find(&tree, r"C:\work\a.rs:4").is_err());
    }

    #[test]
    fn a_folder_lists_what_it_holds_and_a_file_has_nothing_to_list() {
        let dir = meh_testing::Folder::new();
        fs::create_dir_all(dir.join("src/.git")).unwrap();
        fs::write(dir.join("a.bin"), [0xff, 0xfe]).unwrap();
        let tree = Worktree {
            path: dir.clone(),
            ..Worktree::default()
        };
        let list = |path: &str| answer(&tree, &Look::List { path: path.into() });
        let all = json!([{"name": "a.bin", "folder": false}, {"name": "src", "folder": true}]);
        assert_eq!(list(""), Ok(all));
        assert_eq!(list("src"), Ok(json!([])));
        assert_eq!(list("a.bin"), Ok(Value::Null));
        assert_eq!(answer(&tree, &read("a.bin")), Ok(json!({"not_text": true})));
        assert_eq!(answer(&tree, &read("gone")), Err("gone isn't there".into()));
    }
}
