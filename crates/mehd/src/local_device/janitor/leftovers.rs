use crate::{
    habitat::{delete, sandbox::layout::list_sandbox_threads},
    local_device::LocalDevice,
    worker::WorkerError,
};
use std::{collections::HashSet, fs::Metadata, path::Path, time::Duration};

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
        let sandboxes = self.home().sandboxes();
        let there = sandboxes.clone();
        let there = meh_telemetry::blocking(move || list_sandbox_threads(&there)).await?;
        let known = self.worker().look_up(|reads| reads.these(&there))?;
        let used: HashSet<_> = known
            .into_iter()
            .map(|(thread, ..)| sandboxes.join(thread.to_string()))
            .collect();
        let clean = move || {
            remove_unused(&sandboxes, |one| {
                (!used.contains(one)).then_some(MAY_BE_STARTING)
            })
        };
        Ok(meh_telemetry::blocking(clean).await??)
    }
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
