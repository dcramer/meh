use super::{
    Held, LocalDevice, Toward,
    clones::{self, Spot},
    folder_guard::FolderGuard,
};
use crate::{
    git_proxy::ProxyUse,
    habitat, log_error, repository,
    worker::{Worker, WorkerError},
};
use meh_daemon_common::{formatting::error_string, home::Home};
use meh_link::{
    api::{
        FoundRepository, KnownProject, SeenFolder,
        projects::{FailedSetup, ProjectFolder},
    },
    pairing::Bytes,
    rpc::{RpcError, RpcErrorKind},
    shared::same_remote,
};
use meh_proto::id::{ProjectId, ThreadId};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::sync::{RwLock, RwLockReadGuard};

const CLONES_TO: &str = "clones-to";
const CHECKOUTS: &str = "checkouts";
const MOVING: &str = "repo-moving";
const STARTS_WITHIN: Duration = Duration::from_secs(10);

type Folders = BTreeMap<ProjectId, PathBuf>;

#[derive(Default)]
pub(super) struct Repos {
    cloning: tokio::sync::Mutex<()>,
    stay: RwLock<()>,
}

impl Repos {
    pub(super) async fn stay(&self) -> RwLockReadGuard<'_, ()> {
        self.stay.read().await
    }
}

pub(super) struct Checkouts(Folders);

impl Checkouts {
    pub(super) fn all(&self) -> &Folders {
        &self.0
    }

    pub(super) fn of(&self, project: ProjectId) -> Option<&PathBuf> {
        self.0.get(&project)
    }

    pub(super) fn go_with(
        &mut self,
        project: ProjectId,
        to: ProjectId,
        worker: &Worker,
    ) -> Result<(), WorkerError> {
        let Some(path) = self.0.remove(&project) else {
            return Ok(());
        };
        self.0.entry(to).or_insert(path);
        self.save(worker)
    }

    fn save(&self, worker: &Worker) -> Result<(), WorkerError> {
        worker.set_setting(CHECKOUTS, &self.0)
    }

    pub(super) fn load(worker: &Worker) -> Result<Self, WorkerError> {
        let mut all = Self(worker.setting(CHECKOUTS)?);
        let moving = worker.setting::<Option<(PathBuf, PathBuf)>>(MOVING)?;
        let Some((from, to)) = moving else {
            return Ok(all);
        };
        if !from.exists() && to.is_dir() {
            follow(worker, &from, &to)?;
            all.point(&from, &to);
            all.save(worker)?;
        }
        worker.set_setting(MOVING, &None::<(PathBuf, PathBuf)>)?;
        Ok(all)
    }

    fn point(&mut self, from: &Path, to: &Path) {
        let its = self.0.values_mut().filter(|path| *path == from);
        its.for_each(|path| *path = to.to_owned());
    }
}

pub fn clones_folder(worker: &Worker, home: &Home) -> Result<PathBuf, WorkerError> {
    let chosen = worker.setting::<Option<PathBuf>>(CLONES_TO)?;
    Ok(chosen.unwrap_or_else(|| home.repositories()))
}

fn follow(worker: &Worker, from: &Path, to: &Path) -> Result<(), WorkerError> {
    worker.repo_moves(from, to, || {
        repository::update_relocated_links(from, to);
        Ok(())
    })
}

fn is_in(path: &Path, folder: &Path) -> bool {
    let really = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_owned());
    really(path).parent() == Some(&really(folder))
}

fn repository_at(path: &str, user: &Path) -> Result<PathBuf, RpcError> {
    let path = match path.strip_prefix("~/") {
        Some(rest) => user.join(rest),
        None => PathBuf::from(path),
    };
    repository::top(&path).map_err(|_| {
        let why = format!("{} isn't a git repository", path.display());
        RpcError::new(RpcErrorKind::NotARepository, why)
    })
}

impl LocalDevice {
    pub(super) fn clones_folder(&self) -> Result<PathBuf, String> {
        clones_folder(&self.0.worker, &self.0.home).map_err(error_string)
    }

    fn shown(&self, path: &Path) -> String {
        clones::shown(path, &self.0.user)
    }

