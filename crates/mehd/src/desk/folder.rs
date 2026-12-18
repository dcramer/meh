use super::Desk;
use crate::{
    words::say,
    worktree::{self, Worktree},
};
use meh_proto::{
    folder::{Entry, File, Found, Look, Seen, Watched},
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

const LARGEST: u64 = 512 * 1024;
const EVERY: Duration = Duration::from_secs(1);
const REST_FOR_WORK: u32 = 20;
const ANSWERS_WITHIN: Duration = Duration::from_secs(25);

impl Desk {
    pub async fn look_in_folder(&self, thread: ThreadId, look: Look) -> Result<Seen, String> {
        let local = self.worker().local(thread).map_err(say)?;
        let found = if let Look::Screen { by } = &look {
            let says = self.screens().says(thread, by);
            Found::Answer(json!(says.map(|says| json!({"says": says}))))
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

fn answer(tree: &Worktree, look: &Look) -> Result<Value, String> {
    Ok(match look {
        Look::Changes => json!(worktree::changes(tree).map_err(say)?),
        Look::Diff { path } => {
            within(tree, path)?;
            json!(worktree::diff(tree, path).map_err(say)?)
        }
        Look::List { path } => json!(entries(&there(tree, path)?)?),
        Look::Read { path } => json!(file(&there(tree, path)?)?),
        Look::Branch => json!(worktree::checked_out(tree).map_err(say)?),
        Look::Screen { .. } => Value::Null,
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
        let dir = std::env::temp_dir().join(format!("meh-folder-{}", rand::random::<u64>()));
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
            "link",
            "links/secret",
            "links/none",
            "ok.txt/../../secret",
            ".git/config",
        ];
        for path in paths {
            let path = path.to_owned();
            let looks = [
                Look::Diff { path: path.clone() },
                Look::List { path: path.clone() },
                Look::Read { path: path.clone() },
            ];
            for look in looks {
                let why = answer(&tree, &look).unwrap_err();
                assert!(why.starts_with("that's outside"), "{path}: {why}");
            }
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_folder_lists_what_it_holds_and_a_file_has_nothing_to_list() {
        let dir = std::env::temp_dir().join(format!("meh-folder-{}", rand::random::<u64>()));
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
        fs::remove_dir_all(dir).unwrap();
    }
}
