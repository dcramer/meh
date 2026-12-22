use crate::{carried::Carried, prefs::Folder};
use meh_client::link::Link;
use meh_link::{
    api::updates::{GetBuildPart, GetBuildsToJoin},
    build::{Build, sum_of},
    client::ClientError,
    release::{Feed, Keys, ReleaseError, Version},
};
use std::{
    fs::File,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::Mutex;

#[derive(Debug, thiserror::Error)]
pub enum BringError {
    #[error(transparent)]
    Gateway(#[from] ClientError),
    #[error(transparent)]
    Release(#[from] ReleaseError),
    #[error("couldn't save mehd in {at}: {error}")]
    Save { at: String, error: io::Error },
    #[error("your gateway runs {0}, which has no mehd for this kind of device")]
    NotBuiltFor(String),
    #[error("your gateway runs {0}, which you built, and doesn't have its mehd for this device")]
    OnlyBuiltThere(String),
    #[error("mehd arrived damaged. Try again")]
    Damaged,
}

#[derive(Clone)]
pub struct Brings {
    carried: Vec<Carried>,
    gateway: Option<Arc<OfGateway>>,
}

struct OfGateway {
    link: Link,
    runs: Option<String>,
    folder: PathBuf,
    one_at_a_time: Mutex<()>,
}

impl Brings {
    pub fn for_a_gateway(carried: Vec<Carried>) -> Self {
        let gateway = None;
        Self { carried, gateway }
    }

    pub fn to_join(
        link: Link,
        runs: Option<String>,
        carried: Vec<Carried>,
        folder: &Folder,
    ) -> Self {
        let gateway = OfGateway {
            link,
            runs,
            folder: folder.0.join("joining"),
            one_at_a_time: Mutex::default(),
        };
        Self {
            carried,
            gateway: Some(Arc::new(gateway)),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.carried.is_empty() && self.gateway.is_none()
    }

    pub async fn get(&self, file: &str) -> Result<Option<Carried>, BringError> {
        let own = self.carried.iter().find(|it| it.build.file == file);
        let Some(gateway) = &self.gateway else {
            return Ok(own.cloned());
        };
        let _alone = gateway.one_at_a_time.lock().await;
        let builds = match gateway.link.ask(GetBuildsToJoin {}).await {
            Err(ClientError::OlderGateway { .. }) => return Ok(own.cloned()),
            said => said?,
        };
        let Some(builds) = builds else {
            let runs = gateway.runs.as_deref();
            return match own.filter(|own| Some(own.build.version.as_str()) == runs) {
                Some(own) => Ok(Some(own.clone())),
                None => gateway.fetches_what_it_runs(file).await.map(Some),
            };
        };
        let runs = builds
            .first()
            .map(|it| meh_link::release::name(&it.version));
        gateway.forgets_all_but(&builds);
        let build = builds.into_iter().find(|it| it.file == file);
        let build = build.ok_or_else(|| BringError::NotBuiltFor(runs.unwrap_or_default()))?;
        match own.filter(|own| own.build.sum == build.sum) {
            Some(own) => Ok(Some(own.clone())),
            None => gateway.gets(build).await.map(Some),
        }
    }
}

impl OfGateway {
    fn forgets_all_but(&self, builds: &[Build]) {
        for kept in std::fs::read_dir(&self.folder).into_iter().flatten() {
            let Ok(kept) = kept else { continue };
            let name = kept.file_name();
            if !builds.iter().any(|build| name == build.sum.as_str()) {
                let _ = std::fs::remove_dir_all(kept.path());
            }
        }
    }

    async fn fetches_what_it_runs(&self, file: &str) -> Result<Carried, BringError> {
        let runs = self.runs.clone().unwrap_or_default();
        let version = runs.parse::<Version>().ok().filter(|it| it.is_release());
        let (Some(version), Some(keys)) = (version, Keys::BUILT_IN) else {
            let runs = meh_link::release::name(&runs);
            return Err(BringError::OnlyBuiltThere(runs));
        };
        let folder = self.folder.join(&runs);
        let path = folder.join(file);
        let failed = |error| BringError::Save {
            at: folder.display().to_string(),
            error,
        };
        std::fs::create_dir_all(&folder).map_err(failed)?;
        Feed::default()
            .get(version, file, keys.release_only(), &path)
            .await?;
        runs_as_a_program(&path).map_err(failed)?;
        let build = Build {
            file: file.to_owned(),
            version: runs,
            sum: sum_of(&path).map_err(failed)?,
            size: path.metadata().map_err(failed)?.len(),
            ..Build::default()
        };
        Ok(Carried { path, build })
    }

    async fn gets(&self, build: Build) -> Result<Carried, BringError> {
        let path = self.folder.join(&build.sum).join(&build.file);
        let is_there = |path: &Path| sum_of(path).is_ok_and(|sum| sum == build.sum);
        if !is_there(&path) {
            let failed = |error| BringError::Save {
                at: self.folder.display().to_string(),
                error,
            };
            std::fs::create_dir_all(self.folder.join(&build.sum)).map_err(failed)?;
            if !self.sends(&build, &path).await? {
                downloads(&build, &path).await?;
            }
            if !is_there(&path) {
                return Err(BringError::Damaged);
            }
            runs_as_a_program(&path).map_err(failed)?;
        }
        Ok(Carried { path, build })
    }

    async fn sends(&self, build: &Build, to: &Path) -> Result<bool, BringError> {
        let failed = |error| BringError::Save {
            at: to.display().to_string(),
            error,
        };
        let (sum, mut at) = (&build.sum, 0);
        let mut file = File::create(to).map_err(failed)?;
        while at < build.size {
            let sum = sum.clone();
            let Some(part) = self.link.ask(GetBuildPart { sum, at }).await? else {
                return Ok(false);
            };
            if part.0.is_empty() {
                return Err(BringError::Damaged);
            }
            file.write_all(&part.0).map_err(failed)?;
            at += part.0.len() as u64;
        }
        Ok(true)
    }
}

async fn downloads(build: &Build, to: &Path) -> Result<(), BringError> {
    let runs = || meh_link::release::name(&build.version);
    let version = build.version.parse::<Version>();
    let keys = Keys::BUILT_IN.filter(|_| build.proof.is_some());
    let (Ok(version), Some(keys)) = (version, keys) else {
        return Err(BringError::OnlyBuiltThere(runs()));
    };
    Ok(Feed::default().get(version, &build.file, keys, to).await?)
}

#[cfg(unix)]
fn runs_as_a_program(program: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(program, PermissionsExt::from_mode(0o755))
}

#[cfg(not(unix))]
fn runs_as_a_program(_: &Path) -> io::Result<()> {
    Ok(())
}
