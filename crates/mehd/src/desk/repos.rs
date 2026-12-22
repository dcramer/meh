use super::{
    Desk, Held, Toward,
    clones::{self, Spot},
    guarded::Guard,
    repository_at, say,
};
use crate::{
    habitat,
    home::Home,
    log_error, repository,
    worker::{Worker, WorkerError},
};
use meh_link::{
    api::projects::{FailedSetup, ProjectFolder},
    shared::same_remote,
};
use meh_proto::id::{ProjectId, ThreadId};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

const CLONES_TO: &str = "clones-to";
pub const CHECKOUTS: &str = "checkouts";
const MOVING: &str = "repo-moving";
const STARTS_WITHIN: Duration = Duration::from_secs(10);

type Checkouts = BTreeMap<ProjectId, PathBuf>;

pub fn clones_folder(worker: &Worker, home: &Home) -> Result<PathBuf, WorkerError> {
    let chosen = worker.setting::<Option<PathBuf>>(CLONES_TO)?;
    Ok(chosen.unwrap_or_else(|| home.repositories()))
}

pub fn checkouts(worker: &Worker) -> Result<Checkouts, WorkerError> {
    let mut all: Checkouts = worker.setting(CHECKOUTS)?;
    let moving = worker.setting::<Option<(PathBuf, PathBuf)>>(MOVING)?;
    let Some((from, to)) = moving else {
        return Ok(all);
    };
    if !from.exists() && to.is_dir() {
        follow(worker, &from, &to)?;
        point(&mut all, &from, &to);
        worker.set_setting(CHECKOUTS, &all)?;
    }
    worker.set_setting(MOVING, &None::<(PathBuf, PathBuf)>)?;
    Ok(all)
}

fn follow(worker: &Worker, from: &Path, to: &Path) -> Result<(), WorkerError> {
    worker.repo_moves(from, to, || {
        repository::was_moved(from, to);
        Ok(())
    })
}

fn point(checkouts: &mut Checkouts, from: &Path, to: &Path) {
    let its = checkouts.values_mut().filter(|path| *path == from);
    its.for_each(|path| *path = to.to_owned());
}

fn is_in(path: &Path, folder: &Path) -> bool {
    let really = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_owned());
    really(path).parent() == Some(&really(folder))
}

impl Desk {
    pub(super) fn clones_folder(&self) -> Result<PathBuf, String> {
        clones_folder(&self.0.worker, &self.0.home).map_err(say)
    }

    fn shown(&self, path: &Path) -> String {
        clones::shown(path, &self.0.user)
    }

