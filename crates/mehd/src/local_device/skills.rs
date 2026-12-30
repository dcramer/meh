mod guide;
pub mod offered;
mod served;
pub mod storage;
mod uncommitted;

pub use crate::repository::guide::skills_for;

use self::{offered::Offered, uncommitted::UNCOMMITTED};
use super::{LocalDevice, last_used};
use crate::{
    adapter::skills::in_packs,
    git::GitError,
    git_proxy::ProxyUse,
    log_error,
    repository::{self, ForAgents, Toward, agent_worktree_include_files, for_agents},
};
use meh_daemon_common::{
    formatting::error_string,
    home::Home,
    packs::{frontmatter::shortened, is_a_name, is_a_sum, sum_of},
};
use meh_link::{
    api::{gateway_rpc::GivenSkill, worker_commands},
    shared::{SkillOrigin, State, ToolOwner},
};
use meh_proto::{
    id::{ChatId, ProjectId, SpaceId, ThreadId},
    skills::{Skill, pack_name},
    thread::ThreadTarget,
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

const LAID_OUT: &str = "project-";
const SUM_LENGTH: usize = 16;
const NEWEST_WITHIN: Duration = Duration::from_secs(5);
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
    given: Vec<GivenSkill>,
    for_projects: BTreeMap<ProjectId, Vec<String>>,
    for_chats: BTreeMap<ChatId, Vec<String>>,
    for_spaces: BTreeMap<SpaceId, Vec<String>>,
    sources: BTreeMap<String, String>,
}

impl Known {
    fn follow(&mut self, state: &State) {
        let its = |target: ThreadTarget| -> Vec<_> {
            let its = state.skills_for(target);
            its.map(str::to_owned).collect()
        };
        let all = state
            .projects
            .keys()
            .map(|project| (*project, its((*project).into())));
        self.for_projects = all.filter(|(_, its)| !its.is_empty()).collect();
        let chats = state.chats.keys();
        let chats = chats.map(|chat| (*chat, its(ThreadTarget::Chat(*chat))));
        self.for_chats = chats.filter(|(_, its)| !its.is_empty()).collect();
        let spaces = state.spaces.keys();
        let spaces = spaces.map(|space| (*space, its(ThreadTarget::Space(*space))));
        self.for_spaces = spaces.filter(|(_, its)| !its.is_empty()).collect();
        let sources = state.skill_sources().into_iter();
        let sources = sources.map(|(repository, source)| (repository.to_owned(), source));
        self.sources = sources.collect();
    }

    fn of(&self, target: ThreadTarget) -> Vec<Offered> {
        let repositories = match target {
            ThreadTarget::Project(project) => self.for_projects.get(&project),
            ThreadTarget::Space(space) => self.for_spaces.get(&space),
            ThreadTarget::Chat(chat) => {
                let before = || self.for_projects.get(&chat.as_project());
                self.for_chats.get(&chat).or_else(before)
            }
        };
        let repositories = repositories.into_iter().flatten();
        let skills = repositories.flat_map(|repository| {
            let label = self.sources.get(repository).cloned();
            let label = label.unwrap_or_else(|| pack_name(repository));
            self.from(SkillOrigin::Repository(repository.clone()))
                .map(move |is| Offered {
                    label: label.clone(),
                    serving: None,
                    is: is.clone(),
                })
        });
        skills.collect()
    }

