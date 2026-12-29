use crate::{bundled_builds::BundledBuild, prefs::Folder};
use meh_client::link::Link;
use meh_link::{
    api::updates::{GetBuildPart, GetBuildsToJoin},
    build::{Build, PART, sum_of},
    client::ClientError,
    keys::remove,
    release::{Feed, ReleaseError, ReleaseKeys, Version},
};
use std::{
    fs::File,
    io::{self, Read as _, Seek as _, SeekFrom, Write as _},
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::{
    sync::{Mutex, MutexGuard},
    task::{JoinError, JoinSet},
};

static ONE_AT_A_TIME: Mutex<()> = Mutex::const_new(());

#[derive(Debug, thiserror::Error)]
pub enum DaemonBuildError {
    #[error(transparent)]
    Gateway(#[from] ClientError),
    #[error(transparent)]
    Release(#[from] ReleaseError),
    #[error("couldn't save mehd in {at}: {error}")]
    Save { at: String, error: io::Error },
    #[error("couldn't read {at}: {error}")]
    Read { at: String, error: io::Error },
    #[error("couldn't pass mehd on: {0}")]
    Pass(#[from] io::Error),
    #[error("your gateway runs {0}, which has no mehd for this kind of device")]
    NotBuiltFor(String),
    #[error("your gateway runs {0}, which you built, and doesn't have its mehd for this device")]
    OnlyBuiltThere(String),
    #[error("mehd arrived damaged. Try again")]
    Damaged,
}

#[derive(Clone)]
pub struct DaemonBuilds {
    carried: Vec<BundledBuild>,
    gateway: Option<Arc<OfGateway>>,
}

struct OfGateway {
    link: Link,
    runs: Option<String>,
    folder: PathBuf,
}

pub struct Found {
    pub carried: BundledBuild,
    rest: Rest,
}

enum Rest {
    Here(File),
    Coming(JoinSet<Result<File, DaemonBuildError>>),
}

pub enum Next {
    Bytes(Vec<u8>),
    NotYet,
}

impl Found {
    fn here(carried: BundledBuild) -> Result<Self, DaemonBuildError> {
        let file = File::open(&carried.path).map_err(cant_read(&carried.path))?;
        let rest = Rest::Here(file);
        Ok(Self { carried, rest })
    }

    pub async fn arrives(&mut self) -> Result<(), DaemonBuildError> {
        if let Rest::Coming(coming) = &mut self.rest {
            let came = coming.join_next().await;
            self.settles(came)?;
        }
        Ok(())
    }

    fn settles(
        &mut self,
        came: Option<Result<Result<File, DaemonBuildError>, JoinError>>,
    ) -> Result<(), DaemonBuildError> {
        let came = came.and_then(Result::ok).ok_or(DaemonBuildError::Damaged)?;
        self.rest = Rest::Here(came?);
        Ok(())
    }

    pub fn next(&mut self, at: u64) -> Result<Next, DaemonBuildError> {
        if let Rest::Coming(coming) = &mut self.rest
            && let Some(came) = coming.try_join_next()
        {
            self.settles(Some(came))?;
        }
        let path = &self.carried.path;
        let most = PART.min(usize::try_from(self.carried.build.size - at).unwrap_or(PART));
        let read = |mut file: &File| {
            let mut bytes = vec![];
            file.seek(SeekFrom::Start(at))?;
            file.take(most as u64).read_to_end(&mut bytes)?;
            Ok(bytes)
        };
        let (bytes, is_here) = match &self.rest {
            Rest::Here(file) => (read(file), true),
            Rest::Coming(_) => match File::open(path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Next::NotYet),
                opened => (opened.and_then(|file| read(&file)), false),
            },
        };
        let bytes = bytes.map_err(cant_read(path))?;
        match (bytes.is_empty(), is_here) {
            (true, true) => Err(DaemonBuildError::Damaged),
            (true, false) => Ok(Next::NotYet),
            (false, _) => Ok(Next::Bytes(bytes)),
        }
    }
}

fn cant_read(path: &Path) -> impl FnOnce(io::Error) -> DaemonBuildError {
    let at = path.display().to_string();
    move |error| DaemonBuildError::Read { at, error }
}

impl DaemonBuilds {
    pub fn for_a_gateway(carried: Vec<BundledBuild>) -> Self {
        let gateway = None;
        Self { carried, gateway }
    }

    pub fn to_join(
        link: Link,
        runs: Option<String>,
        carried: Vec<BundledBuild>,
        folder: &Folder,
    ) -> Self {
        let gateway = OfGateway {
            link,
            runs,
            folder: folder.0.join("joining"),
        };
        Self {
            carried,
            gateway: Some(Arc::new(gateway)),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.carried.is_empty() && self.gateway.is_none()
    }

    pub async fn get(&self, file: &str) -> Result<Option<BundledBuild>, DaemonBuildError> {
        let Some(mut found) = self.find(file).await? else {
            return Ok(None);
        };
        found.arrives().await?;
        Ok(Some(found.carried))
    }

    async fn own(&self, file: &str) -> Option<BundledBuild> {
        let own = self
            .carried
            .iter()
            .find(|it| it.build.file == file)?
            .clone();
        let measured = meh_telemetry::blocking(move || own.as_it_is_now());
        measured.await.ok()?
    }

    pub async fn find(&self, file: &str) -> Result<Option<Found>, DaemonBuildError> {
        let own = self.own(file).await;
        let Some(gateway) = &self.gateway else {
            return own.map(Found::here).transpose();
        };
        let builds = match gateway.link.ask(GetBuildsToJoin {}).await {
            Err(ClientError::OlderGateway { .. }) => return own.map(Found::here).transpose(),
            said => said?,
        };
        let Some(builds) = builds else {
            let runs = gateway.runs.as_deref();
            let own = own.filter(|own| Some(own.build.version.as_str()) == runs);
            let carried = match own {
                Some(own) => own,
                None => {
                    let _alone = ONE_AT_A_TIME.lock().await;
                    gateway.fetches_what_it_runs(file).await?
                }
            };
            return Found::here(carried).map(Some);
        };
        let runs = builds
            .first()
            .map(|it| meh_link::release::name(&it.version));
        let build = builds.iter().find(|it| it.file == file).cloned();
        let build = build.ok_or_else(|| DaemonBuildError::NotBuiltFor(runs.unwrap_or_default()))?;
        if let Some(own) = own.filter(|own| own.build.sum == build.sum) {
            return Found::here(own).map(Some);
        }
        let path = gateway.folder.join(&build.sum).join(&build.file);
        let wanted = BundledBuild { path, build };
        if wanted.is_whole().await {
            return Found::here(wanted).map(Some);
        }
        let alone = ONE_AT_A_TIME.lock().await;
        gateway.forgets_all_but(&builds);
        gateway.clone().gets(wanted, alone).await.map(Some)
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

    async fn fetches_what_it_runs(&self, file: &str) -> Result<BundledBuild, DaemonBuildError> {
        let runs = self.runs.clone().unwrap_or_default();
        let version = runs.parse::<Version>().ok().filter(|it| it.is_release());
        let (Some(version), Some(keys)) = (version, ReleaseKeys::BUILT_IN) else {
            let runs = meh_link::release::name(&runs);
            return Err(DaemonBuildError::OnlyBuiltThere(runs));
        };
        let folder = self.folder.join(&runs);
        let path = folder.join(file);
        let failed = |error| DaemonBuildError::Save {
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
        Ok(BundledBuild { path, build })
    }

    async fn gets(
        self: Arc<Self>,
        carried: BundledBuild,
        alone: MutexGuard<'static, ()>,
    ) -> Result<Found, DaemonBuildError> {
        if carried.is_whole().await {
            return Found::here(carried);
        }
        let failed = |error| DaemonBuildError::Save {
            at: self.folder.display().to_string(),
            error,
        };
        std::fs::create_dir_all(self.folder.join(&carried.build.sum)).map_err(failed)?;
        remove(&carried.path).map_err(failed)?;
        let (gateway, wanted) = (self.clone(), carried.clone());
        let mut coming = JoinSet::new();
        coming.spawn(async move {
            let _alone = alone;
            gateway.fetches(&wanted).await
        });
        let rest = Rest::Coming(coming);
        Ok(Found { carried, rest })
    }

    async fn fetches(&self, wanted: &BundledBuild) -> Result<File, DaemonBuildError> {
        let BundledBuild { path, build } = wanted;
        if !self.sends(build, path).await? {
            downloads(build, path).await?;
        }
        if !wanted.is_whole().await {
            return Err(DaemonBuildError::Damaged);
        }
        runs_as_a_program(path).map_err(|error| DaemonBuildError::Save {
            at: path.display().to_string(),
            error,
        })?;
        File::open(path).map_err(cant_read(path))
    }

    async fn sends(&self, build: &Build, to: &Path) -> Result<bool, DaemonBuildError> {
        let failed = |error| DaemonBuildError::Save {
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
                return Err(DaemonBuildError::Damaged);
            }
            file.write_all(&part.0).map_err(failed)?;
            at += part.0.len() as u64;
        }
        Ok(true)
    }
}

async fn downloads(build: &Build, to: &Path) -> Result<(), DaemonBuildError> {
    let runs = || meh_link::release::name(&build.version);
    let version = build.version.parse::<Version>();
    let keys = ReleaseKeys::BUILT_IN.filter(|_| build.proof.is_some());
    let (Ok(version), Some(keys)) = (version, keys) else {
        return Err(DaemonBuildError::OnlyBuiltThere(runs()));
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
