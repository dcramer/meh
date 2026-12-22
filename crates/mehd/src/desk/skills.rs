mod guide;
pub mod kept;
mod served;
mod uncommitted;

use self::uncommitted::UNCOMMITTED;
use super::{Desk, last_used};
use crate::{
    adapter::Looks,
    git::GitError,
    habitat::LivesIn,
    home::Home,
    log_error,
    packs::{Pack, about::shortened, is_a_sum, sum_of},
    repository::{self, ForAgents, Toward, for_agents, included_for_agents},
    way::Way,
    words::say,
};
use meh_link::{api::for_worker, shared::State};
use meh_proto::{
    id::{ProjectId, ThreadId},
    skills::{Picked, Skill, pack_name},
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

const FETCH: Duration = Duration::from_secs(30);
const NEWEST_WITHIN: Duration = Duration::from_secs(5);
const LIST: Duration = Duration::from_secs(30);
const KEEP_UNUSED: Duration = Duration::from_secs(14 * 24 * 60 * 60);
pub const KNOWN: &str = "skills";

pub struct Skills {
    folder: PathBuf,
    known: Mutex<Known>,
    laying: tokio::sync::Mutex<()>,
    began_with: Mutex<BTreeMap<ThreadId, BTreeSet<String>>>,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Known {
    packs: BTreeMap<String, String>,
    wanted: BTreeMap<ProjectId, Vec<Wanted>>,
}

impl Known {
    fn follow(&mut self, state: &State) {
        let wanted = |project| {
            let its = state.skills_for(project);
            let its = its.filter_map(|(repository, picked)| {
                let sum = self.packs.get(repository).filter(|sum| is_a_sum(sum))?;
                Some(Wanted {
                    repository: repository.to_owned(),
                    sum: sum.clone(),
                    picked: picked.clone(),
                })
            });
            its.collect::<Vec<_>>()
        };
        let projects = state.projects.keys();
        let all = projects.map(|project| (*project, wanted(*project)));
        self.wanted = all.filter(|(_, wanted)| !wanted.is_empty()).collect();
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Wanted {
    repository: String,
    sum: String,
    picked: Picked,
}

impl Wanted {
    fn folder(&self) -> io::Result<String> {
        let what = serde_json::to_vec(&(&self.sum, &self.picked))?;
        let key = &sum_of(&what)[..16];
        Ok(format!("{}-{key}", pack_name(&self.repository)))
    }

    fn lay_out(&self, pack: &Pack, folder: &Path) -> io::Result<()> {
        let skills = folder.join("skills");
        pack.put_in(&skills, |skill| self.picked.has(skill))?;
        std::fs::create_dir_all(&skills)?;
        link_all(&skills, &folder.join(".agents/skills"))?;
        let about = format!("Skills from {}", self.repository);
        make_a_plugin(folder, &pack_name(&self.repository), &about, &self.sum)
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

fn link_all(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let to = to.join(entry.file_name());
        match entry.file_type()?.is_dir() {
            true => link_all(&entry.path(), &to)?,
            false => std::fs::hard_link(entry.path(), to)?,
        }
    }
    Ok(())
}

impl Skills {
    pub fn new(home: &Home, known: Known) -> Self {
        Self {
            folder: home.0.join("skills/ready"),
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
        let folder = self.folder.join(name);
        let _one = self.laying.lock().await;
        if !folder.exists() {
            let coming = format!("{name}.{:x}.coming", rand::random::<u64>());
            let coming = self.folder.join(coming);
            lay_out(&coming).await?;
            std::fs::rename(&coming, &folder).map_err(say)?;
        }
        last_used::is_now(&folder).map_err(say)?;
        Ok(folder)
    }

    async fn ready(&self, wanted: &Wanted, way: Option<&Way>) -> Result<PathBuf, String> {
        let name = wanted.folder().map_err(say)?;
        let lay_out = async |folder: &Path| {
            let way = way.ok_or("this device isn't connected to the gateway")?;
            let fetched = tokio::time::timeout(FETCH, way.skills(&wanted.sum)).await;
            let fetched = fetched.map_err(|_| "the gateway took too long to send them")??;
            let pack = Pack::read(&fetched, &wanted.sum).map_err(say)?;
            wanted.lay_out(&pack, folder).map_err(say)
        };
        self.laid_out(&name, lay_out).await
    }

    pub async fn forget_unused(&self) -> io::Result<()> {
        let _one = self.laying.lock().await;
        let folders = match std::fs::read_dir(&self.folder) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            folders => folders?,
        };
        for folder in folders {
            let folder = folder?.path();
            if !last_used::is_within(&folder, KEEP_UNUSED) {
                std::fs::remove_dir_all(folder)?;
            }
        }
        Ok(())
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

    pub(super) fn use_packs(&self, packs: BTreeMap<String, String>) {
        let state = self.state();
        self.know_skills(|known| {
            known.packs = packs;
            known.follow(&state);
        });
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
        let known = self.0.skills.known.lock().unwrap().clone();
        let way = self.0.way.lock().unwrap().clone();
        let mut ready = vec![];
        for wanted in known.wanted.get(&project).into_iter().flatten() {
            match self.0.skills.ready(wanted, way.as_ref()).await {
                Ok(folder) => ready.push(folder),
                Err(error) => tracing::warn!(
                    "exception.message" = %error, "a thread starts without some of its skills"
                ),
            }
        }
        for folder in self.connector_skills(project).await {
            match folder {
                Ok(folder) => ready.push(folder),
                Err(error) => tracing::warn!(
                    "exception.message" = %error, "a thread starts without a connector's skills"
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

    fn is_only_here(
        &self,
        project: ProjectId,
        copied: Vec<String>,
    ) -> impl Fn(&Skill) -> bool + use<> {
        let known = self.0.skills.known.lock().unwrap();
        let picked = known.wanted.get(&project).into_iter().flatten();
        let picked: BTreeSet<_> = picked.map(|its| pack_name(&its.repository)).collect();
        let copied = copied.into_iter().filter_map(|file| {
            let skill = Path::new(&file)
                .parent()
                .filter(|_| file.ends_with("/SKILL.md"))?;
            Some(skill.file_name()?.to_str()?.to_owned())
        });
        let copied: BTreeSet<_> = copied.collect();
        move |skill| match skill.name.split_once(':') {
            Some((from, _)) if picked.contains(from) => false,
            Some((UNCOMMITTED, _)) => true,
            _ => skill.is_only_here || copied.contains(&skill.name),
        }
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
        let (folder, packs) = tokio::join!(self.its_folder(&of), self.packs(of.project));
        let looks = Looks {
            profile: of.profile,
            folder: folder?,
            packs,
        };
        self.0.catalog.skills(&looks).await
    }

    pub(super) async fn list_skills(&self, of: for_worker::Skills) -> Result<Vec<Skill>, String> {
        let is_only_here = self.is_only_here(of.project, self.copied(of.project).await);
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
            .filter(|its| !served::is_a_connectors(its))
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
    use crate::packs::Packed;
    use meh_link::pairing::Bytes;

    fn pack() -> Pack {
        let file = |text: &str| Packed {
            is_program: false,
            content: Bytes(text.as_bytes().to_vec()),
        };
        let skill = |text: &str| [("SKILL.md".to_owned(), file(text))].into();
        let skills = [("ship", "Ship."), ("test", "Test.")];
        Pack {
            skills: skills
                .map(|(name, text)| (name.to_owned(), skill(text)))
                .into(),
        }
    }

    #[tokio::test]
    async fn only_whats_picked_is_laid_out_and_only_until_its_long_unused() {
        let home = meh_testing::Folder::new().holds(Home);
        let skills = Skills::new(&home, Known::default());
        let wanted = Wanted {
            repository: "acme/agent.skills".to_owned(),
            sum: pack().written().unwrap().0,
            picked: Picked::Only(["ship".to_owned()].into()),
        };
        let folder = skills.folder.join(wanted.folder().unwrap());
        assert!(skills.ready(&wanted, None).await.is_err());
        wanted.lay_out(&pack(), &folder).unwrap();
        assert_eq!(skills.ready(&wanted, None).await.unwrap(), folder);
        for root in ["skills", ".agents/skills"] {
            assert!(folder.join(root).join("ship/SKILL.md").exists());
            assert!(!folder.join(root).join("test").exists());
        }
        let manifest = std::fs::read(folder.join(".claude-plugin/plugin.json")).unwrap();
        let manifest: serde_json::Value = serde_json::from_slice(&manifest).unwrap();
        assert_eq!(manifest["name"], "acme-agent-skills");
        skills.forget_unused().await.unwrap();
        assert!(folder.exists());
        last_used::was_long_ago(&folder);
        skills.forget_unused().await.unwrap();
        assert!(!folder.exists());
    }
}