    pub(super) fn project_folders(&self, held: &Held) -> BTreeMap<ProjectId, ProjectFolder> {
        let clones = log_error("couldn't read where repos are cloned", self.clones_folder());
        let its = held.checkouts.all().iter();
        let its = its
            .filter(|(id, path)| held.settings.state().projects.contains_key(id) && path.is_dir());
        let own = self.0.home.repositories();
        let its = its.map(|(id, path)| {
            let is_folder = held.settings.state().is_folder(*id);
            let is_with_clones =
                !is_folder && clones.as_ref().is_some_and(|clones| is_in(path, clones));
            let chosen = clones.as_ref().filter(|clones| **clones != own);
            let moves_to = chosen.filter(|_| !is_folder && !is_with_clones);
            let folder = ProjectFolder {
                shown: self.shown(path),
                is_with_clones,
                moves_to: moves_to.map(|to| self.shown(to)),
            };
            (*id, folder)
        });
        its.collect()
    }

    pub(super) fn failed_setups(&self, held: &Held) -> BTreeMap<ProjectId, FailedSetup> {
        if !held.settings.have_been_heard() {
            return held.device_info.current().projects.setups_failed.clone();
        }
        let still_has = |project, script: &str| {
            let its = held.settings.state().projects.get(&project);
            its.is_some_and(|its| its.setup.script.as_deref() == Some(script))
        };
        let failed = self.0.worker.failed_setups(still_has);
        log_error("couldn't read which setups failed", failed).unwrap_or_default()
    }

    pub(super) fn knows_failed_setups(&self) {
        let setups_failed = self.failed_setups(&self.0.held.lock().unwrap());
        self.set_info(|info| info.projects.setups_failed = setups_failed);
    }

    async fn make_ready(&self, folder: &Path) -> Result<(), String> {
        if folder == self.0.home.repositories() {
            return Ok(());
        }
        let (folder, user) = (folder.to_owned(), self.0.user.clone());
        let own = self.0.home.0.clone();
        let ready = move || clones::make_ready(&folder, &user, &own);
        meh_telemetry::blocking(ready).await.map_err(error_string)?
    }

    pub(super) async fn clone_to(
        &self,
        folder: Option<String>,
        move_repos: bool,
    ) -> Result<String, String> {
        let own = self.0.home.repositories();
        let folder = folder.map(|typed| clones::read(&typed, &self.0.user));
        let folder = folder.transpose()?.filter(|folder| *folder != own);
        let (before, to) = (self.clones_folder()?, folder.clone().unwrap_or(own));
        self.make_ready(&to).await?;
        let moves = match move_repos && before != to {
            true => self.whats_in(&before, &to)?,
            false => vec![],
        };
        for (project, path) in &moves {
            self.can_move(*project, path)?;
        }
        self.0
            .worker
            .set_setting(CLONES_TO, &folder)
            .map_err(error_string)?;
        let shown = self.shown(&to);
        self.set_info(|info| info.projects.clones_to = Some(shown.clone()));
        self.match_up(&mut self.0.held.lock().unwrap());
        for (project, path) in moves {
            self.move_repo(project, path).await?;
        }
        Ok(shown)
    }

    fn whats_in(&self, folder: &Path, to: &Path) -> Result<Vec<(ProjectId, PathBuf)>, String> {
        let held = self.0.held.lock().unwrap();
        let its = held.checkouts.all().iter();
        let its = its.filter(|(id, path)| {
            held.settings.state().projects.contains_key(id)
                && !held.settings.state().is_folder(**id)
                && path.is_dir()
                && is_in(path, folder)
        });
        let its = its.filter_map(|(id, path)| Some((*id, to.join(path.file_name()?))));
        Ok(its.collect())
    }

    fn can_move(&self, project: ProjectId, to: &Path) -> Result<PathBuf, String> {
        let from = self.known_checkout(project)?;
        let from = from.ok_or("that project isn't on this device")?;
        let stays = |why: String| {
            format!(
                "couldn't move {} to {}: {why}",
                self.shown(&from),
                self.shown(to)
            )
        };
        match repository::check_relocate(&from, to) {
            Ok(()) => Ok(from),
            Err(why) => Err(stays(why.to_string())),
        }
    }

