use super::{LocalDevice, clones, error_string};
use crate::{
    habitat,
    repository::{self, FoundInFolder},
};
use meh_link::{
    api::{MadeProject, Unstarted, gateway_rpc::MakeProject},
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::id::ProjectId;
use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};

const MOST_NAMES: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ground {
    Nothing,
    Folder,
    Repository,
}

struct Places {
    user: PathBuf,
    own: PathBuf,
    clones: PathBuf,
}

impl Places {
    fn shown(&self, path: &Path) -> String {
        clones::shown(path, &self.user)
    }

    fn ground(&self, path: &Path) -> Result<Ground, String> {
        let shown = self.shown(path);
        if self.user.starts_with(path) {
            return Err(format!("{shown} is too much for one project"));
        }
        if path.starts_with(&self.own) && path.parent() != Some(&*self.clones) {
            return Err(format!("{shown} is where meh keeps its own files"));
        }
        match path.metadata() {
            Ok(is) if !is.is_dir() => Err(format!("{shown} isn't a folder")),
            Ok(_) => self.ground_in(path),
            Err(error) if error.kind() == ErrorKind::NotFound => {
                let mut above = path.ancestors().skip(1);
                let above = above.find(|at| at.exists()).unwrap_or(Path::new("/"));
                if !above.is_dir() {
                    return Err(format!("{} isn't a folder", self.shown(above)));
                }
                self.refuse_inside_another(path, repository::top(above).ok().as_deref())?;
                Ok(Ground::Nothing)
            }
            Err(error) if error.kind() == ErrorKind::NotADirectory => {
                Err(format!("{shown} is below something that isn't a folder"))
            }
            Err(error) => Err(format!("couldn't look at {shown}: {error}")),
        }
    }

    fn ground_in(&self, folder: &Path) -> Result<Ground, String> {
        let is_its_own = folder.join(".git").symlink_metadata().is_ok();
        match repository::top(folder) {
            Ok(_) if is_its_own && repository::has_no_commits(folder) => Ok(Ground::Repository),
            Ok(_) if is_its_own => Err(format!("{} is a repository already", self.shown(folder))),
            Ok(top) => {
                self.refuse_inside_another(folder, Some(&top))?;
                Ok(Ground::Folder)
            }
            Err(error) if is_its_own => Err(error.to_string()),
            Err(_) => Ok(Ground::Folder),
        }
    }

    fn refuse_inside_another(&self, path: &Path, top: Option<&Path>) -> Result<(), String> {
        let user = self.user.canonicalize();
        let user = user.as_deref().unwrap_or(&self.user);
        match top.filter(|top| !user.starts_with(top)) {
            Some(top) => Err(format!(
                "{} is inside another repository, {}",
                self.shown(path),
                self.shown(top)
            )),
            None => Ok(()),
        }
    }
}

fn folder_name(project: &str) -> String {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    if !project.contains(|c: char| c.is_ascii_alphanumeric()) {
        "project".to_owned()
    } else if project.chars().all(is_plain) && !project.starts_with(['.', '-']) {
        project.to_owned()
    } else {
        habitat::slug(project)
    }
}

