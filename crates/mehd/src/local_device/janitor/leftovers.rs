use crate::{
    habitat::{HabitatLocation, delete, sandbox::layout::list_sandbox_threads},
    local_device::LocalDevice,
    worker::WorkerError,
};
use std::{
    collections::HashSet,
    fs::Metadata,
    path::{Path, PathBuf},
    time::Duration,
};

const MAY_BE_STARTING: Duration = Duration::from_secs(60 * 60);
const ITS_MESSAGE_MAY_COME: Duration = Duration::from_secs(5 * 60);

impl LocalDevice {
    pub async fn clean_chats(&self) -> Result<(), WorkerError> {
        let used = self.worker().look_up(|reads| reads.repos_of_chats())?;
        let used: HashSet<_> = used.into_iter().collect();
        let folder = self.home().chat_repositories();
        let clean = move || {
            remove_unused(&folder, |one| {
                (!used.contains(one)).then_some(MAY_BE_STARTING)
            })
        };
        Ok(meh_telemetry::blocking(clean).await??)
    }

    pub async fn forget_old_secrets(&self, now_ms: u64) -> Result<(), WorkerError> {
        let files = self.home().files();
        let forget = move || files.forget_old_secrets(now_ms);
        Ok(meh_telemetry::blocking(forget).await??)
    }

    pub async fn clean_files(&self) -> Result<(), WorkerError> {
        let files = self.home().files();
        let there = files.clone();
        let there = meh_telemetry::blocking(move || there.threads()).await??;
        let (mut used, mut over) = (HashSet::new(), HashSet::new());
        for (thread, summary, local) in self.worker().look_up(|reads| reads.these(&there))? {
            let is_archived_and_removed = summary.archived.is_some() && local.removed;
            match is_archived_and_removed || summary.has_expired() {
                true => over.insert(files.of(thread)),
                false => used.insert(files.of(thread)),
            };
        }
        let clean = move || {
            remove_unused(files.folder(), |one| match over.contains(one) {
                true => Some(ITS_MESSAGE_MAY_COME),
                false => {
                    let is_over = !used.contains(one) && !is_being_written(one);
                    is_over.then_some(MAY_BE_STARTING)
                }
            })
        };
        Ok(meh_telemetry::blocking(clean).await??)
    }
}

fn is_being_written(folder: &Path) -> bool {
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut files = files.filter_map(|one| one.metadata().ok().filter(Metadata::is_file));
    files.any(|file| {
        let written = file.modified().ok().and_then(|at| at.elapsed().ok());
        written.is_none_or(|age| age < MAY_BE_STARTING)
    })
}

impl LocalDevice {
    pub async fn clean_sandboxes(&self) -> Result<(), WorkerError> {
        let current = self.home().sandboxes();
        let legacy = self.home().legacy_sandboxes();
        let scan_dirs = [current.clone(), legacy.clone()];
        let there = meh_telemetry::blocking(move || {
            let mut ids = list_sandbox_threads(&scan_dirs[0]);
            ids.extend(list_sandbox_threads(&scan_dirs[1]));
            ids
        })
        .await?;
        let known = self.worker().look_up(|reads| reads.these(&there))?;
        let used_roots: Vec<PathBuf> = known
            .into_iter()
            .filter_map(|(_, _, local)| match local.lives_in {
                HabitatLocation::Sandbox(instance) => Some(instance.layout.root()),
                _ => None,
            })
            .collect();
        let clean = move || clean_sandbox_dirs(&current, &legacy, &used_roots);
        Ok(meh_telemetry::blocking(clean).await??)
    }
}

fn clean_sandbox_dirs(
    current: &Path,
    legacy: &Path,
    used_roots: &[PathBuf],
) -> std::io::Result<()> {
    let mut used = HashSet::new();
    for root in used_roots {
        used.insert(root.clone());
        if let Ok(canonical) = root.canonicalize() {
            used.insert(canonical);
        }
    }
    let is_used = |path: &Path| {
        used.contains(path)
            || path
                .canonicalize()
                .ok()
                .is_some_and(|canonical| used.contains(&canonical))
    };
    for dir in [current, legacy] {
        remove_unused(dir, |one| (!is_used(one)).then_some(MAY_BE_STARTING))?;
    }
    let _ = std::fs::remove_dir(legacy);
    Ok(())
}

fn remove_unused(
    folder: &Path,
    goes_after: impl Fn(&Path) -> Option<Duration>,
) -> std::io::Result<()> {
    let all = match std::fs::read_dir(folder) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        all => all?,
    };
    for one in all {
        let one = one?;
        let Some(after) = goes_after(&one.path()) else {
            continue;
        };
        let made = one.metadata()?.modified()?;
        let is_new = made.elapsed().is_ok_and(|age| age < after);
        if !is_new {
            delete(&one.path())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    fn backdate(path: &Path) {
        let old = SystemTime::now() - Duration::from_secs(2 * 60 * 60);
        let file = std::fs::File::open(path).unwrap();
        file.set_modified(old).unwrap();
    }

    #[test]
    fn clean_sandbox_dirs_protects_live_sandboxes_in_both_locations_and_removes_empty_legacy_dir() {
        let dir = meh_testing::TestDir::new();
        let current = dir.join("sandboxes");
        let legacy = dir.join("rooms");
        let live_new = current.join("live-new");
        let orphan_new = current.join("orphan-new");
        let live_old = legacy.join("live-old");
        let orphan_old = legacy.join("orphan-old");
        for path in [&live_new, &orphan_new, &live_old, &orphan_old] {
            std::fs::create_dir_all(path).unwrap();
            backdate(path);
        }

        let alias = dir.join("rooms-alias");
        std::os::unix::fs::symlink(&legacy, &alias).unwrap();
        let used = vec![live_new.clone(), alias.join("live-old")];
        clean_sandbox_dirs(&current, &legacy, &used).unwrap();

        assert!(live_new.exists());
        assert!(!orphan_new.exists());
        assert!(live_old.exists());
        assert!(!orphan_old.exists());
        assert!(legacy.exists(), "legacy dir stays while live_old remains");

        clean_sandbox_dirs(&current, &legacy, std::slice::from_ref(&live_new)).unwrap();
        assert!(!live_old.exists());
        assert!(!legacy.exists());
        assert!(live_new.exists());
    }
}