    async fn move_repo(&self, project: ProjectId, to: PathBuf) -> Result<(), String> {
        let nobody_starts = tokio::time::timeout(STARTS_WITHIN, self.0.repos.stay.write());
        let _nobody_starts = nobody_starts
            .await
            .map_err(|_| "a thread is starting there. Try again in a moment")?;
        let from = self.can_move(project, &to)?;
        let (local_device, shown) = (self.clone(), self.shown(&from));
        let moved = meh_telemetry::blocking(move || {
            let worker = &local_device.0.worker;
            worker
                .set_setting(MOVING, &Some((&from, &to)))
                .map_err(error_string)?;
            let moved = worker.repo_moves(&from, &to, || repository::move_repository(&from, &to));
            if moved.is_ok() {
                let mut held = local_device.0.held.lock().unwrap();
                held.checkouts.point(&from, &to);
                local_device.save_checkouts(&mut held)?;
            }
            worker
                .set_setting(MOVING, &None::<(PathBuf, PathBuf)>)
                .map_err(error_string)?;
            moved.map_err(error_string)
        });
        let moved: Result<(), String> = moved.await.map_err(error_string)?;
        moved.map_err(|why| format!("couldn't move {shown}: {why}"))
    }

    pub(super) async fn use_folder(
        &self,
        project: ProjectId,
        path: Option<String>,
        move_repo: bool,
    ) -> Result<String, String> {
        if self.is_folder(project) {
            return Err("this project is a folder, not a repository".to_owned());
        }
        let now = self.known_checkout(project)?;
        let now = now.ok_or("that project isn't on this device")?;
        let to = match path {
            Some(typed) => clones::read(&typed, &self.0.user)?,
            None => self
                .clones_folder()?
                .join(now.file_name().unwrap_or_default()),
        };
        let shown = self.shown(&to);
        if to == now {
            return Ok(shown);
        }
        let is_empty = repository::is_empty_or_absent(&to).map_err(error_string)?;
        if move_repo || is_empty {
            self.make_ready(to.parent().ok_or("choose a folder")?)
                .await?;
        }
        if move_repo {
            self.move_repo(project, to).await?;
        } else if is_empty {
            let (name, remote) = self.name_and_remote(project)?;
            let remote = remote.ok_or_else(|| {
                format!("{name} has no remote to clone it from, so it can only be moved")
            })?;
            let _one_at_a_time = self.0.repos.cloning.lock().await;
            self.clone_at(remote, to.clone(), ProxyUse::IfTheComputersGitCant)
                .await
                .map_err(|why| format!("couldn't clone {name} to {shown}: {why}"))?;
            self.set_checkout(project, to)?;
        } else {
            self.use_whats_there(project, to).await?;
        }
        Ok(shown)
    }

    async fn use_whats_there(&self, project: ProjectId, to: PathBuf) -> Result<(), String> {
        let (name, its) = self.name_and_remote(project)?;
        let shown = self.shown(&to);
        let user = self.0.user.clone();
        let look = move || {
            let top = repository_at(&to.display().to_string(), &user).map_err(error_string)?;
            let remote = repository::remote(&top);
            Ok::<_, String>((top, remote))
        };
        let (top, remote) = meh_telemetry::blocking(look)
            .await
            .map_err(error_string)??;
        let is_it = match (&its, &remote) {
            (Some(its), Some(remote)) => same_remote(its, remote),
            (its, remote) => its.is_none() && remote.is_none(),
        };
        if !is_it {
            return Err(format!("{shown} isn't {name}"));
        }
        self.set_checkout(project, top)
    }

    fn name_and_remote(&self, project: ProjectId) -> Result<(String, Option<String>), String> {
        let held = self.0.held.lock().unwrap();
        let project = held
            .settings
            .state()
            .projects
            .get(&project)
            .ok_or("no such project")?;
        Ok((project.name.clone(), project.remote.clone()))
    }

    async fn clone_at(&self, remote: String, to: PathBuf, used: ProxyUse) -> Result<(), String> {
        let toward = Toward::Url(remote.clone());
        let git_proxy = self.git_proxy(&self.0.user, toward, used).await;
        let cloned = move || clones::clone(&remote, &to, git_proxy.as_ref());
        meh_telemetry::blocking(cloned)
            .await
            .map_err(error_string)?
    }

    async fn clone_here(
        &self,
        name: &str,
        remote: String,
        used: ProxyUse,
    ) -> Result<PathBuf, String> {
        let folder = self.clones_folder()?;
        if !folder.is_dir() {
            return Err(format!(
                "couldn't clone {name}: {} isn't there anymore. Choose another folder for cloned repos in this \
                 device's settings",
                self.shown(&folder)
            ));
        }
        let own_name = clones::repository_name(&remote, name);
        let (user, address) = (self.0.user.clone(), remote.clone());
        let look =
            move || clones::spot(&FolderGuard::for_home(&user), &folder, &own_name, &address);
        let spot = meh_telemetry::blocking(look).await.map_err(error_string)?;
        let cloned = match spot {
            None => Err("every name for it is taken".to_owned()),
            Some(Spot::Here(path)) => Ok(path),
            Some(Spot::Free(path)) => self
                .clone_at(remote, path.clone(), used)
                .await
                .map(|()| path),
        };
        cloned.map_err(|why| format!("couldn't clone {name} here: {why}"))
    }

