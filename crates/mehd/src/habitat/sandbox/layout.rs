use crate::{
    habitat::{
        Question, WorktreeStatus,
        worktree::{STAGED_DELETE_PREFIX, delete},
    },
    log_error,
};
use meh_daemon_common::{private::remove, temp_dir::remove_stale};
use meh_proto::id::ThreadId;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};

const STALE_EXPORT_AGE: Duration = Duration::from_secs(60 * 60);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct SandboxLayout(PathBuf);

#[derive(Serialize, Deserialize)]
pub struct CachedStatus {
    pub answers: Vec<(Question, Value)>,
    pub look: WorktreeStatus,
}

pub fn list_sandbox_threads(sandboxes_dir: &Path) -> BTreeSet<ThreadId> {
    let entries = fs::read_dir(sandboxes_dir).into_iter().flatten().flatten();
    entries
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .collect()
}

impl SandboxLayout {
    pub fn for_thread(sandboxes_dir: &Path, thread: ThreadId) -> Self {
        Self(sandboxes_dir.join(thread.to_string()))
    }

    pub fn root(&self) -> PathBuf {
        self.0.clone()
    }

    pub fn exists(&self) -> bool {
        self.0.symlink_metadata().is_ok()
    }

    pub fn inside_dir(&self) -> PathBuf {
        self.0.join("in")
    }

    fn outside_dir(&self) -> PathBuf {
        self.0.join("out")
    }

    pub fn exports_dir(&self) -> PathBuf {
        self.0.join("taken")
    }

    pub fn git_dir(&self) -> PathBuf {
        self.inside_dir().join("git")
    }

    pub fn home_dir(&self) -> PathBuf {
        self.inside_dir().join("home")
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.inside_dir().join("cache")
    }

    pub fn tmp_dir(&self) -> PathBuf {
        self.inside_dir().join("tmp")
    }

    pub fn sockets_dir(&self) -> PathBuf {
        self.outside_dir().join("run")
    }

    pub fn stderr_log(&self) -> PathBuf {
        self.outside_dir().join("complaints")
    }

    pub fn isolation_dir(&self) -> PathBuf {
        self.outside_dir().join("wall")
    }

    pub fn macos_dir(&self) -> PathBuf {
        self.shared_dir().join("on-a-mac")
    }

    pub fn proxy_dir(&self) -> PathBuf {
        self.outside_dir().join("doors")
    }

    pub fn keys_file(&self) -> PathBuf {
        self.outside_dir().join("keys.json")
    }

    pub fn skills_dir(&self) -> PathBuf {
        self.shared_dir().join("skills")
    }

    pub fn models_file(&self) -> PathBuf {
        self.shared_dir().join("models.json")
    }

    pub fn agent_dir(&self) -> PathBuf {
        self.home_dir().join("agent")
    }

    pub fn shared_dir(&self) -> PathBuf {
        self.outside_dir().join("given")
    }

    pub fn shared_files_dir(&self) -> PathBuf {
        self.shared_dir().join("files")
    }

    pub fn extension_data_dir(&self, extension: &str) -> PathBuf {
        self.home_dir().join(".meh/extensions").join(extension)
    }

    pub fn extension_cache_dir(&self, extension: &str) -> PathBuf {
        self.cache_dir().join("of-extensions").join(extension)
    }

    pub fn no_extra_work_marker(&self) -> PathBuf {
        self.outside_dir().join("has-nothing-else")
    }

    fn cached_status_file(&self) -> PathBuf {
        self.outside_dir().join("last-said.json")
    }

    pub fn write_cached_status(&self, status: &CachedStatus) -> io::Result<()> {
        fs::write(self.cached_status_file(), serde_json::to_vec(status)?)
    }

    pub fn read_cached_status(&self) -> Option<CachedStatus> {
        serde_json::from_slice(&fs::read(self.cached_status_file()).ok()?).ok()
    }

    pub fn clear_cached_status(&self) -> io::Result<()> {
        remove(&self.cached_status_file())
    }

    pub fn cleanup_ephemeral(&self) {
        for folder in [self.cache_dir(), self.tmp_dir(), self.shared_dir()] {
            if let Err(error) = delete(&folder) {
                tracing::warn!("exception.message" = %error, "couldn't delete all of a sandbox that rests");
            }
        }
        self.cleanup_stale_exports();
    }

    pub fn cleanup_stale_exports(&self) {
        log_error(
            "couldn't delete what was copied out of a sandbox",
            remove_stale(&self.exports_dir(), STALE_EXPORT_AGE),
        );
    }

    pub fn remove(&self) -> io::Result<()> {
        let staged = self.staged_delete_path();
        delete(&staged)?;
        match fs::rename(&self.0, &staged) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
            Ok(()) => delete(&staged),
        }
    }

    pub(super) fn staged_delete_path(&self) -> PathBuf {
        let name = self.0.file_name().unwrap_or_default().to_string_lossy();
        self.0
            .with_file_name(format!("{STAGED_DELETE_PREFIX}{name}"))
    }

    pub fn create_dirs(&self) -> io::Result<()> {
        let dirs = [
            self.0.clone(),
            self.inside_dir(),
            self.outside_dir(),
            self.home_dir(),
            self.agent_dir(),
            self.cache_dir(),
            self.tmp_dir(),
            self.sockets_dir(),
            self.proxy_dir(),
            self.shared_dir(),
        ];
        for folder in dirs {
            fs::create_dir_all(&folder)?;
        }
        fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700))
    }
}
