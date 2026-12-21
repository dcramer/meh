use super::{
    LONGEST_LOOK, Skill, State, Version,
    archive::Opened,
    changed_versions,
    looking::{Head, fetch},
    packs_for, settle,
};
use crate::{
    gateway::{
        Gateway, GatewayError, Keep, Result, View, While,
        base::work::{Did, Failed, Next},
        shared::{access::Caller, trouble::Trouble},
    },
    now_ms,
    packs::{Pack, sum_of},
};
use meh_link::api::work::{Key, Kind};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

const COMING: &str = "coming-";
const NOBODY_FINISHES: Duration = Duration::from_secs(60 * 60);
const GONE: &str = "this device doesn't use those skills any more";

pub(super) fn unsaved(error: io::Error) -> Trouble {
    Trouble::Refused(format!("the gateway couldn't save its skills: {error}"))
}

pub(super) struct Coming(PathBuf);

impl Coming {
    pub(super) fn to(folder: &Path) -> io::Result<Self> {
        fs::create_dir_all(folder)?;
        let name = format!("{COMING}{:x}", rand::random::<u64>());
        Ok(Self(folder.join(name)))
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }

    pub(super) fn stays_as(self, sum: &str) -> io::Result<()> {
        fs::rename(&self.0, self.0.with_file_name(sum))
    }
}

impl Drop for Coming {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub(super) fn may_be_left(view: &mut View) {
    view.mine_mut::<State>().tidied = None;
}

pub(super) struct Packed {
    pub(super) sum: String,
    pub(super) skills: BTreeMap<String, Skill>,
    pub(super) coming: Coming,
}

pub(super) fn write(folder: &Path, opened: Opened) -> io::Result<Packed> {
    let Opened { pack, mut abouts } = opened;
    let mut skills = BTreeMap::new();
    for (name, files) in &pack.skills {
        let about = abouts.remove(name).unwrap_or_default();
        let sum = sum_of(&serde_json::to_vec(files)?);
        skills.insert(name.clone(), Skill { about, sum });
    }
    let (sum, written) = pack.written()?;
    let coming = Coming::to(folder)?;
    fs::write(coming.path(), written)?;
    Ok(Packed {
        sum,
        skills,
        coming,
    })
}

async fn read(folder: &Path, sum: &str) -> Option<Vec<u8>> {
    let (path, sum) = (folder.join(sum), sum.to_owned());
    let whole = meh_telemetry::blocking(move || {
        let pack = fs::read(path).ok()?;
        Pack::read(&pack, &sum).is_ok().then_some(pack)
    });
    whole.await.ok().flatten()
}

fn gone() -> GatewayError {
    GatewayError::Worker(GONE.into())
}

fn its(view: &View, caller: &Caller, sum: &str) -> Option<(String, Version, PathBuf)> {
    let its_packs = packs_for(view, caller.device());
    let state = view.mine::<State>();
    let mut its = its_packs.iter().filter(|(_, its)| *its == sum);
    let (repository, _) = its.next()?;
    let version = state.known.in_use.get(repository)?.clone();
    Some((repository.clone(), version, state.folder.clone()))
}

pub async fn pack_for(gateway: Gateway, caller: Caller, sum: String) -> Result<Vec<u8>> {
    let found = gateway.with(|core| its(&core.view(), &caller, &sum));
    bring(&gateway, found.ok_or_else(gone)?).await
}

pub(super) async fn bring(
    gateway: &Gateway,
    (repository, version, folder): (String, Version, PathBuf),
) -> Result<Vec<u8>> {
    let sum = version.sum.clone();
    if let Some(pack) = read(&folder, &sum).await {
        return Ok(pack);
    }
    let key = Key::new(Kind::SkillPacks, sum.clone());
    let again = fetch_again(gateway.clone(), repository, version);
    let fetching = gateway.with(|core| {
        let mut view = core.view();
        view.work(|work| work.once(key, LONGEST_LOOK, again, now_ms()))
    });
    fetching.ends().await?;
    read(&folder, &sum).await.ok_or_else(gone)
}

async fn fetch_again(
    gateway: Gateway,
    repository: String,
    version: Version,
) -> std::result::Result<(), Failed> {
    let (github, folder) = gateway.with(|core| {
        let view = core.view();
        (view.github().clone(), view.mine::<State>().folder.clone())
    });
    if read(&folder, &version.sum).await.is_some() {
        return Ok(());
    }
    let head = Head {
        name: version.name.clone(),
        commit: version.commit.clone(),
        is_yours: version.is_yours,
    };
    let (again, coming) = fetch(&github, &folder, &repository, &head).await?;
    gateway.with(|core| {
        may_be_left(&mut core.view());
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            coming.stays_as(&again.sum).map_err(unsaved)?;
            settle(step, |known| {
                let newest = known.newest.get_mut(&repository);
                let newest = newest.and_then(|newest| newest.is.as_mut());
                let in_use = known.in_use.get_mut(&repository);
                for its in newest.into_iter().chain(in_use) {
                    if its.commit == again.commit && its.sum == version.sum {
                        its.sum.clone_from(&again.sum);
                        its.skills.clone_from(&again.skills);
                    }
                }
            })
        })
        .map(|()| changed_versions(&mut core.view()))
    })?;
    Ok(())
}

pub(super) async fn tidy(gateway: Gateway, _: String) -> Did {
    let folder = gateway.with(|core| core.view().mine::<State>().folder.clone());
    let listing = meh_telemetry::blocking(move || list(&folder));
    let Listed {
        files,
        old,
        is_more,
    } = listing.await.unwrap_or_default();
    gateway.with(|core| {
        let mut view = core.view();
        let state = view.mine_mut::<State>();
        let wanted = state.known.packs();
        let unwanted = files.iter().filter(|file| !wanted.contains(*file));
        for file in unwanted.chain(&old) {
            let _ = fs::remove_file(state.folder.join(file));
        }
        state.tidied = Some(wanted);
    });
    Ok(match is_more {
        true => Next::At(now_ms() + NOBODY_FINISHES.as_millis() as u64),
        false => Next::Usual,
    })
}

#[derive(Default)]
struct Listed {
    files: Vec<String>,
    old: Vec<String>,
    is_more: bool,
}

fn list(folder: &Path) -> Listed {
    let mut listed = Listed::default();
    for file in fs::read_dir(folder).into_iter().flatten().flatten() {
        let Ok(name) = file.file_name().into_string() else {
            continue;
        };
        if !name.starts_with(COMING) {
            listed.files.push(name);
            continue;
        }
        let since = file.metadata().and_then(|about| about.modified()).ok();
        let age = since.and_then(|since| since.elapsed().ok());
        match age.is_some_and(|age| age >= NOBODY_FINISHES) {
            true => listed.old.push(name),
            false => listed.is_more = true,
        }
    }
    listed
}