    pub(super) fn known_checkout(&self, project: ProjectId) -> Result<Option<PathBuf>, String> {
        let held = self.0.held.lock().unwrap();
        let known = held
            .settings
            .state()
            .projects
            .get(&project)
            .ok_or("no such project")?;
        match held.checkouts.of(project) {
            Some(path) if !path.is_dir() => Err(format!(
                "{} isn't at {} anymore",
                known.name,
                self.shown(path)
            )),
            known => Ok(known.cloned()),
        }
    }

    fn follow_to_where_it_is(&self, project: ProjectId) -> Result<(), String> {
        if self.is_folder(project) {
            return Ok(());
        }
        let (_, its) = self.name_and_remote(project)?;
        let gone = self.0.held.lock().unwrap().checkouts.of(project).cloned();
        let Some(gone) = gone.filter(|path| !path.is_dir()) else {
            return Ok(());
        };
        let trees = self.0.worker.worktrees_of(&gone).map_err(error_string)?;
        let found = self.known_folders()?.look().into_iter();
        let found = found.filter(|found| !found.is_protected);
        let found: Vec<_> = found
            .map(|found| {
                (
                    PathBuf::from(found.repository.path),
                    found.repository.remote,
                )
            })
            .collect();
        let is_it = |path: &Path| habitat::has_any_of(path, &trees).unwrap_or(false);
        if let Some((path, _)) = found.iter().find(|(path, _)| is_it(path)) {
            follow(&self.0.worker, &gone, path).map_err(error_string)?;
            let mut held = self.0.held.lock().unwrap();
            held.checkouts.point(&gone, path);
            return self.save_checkouts(&mut held);
        }
        let is_the_same = |remote: &Option<String>| {
            let both = its.as_deref().zip(remote.as_deref());
            both.is_some_and(|(its, remote)| same_remote(its, remote))
        };
        match found.into_iter().find(|(_, remote)| is_the_same(remote)) {
            Some((path, _)) => self.set_checkout(project, path),
            None => Ok(()),
        }
    }

    pub(super) async fn repo_for(
        &self,
        project: ProjectId,
        parent: Option<ThreadId>,
        used: ProxyUse,
    ) -> Result<PathBuf, String> {
        let repo = self.checkout(project, used).await?;
        let worker = &self.0.worker;
        let parent = parent.filter(|it| worker.project(*it).is_ok_and(|its| its == project));
        match parent {
            Some(parent) => Ok(worker.local(parent).map_err(error_string)?.repo),
            None => Ok(repo),
        }
    }

    async fn checkout(&self, project: ProjectId, used: ProxyUse) -> Result<PathBuf, String> {
        if let Ok(Some(path)) = self.known_checkout(project) {
            return Ok(path);
        }
        let _one_at_a_time = self.0.repos.cloning.lock().await;
        if let Some(path) = self.find_checkout(project).await? {
            return Ok(path);
        }
        let (name, remote) = self.name_and_remote(project)?;
        let remote = remote.ok_or_else(|| format!("{name} isn't on this device"))?;
        let path = self.clone_here(&name, remote, used).await?;
        self.add_checkout(project, path)?;
        let known = self.known_checkout(project)?;
        known.ok_or_else(|| format!("{name} isn't on this device"))
    }

    pub(super) async fn find_checkout(
        &self,
        project: ProjectId,
    ) -> Result<Option<PathBuf>, String> {
        if let Ok(Some(path)) = self.known_checkout(project) {
            return Ok(Some(path));
        }
        let local_device = self.clone();
        meh_telemetry::blocking(move || local_device.follow_to_where_it_is(project))
            .await
            .map_err(error_string)??;
        if let Some(path) = self.known_checkout(project)? {
            return Ok(Some(path));
        }
        let (_, Some(remote)) = self.name_and_remote(project)? else {
            return Ok(None);
        };
        let (local_device, missing) = (self.clone(), [(project, remote)]);
        meh_telemetry::blocking(move || local_device.look_for(&missing))
            .await
            .map_err(error_string)??;
        self.known_checkout(project)
    }

