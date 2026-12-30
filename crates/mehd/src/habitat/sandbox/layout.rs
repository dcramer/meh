use crate::{
    habitat::{
        HabitatQuery, WorktreeStatus,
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
    ffi::OsStr,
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
    pub answers: Vec<(HabitatQuery, Value)>,
    #[serde(rename = "look")]
    pub status: WorktreeStatus,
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

    fn uses_legacy_layout(&self) -> bool {
        let has_dir = |name: &str| {
            self.0
                .join(name)
                .symlink_metadata()
                .is_ok_and(|meta| meta.is_dir())
        };
        if has_dir("guest") || has_dir("host") {
            return false;
        }
        self.0.parent().and_then(Path::file_name) == Some(OsStr::new("rooms"))
            || has_dir("in")
            || has_dir("out")
    }

    fn inside_for(&self, legacy: bool) -> PathBuf {
        self.0.join(if legacy { "in" } else { "guest" })
    }

    fn outside_for(&self, legacy: bool) -> PathBuf {
        self.0.join(if legacy { "out" } else { "host" })
    }

    fn shared_for(&self, legacy: bool) -> PathBuf {
        self.outside_for(legacy)
            .join(if legacy { "given" } else { "shared" })
    }

    fn macos_for(&self, legacy: bool) -> PathBuf {
        self.shared_for(legacy)
            .join(if legacy { "on-a-mac" } else { "macos" })
    }

    pub fn inside_dir(&self) -> PathBuf {
        self.inside_for(self.uses_legacy_layout())
    }

    fn outside_dir(&self) -> PathBuf {
        self.outside_for(self.uses_legacy_layout())
    }

    pub fn exports_dir(&self) -> PathBuf {
        self.0.join(if self.uses_legacy_layout() {
            "taken"
        } else {
            "exports"
        })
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
        let legacy = self.uses_legacy_layout();
        self.outside_for(legacy)
            .join(if legacy { "complaints" } else { "stderr.log" })
    }

    pub fn isolation_dir(&self) -> PathBuf {
        let legacy = self.uses_legacy_layout();
        self.outside_for(legacy)
            .join(if legacy { "wall" } else { "isolation" })
    }

    pub fn macos_dir(&self) -> PathBuf {
        self.macos_for(self.uses_legacy_layout())
    }

    pub fn macos_cache_dir(&self) -> PathBuf {
        let legacy = self.uses_legacy_layout();
        self.inside_for(legacy)
            .join("cache")
            .join(if legacy { "of-macos" } else { "macos" })
    }

    pub fn macos_state_file(&self) -> PathBuf {
        let legacy = self.uses_legacy_layout();
        self.outside_for(legacy)
            .join(if legacy { "wall" } else { "isolation" })
            .join(if legacy { "kept.json" } else { "state.json" })
    }

    pub fn macos_guard_file(&self, run_dir: &Path) -> PathBuf {
        run_dir.join(if self.uses_legacy_layout() {
            "guarded.json"
        } else {
            "guard.json"
        })
    }

    pub fn xcode_config_file(&self) -> PathBuf {
        let legacy = self.uses_legacy_layout();
        self.macos_for(legacy).join(if legacy {
            "room.xcconfig"
        } else {
            "sandbox.xcconfig"
        })
    }

    pub fn proxy_dir(&self) -> PathBuf {
        let legacy = self.uses_legacy_layout();
        self.outside_for(legacy)
            .join(if legacy { "doors" } else { "proxy" })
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
        self.shared_for(self.uses_legacy_layout())
    }

    pub fn shared_files_dir(&self) -> PathBuf {
        self.shared_dir().join("files")
    }

    pub fn extension_data_dir(&self, extension: &str) -> PathBuf {
        self.home_dir().join(".meh/extensions").join(extension)
    }

    pub fn extension_cache_dir(&self, extension: &str) -> PathBuf {
        let legacy = self.uses_legacy_layout();
        self.inside_for(legacy)
            .join("cache")
            .join(if legacy {
                "of-extensions"
            } else {
                "extensions"
            })
            .join(extension)
    }

    pub fn no_extra_work_marker(&self) -> PathBuf {
        let legacy = self.uses_legacy_layout();
        self.outside_for(legacy)
            .join(if legacy { "has-nothing-else" } else { "clean" })
    }

    fn cached_status_file(&self) -> PathBuf {
        let legacy = self.uses_legacy_layout();
        self.outside_for(legacy).join(if legacy {
            "last-said.json"
        } else {
            "status-cache.json"
        })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_layout_uses_technical_directory_and_file_names() {
        let dir = meh_testing::TestDir::new();
        let thread = ThreadId::made_at(1);
        let layout = SandboxLayout::for_thread(&dir.join("sandboxes"), thread);
        let root = layout.root();
        assert_eq!(layout.inside_dir(), root.join("guest"));
        assert_eq!(layout.git_dir(), root.join("guest/git"));
        assert_eq!(layout.home_dir(), root.join("guest/home"));
        assert_eq!(layout.agent_dir(), root.join("guest/home/agent"));
        assert_eq!(layout.cache_dir(), root.join("guest/cache"));
        assert_eq!(
            layout.extension_cache_dir("acme"),
            root.join("guest/cache/extensions/acme")
        );
        assert_eq!(layout.macos_cache_dir(), root.join("guest/cache/macos"));
        assert_eq!(layout.tmp_dir(), root.join("guest/tmp"));
        assert_eq!(layout.sockets_dir(), root.join("host/run"));
        assert_eq!(layout.stderr_log(), root.join("host/stderr.log"));
        assert_eq!(layout.isolation_dir(), root.join("host/isolation"));
        assert_eq!(
            layout.macos_state_file(),
            root.join("host/isolation/state.json")
        );
        assert_eq!(
            layout.macos_guard_file(&root.join("host/isolation/run1")),
            root.join("host/isolation/run1/guard.json")
        );
        assert_eq!(layout.proxy_dir(), root.join("host/proxy"));
        assert_eq!(layout.keys_file(), root.join("host/keys.json"));
        assert_eq!(layout.shared_dir(), root.join("host/shared"));
        assert_eq!(layout.shared_files_dir(), root.join("host/shared/files"));
        assert_eq!(layout.skills_dir(), root.join("host/shared/skills"));
        assert_eq!(layout.models_file(), root.join("host/shared/models.json"));
        assert_eq!(layout.macos_dir(), root.join("host/shared/macos"));
        assert_eq!(
            layout.xcode_config_file(),
            root.join("host/shared/macos/sandbox.xcconfig")
        );
        assert_eq!(layout.no_extra_work_marker(), root.join("host/clean"));
        assert_eq!(
            layout.cached_status_file(),
            root.join("host/status-cache.json")
        );
        assert_eq!(layout.exports_dir(), root.join("exports"));
    }

    #[test]
    fn legacy_rooms_layout_preserves_existing_paths_and_ignores_stray_files() {
        let dir = meh_testing::TestDir::new();
        let thread = ThreadId::made_at(2);
        let legacy = SandboxLayout::for_thread(&dir.join("rooms"), thread);
        let root = legacy.root();
        assert_eq!(legacy.inside_dir(), root.join("in"));
        assert_eq!(legacy.git_dir(), root.join("in/git"));
        assert_eq!(legacy.agent_dir(), root.join("in/home/agent"));
        assert_eq!(
            legacy.extension_cache_dir("acme"),
            root.join("in/cache/of-extensions/acme")
        );
        assert_eq!(legacy.macos_cache_dir(), root.join("in/cache/of-macos"));
        assert_eq!(legacy.sockets_dir(), root.join("out/run"));
        assert_eq!(legacy.stderr_log(), root.join("out/complaints"));
        assert_eq!(legacy.isolation_dir(), root.join("out/wall"));
        assert_eq!(legacy.macos_state_file(), root.join("out/wall/kept.json"));
        assert_eq!(
            legacy.macos_guard_file(&root.join("out/wall/run1")),
            root.join("out/wall/run1/guarded.json")
        );
        assert_eq!(legacy.proxy_dir(), root.join("out/doors"));
        assert_eq!(legacy.shared_dir(), root.join("out/given"));
        assert_eq!(legacy.macos_dir(), root.join("out/given/on-a-mac"));
        assert_eq!(
            legacy.xcode_config_file(),
            root.join("out/given/on-a-mac/room.xcconfig")
        );
        assert_eq!(
            legacy.no_extra_work_marker(),
            root.join("out/has-nothing-else")
        );
        assert_eq!(legacy.cached_status_file(), root.join("out/last-said.json"));
        assert_eq!(legacy.exports_dir(), root.join("taken"));

        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("guest"), "not-a-dir").unwrap();
        assert_eq!(legacy.inside_dir(), root.join("in"));

        let moved = SandboxLayout::for_thread(&dir.join("other"), thread);
        fs::create_dir_all(moved.root().join("in")).unwrap();
        assert_eq!(moved.inside_dir(), moved.root().join("in"));
        assert_eq!(moved.sockets_dir(), moved.root().join("out/run"));

        let current = SandboxLayout::for_thread(&dir.join("sandboxes"), thread);
        current.create_dirs().unwrap();
        fs::create_dir_all(current.root().join("in")).unwrap();
        assert_eq!(current.inside_dir(), current.root().join("guest"));
    }
}
