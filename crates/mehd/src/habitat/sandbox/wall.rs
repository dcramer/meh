#[cfg(target_os = "linux")]
mod bubblewrap;
mod opens;

#[cfg(target_os = "linux")]
pub use bubblewrap::Bubblewrap;
pub use opens::toolchains;

use super::{door::Listens, room::Room};
use crate::{adapter::Reply, processes::Environment};
use std::{ffi::OsString, io, os::fd::OwnedFd, path::PathBuf, sync::Arc};

pub struct Behind {
    pub room: Room,
    pub work: PathBuf,
    pub reads: Vec<PathBuf>,
    pub writes: Vec<PathBuf>,
    pub environment: Environment,
}

pub struct Runs {
    pub command: Vec<OsString>,
    pub listens_on: OwnedFd,
}

pub struct WayOut {
    pub listens: Listens,
    pub port: u16,
    pub relays_to: Option<PathBuf>,
    pub dialled_at: Option<PathBuf>,
}

pub struct Raised {
    pub starter: u32,
    pub first: u32,
}

pub fn of_this_system(person: PathBuf) -> Arc<dyn Wall> {
    #[cfg(target_os = "linux")]
    return Arc::new(Bubblewrap { home: person });
    #[cfg(not(target_os = "linux"))]
    {
        drop(person);
        Arc::new(NoWall)
    }
}

#[cfg(not(target_os = "linux"))]
const NONE_YET: &str = "meh can't make sandboxes on this system yet";

#[cfg(not(target_os = "linux"))]
struct NoWall;

#[cfg(not(target_os = "linux"))]
impl Wall for NoWall {
    fn first_part(&self) -> &'static str {
        "--on-stdin"
    }

    fn check(&self) -> Reply<'_, ()> {
        Box::pin(async { Err(NONE_YET.to_owned()) })
    }

    fn opens(&self, _: &Room) -> io::Result<WayOut> {
        Err(io::Error::other(NONE_YET))
    }

    fn raise<'a>(&'a self, _: &'a Behind, _: Runs) -> Reply<'a, Raised> {
        Box::pin(async { Err(NONE_YET.to_owned()) })
    }
}

pub trait Wall: Send + Sync {
    fn first_part(&self) -> &'static str;
    fn check(&self) -> Reply<'_, ()>;
    fn opens(&self, room: &Room) -> io::Result<WayOut>;
    fn raise<'a>(&'a self, behind: &'a Behind, runs: Runs) -> Reply<'a, Raised>;
}
