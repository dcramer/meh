#[cfg(target_os = "linux")]
mod bubblewrap;
mod opens;

#[cfg(target_os = "linux")]
pub use bubblewrap::Bubblewrap;
pub use opens::toolchains;

use super::room::Room;
use crate::{adapter::Reply, processes::Environment};
use std::{ffi::OsString, os::fd::OwnedFd, path::PathBuf};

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

pub struct Raised {
    pub starter: u32,
    pub first: u32,
}

pub trait Wall: Send + Sync {
    fn first_part(&self) -> &'static str;
    fn check(&self) -> Reply<'_, ()>;
    fn raise<'a>(&'a self, behind: &'a Behind, runs: Runs) -> Reply<'a, Raised>;
}