fn make_a_folder_called(name: &str, within: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(within).map_err(error_string)?;
    for n in 1..=MOST_NAMES {
        let path = within.join(match n {
            1 => name.to_owned(),
            n => format!("{name}-{n}"),
        });
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    Err("every name for it is taken".to_owned())
}

fn start(folder: &Path, ground: Ground, with_files: bool) -> Result<(), String> {
    let begin = || {
        if ground != Ground::Repository {
            repository::init(folder)?;
        }
        repository::make_the_first_commit(folder, with_files)
    };
    let begun = begin();
    if begun.is_err() && ground != Ground::Repository {
        let _ = std::fs::remove_dir_all(folder.join(".git"));
    }
    if begun.is_err() && ground == Ground::Nothing {
        let _ = std::fs::remove_dir(folder);
    }
    begun.map_err(error_string)
}

impl LocalDevice {
    fn places_for_new(&self) -> Places {
        Places {
            user: self.0.user.clone(),
            own: self.0.home.0.clone(),
            clones: self.0.home.repositories(),
        }
    }

    pub(super) fn uses_folder(&self, path: &Path) -> Option<(ProjectId, String)> {
        let held = self.0.held.lock().unwrap();
        let mut checkouts = held.checkouts.all().iter().filter(|(_, at)| *at == path);
        checkouts.find_map(|(id, _)| {
            let project = held.settings.state().projects.get(id)?;
            project.is_folder.then(|| (*id, project.name.clone()))
        })
    }

    fn uses(&self, path: &Path) -> Option<(ProjectId, String)> {
        let held = self.0.held.lock().unwrap();
        let mut checkouts = held.checkouts.all().iter().filter(|(_, at)| *at == path);
        checkouts
            .find_map(|(id, _)| Some((*id, held.settings.state().projects.get(id)?.name.clone())))
    }

    async fn look_on(&self, path: PathBuf) -> Result<(Ground, Unstarted), String> {
        let places = self.places_for_new();
        let shown = places.shown(&path);
        if let Some((_, name)) = self.uses(&path) {
            return Err(format!("{name} is already at {shown}"));
        }
        let at = path.clone();
        let ground = meh_telemetry::blocking(move || places.ground(&at));
        let ground = ground.await.map_err(error_string)??;
        let (files, has_repositories) = match ground {
            Ground::Nothing => (None, false),
            Ground::Folder | Ground::Repository => {
                let found = repository::loose_files(&path, ground == Ground::Repository)
                    .await
                    .map_err(|error| format!("couldn't look in {shown}: {error}"))?;
                match found {
                    FoundInFolder::Empty => (None, false),
                    FoundInFolder::Files(files) => (Some(files), false),
                    FoundInFolder::HasRepositories => (None, true),
                }
            }
        };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let unstarted = Unstarted {
            name: name.into_owned(),
            path: path.display().to_string(),
            shown,
            is_there: ground != Ground::Nothing,
            files,
            has_repositories,
        };
        Ok((ground, unstarted))
    }

    pub(super) async fn look_for_new(&self, path: &str) -> Result<Unstarted, String> {
        let path = clones::read(path, &self.0.user)?;
        Ok(self.look_on(path).await?.1)
    }

    pub(super) async fn refuse_files_without_a_commit(&self, top: &Path) -> Result<(), RpcError> {
        if self.uses(top).is_some() {
            return Ok(());
        }
        let at = top.to_owned();
        let is_new = move || repository::has_no_commits(&at) && repository::remote(&at).is_none();
        if !meh_telemetry::blocking(is_new)
            .await
            .map_err(error_string)?
        {
            return Ok(());
        }
        let files = repository::loose_files(top, true).await;
        if matches!(files, Ok(FoundInFolder::Empty)) {
            return Ok(());
        }
        let shown = clones::shown(top, &self.0.user);
        let why = format!("{shown} has files, but no commit yet");
        Err(RpcError::new(RpcErrorKind::NotARepository, why))
    }

    pub(super) async fn make_project(&self, make: MakeProject) -> Result<MadeProject, String> {
        let _one_at_a_time = self.0.making.lock().await;
        let made_before = self
            .0
            .held
            .lock()
            .unwrap()
            .checkouts
            .of(make.project)
            .cloned();
        if let Some(path) = made_before {
            let at = path.clone();
            let is_folder = meh_telemetry::blocking(move || {
                !at.join(".git").exists() || repository::has_no_commits(&at)
            })
            .await
            .map_err(error_string)?;
            return Ok(MadeProject {
                path: path.display().to_string(),
                is_folder,
            });
        }
        let name = make.name;
        let (path, is_folder) = match make.path {
            None => {
                let within = self.clones_folder()?;
                let folder = folder_name(&name);
                let path = meh_telemetry::blocking(move || {
                    let path = make_a_folder_called(&folder, &within)?;
                    start(&path, Ground::Nothing, false)?;
                    repository::top(&path).map_err(error_string)
                })
                .await;
                (path, false)
            }
            Some(path) => {
                let path = clones::read(&path, &self.0.user)?;
                let (ground, is) = self.look_on(path.clone()).await?;
                if is.has_repositories {
                    if make.commit.is_some() {
                        return Err(format!("the files in {} just changed", is.shown));
                    }
                    self.set_checkout(make.project, path.clone())?;
                    return Ok(MadeProject {
                        path: path.display().to_string(),
                        is_folder: true,
                    });
                }
                let mark = is.files.and_then(|files| files.mark);
                let with_files = make.commit.is_some();
                if with_files && make.commit != mark {
                    return Err(format!("the files in {} just changed", is.shown));
                }
                let path = meh_telemetry::blocking(move || {
                    if ground == Ground::Nothing {
                        std::fs::create_dir_all(&path).map_err(error_string)?;
                    }
                    start(&path, ground, with_files)?;
                    repository::top(&path).map_err(error_string)
                })
                .await;
                (path, false)
            }
        };
        let path = path.map_err(error_string)?;
        let path = path.map_err(|why: String| format!("couldn't start {name}: {why}"))?;
        self.set_checkout(make.project, path.clone())?;
        Ok(MadeProject {
            path: path.display().to_string(),
            is_folder,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_named_after_its_project() {
        for (project, folder) in [
            ("api", "api"),
            ("My App!", "my-app"),
            ("web.js", "web.js"),
            ("..", "project"),
            (".hidden", "hidden"),
            ("日本", "project"),
            ("a:b", "a-b"),
        ] {
            assert_eq!(folder_name(project), folder, "{project}");
        }
    }
}