    pub(super) fn project_folders(&self, held: &Held) -> BTreeMap<ProjectId, ProjectFolder> {
        let clones = log_error("couldn't read where repos are cloned", self.clones_folder());
        let its = held.checkouts.iter();
        let its = its.filter(|(id, path)| held.state.projects.contains_key(id) && path.is_dir());
        let own = self.0.home.repositories();
        let its = its.map(|(id, path)| {
            let is_folder = held.state.is_folder(*id);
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
        if !held.has_heard_the_state {
            return held.info.projects.setups_failed.clone();
        }
        let still_has = |project, script: &str| {
            let its = held.state.projects.get(&project);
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
        meh_telemetry::blocking(ready).await.map_err(say)?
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
        self.0.worker.set_setting(CLONES_TO, &folder).map_err(say)?;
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
        let its = held.checkouts.iter();
        let its = its.filter(|(id, path)| {
            held.state.projects.contains_key(id)
                && !held.state.is_folder(**id)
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
        match repository::can_move(&from, to) {
            Ok(()) => Ok(from),
            Err(why) => Err(stays(why.to_string())),
        }
    }

    async fn move_repo(&self, project: ProjectId, to: PathBuf) -> Result<(), String> {
        let nobody_starts = tokio::time::timeout(STARTS_WITHIN, self.0.repos_stay.write());
        let _nobody_starts = nobody_starts
            .await
            .map_err(|_| "a thread is starting there. Try again in a moment")?;
        let from = self.can_move(project, &to)?;
        let (desk, shown) = (self.clone(), self.shown(&from));
        let moved = meh_telemetry::blocking(move || {
            let worker = &desk.0.worker;
            worker
                .set_setting(MOVING, &Some((&from, &to)))
                .map_err(say)?;
            let moved = worker.repo_moves(&from, &to, || repository::move_to(&from, &to));
            if moved.is_ok() {
                let mut held = desk.0.held.lock().unwrap();
                point(&mut held.checkouts, &from, &to);
                desk.save_checkouts(&mut held)?;
            }
            worker
                .set_setting(MOVING, &None::<(PathBuf, PathBuf)>)
                .map_err(say)?;
            moved.map_err(say)
        });
        let moved: Result<(), String> = moved.await.map_err(say)?;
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
        let is_free = repository::is_free(&to).map_err(say)?;
        if move_repo || is_free {
            self.make_ready(to.parent().ok_or("choose a folder")?)
                .await?;
        }
        if move_repo {
            self.move_repo(project, to).await?;
        } else if is_free {
            let (name, remote) = self.name_and_remote(project)?;
            let remote = remote.ok_or_else(|| {
                format!("{name} has no remote to clone it from, so it can only be moved")
            })?;
            let _one_at_a_time = self.0.cloning.lock().await;
            self.clone_at(remote, to.clone())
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
            let top = repository_at(&to.display().to_string(), &user).map_err(say)?;
            let remote = repository::remote(&top);
            Ok::<_, String>((top, remote))
        };
        let (top, remote) = meh_telemetry::blocking(look).await.map_err(say)??;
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
        let project = held.state.projects.get(&project).ok_or("no such project")?;
        Ok((project.name.clone(), project.remote.clone()))
    }

    async fn clone_at(&self, remote: String, to: PathBuf) -> Result<(), String> {
        let toward = Toward::Url(remote.clone());
        let passage = self.passage(&self.0.user, toward).await;
        let cloned = move || clones::clone(&remote, &to, passage.as_ref());
        meh_telemetry::blocking(cloned).await.map_err(say)?
    }

    async fn clone_here(&self, name: &str, remote: String) -> Result<PathBuf, String> {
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
        let look = move || clones::spot(&Guard::of(&user), &folder, &own_name, &address);
        let spot = meh_telemetry::blocking(look).await.map_err(say)?;
        let cloned = match spot {
            None => Err("every name for it is taken".to_owned()),
            Some(Spot::Here(path)) => Ok(path),
            Some(Spot::Free(path)) => self.clone_at(remote, path.clone()).await.map(|()| path),
        };
        cloned.map_err(|why| format!("couldn't clone {name} here: {why}"))
    }

    pub(super) fn known_checkout(&self, project: ProjectId) -> Result<Option<PathBuf>, String> {
        let held = self.0.held.lock().unwrap();
        let known = held.state.projects.get(&project).ok_or("no such project")?;
        match held.checkouts.get(&project) {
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
        let gone = self.0.held.lock().unwrap().checkouts.get(&project).cloned();
        let Some(gone) = gone.filter(|path| !path.is_dir()) else {
            return Ok(());
        };
        let trees = self.0.worker.worktrees_of(&gone).map_err(say)?;
        let found = self.known_folders()?.look().into_iter();
        let found = found.filter(|found| !found.is_guarded);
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
            follow(&self.0.worker, &gone, path).map_err(say)?;
            let mut held = self.0.held.lock().unwrap();
            point(&mut held.checkouts, &gone, path);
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
    ) -> Result<PathBuf, String> {
        let repo = self.checkout(project).await?;
        let worker = &self.0.worker;
        let parent = parent.filter(|it| worker.project(*it).is_ok_and(|its| its == project));
        match parent {
            Some(parent) => Ok(worker.local(parent).map_err(say)?.repo),
            None => Ok(repo),
        }
    }

    async fn checkout(&self, project: ProjectId) -> Result<PathBuf, String> {
        if let Ok(Some(path)) = self.known_checkout(project) {
            return Ok(path);
        }
        let _one_at_a_time = self.0.cloning.lock().await;
        if let Some(path) = self.find_checkout(project).await? {
            return Ok(path);
        }
        let (name, remote) = self.name_and_remote(project)?;
        let remote = remote.ok_or_else(|| format!("{name} isn't on this device"))?;
        let path = self.clone_here(&name, remote).await?;
        self.add_checkout(project, path)?;
        let used = self.known_checkout(project)?;
        used.ok_or_else(|| format!("{name} isn't on this device"))
    }

    pub(super) async fn find_checkout(
        &self,
        project: ProjectId,
    ) -> Result<Option<PathBuf>, String> {
        if let Ok(Some(path)) = self.known_checkout(project) {
            return Ok(Some(path));
        }
        let desk = self.clone();
        meh_telemetry::blocking(move || desk.follow_to_where_it_is(project))
            .await
            .map_err(say)??;
        if let Some(path) = self.known_checkout(project)? {
            return Ok(Some(path));
        }
        let (_, Some(remote)) = self.name_and_remote(project)? else {
            return Ok(None);
        };
        let (desk, missing) = (self.clone(), [(project, remote)]);
        meh_telemetry::blocking(move || desk.look_for(&missing))
            .await
            .map_err(say)??;
        self.known_checkout(project)
    }

    pub(super) fn set_checkout(&self, project: ProjectId, path: PathBuf) -> Result<(), String> {
        let mut held = self.0.held.lock().unwrap();
        held.checkouts.insert(project, path);
        self.save_checkouts(&mut held)
    }

    pub(super) fn add_checkout(&self, project: ProjectId, path: PathBuf) -> Result<(), String> {
        let mut held = self.0.held.lock().unwrap();
        if held.checkouts.contains_key(&project) {
            return Ok(());
        }
        held.checkouts.insert(project, path);
        self.save_checkouts(&mut held)
    }

    pub(super) fn save_checkouts(&self, held: &mut Held) -> Result<(), String> {
        let worker = &self.0.worker;
        worker
            .set_setting(CHECKOUTS, &held.checkouts)
            .map_err(say)?;
        self.match_up(held);
        Ok(())
    }
}
