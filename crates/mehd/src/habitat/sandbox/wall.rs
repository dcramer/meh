#[cfg(target_os = "linux")]
mod bubblewrap;
mod opens;
#[cfg(target_os = "macos")]
pub mod seatbelt;

#[cfg(target_os = "linux")]
pub use bubblewrap::Bubblewrap;
pub use opens::{rusts_own, toolchains};
#[cfg(target_os = "macos")]
pub use seatbelt::Seatbelt;

use super::{egress_proxy::ProxyListener, layout::SandboxLayout};
use crate::{adapter::Reply, processes::Environment};
use meh_link::habitat::WhyNot;
use std::{ffi::OsString, io, os::fd::OwnedFd, path::PathBuf, sync::Arc};

pub struct Behind {
    pub room: SandboxLayout,
    pub work: PathBuf,
    pub reads: Vec<PathBuf>,
    pub writes: Vec<PathBuf>,
    pub port: Option<u16>,
    pub environment: Environment,
}

pub struct Runs {
    pub command: Vec<OsString>,
    pub listens_on: OwnedFd,
}

pub struct WayOut {
    pub listens: ProxyListener,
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
    #[cfg(target_os = "macos")]
    return Arc::new(Seatbelt { home: person });
}

pub fn away_from_the_keychain(command: Vec<String>) -> Vec<String> {
    #[cfg(target_os = "macos")]
    return seatbelt::away_from_the_keychain(command);
    #[cfg(not(target_os = "macos"))]
    command
}

pub trait Wall: Send + Sync {
    fn first_part(&self) -> &'static str;
    fn check(&self) -> Reply<'_, (), WhyNot>;
    fn opens(&self, layout: &SandboxLayout) -> io::Result<WayOut>;
    fn path(&self, layout: &SandboxLayout, reads: &[PathBuf], given: String) -> String;
    fn temporary(&self, layout: &SandboxLayout) -> PathBuf;
    fn raise<'a>(&'a self, behind: &'a Behind, runs: Runs) -> Reply<'a, Raised>;
    fn ends<'a>(&'a self, layout: &'a SandboxLayout) -> Reply<'a, ()>;
    fn serves(&self, layout: &SandboxLayout, port: u16) -> io::Result<bool>;

    fn runner_behind(&self, first: u32) -> u32 {
        first
    }
}
