use meh_proto::id::ThreadId;
use std::{
    fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Room(PathBuf);

impl Room {
    pub fn of(rooms: &Path, thread: ThreadId) -> Self {
        Self(rooms.join(thread.to_string()))
    }

    pub fn inside(&self) -> PathBuf {
        self.0.join("in")
    }

    fn outside(&self) -> PathBuf {
        self.0.join("out")
    }

    pub fn git(&self) -> PathBuf {
        self.inside().join("git")
    }

    pub fn home(&self) -> PathBuf {
        self.inside().join("home")
    }

    pub fn runner(&self) -> PathBuf {
        self.inside().join("meh")
    }

    pub fn cache(&self) -> PathBuf {
        self.inside().join("cache")
    }

    pub fn temporary(&self) -> PathBuf {
        self.inside().join("tmp")
    }

    pub fn sockets(&self) -> PathBuf {
        self.outside().join("run")
    }

    pub fn complaints(&self) -> PathBuf {
        self.outside().join("complaints")
    }

    pub fn doors(&self) -> PathBuf {
        self.outside().join("doors")
    }

    pub fn make(&self) -> io::Result<()> {
        let own = [
            self.0.clone(),
            self.inside(),
            self.outside(),
            self.home(),
            self.runner(),
            self.cache(),
            self.temporary(),
            self.sockets(),
            self.doors(),
        ];
        for folder in own {
            fs::create_dir_all(&folder)?;
        }
        fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700))
    }
}