    fn from(&self, from: SkillOrigin) -> impl Iterator<Item = &GivenSkill> {
        self.given.iter().filter(move |its| its.from == from)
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

    async fn materialized(
        &self,
        name: &str,
        materialize: impl AsyncFnOnce(&Path) -> Result<(), String>,
    ) -> Result<PathBuf, String> {
        let ready = self.home.skills_laid_out();
        let folder = ready.join(name);
        let _one = self.laying.lock().await;
        if !folder.exists() {
            let coming = format!("{name}.{:x}.coming", rand::random::<u64>());
            let coming = ready.join(coming);
            materialize(&coming).await?;
            std::fs::rename(&coming, &folder).map_err(error_string)?;
        }
        last_used::is_now(&folder).map_err(error_string)?;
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

impl LocalDevice {
    fn know_skills(&self, change: impl FnOnce(&mut Known)) {
        let mut known = self.0.skills.known.lock().unwrap();
        let before = known.clone();
        change(&mut known);
        if *known != before {
            let saved = self.0.worker.set_setting(KNOWN, &*known);
            log_error("couldn't save which skills there are", saved);
        }
    }

    pub(super) fn use_skills(&self, mut given: Vec<GivenSkill>) {
        given.retain(|its| is_a_name(&its.name) && is_a_sum(&its.sum));
        self.know_skills(|known| known.given = given);
    }

    pub fn given_by(&self, whose: ToolOwner) -> BTreeSet<String> {
        let known = self.0.skills.known.lock().unwrap();
        let its = known.from(SkillOrigin::Connector(whose));
        its.map(|skill| skill.id.clone()).collect()
    }

    pub(super) fn follow_skills(&self, state: &State) {
        self.know_skills(|known| known.follow(state));
    }

    pub(super) async fn forget_skills(&self) -> io::Result<()> {
        self.forget_served().await?;
        self.0.skills.forget_unused().await
    }

    pub async fn skills(&self, thread: ThreadId) -> Vec<PathBuf> {
        match self.0.worker.target(thread) {
            Ok(target) => {
                self.begins_with_whats_on(thread, target);
                self.packs(target).await
            }
            Err(_) => vec![],
        }
    }

    async fn packs(&self, target: ThreadTarget) -> Vec<PathBuf> {
        let mut ready = vec![];
        for folder in self.skill_stand_ins(target).await {
            match folder {
                Ok(folder) => ready.push(folder),
                Err(error) => tracing::warn!(
                    "exception.message" = %error, "a thread starts without some of its skills"
                ),
            }
        }
        match self.uncommitted_in(target).await {
            Ok((_, folder)) => ready.extend(folder),
            Err(error) => tracing::warn!(
                "exception.message" = %error, "a thread starts without what isn't committed"
            ),
        }
        ready
    }

    async fn uncommitted_in(
        &self,
        target: ThreadTarget,
    ) -> Result<(Vec<String>, Option<PathBuf>), String> {
        match target.project() {
            Some(project) => self.uncommitted(project).await,
            None => Ok(Default::default()),
        }
    }

    pub(super) fn is_folder(&self, project: ProjectId) -> bool {
        self.state().is_folder(project)
    }

    async fn as_a_new_thread_has_it(&self, target: ThreadTarget) -> Result<PathBuf, String> {
        let Some(project) = target.project() else {
            return self.lay_out_for_agents(|| Ok(ForAgents::default())).await;
        };
        if self.is_folder(project) {
            return self
                .known_checkout(project)?
                .ok_or_else(|| "that project isn't on this device".to_owned());
        }
        let Some(repo) = self.find_checkout(project).await? else {
            return Err("that project isn't on this device".to_owned());
        };
        let fetch = async {
            let git_proxy = self
                .git_proxy(&repo, Toward::Fetching, ProxyUse::IfTheComputersGitCant)
                .await;
            let at = repo.clone();
            meh_telemetry::blocking(move || repository::fetch(&at, git_proxy.as_ref())).await
        };
        let _ = tokio::time::timeout(NEWEST_WITHIN, fetch).await;
        self.lay_out_for_agents(move || match repository::would_start_at(&repo) {
            Some(start) => {
                let copied = agent_worktree_include_files(&repo, &start)?;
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
            let name = format!("{LAID_OUT}{}", &sum_of(&its.whats_in_it()?)[..SUM_LENGTH]);
            Ok::<_, GitError>((name, its))
        };
        let found = meh_telemetry::blocking(find).await.map_err(error_string)?;
        let (name, its) = found.map_err(error_string)?;
        let materialize = async |folder: &Path| {
            let folder = folder.to_owned();
            let put = meh_telemetry::blocking(move || its.put_in(&folder)).await;
            put.map_err(error_string)?.map_err(error_string)
        };
        self.0.skills.materialized(&name, materialize).await
    }

    async fn its_folder(&self, of: &worker_commands::Skills) -> Result<PathBuf, String> {
        let its = |thread| {
            let local = self.0.worker.local(thread).ok()?;
            Some(self.0.worker.habitat_of(thread, &local))
        };
        match of.thread.and_then(its) {
            Some(habitat) => {
                let opened = habitat.exists().then(|| habitat.host_path().ok());
                if let Some(folder) = opened.flatten() {
                    return Ok(folder);
                }
                let its = habitat.for_agents().await.map_err(error_string)?;
                self.lay_out_for_agents(|| Ok(its)).await
            }
            None => self.as_a_new_thread_has_it(of.target).await,
        }
    }

    pub(super) async fn list_skills(
        &self,
        of: worker_commands::Skills,
    ) -> Result<Vec<Skill>, String> {
        let agent = self.state().profiles.get(&of.profile).map(|it| it.harness);
        let agent = agent.ok_or("this device doesn't know that profile yet")?;
        let (folder, uncommitted) =
            tokio::join!(self.its_folder(&of), self.uncommitted_in(of.target));
        let folder = folder?;
        if !folder.is_dir() {
            return Err("that project's folder isn't there now".to_owned());
        }
        let (copied, uncommitted) = uncommitted.unwrap_or_else(|error| {
            tracing::warn!("exception.message" = %error, "couldn't list what isn't committed");
            Default::default()
        });
        let look = move || {
            let inside = std::fs::canonicalize(&folder).unwrap_or_default();
            let copied: BTreeSet<_> = copied.iter().map(|file| inside.join(file)).collect();
            let committed = skills_for(agent, &folder).into_iter().map(|its| Skill {
                is_only_here: copied.contains(&its.leads_to),
                name: its.name,
                about: its.about,
            });
            let not_committed = in_packs(uncommitted.as_slice()).into_iter();
            let not_committed = not_committed.map(|its| Skill {
                is_only_here: true,
                ..its
            });
            let mut all: Vec<_> = committed.chain(not_committed).collect();
            for its in &mut all {
                its.about = shortened(&its.about);
            }
            all
        };
        meh_telemetry::blocking(look).await.map_err(error_string)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::shared::{Project, Skills as FromRepository};

    #[test]
    fn two_that_look_alike_are_told_apart_also_when_nothing_was_heard_yet() {
        let project = ProjectId::made_at(1);
        let mut state = State::default();
        state.projects.insert(project, Project::default());
        let mut known = Known::default();
        for repository in ["acme/a-b", "acme/a_b"] {
            state
                .skills
                .insert(repository.into(), FromRepository::default());
            known.given.push(GivenSkill {
                from: SkillOrigin::Repository(repository.into()),
                id: "ship".into(),
                name: "ship".into(),
                about: String::new(),
                sum: sum_of(repository.as_bytes()),
            });
        }
        known.follow(&state);
        let saved = serde_json::to_string(&known).unwrap();
        let after_a_restart: Known = serde_json::from_str(&saved).unwrap();
        let all = after_a_restart.of(project.into()).into_iter();
        let sources: Vec<_> = all.map(|its| its.label).collect();
        assert_eq!(sources, ["acme-a-b", "acme-a-b-2"]);
    }

    #[tokio::test]
    async fn a_folder_is_laid_out_once_and_goes_when_its_long_unused() {
        let home = meh_testing::TestDir::new().holds(Home);
        let skills = Skills::new(&home, Known::default());
        let lays = async |_: &Path| Err("nothing lays it out".to_owned());
        assert!(skills.materialized("its", lays).await.is_err());
        let makes = async |folder: &Path| std::fs::create_dir_all(folder).map_err(error_string);
        let folder = skills.materialized("its", makes).await.unwrap();
        assert_eq!(skills.materialized("its", lays).await.unwrap(), folder);
        skills.forget_unused().await.unwrap();
        assert!(folder.exists());
        last_used::was_long_ago(&folder);
        skills.forget_unused().await.unwrap();
        assert!(!folder.exists());
    }
}
