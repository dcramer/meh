mod archive;
mod there;

use super::{
    Core, Gateway, GatewayError, Result as Answer,
    github::GitHub,
    kept::{Held, Kept, Result, Source, Trouble},
};
use crate::{
    now_ms,
    packs::{Pack, sum_of},
};
use archive::Opened;
use meh_link::{
    api::{KnownSkill, KnownSkills, News, UpdateSkills, order},
    shared::State,
};
use meh_proto::{
    id::DeviceId,
    skills::{Picked, repository_of},
};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
pub use there::Lists;

pub type Skills = Kept<Repositories>;

const IN_USE: &str = "skills in use";
const NEWEST: &str = "skills";
const LARGEST_ARCHIVE: u64 = 200 * 1024 * 1024;
const DOWNLOAD: Duration = Duration::from_secs(15 * 60);
const LOOK: Duration = Duration::from_secs(60);
const EVERY: Duration = Duration::from_secs(5 * 60);
const SIGNED_OUT_EVERY: Duration = Duration::from_secs(60 * 60);
const LONGEST_WAIT: Duration = Duration::from_secs(60 * 60);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Version {
    pub name: String,
    pub commit: String,
    pub sum: String,
    pub is_yours: bool,
    pub skills: BTreeMap<String, Skill>,
    pub waiting: BTreeSet<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Skill {
    pub about: String,
    pub sum: String,
}

#[derive(Default)]
struct Look {
    next_ms: u64,
    failures: u32,
}

impl Look {
    fn fail(&mut self) {
        let wait = LOOK * 2_u32.saturating_pow(self.failures);
        self.failures += 1;
        self.next_ms = now_ms() + wait.min(LONGEST_WAIT).as_millis() as u64;
    }
}

#[derive(Default)]
pub struct InUse {
    versions: BTreeMap<String, Version>,
    looks: BTreeMap<String, Look>,
}

impl InUse {
    pub fn open(store: &super::Store) -> Answer<Self> {
        let versions = store.kept(IN_USE)?;
        Ok(Self {
            versions,
            ..Self::default()
        })
    }

    fn packs(&self) -> BTreeMap<String, String> {
        let packs = self.versions.iter();
        packs
            .map(|(repository, version)| (repository.clone(), version.sum.clone()))
            .collect()
    }

    pub fn look_again(&mut self) {
        self.looks.clear();
    }
}

fn changed(before: &Version, now: &Version, picked: &Picked) -> BTreeSet<String> {
    let names: BTreeSet<_> = before.skills.keys().chain(now.skills.keys()).collect();
    let sum =
        |version: &Version, name: &String| version.skills.get(name).map(|skill| skill.sum.clone());
    let matters = |name: &String| picked.has(name) || before.waiting.contains(name);
    let differs = |name: &&String| matters(name) && sum(before, name) != sum(now, name);
    names.into_iter().filter(differs).cloned().collect()
}

fn decide(before: Option<&Version>, newest: &Version, picked: &Picked) -> Version {
    let Some(before) = before.filter(|_| !newest.is_yours) else {
        return newest.clone();
    };
    let waiting = changed(before, newest, picked);
    match waiting.is_empty() {
        true => newest.clone(),
        false => Version {
            waiting,
            ..before.clone()
        },
    }
}

fn shown(version: &Version, newest: &str) -> KnownSkills {
    let skills = version.skills.iter().map(|(name, skill)| KnownSkill {
        name: name.clone(),
        about: skill.about.clone(),
    });
    KnownSkills {
        name: version.name.clone(),
        commit: version.commit.clone(),
        skills: skills.collect(),
        changed: version.waiting.iter().cloned().collect(),
        newest: newest.to_owned(),
        trouble: None,
    }
}

#[derive(Clone)]
pub struct Repositories {
    github: GitHub,
    folder: PathBuf,
    read: Arc<Mutex<BTreeMap<String, Version>>>,
}

struct Head {
    name: String,
    commit: String,
    is_yours: bool,
}

impl Head {
    fn mark(&self) -> String {
        let Self {
            name,
            commit,
            is_yours,
        } = self;
        format!("{name} {commit} {is_yours}")
    }
}

fn unsaved(error: std::io::Error) -> Trouble {
    Trouble::Refused(format!("the gateway couldn't save its skills: {error}"))
}

impl Repositories {
    pub fn on(github: GitHub, folder: PathBuf, held: &BTreeMap<String, Held<Version>>) -> Self {
        let read = held.iter();
        let read = read.map(|(repository, held)| (repository.clone(), held.known.is.clone()));
        Self {
            github,
            folder,
            read: Arc::new(Mutex::new(read.collect())),
        }
    }

    async fn version(&self, repository: &str) -> Result<Version> {
        let head = self.head(repository).await?;
        let read = self.read.lock().unwrap().get(repository).cloned();
        let same = read.filter(|its| its.commit == head.commit);
        let version = match same.filter(|its| self.folder.join(&its.sum).exists()) {
            Some(same) => Version {
                name: head.name,
                is_yours: head.is_yours,
                ..same
            },
            None => self.fetch(repository, head).await?,
        };
        let mut read = self.read.lock().unwrap();
        read.insert(repository.to_owned(), version.clone());
        Ok(version)
    }

    async fn head(&self, repository: &str) -> Result<Head> {
        if repository_of(repository).as_deref() != Some(repository) {
            return Err(Trouble::Refused("that isn't a GitHub repository".into()));
        }
        let ask = self
            .github
            .rest(Method::GET, &format!("/repos/{repository}"));
        let ask = ask.header("accept", "application/vnd.github+json");
        let said = self.github.answered(ask).await?.bytes().await;
        let said = said
            .ok()
            .and_then(|said| serde_json::from_slice(&said).ok());
        let said: Value = said.ok_or(Trouble::Unreachable("GitHub"))?;
        let name = said["full_name"].as_str().unwrap_or(repository);
        let branch = said["default_branch"].as_str().unwrap_or("HEAD");
        let branch: String = url::form_urlencoded::byte_serialize(branch.as_bytes()).collect();
        let ask = self.github.rest(
            Method::GET,
            &format!("/repos/{repository}/commits/{branch}"),
        );
        let ask = ask.header("accept", "application/vnd.github.sha");
        let commit = self.github.answered(ask).await?.text().await;
        let commit = commit.map_err(|_| Trouble::Unreachable("GitHub"))?;
        if !is_a_commit(&commit) {
            return Err(Trouble::Refused("GitHub didn't say what's newest".into()));
        }
        Ok(Head {
            name: name.to_owned(),
            commit,
            is_yours: said["permissions"]["push"] == true,
        })
    }

    async fn fetch(&self, repository: &str, head: Head) -> Result<Version> {
        std::fs::create_dir_all(&self.folder).map_err(unsaved)?;
        let coming = Coming(
            self.folder
                .join(format!("coming-{:x}", rand::random::<u64>())),
        );
        self.download(repository, &head.commit, &coming.0).await?;
        let (folder, name) = (self.folder.clone(), repository.to_owned());
        let opened = meh_telemetry::blocking(move || {
            let opened =
                archive::open(&coming.0, &name).map_err(|why| Trouble::Refused(why.to_string()))?;
            save(&folder, opened).map_err(unsaved)
        });
        let (sum, skills) = opened.await.map_err(|error| unsaved(error.into()))??;
        let Head {
            name,
            commit,
            is_yours,
        } = head;
        Ok(Version {
            name,
            commit,
            sum,
            is_yours,
            skills,
            waiting: BTreeSet::new(),
        })
    }

    async fn download(&self, repository: &str, commit: &str, to: &Path) -> Result<()> {
        let path = format!("/repos/{repository}/tarball/{commit}");
        let ask = self.github.rest(Method::GET, &path).timeout(DOWNLOAD);
        let ask = ask.header("accept", "application/vnd.github+json");
        let mut coming = self.github.answered(ask).await?;
        let mut file = std::fs::File::create(to).map_err(unsaved)?;
        let mut size = 0;
        while let Some(part) = coming
            .chunk()
            .await
            .map_err(|_| Trouble::Unreachable("GitHub"))?
        {
            size += part.len() as u64;
            if size > LARGEST_ARCHIVE {
                return Err(Trouble::Refused("it's too big a repository".into()));
            }
            file.write_all(&part).map_err(unsaved)?;
        }
        Ok(())
    }

    async fn pack(&self, sum: &str) -> Option<Vec<u8>> {
        let (path, sum) = (self.folder.join(sum), sum.to_owned());
        let whole = meh_telemetry::blocking(move || {
            let pack = std::fs::read(path).ok()?;
            Pack::read(&pack, &sum).is_ok().then_some(pack)
        });
        whole.await.ok().flatten()
    }

    fn keep_only(&self, sums: &BTreeSet<String>) {
        let Ok(files) = std::fs::read_dir(&self.folder) else {
            return;
        };
        for file in files.flatten() {
            let name = file.file_name();
            let is_wanted = name.to_str().is_some_and(|name| sums.contains(name));
            if !is_wanted {
                let _ = std::fs::remove_file(file.path());
            }
        }
    }
}

struct Coming(PathBuf);

impl Drop for Coming {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn is_a_commit(text: &str) -> bool {
    text.len() >= 40 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn save(folder: &Path, opened: Opened) -> std::io::Result<(String, BTreeMap<String, Skill>)> {
    let Opened { pack, mut abouts } = opened;
    let mut skills = BTreeMap::new();
    for (name, files) in &pack.skills {
        let about = abouts.remove(name).unwrap_or_default();
        let sum = sum_of(&serde_json::to_vec(files)?);
        skills.insert(name.clone(), Skill { about, sum });
    }
    let (sum, written) = pack.written()?;
    let coming = Coming(folder.join(format!("coming-{:x}", rand::random::<u64>())));
    std::fs::write(&coming.0, written)?;
    std::fs::rename(&coming.0, folder.join(&sum))?;
    Ok((sum, skills))
}

impl Source for Repositories {
    type Key = String;
    type Value = Version;

    async fn peek(&self, keys: &[String]) -> Result<BTreeMap<String, Result<String>>> {
        let mut marks = BTreeMap::new();
        for repository in keys {
            let head = self.head(repository).await;
            marks.insert(repository.clone(), head.map(|head| head.mark()));
        }
        Ok(marks)
    }

    async fn read(&self, keys: &[String]) -> Result<BTreeMap<String, Result<Version>>> {
        let mut read = BTreeMap::new();
        for repository in keys {
            read.insert(repository.clone(), self.version(repository).await);
        }
        Ok(read)
    }
}

impl Gateway {
    pub(super) fn skills_changed(&self, repository: &String, held: Option<&Held<Version>>) {
        let mut core = self.core();
        if let Err(error) = core.store.keep(NEWEST, repository, held) {
            meh_telemetry::report!(error, "couldn't save what skills there are");
        }
        self.settle_skills(&mut core);
    }

    pub(super) fn settle_skills(&self, core: &mut Core) {
        let known = known_in(&core.index.state, |repository| {
            self.0.skills.known(repository)
        });
        let mut shown_now = BTreeMap::new();
        for (repository, picked, newest) in known {
            let Some(newest) = newest else {
                let still = core.index.skills.remove(&repository).unwrap_or_default();
                shown_now.insert(repository, still);
                continue;
            };
            let had = core.skills.versions.get(&repository);
            let version = decide(had, &newest.is, &picked);
            let trouble = newest.trouble;
            let known = KnownSkills {
                trouble,
                ..shown(&version, &newest.is.commit)
            };
            shown_now.insert(repository.clone(), known);
            self.use_skills(core, repository, version);
        }
        let gone = core.skills.versions.keys();
        let gone: Vec<_> = gone
            .filter(|its| !core.index.state.skills.contains_key(*its))
            .cloned()
            .collect();
        for repository in gone {
            core.skills.versions.remove(&repository);
            keep(core, &repository, None);
        }
        self.show_skills(core, shown_now);
        core.pass_on_skills();
    }

    fn use_skills(&self, core: &mut Core, repository: String, version: Version) {
        if core.skills.versions.get(&repository) != Some(&version) {
            keep(core, &repository, Some(&version));
            core.skills.versions.insert(repository, version);
        }
    }

    fn show_skills(&self, core: &mut Core, skills: BTreeMap<String, KnownSkills>) {
        if core.index.skills != skills {
            core.index.skills.clone_from(&skills);
            self.tell(News::Skills { skills });
        }
    }

    pub async fn watch_skills(self) {
        loop {
            self.look_at_skills().await;
            let _ = tokio::time::timeout(LOOK, self.0.skills_wanted.notified()).await;
        }
    }

    #[doc(hidden)]
    pub fn look_at_skills_again(&self) {
        self.core().skills.look_again();
        self.0.skills_wanted.notify_one();
    }

    async fn look_at_skills(&self) {
        let every = match self.0.github.token() {
            Some(_) => EVERY,
            None => SIGNED_OUT_EVERY,
        };
        let (wanted, due) = {
            let Ok(mut core) = self.changing() else {
                return;
            };
            let wanted: BTreeSet<_> = core.index.state.skills.keys().cloned().collect();
            let now = now_ms();
            let looks = &mut core.skills.looks;
            looks.retain(|its, _| wanted.contains(its));
            let is_due = |its: &&String| looks.get(*its).is_none_or(|look| look.next_ms <= now);
            let due: Vec<_> = wanted.iter().filter(is_due).cloned().collect();
            for its in &due {
                let look = looks.entry(its.clone()).or_default();
                look.next_ms = now + every.as_millis() as u64;
            }
            (wanted, due)
        };
        self.0.skills.keep_only(&wanted);
        for repository in due {
            let troubles = self
                .0
                .skills
                .refresh(std::slice::from_ref(&repository))
                .await;
            match troubles.get(&repository) {
                Some(trouble) => self.couldnt_look(&repository, trouble),
                None => self.could_look(&repository),
            }
        }
        self.forget_packs().await;
    }

    fn could_look(&self, repository: &str) {
        if let Some(look) = self.core().skills.looks.get_mut(repository) {
            look.failures = 0;
        }
    }

    fn couldnt_look(&self, repository: &str, trouble: &Trouble) {
        let mut core = self.core();
        if let Some(look) = core.skills.looks.get_mut(repository) {
            match trouble {
                Trouble::Unreachable(_) => look.fail(),
                _ => look.failures = 0,
            }
        }
        if self.0.skills.known(&repository.to_owned()).is_none() {
            let mut skills = core.index.skills.clone();
            if let Some(known) = skills.get_mut(repository) {
                known.trouble = Some(trouble.to_string());
            }
            self.show_skills(&mut core, skills);
        }
    }

    async fn forget_packs(&self) {
        let _one = self.0.fetching_skills.lock().await;
        let in_use = self.core().skills.packs();
        let newest = in_use.keys().filter_map(|its| self.0.skills.known(its));
        let newest: Vec<_> = newest.map(|known| known.is.sum).collect();
        let sums = in_use.into_values().chain(newest).collect();
        self.0.packs.keep_only(&sums);
    }

    pub fn update_skills(&self, device: DeviceId, update: &UpdateSkills) -> Answer<()> {
        let UpdateSkills { repository, to } = update;
        let mut core = self.changing()?;
        core.only_clients(device, "update skills")?;
        let newest = self.0.skills.known(repository);
        let newest = newest.filter(|newest| newest.is.commit == *to);
        let Some(newest) = newest else {
            let why = "they've changed again since. Look at what's new first";
            return Err(GatewayError::Worker(why.into()));
        };
        let what = format!("updated the skills of {}", newest.is.name);
        self.use_skills(&mut core, repository.clone(), newest.is);
        self.audit(&mut core, device, &what, false);
        self.settle_skills(&mut core);
        Ok(())
    }

    pub async fn own_skills(&self, sum: &str) -> Answer<Vec<u8>> {
        self.skills(self.0.own, sum).await
    }

    pub async fn skills(&self, worker: DeviceId, sum: &str) -> Answer<Vec<u8>> {
        let gone = || GatewayError::Worker("this device doesn't use those skills any more".into());
        let (repository, version) = {
            let core = self.core();
            let its_packs = core.packs_for(worker);
            let mut in_use = core.skills.versions.iter();
            let its = in_use.find(|(repository, version)| {
                version.sum == sum && its_packs.contains_key(*repository)
            });
            let (repository, version) = its.ok_or_else(gone)?;
            (repository.clone(), version.clone())
        };
        if let Some(pack) = self.0.packs.pack(sum).await {
            return Ok(pack);
        }
        let _one = self.0.fetching_skills.lock().await;
        if let Some(pack) = self.0.packs.pack(sum).await {
            return Ok(pack);
        }
        let head = Head {
            name: version.name.clone(),
            commit: version.commit.clone(),
            is_yours: version.is_yours,
        };
        let again = self.0.packs.fetch(&repository, head).await?;
        if again.sum != sum {
            let mut core = self.core();
            if core.skills.versions.get(&repository) == Some(&version) {
                self.use_skills(&mut core, repository, again);
                core.pass_on_skills();
            }
            return Err(gone());
        }
        self.0.packs.pack(sum).await.ok_or_else(gone)
    }
}

fn keep(core: &Core, repository: &String, version: Option<&Version>) {
    if let Err(error) = core.store.keep(IN_USE, repository, version) {
        meh_telemetry::report!(error, "couldn't save which skills are in use");
    }
}

type Newest = Option<meh_proto::known::Known<Version>>;

fn known_in(state: &State, newest: impl Fn(&String) -> Newest) -> Vec<(String, Picked, Newest)> {
    let listed = state.skills.iter();
    listed
        .map(|(repository, its)| (repository.clone(), its.picked.clone(), newest(repository)))
        .collect()
}

impl Core {
    fn packs_for(&self, worker: DeviceId) -> BTreeMap<String, String> {
        let state = &self.index.state;
        let projects = state.projects.keys().copied();
        let its = projects.filter(|project| self.is_for(worker, *project));
        let wanted: BTreeSet<_> = its
            .flat_map(|project| state.skills_for(project))
            .map(|(repository, _)| repository)
            .collect();
        let mut packs = self.skills.packs();
        packs.retain(|repository, _| wanted.contains(repository.as_str()));
        packs
    }

    pub(super) fn send_skills(&mut self, worker: DeviceId) {
        let packs = self.packs_for(worker);
        let Some(link) = self.links.get_mut(worker) else {
            return;
        };
        if link.packs.as_ref() != Some(&packs) {
            link.packs = Some(packs.clone());
            let _ = self.send(worker, None, order::Skills { packs });
        }
    }

    fn pass_on_skills(&mut self) {
        for worker in self.links.keys().copied().collect::<Vec<_>>() {
            self.send_skills(worker);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(commit: &str, is_yours: bool, skills: &[(&str, &str)]) -> Version {
        let skill = |sum: &str| Skill {
            sum: sum.to_owned(),
            ..Skill::default()
        };
        let skills = skills.iter();
        Version {
            commit: commit.to_owned(),
            is_yours,
            skills: skills
                .map(|(n, sum)| ((*n).to_owned(), skill(sum)))
                .collect(),
            ..Version::default()
        }
    }

    fn only(name: &str) -> Picked {
        Picked::Only([name.to_owned()].into())
    }

    #[test]
    fn someone_elses_change_waits_only_when_its_to_a_skill_thats_on() {
        let before = version("1", false, &[("a", "1"), ("b", "1")]);
        let newest = version("2", false, &[("a", "1"), ("b", "2"), ("c", "1")]);
        let decided = |picked: &Picked| {
            let version = decide(Some(&before), &newest, picked);
            let waiting: Vec<_> = version.waiting.into_iter().collect();
            (version.commit, waiting.join(" "))
        };
        assert_eq!(decided(&only("a")), ("2".into(), String::new()));
        assert_eq!(decided(&only("b")), ("1".into(), "b".into()));
        assert_eq!(decided(&Picked::All), ("1".into(), "b c".into()));
        assert_eq!(decided(&Picked::default()), ("2".into(), String::new()));
        let gone = version("3", false, &[("a", "1")]);
        let waiting = decide(Some(&before), &gone, &only("b")).waiting;
        assert_eq!(waiting, ["b".to_owned()].into());
    }

    #[test]
    fn switching_a_skill_off_and_on_doesnt_take_its_change() {
        let before = version("1", false, &[("a", "1"), ("b", "1")]);
        let newest = version("2", false, &[("a", "2"), ("b", "1")]);
        let waits = decide(Some(&before), &newest, &only("a"));
        let off = decide(Some(&waits), &newest, &Picked::default());
        assert_eq!((&*off.commit, off.waiting.len()), ("1", 1));
        let on = decide(Some(&off), &newest, &Picked::All);
        assert_eq!(on, waits);
        let back = version("3", false, &[("a", "1"), ("b", "2")]);
        assert_eq!(decide(Some(&off), &back, &only("a")), back);
    }

    #[test]
    fn what_keeps_failing_is_tried_less_and_less() {
        let mut look = Look::default();
        let mut waits = (0..40).map(|_| {
            look.fail();
            (look.next_ms - now_ms()).div_ceil(60_000)
        });
        let first: Vec<_> = waits.by_ref().take(7).collect();
        assert_eq!(first, [1, 2, 4, 8, 16, 32, 60]);
        assert_eq!(waits.last(), Some(60));
    }

    #[test]
    fn the_first_version_and_every_one_of_yours_is_used() {
        let newest = version("2", false, &[("a", "2")]);
        assert_eq!(decide(None, &newest, &Picked::All), newest);
        let before = version("1", true, &[("a", "1")]);
        let yours = version("2", true, &[("a", "2")]);
        let decided = decide(Some(&before), &yours, &Picked::All);
        assert_eq!(decided, yours);
    }
}
