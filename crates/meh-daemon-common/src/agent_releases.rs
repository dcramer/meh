pub mod google;
pub mod npm_registry;
pub mod release_policy;
#[cfg(any(test, feature = "test"))]
pub mod tests;

use crate::{log_error, native_agents::native_agent};
use google::{GoogleError, GoogleManifests};
use meh_harness::Source;
use meh_link::{
    api::agents::{AgentFile, AskForAgent},
    release::Version,
};
use meh_proto::{
    extension::{Agent, Installed},
    profile::Harness,
    system::System,
};
use npm_registry::{NpmError, NpmRegistry};
use std::collections::{BTreeMap, BTreeSet};

pub const NODE_VERSION: &str = include_str!("../../../.node-version").trim_ascii();

#[derive(Debug, thiserror::Error)]
pub enum ReleaseError {
    #[error("meh has no agents for {0}")]
    System(String),
    #[error(transparent)]
    Npm(#[from] NpmError),
    #[error(transparent)]
    Google(#[from] GoogleError),
    #[error("the newest one there is, {0}, is too old")]
    NothingNewer(Version),
    #[error("the newest one doesn't work with meh yet")]
    Held,
    #[error("the gateway didn't say which one to get")]
    Unreadable,
}

type Result<T> = std::result::Result<T, ReleaseError>;

pub fn current_system() -> Result<&'static str> {
    let unknown = || format!("{} on {}", std::env::consts::OS, std::env::consts::ARCH);
    System::HERE
        .map(System::name)
        .ok_or_else(|| ReleaseError::System(unknown()))
}

pub fn check_system(system: &str) -> Result<()> {
    System::named(system)
        .map(drop)
        .ok_or_else(|| ReleaseError::System(system.to_owned()))
}

pub fn declared_program(of: Harness) -> Option<&'static Installed> {
    Agent::built_in(of)?.program.as_ref()
}

pub fn follows_npm_latest(of: Harness) -> bool {
    declared_program(of).is_some()
}

fn release_source(of: Harness) -> Source {
    let agent = native_agent(of);
    agent.map_or(Source::ItsExtension, |agent| (agent.on_device)().source())
}

pub fn oldest_supported(of: Harness) -> Version {
    let declared = || declared_program(of)?.since.parse().ok();
    match release_source(of) {
        Source::Google { oldest } => oldest,
        Source::ItsExtension => declared().unwrap_or(Version::new(0, 0, 0)),
    }
}

pub fn allowed_version(
    of: Harness,
    newest: Version,
    max: Option<Version>,
    oldest: Version,
) -> Result<Version> {
    let max = max.filter(|max| *max >= oldest).unwrap_or(newest);
    if newest > max && !follows_npm_latest(of) {
        return Err(ReleaseError::Held);
    }
    let version = newest.min(max);
    match version < oldest {
        true => Err(ReleaseError::NothingNewer(version)),
        false => Ok(version),
    }
}

#[derive(Clone, Debug, Default)]
pub struct ReleaseSources {
    pub npm: NpmRegistry,
    pub google: GoogleManifests,
}

impl ReleaseSources {
    pub async fn newest(&self, of: Harness) -> Result<Version> {
        let system = current_system()?;
        if let Source::Google { .. } = release_source(of) {
            return Ok(self.google.newest(system).await?);
        }
        let npm = declared_program(of).and_then(|program| program.npm.as_ref());
        let packages = npm.ok_or(ReleaseError::Unreadable)?.packages();
        let newest = self.npm.newest(&packages).await?;
        newest.ok_or(ReleaseError::Unreadable)
    }

    pub async fn newest_per_system(
        &self,
        of: Harness,
        systems: BTreeSet<System>,
    ) -> BTreeMap<String, Version> {
        let mut found = BTreeMap::new();
        if follows_npm_latest(of) {
            return found;
        }
        for system in systems.into_iter().map(System::name) {
            if let Some(version) = log_error(
                "couldn't look for an agent for another system",
                self.google.newest(system).await,
            ) {
                found.insert(system.to_owned(), version);
            }
        }
        found
    }

    pub async fn file(
        &self,
        asked: &AskForAgent,
        newest: Option<Version>,
        max: Option<Version>,
    ) -> Result<AgentFile> {
        let (of, system) = (asked.harness, asked.system.as_str());
        let oldest = asked.oldest.parse();
        let oldest = oldest.unwrap_or_else(|()| oldest_supported(of));
        if let Source::Google { .. } = release_source(of) {
            let (version, file) = self.google.file(system).await?;
            allowed_version(of, version, max, oldest)?;
            return Ok(file);
        }
        let program = declared_program(of).ok_or(ReleaseError::Unreadable)?;
        let newest = newest.ok_or(ReleaseError::Unreadable)?;
        let version = allowed_version(of, newest, max, oldest)?;
        self.npm_file(program, version, system).await
    }

    pub async fn npm_file(
        &self,
        program: &Installed,
        version: Version,
        system: &str,
    ) -> Result<AgentFile> {
        let npm = program.npm.as_ref().ok_or(ReleaseError::Unreadable)?;
        let package = System::named(system).and_then(|on| npm.package(on));
        let package = package.ok_or_else(|| ReleaseError::System(system.to_owned()))?;
        Ok(self.npm.file(&package, version).await?)
    }
}
