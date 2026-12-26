use super::{
    Outpost,
    guarded::{Chosen, Guard, Way},
};
use crate::{
    formatting::error_string,
    habitat::{
        ExportError, ExportLimits, ExportedFile, LARGEST_SHOWN, Question, cant_show, expand_home,
        in_wsl, is_external_spelling, is_procfs, read_file, sniff_mime, within, without_line,
    },
};
use meh_link::answer::{Failure, FailureKind};
use meh_proto::{
    cards::mime_of,
    folder::{File, Look, Place},
    id::ThreadId,
};
use std::path::{Path, PathBuf};
use url::Url;

const OUTSIDE: &str = "that's outside this thread's folder";
const SECRET: &str = "that's a key you gave it, which meh doesn't show";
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

pub(super) fn why_not(why: ExportError) -> Failure {
    match why {
        ExportError::IsMissing => Failure::new(FailureKind::Gone, GONE),
        ExportError::IsAFolder => "that's a folder".into(),
        ExportError::IsNoFile => "that isn't a file".into(),
        ExportError::IsASecret => SECRET.into(),
        why => why.describe("that").into(),
    }
}

const DENIED_HOME_PATHS: &[&str] = &[
    ".ssh",
    ".aws",
    ".gnupg",
    ".netrc",
    ".npmrc",
    ".pypirc",
    ".git-credentials",
    ".config/gh",
    ".config/gcloud",
    ".docker/config.json",
    ".kube/config",
];

fn is_under(path: &Path, root: &Path) -> bool {
    let real_root = root.canonicalize().ok();
    let real_path = path.canonicalize().ok();
    fn strip(x: &Path) -> &Path {
        x.strip_prefix("/System/Volumes/Data").unwrap_or(x)
    }
    let check = |p: &Path, r: &Path| {
        if cfg!(target_os = "macos") {
            let p = strip(p).to_string_lossy().to_lowercase();
            let r = strip(r).to_string_lossy().to_lowercase();
            p == r || p.starts_with(&format!("{r}/"))
        } else {
            p.starts_with(r)
        }
    };
    check(path, root)
        || real_root.as_deref().is_some_and(|r| check(path, r))
        || real_path.as_deref().is_some_and(|p| check(p, root))
        || real_path
            .as_deref()
            .zip(real_root.as_deref())
            .is_some_and(|(p, r)| check(p, r))
}

fn is_a_file(path: PathBuf) -> Result<ExportedFile, Failure> {
    if is_procfs(&path) || path.canonicalize().is_ok_and(|real| is_procfs(&real)) {
        return Err(why_not(ExportError::IsNoFile));
    }
    match path.metadata() {
        Ok(is) if is.is_file() => Ok(ExportedFile::in_place(path)),
        Ok(is) if is.is_dir() => Err(why_not(ExportError::IsAFolder)),
        Ok(_) => Err(why_not(ExportError::IsNoFile)),
        Err(_) => Err(why_not(ExportError::IsMissing)),
    }
}

fn openable(user: &Path, path: &Path) -> Result<PathBuf, Failure> {
    if !cfg!(target_os = "macos") {
        return Ok(path.to_owned());
    }
    match Guard::of(user).way_to(path, &Chosen::NOTHING) {
        Way::Open(path) => Ok(path),
        Way::Guarded => Err(GUARDED.into()),
        Way::Nowhere => Err(why_not(ExportError::IsMissing)),
    }
}

