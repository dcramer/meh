use crate::{
    habitat::{Look, Question, worktree::delete},
    log_error,
    private::remove,
    scratch::sweep,
};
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

const LEFT_BY_A_CRASH: Duration = Duration::from_secs(60 * 60);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Room(PathBuf);

#[derive(Serialize, Deserialize)]
pub struct LastSaid {
    pub answers: Vec<(Question, Value)>,
    pub look: Look,
}

pub fn threads_in(rooms: &Path) -> BTreeSet<ThreadId> {
    let all = fs::read_dir(rooms).into_iter().flatten().flatten();
    all.filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .collect()
}

impl Room {
    pub fn of(rooms: &Path, thread: ThreadId) -> Self {
        Self(rooms.join(thread.to_string()))
    }

    pub fn folder(&self) -> PathBuf {
        self.0.clone()
    }

    pub fn is_made(&self) -> bool {
        self.0.symlink_metadata().is_ok()
    }

    pub fn is_gone(&self) -> bool {
        let there = self.0.symlink_metadata();
        there.is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
    }

    pub fn inside(&self) -> PathBuf {
        self.0.join("in")
    }

    fn outside(&self) -> PathBuf {
        self.0.join("out")
    }

    pub fn taken(&self) -> PathBuf {
        self.0.join("taken")
    }

    pub fn git(&self) -> PathBuf {
        self.inside().join("git")
    }

    pub fn home(&self) -> PathBuf {
        self.inside().join("home")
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

    pub fn wall(&self) -> PathBuf {
        self.outside().join("wall")
    }

    pub fn on_a_mac(&self) -> PathBuf {
        self.given().join("on-a-mac")
    }

    pub fn doors(&self) -> PathBuf {
        self.outside().join("doors")
    }

    pub fn keys(&self) -> PathBuf {
        self.outside().join("keys.json")
    }

    pub fn skills(&self) -> PathBuf {
        self.given().join("skills")
    }

    pub fn models(&self) -> PathBuf {
        self.given().join("models.json")
    }

    pub fn agent(&self) -> PathBuf {
        self.home().join("agent")
    }

    pub fn given(&self) -> PathBuf {
        self.outside().join("given")
    }

    pub fn given_files(&self) -> PathBuf {
        self.given().join("files")
    }

    pub fn data_of(&self, extension: &str) -> PathBuf {
        self.home().join(".meh/extensions").join(extension)
    }

    pub fn cache_of(&self, extension: &str) -> PathBuf {
        self.cache().join("of-extensions").join(extension)
    }

    pub fn has_nothing_else(&self) -> PathBuf {
        self.outside().join("has-nothing-else")
    }

    fn last_said(&self) -> PathBuf {
        self.outside().join("last-said.json")
    }

    pub fn keeps_what_it_said(&self, said: &LastSaid) -> io::Result<()> {
        fs::write(self.last_said(), serde_json::to_vec(said)?)
    }

    pub fn has_last_said(&self) -> Option<LastSaid> {
        serde_json::from_slice(&fs::read(self.last_said()).ok()?).ok()
    }

    pub fn wakes(&self) -> io::Result<()> {
        remove(&self.last_said())
    }

    pub fn rests(&self) {
        for folder in [self.cache(), self.temporary(), self.given()] {
            if let Err(error) = delete(&folder) {
                tracing::warn!("exception.message" = %error, "couldn't delete all of a sandbox that rests");
            }
        }
        self.sweeps_what_was_taken();
    }

    pub fn sweeps_what_was_taken(&self) {
        log_error(
            "couldn't delete what was copied out of a sandbox",
            sweep(&self.taken(), LEFT_BY_A_CRASH),
        );
    }

    pub fn remove(&self) -> io::Result<()> {
        delete(&self.0)
    }

    pub fn keeps_only_its_repository(&self) -> io::Result<()> {
        let (inside, git) = (self.inside(), self.git());
        for folder in [&self.0, &inside] {
            let all = match fs::read_dir(folder) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
                all => all?,
            };
            for one in all {
                let one = one?.path();
                if one == inside || one == git {
                    continue;
                }
                match one.is_dir() && !one.is_symlink() {
                    true => delete(&one)?,
                    false => remove(&one)?,
                }
            }
        }
        Ok(())
    }

    pub fn make(&self) -> io::Result<()> {
        let own = [
            self.0.clone(),
            self.inside(),
            self.outside(),
            self.home(),
            self.agent(),
            self.cache(),
            self.temporary(),
            self.sockets(),
            self.doors(),
            self.given(),
        ];
        for folder in own {
            fs::create_dir_all(&folder)?;
        }
        fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700))
    }
}
