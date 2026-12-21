use super::{
    Desk,
    guarded::{Chosen, Guard, Way},
};
use crate::{
    habitat::{
        LARGEST_TAKEN_OUT, NotTaken, Question, Taken, cant_show, in_wsl, read_file, shown,
        without_line,
    },
    words::say,
};
use meh_link::{
    answer::{Failure, FailureKind},
    size::words,
};
use meh_proto::{
    folder::{File, Look, Place},
    id::ThreadId,
};
use std::path::{Path, PathBuf};
use url::Url;

const OUTSIDE: &str = "that's outside this thread's folder";
const GONE: &str = "that file is gone";
const GUARDED: &str = "macOS keeps that folder private, so meh can't open it";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Is {
    InTheFolder,
    Given,
    Named,
}

pub(super) struct Linked {
    place: Place,
    is: Is,
}

impl Linked {
    pub fn path(&self) -> &str {
        &self.place.path
    }
}

fn why_not(why: NotTaken) -> Failure {
    match why {
        NotTaken::IsMissing => Failure::new(FailureKind::Gone, GONE),
        NotTaken::IsAFolder => "that's a folder".into(),
        NotTaken::IsNoFile => "that isn't a file".into(),
        NotTaken::IsTooBig => {
            let most = words(LARGEST_TAKEN_OUT);
            format!("at most {most} can come out of a sandbox").into()
        }
    }
}

fn is_a_file(path: PathBuf) -> Result<Taken, Failure> {
    match path.metadata() {
        Ok(is) if is.is_file() => Ok(Taken::At(path)),
        Ok(is) if is.is_dir() => Err(why_not(NotTaken::IsAFolder)),
        Ok(_) => Err(why_not(NotTaken::IsNoFile)),
        Err(_) => Err(why_not(NotTaken::IsMissing)),
    }
}

fn openable(user: &Path, path: &Path) -> Result<PathBuf, Failure> {
    if !cfg!(target_os = "macos") {
        return Ok(path.to_owned());
    }
    match Guard::of(user).way_to(path, &Chosen::NOTHING) {
        Way::Open(path) => Ok(path),
        Way::Guarded => Err(GUARDED.into()),
        Way::Nowhere => Err(why_not(NotTaken::IsMissing)),
    }
}

impl Desk {
    pub(super) async fn linked(&self, thread: ThreadId, link: &str) -> Result<Linked, Failure> {
        let whole = std::iter::once((link, None));
        let ways = whole.chain(without_line(link).map(|(path, line)| (path, Some(line))));
        let ways: Vec<_> = ways.collect();
        let place = |path: &str, line| Place {
            path: path.to_owned(),
            line,
            saves: None,
        };
        for (path, line) in &ways {
            if self.was_given(thread, path)? {
                let place = place(path, *line);
                let is = Is::Given;
                return Ok(Linked { place, is });
            }
        }
        let local = self.worker().local(thread).map_err(say)?;
        if !local.removed {
            let habitat = self.worker().habitat_of(thread, &local);
            let link = link.to_owned();
            let found = habitat.ask(Question::Folder(Look::Find { link })).await;
            let found = serde_json::from_value(found.map_err(say)?).map_err(say)?;
            if let Some(place) = found {
                let is = Is::InTheFolder;
                return Ok(Linked { place, is });
            }
        }
        let folder = self.worker().habitat_of(thread, &local).runs_in();
        for (path, line) in ways.iter().rev() {
            let is_named = self.worker().names(thread, path).map_err(say)?;
            if is_named && !Path::new(path).starts_with(&folder) {
                let place = place(path, *line);
                let is = Is::Named;
                return Ok(Linked { place, is });
            }
        }
        Err(match local.removed {
            true => Failure::new(FailureKind::Gone, "its folder is gone"),
            false => OUTSIDE.into(),
        })
    }

    fn was_given(&self, thread: ThreadId, path: &str) -> Result<bool, Failure> {
        let path = in_wsl(path).unwrap_or_else(|| path.to_owned());
        let Ok(uri) = Url::from_file_path(path) else {
            return Ok(false);
        };
        Ok(self.worker().has_link(thread, uri.as_str()).map_err(say)?)
    }

    pub(super) async fn take(&self, thread: ThreadId, linked: &Linked) -> Result<Taken, Failure> {
        let path = &linked.place.path;
        let on_it = in_wsl(path).unwrap_or_else(|| path.clone());
        if linked.is == Is::Given {
            return is_a_file(on_it.into());
        }
        let habitat = self.worker().habitat(thread).map_err(say)?;
        let is_sandboxed = self.worker().is_sandboxed(thread).map_err(say)?;
        if linked.is == Is::Named && !is_sandboxed {
            let user = self.0.user.clone();
            let path = match on_it.strip_prefix("~/") {
                Some(rest) => user.join(rest),
                None => habitat.runs_in().join(on_it),
            };
            let opened = move || is_a_file(openable(&user, &path)?);
            return meh_telemetry::blocking(opened).await.map_err(say)?;
        }
        let taken = habitat.take_out(on_it).await.map_err(say)?;
        taken.map_err(why_not)
    }

    pub(super) async fn finds(&self, thread: ThreadId, link: &str) -> Result<Place, Failure> {
        let linked = self.linked(thread, link).await?;
        if linked.is == Is::InTheFolder {
            return Ok(linked.place);
        }
        let taken = self.take(thread, &linked).await?;
        let looks = move || match taken {
            Taken::At(path) => cant_show(&path),
            Taken::Copied(bytes) => {
                let size = bytes.len() as u64;
                (!matches!(shown(bytes), File::Text(_))).then_some(size)
            }
        };
        let saves = meh_telemetry::blocking(looks).await.map_err(say)?;
        Ok(Place {
            saves,
            ..linked.place
        })
    }

    pub(super) async fn reads_elsewhere(
        &self,
        thread: ThreadId,
        path: &str,
    ) -> Result<Option<File>, Failure> {
        let linked = self.linked(thread, path).await?;
        if linked.is == Is::InTheFolder {
            return Ok(None);
        }
        let read = match self.take(thread, &linked).await? {
            Taken::At(path) => {
                let read = meh_telemetry::blocking(move || read_file(&path));
                read.await.map_err(say)??
            }
            Taken::Copied(bytes) => shown(bytes),
        };
        Ok(Some(read))
    }
}