impl Outpost {
    pub(super) async fn linked(&self, thread: ThreadId, link: &str) -> Result<Linked, Failure> {
        let whole = std::iter::once((link, None));
        let ways = whole.chain(without_line(link).map(|(path, line)| (path, Some(line))));
        let ways: Vec<_> = ways.collect();
        let place = |path: &str, line| Place {
            path: path.to_owned(),
            line,
            saves: None,
            mime: None,
        };
        for (path, line) in &ways {
            if self.was_given(thread, path)? {
                let place = place(path, *line);
                let is = Is::Given;
                return Ok(Linked { place, is });
            }
        }
        let local = self.worker().local(thread).map_err(error_string)?;
        if !local.removed {
            let habitat = self.worker().habitat_of(thread, &local);
            let link = link.to_owned();
            let found = habitat.ask(Question::Folder(Look::Find { link })).await;
            let found =
                serde_json::from_value(found.map_err(error_string)?).map_err(error_string)?;
            if let Some(place) = found {
                let is = Is::InTheFolder;
                return Ok(Linked { place, is });
            }
        }
        let folder = self.worker().habitat_of(thread, &local).runs_in();
        for (path, line) in ways.iter().rev() {
            if !is_external_spelling(path) {
                continue;
            }
            let is_named = self.worker().names(thread, path).map_err(error_string)?;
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

    fn is_denied_named_path(&self, path: &Path) -> bool {
        if is_procfs(path) || self.holds_a_secret_at(path) || is_under(path, &self.home().0) {
            return true;
        }
        let user = &self.0.user;
        DENIED_HOME_PATHS
            .iter()
            .any(|denied| is_under(path, &user.join(denied)))
    }

    fn file_at(
        &self,
        thread: ThreadId,
        path: PathBuf,
        is_named: bool,
    ) -> Result<ExportedFile, Failure> {
        if self.holds_a_secret_at(&path) {
            return Err(why_not(ExportError::IsASecret));
        }
        let canonical = path
            .canonicalize()
            .map_err(|_| why_not(ExportError::IsMissing))?;
        if self.holds_a_secret_at(&canonical) {
            return Err(why_not(ExportError::IsASecret));
        }
        if is_named {
            if self.is_denied_named_path(&canonical) || self.is_denied_named_path(&path) {
                return Err(OUTSIDE.into());
            }
        } else if is_under(&canonical, &self.home().0)
            && !is_under(&canonical, &self.home().files().of(thread))
            && !is_under(&canonical, &self.home().worktrees())
            && !is_under(&canonical, &self.home().chats())
        {
            return Err(OUTSIDE.into());
        }
        is_a_file(canonical)
    }

    pub(super) fn holds_a_secret_at(&self, path: &Path) -> bool {
        self.home().files().holds_a_secret_at(path)
    }

    fn was_given(&self, thread: ThreadId, path: &str) -> Result<bool, Failure> {
        let path = in_wsl(path).unwrap_or_else(|| path.to_owned());
        let Ok(uri) = Url::from_file_path(path) else {
            return Ok(false);
        };
        Ok(self
            .worker()
            .has_link(thread, uri.as_str())
            .map_err(error_string)?)
    }

    pub(super) async fn take(
        &self,
        thread: ThreadId,
        linked: &Linked,
        most_bytes: u64,
    ) -> Result<Result<ExportedFile, ExportError>, Failure> {
        let path = &linked.place.path;
        let on_it = in_wsl(path).unwrap_or_else(|| path.clone());
        if linked.is == Is::Given {
            return self.file_at(thread, on_it.into(), false).map(Ok);
        }
        let is_sandboxed = self.worker().is_sandboxed(thread).map_err(error_string)?;
        if linked.is == Is::Named && !is_sandboxed {
            let user = self.0.user.clone();
            let folder = self
                .worker()
                .habitat(thread)
                .map_err(error_string)?
                .runs_in();
            let expanded = expand_home(Some(&user), &on_it);
            let path = match expanded.is_absolute() {
                true => expanded,
                false => folder.join(expanded),
            };
            let outpost = self.clone();
            let opened = move || {
                let resolved = openable(&user, &path)?;
                let in_worktree = is_under(&resolved, &folder);
                if in_worktree {
                    let root = folder.canonicalize().unwrap_or_else(|_| folder.clone());
                    let rel = resolved
                        .strip_prefix(&folder)
                        .or_else(|_| resolved.strip_prefix(&root))
                        .ok()
                        .and_then(|rel| rel.to_str());
                    match rel {
                        Some(rel) => within(&folder, rel).map_err(|_| Failure::from(OUTSIDE))?,
                        None => return Err(OUTSIDE.into()),
                    };
                }
                outpost.file_at(thread, resolved, !in_worktree)
            };
            return meh_telemetry::blocking(opened)
                .await
                .map_err(error_string)?
                .map(Ok);
        }
        let limits = ExportLimits::file(most_bytes);
        Ok(self.take_out(thread, &on_it, limits).await?)
    }

    pub(super) async fn finds(&self, thread: ThreadId, link: &str) -> Result<Place, Failure> {
        let linked = self.linked(thread, link).await?;
        if linked.is == Is::InTheFolder {
            return Ok(linked.place);
        }
        let (saves, mime) = match self.take(thread, &linked, LARGEST_SHOWN).await? {
            Ok(exported) => {
                let looks = move || (cant_show(exported.path()), sniff_mime(exported.path()));
                meh_telemetry::blocking(looks).await.map_err(error_string)?
            }
            Err(ExportError::IsTooBig { bytes, .. }) => {
                let mime = mime_of(&linked.place.path).map(str::to_owned);
                (Some(bytes), mime)
            }
            Err(why) => return Err(why_not(why)),
        };
        Ok(Place {
            saves,
            mime,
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
        Ok(Some(
            match self.take(thread, &linked, LARGEST_SHOWN).await? {
                Ok(exported) => {
                    let read = meh_telemetry::blocking(move || read_file(exported.path()));
                    read.await.map_err(error_string)??
                }
                Err(ExportError::IsTooBig { .. }) => File::TooBig(true),
                Err(why) => return Err(why_not(why)),
            },
        ))
    }
}