    pub(super) fn set_checkout(&self, project: ProjectId, path: PathBuf) -> Result<(), String> {
        let mut held = self.0.held.lock().unwrap();
        held.checkouts.0.insert(project, path);
        self.save_checkouts(&mut held)
    }

    pub(super) fn add_checkout(&self, project: ProjectId, path: PathBuf) -> Result<(), String> {
        let mut held = self.0.held.lock().unwrap();
        if held.checkouts.of(project).is_some() {
            return Ok(());
        }
        held.checkouts.0.insert(project, path);
        self.save_checkouts(&mut held)
    }

    fn save_checkouts(&self, held: &mut Held) -> Result<(), String> {
        held.checkouts.save(&self.0.worker).map_err(error_string)?;
        self.match_up(held);
        Ok(())
    }

    pub(super) fn look_for(&self, missing: &[(ProjectId, String)]) -> Result<(), String> {
        for found in self.known_folders()?.look() {
            let FoundRepository { path, remote, .. } = found.repository;
            let Some(remote) = remote else { continue };
            for (project, its) in missing {
                if same_remote(&remote, its) {
                    self.add_checkout(*project, PathBuf::from(&path))?;
                }
            }
        }
        Ok(())
    }

    pub(super) async fn use_checkout(
        &self,
        project: ProjectId,
        path: String,
    ) -> Result<(), String> {
        let user = self.0.user.clone();
        if self.is_folder(project) {
            let folder = clones::read(&path, &user)?;
            if !folder.is_dir() {
                return Err(format!("{} isn't a folder", clones::shown(&folder, &user)));
            }
            return self.set_checkout(project, folder);
        }
        let top = meh_telemetry::blocking(move || repository_at(&path, &user));
        let top = top.await.map_err(error_string)?.map_err(error_string)?;
        self.set_checkout(project, top)
    }

    pub(super) async fn look_at_folder(&self, path: String) -> Result<SeenFolder, RpcError> {
        let user = self.0.user.clone();
        if let Ok(read) = clones::read(&path, &user)
            && let Some((id, name)) = self.uses_folder(&read)
        {
            return Ok(SeenFolder {
                path: read.display().to_string(),
                repository: KnownProject {
                    name,
                    remote: None,
                    is_for_chats: false,
                    is_folder: true,
                },
                used_for: Some(id),
                icon: None,
            });
        }
        let looking = meh_telemetry::blocking(move || {
            let top = repository_at(&path, &user)?;
            let remote = repository::remote(&top);
            Ok::<_, RpcError>((top, remote))
        });
        let (top, remote) = looking.await.map_err(error_string)??;
        self.refuse_files_without_a_commit(&top).await?;
        let name = top.file_name().unwrap_or(top.as_os_str());
        let name = name.to_string_lossy().into_owned();
        let used_for = {
            let held = self.0.held.lock().unwrap();
            let is_live = |id: &ProjectId| held.settings.state().projects.contains_key(id);
            let mut checkouts = held.checkouts.all().iter();
            checkouts
                .find(|(id, path)| **path == top && is_live(id))
                .map(|(id, _)| *id)
        };
        let icon = if used_for.is_none() {
            let at = top.clone();
            let scan = meh_telemetry::blocking(move || {
                repository::project_icon::find_in_repo(&at, std::time::Duration::from_secs(2))
            });
            tokio::time::timeout(std::time::Duration::from_secs(2), scan)
                .await
                .ok()
                .and_then(|res| res.ok())
                .flatten()
                .map(|drawn| drawn.png)
        } else {
            None
        };
        Ok(SeenFolder {
            path: top.display().to_string(),
            repository: KnownProject {
                name,
                remote,
                is_for_chats: false,
                is_folder: false,
            },
            used_for,
            icon,
        })
    }

    pub(in crate::local_device) async fn find_project_icon(
        &self,
        project: ProjectId,
    ) -> Result<Option<Bytes>, String> {
        if self.is_for_chats(project) {
            return Ok(None);
        }
        let path = if self.is_folder(project) {
            self.known_checkout(project)?
        } else {
            self.find_checkout(project).await?
        };
        let Some(path) = path else {
            return Err("that project isn't on this device".to_owned());
        };
        let scan = meh_telemetry::blocking(move || {
            repository::project_icon::find_in_repo(&path, std::time::Duration::from_secs(4))
        });
        let found = match tokio::time::timeout(std::time::Duration::from_secs(5), scan).await {
            Ok(result) => result.map_err(error_string)?,
            Err(_) => None,
        };
        Ok(found.map(|drawn| drawn.png))
    }
}
