mod guide;
pub mod kept;
pub mod offered;
mod served;
mod uncommitted;

pub use crate::repository::shared_skills;

use self::{offered::OfRepository, uncommitted::UNCOMMITTED};
use super::{Desk, last_used};
use crate::{
    adapter::Looks,
    git::GitError,
    habitat::LivesIn,
    harness::on_device,
    home::Home,
    log_error,
    packs::{about::shortened, is_a_name, is_a_sum, sum_of},
    repository::{self, ForAgents, Toward, for_agents, included_for_agents},
    words::say,
};
use meh_link::{api::for_worker, shared::State};
use meh_proto::{
    id::{ProjectId, ThreadId},
    skills::{Skill, pack_name},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

const NEWEST_WITHIN: Duration = Duration::from_secs(5);
const LIST: Duration = Duration::from_secs(30);
const KEEP_UNUSED: Duration = Duration::from_secs(14 * 24 * 60 * 60);
pub const KNOWN: &str = "skills";

pub struct Skills {
    home: Home,
    known: Mutex<Known>,
    laying: tokio::sync::Mutex<()>,
    began_with: Mutex<BTreeMap<ThreadId, BTreeSet<(String, String)>>>,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Known {
    in_use: BTreeMap<String, InUse>,
    for_projects: BTreeMap<ProjectId, Vec<String>>,
    sources: BTreeMap<String, String>,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct InUse {
    sum: String,
    abouts: BTreeMap<String, String>,
}

impl Known {
    fn follow(&mut self, state: &State) {
        let its = |project| {
            let its = state.skills_for(project);
            its.map(|(repository, _)| repository.to_owned()).collect()
        };
        let all = state
            .projects
            .keys()
            .map(|project| (*project, its(*project)));
        self.for_projects = all
            .filter(|(_, its): &(_, Vec<_>)| !its.is_empty())
            .collect();
        let sources = state.skill_sources().into_iter();
        let sources = sources.map(|(repository, source)| (repository.to_owned(), source));
        self.sources = sources.collect();
    }

    fn of(&self, project: ProjectId) -> Vec<OfRepository> {
        let repositories = self.for_projects.get(&project).into_iter().flatten();
        let in_use = repositories.filter_map(|its| Some((its, self.in_use.get(its)?)));
        let skills = in_use.flat_map(|(repository, its)| {
            let source = self.sources.get(repository).cloned();
            let source = source.unwrap_or_else(|| pack_name(repository));
            its.abouts.iter().map(move |(name, about)| OfRepository {
                repository: repository.clone(),
                source: source.clone(),
                sum: its.sum.clone(),
                name: name.clone(),
                about: about.clone(),
            })
        });
        skills.collect()
    }
}

fn make_a_plugin(folder: &Path, name: &str, about: &str, sum: &str) -> io::Result<()> {
    let plugin = json!({"name": name, "description": about, "version": &sum[..12]});
    for manifest in ["plugin.json", ".claude-plugin/plugin.json"] {
        let manifest = folder.join(manifest);
        std::fs::create_dir_all(manifest.parent().unwrap_or(folder))?;
        std::fs::write(manifest, plugin.to_string())?;
    }
    Ok(())
}

impl Skills {
    pub fn new(home: &Home, known: Known) -> Self {
        Self {
            home: home.clone(),
            known: Mutex::new(known),
            laying: tokio::sync::Mutex::default(),
            began_with: Mutex::default(),
        }
    }

    pub fn is_broken(&self) -> bool {
        self.known.is_poisoned()
    }

    async fn laid_out(
        &self,
        name: &str,
        lay_out: impl AsyncFnOnce(&Path) -> Result<(), String>,
    ) -> Result<PathBuf, String> {
        let ready = self.home.skills_laid_out();
        let folder = ready.join(name);
        let _one = self.laying.lock().await;
        if !folder.exists() {
            let coming = format!("{name}.{:x}.coming", rand::random::<u64>());
            let coming = ready.join(coming);
            lay_out(&coming).await?;
            std::fs::rename(&coming, &folder).map_err(say)?;
        }
        last_used::is_now(&folder).map_err(say)?;
        Ok(folder)
    }

    pub async fn forget_unused(&self) -> io::Result<()> {
        let _one = self.laying.lock().await;
        let home = self.home.clone();
        let forget = move || {
            let ready = home.skills_laid_out();
            std::fs::create_dir_all(&ready)?;
            for folder in std::fs::read_dir(ready)? {
                let folder = folder?.path();
                if let Some(_held) = last_used::hold_if_unused(&folder, KEEP_UNUSED)? {
                    std::fs::remove_dir_all(folder)?;
                }
            }
            Ok(())
        };
        let forgot = meh_telemetry::blocking(forget).await;
        forgot.map_err(io::Error::other).flatten()
    }
}

fn is_only_here(copied: Vec<String>) -> impl Fn(&Skill) -> bool {
    let copied = copied.into_iter().filter_map(|file| {
        let skill = Path::new(&file)
            .parent()
            .filter(|_| file.ends_with("/SKILL.md"))?;
        Some(skill.file_name()?.to_str()?.to_owned())
    });
    let copied: BTreeSet<_> = copied.collect();
    move |skill| match skill.name.split_once(':') {
        Some((UNCOMMITTED, _)) => true,
        _ => skill.is_only_here || copied.contains(&skill.name),
    }
}

impl Desk {
    fn know_skills(&self, change: impl FnOnce(&mut Known)) {
        let mut known = self.0.skills.known.lock().unwrap();
        let before = known.clone();
        change(&mut known);
        if *known != before {
            let saved = self.0.worker.set_setting(KNOWN, &*known);
            log_error("couldn't save which skills there are", saved);
        }
    }

    pub(super) fn use_skills(
        &self,
        packs: BTreeMap<String, String>,
        mut abouts: BTreeMap<String, BTreeMap<String, String>>,
    ) {
        let packs = packs.into_iter().filter(|(_, sum)| is_a_sum(sum));
        let in_use = packs.map(|(repository, sum)| {
            let mut abouts = abouts.remove(&repository).unwrap_or_default();
            abouts.retain(|name, _| is_a_name(name));
            (repository, InUse { sum, abouts })
        });
        let in_use = in_use.collect();
        self.know_skills(|known| known.in_use = in_use);
    }

    pub(super) fn follow_skills(&self, state: &State) {
        self.know_skills(|known| known.follow(state));
    }

    pub(super) async fn forget_skills(&self) -> io::Result<()> {
        self.forget_served()?;
        self.0.skills.forget_unused().await
    }

    pub async fn skills(&self, thread: ThreadId) -> Vec<PathBuf> {
        match self.0.worker.project(thread) {
            Ok(project) => {
                self.begins_with_whats_on(thread, project);
                self.packs(project).await
            }
            Err(_) => vec![],
        }
    }

    async fn packs(&self, project: ProjectId) -> Vec<PathBuf> {
        let mut ready = vec![];
        for folder in self.skill_stand_ins(project).await {
            match folder {
                Ok(folder) => ready.push(folder),
                Err(error) => tracing::warn!(
                    "exception.message" = %error, "a thread starts without some of its skills"
                ),
            }
        }
        match self.uncommitted(project).await {
            Ok(folder) => ready.extend(folder),
            Err(error) => tracing::warn!(
                "exception.message" = %error, "a thread starts without what isn't committed"
            ),
        }
        ready
    }

    fn is_for_chats(&self, project: ProjectId) -> bool {
        let state = self.state();
        let its = state.projects.get(&project);
        its.is_some_and(|project| project.is_for_chats)
    }

    pub(super) fn is_folder(&self, project: ProjectId) -> bool {
        self.state().is_folder(project)
    }

    async fn copied(&self, project: ProjectId) -> Vec<String> {
        let skips = self.is_for_chats(project) || self.is_folder(project);
        let Ok(Some(repo)) = self.known_checkout(project).map(|it| it.filter(|_| !skips)) else {
            return vec![];
        };
        let look = meh_telemetry::blocking(move || included_for_agents(&repo));
        let found = tokio::time::timeout(NEWEST_WITHIN, look).await;
        found
            .ok()
            .and_then(Result::ok)
            .and_then(Result::ok)
            .unwrap_or_default()
    }

    async fn as_a_new_thread_has_it(&self, project: ProjectId) -> Result<PathBuf, String> {
        if self.is_folder(project) {
            return self
                .known_checkout(project)?
                .ok_or_else(|| "that project isn't on this device".to_owned());
        }
        let Some(repo) = self.find_checkout(project).await? else {
            return match self.is_for_chats(project) {
                true => self.lay_out_for_agents(|| Ok(ForAgents::default())).await,
                false => Err("that project isn't on this device".to_owned()),
            };
        };
        let fetch = async {
            let passage = self.passage(&repo, Toward::Fetching).await;
            let at = repo.clone();
            meh_telemetry::blocking(move || repository::fetch(&at, passage.as_ref())).await
        };
        let _ = tokio::time::timeout(NEWEST_WITHIN, fetch).await;
        self.lay_out_for_agents(move || match repository::would_start_at(&repo) {
            Some(start) => {
                let copied = included_for_agents(&repo)?;
                for_agents(repo, &start, &copied)
            }
            None => Ok(ForAgents::default()),
        })
        .await
    }

    async fn lay_out_for_agents(
        &self,
        find: impl FnOnce() -> Result<ForAgents, GitError> + Send + 'static,
    ) -> Result<PathBuf, String> {
        let find = move || {
            let its = find()?;
            let name = format!("project-{}", &sum_of(&its.whats_in_it()?)[..16]);
            Ok::<_, GitError>((name, its))
        };
        let found = meh_telemetry::blocking(find).await.map_err(say)?;
        let (name, its) = found.map_err(say)?;
        let lay_out = async |folder: &Path| {
            let folder = folder.to_owned();
            let put = meh_telemetry::blocking(move || its.put_in(&folder)).await;
            put.map_err(say)?.map_err(say)
        };
        self.0.skills.laid_out(&name, lay_out).await
    }

    async fn its_folder(&self, of: &for_worker::Skills) -> Result<PathBuf, String> {
        let its = |thread| {
            let local = self.0.worker.local(thread).ok()?;
            let is_on_the_host = matches!(local.lives_in, LivesIn::Host | LivesIn::Folder);
            is_on_the_host.then(|| self.0.worker.habitat_of(thread, &local))
        };
        match of.thread.and_then(its) {
            Some(habitat) if habitat.is_there() => habitat.opened().map_err(say),
            Some(habitat) => {
                let its = habitat.for_agents().await.map_err(say)?;
                self.lay_out_for_agents(|| Ok(its)).await
            }
            None => self.as_a_new_thread_has_it(of.project).await,
        }
    }

    async fn ask_a_new_agent(&self, of: for_worker::Skills) -> Result<Vec<Skill>, String> {
        let agent = self.0.catalog.harness(of.profile);
        if let Some(agent) = agent.filter(|agent| on_device(*agent).waits_for_its_first_use()) {
            self.used_agent(agent);
        }
        let (folder, mut packs) = tokio::join!(self.its_folder(&of), self.packs(of.project));
        let folder = folder?;
        if let Some(agent) = agent {
            packs.extend(shared_skills(self.home(), agent, &folder).await);
        }
        let looks = Looks {
            profile: of.profile,
            folder,
            packs,
        };
        self.0.catalog.skills(&looks).await
    }

    pub(super) async fn list_skills(&self, of: for_worker::Skills) -> Result<Vec<Skill>, String> {
        let is_only_here = is_only_here(self.copied(of.project).await);
        let stand_ins = self.names_of_stand_ins(of.project, of.thread);
        let list = async {
            let its_agents = match of.thread {
                Some(thread) => self.0.worker.skills(thread).await,
                None => None,
            };
            match its_agents {
                Some(skills) => skills.await,
                None => self.ask_a_new_agent(of).await,
            }
        };
        let listed = tokio::time::timeout(LIST, list).await;
        let listed = listed.map_err(|_| "the agent took too long to list its skills")??;
        let mut names = BTreeSet::new();
        let first = listed
            .into_iter()
            .filter(|its| !stand_ins.contains(&its.name))
            .filter(|its| names.insert(its.name.clone()));
        let short = first.map(|its| Skill {
            about: shortened(&its.about),
            is_only_here: is_only_here(&its),
            name: its.name,
        });
        Ok(short.collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::shared::{Project, Skills as FromRepository};
    use meh_proto::skills::Picked;

    #[test]
    fn two_that_look_alike_are_told_apart_also_when_nothing_was_heard_yet() {
        let project = ProjectId::made_at(1);
        let mut state = State::default();
        state.projects.insert(project, Project::default());
        let mut known = Known::default();
        for repository in ["acme/a-b", "acme/a_b"] {
            let its = FromRepository {
                picked: Picked::All,
                group: None,
            };
            state.skills.insert(repository.into(), its);
            let abouts = [("ship".to_owned(), String::new())].into();
            let its = InUse {
                abouts,
                ..InUse::default()
            };
            known.in_use.insert(repository.into(), its);
        }
        known.follow(&state);
        let saved = serde_json::to_string(&known).unwrap();
        let after_a_restart: Known = serde_json::from_str(&saved).unwrap();
        let all = after_a_restart.of(project).into_iter();
        let sources: Vec<_> = all.map(|its| its.source).collect();
        assert_eq!(sources, ["acme-a-b", "acme-a-b-2"]);
    }

    #[tokio::test]
    async fn a_folder_is_laid_out_once_and_goes_when_its_long_unused() {
        let home = meh_testing::Folder::new().holds(Home);
        let skills = Skills::new(&home, Known::default());
        let lays = async |_: &Path| Err("nothing lays it out".to_owned());
        assert!(skills.laid_out("its", lays).await.is_err());
        let makes = async |folder: &Path| std::fs::create_dir_all(folder).map_err(say);
        let folder = skills.laid_out("its", makes).await.unwrap();
        assert_eq!(skills.laid_out("its", lays).await.unwrap(), folder);
        skills.forget_unused().await.unwrap();
        assert!(folder.exists());
        last_used::was_long_ago(&folder);
        skills.forget_unused().await.unwrap();
        assert!(!folder.exists());
    }
}
