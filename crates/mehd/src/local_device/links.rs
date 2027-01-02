use super::{
    LocalDevice,
    folder_guard::{AllowedFolder, FolderGuard, PathAccess},
};
use crate::{
    habitat::{
        ExportError, ExportLimits, ExportedFile, HabitatQuery, MAX_INLINE_FILE_BYTES, expand_home,
        is_external_spelling, is_procfs, read_file, resolve_in_folder, resolve_within_root,
        sniff_mime, strip_line_suffix, unpreviewable_file_size, windows_to_wsl_path,
    },
    harness::on_device,
};
use meh_daemon_common::{files::path_is_under as is_under, formatting::error_string};
use meh_link::rpc::{RpcError, RpcErrorKind};
use meh_proto::{
    cards::mime_of,
    extension::{Agent, ours_in},
    folder::{File, Look, Place},
    id::ThreadId,
    profile::Harness,
};
use std::{
    ffi::OsStr,
    path::{Component, Path, PathBuf},
};
use url::Url;

const OUTSIDE: &str = "that's outside this thread's folder";
const SECRET: &str = "that file contains a key you provided, so meh doesn't show it";
const GONE: &str = "that file no longer exists";
const GUARDED: &str = "macOS doesn't allow meh to open that folder";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Is {
    InTheFolder,
    Given,
    ResourceSnapshot,
    Named,
}

#[derive(Clone, Copy, Debug)]
enum Denied {
    NotReferenced,
    Secret,
    HostPath,
    Procfs,
    OutsideMehHome,
    OutsideWorktree,
    HiddenArtifact,
    SandboxedWorktree,
    GitInternal,
    MacOsGuarded,
    NotRegularFile,
}

pub(super) struct Linked {
    place: Place,
    is: Is,
}

pub(super) fn why_not(why: ExportError) -> RpcError {
    match why {
        ExportError::NotFound => RpcError::new(RpcErrorKind::Gone, GONE),
        ExportError::IsDirectory => "that's a folder".into(),
        ExportError::NotRegularFile => "that isn't a file".into(),
        ExportError::SecretPath => SECRET.into(),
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

fn deny(thread: ThreadId, reason: Denied, failure: RpcError) -> RpcError {
    tracing::info!(%thread, ?reason, "refused thread file link");
    failure
}

fn is_within_safe_root(canonical: &Path, home: &Path, root: &Path) -> bool {
    let Ok(rel) = root.strip_prefix(home) else {
        return false;
    };
    let Ok(real_home) = home.canonicalize() else {
        return false;
    };
    let Ok(real_root) = root.canonicalize() else {
        return false;
    };
    if real_home.starts_with(&real_root) {
        return false;
    }
    if real_root.starts_with(&real_home) && real_root != real_home.join(rel) {
        return false;
    }
    canonical.starts_with(&real_root)
}

fn has_git_component(path: &Path) -> bool {
    path.components()
        .any(|part| matches!(part, Component::Normal(name) if name == ".git"))
}

fn is_hidden_component(part: &OsStr) -> bool {
    part.to_str().is_none_or(|name| name.starts_with('.'))
}

fn is_a_file(thread: ThreadId, path: PathBuf) -> Result<ExportedFile, RpcError> {
    if is_procfs(&path) || path.canonicalize().is_ok_and(|real| is_procfs(&real)) {
        return Err(deny(
            thread,
            Denied::Procfs,
            why_not(ExportError::NotRegularFile),
        ));
    }
    match path.metadata() {
        Ok(is) if is.is_file() => Ok(ExportedFile::in_place(path)),
        Ok(is) if is.is_dir() => Err(why_not(ExportError::IsDirectory)),
        Ok(_) => Err(deny(
            thread,
            Denied::NotRegularFile,
            why_not(ExportError::NotRegularFile),
        )),
        Err(_) => Err(why_not(ExportError::NotFound)),
    }
}

fn openable(thread: ThreadId, user: &Path, path: &Path) -> Result<PathBuf, RpcError> {
    if !cfg!(target_os = "macos") {
        return Ok(path.to_owned());
    }
    match FolderGuard::for_home(user).resolve(path, &AllowedFolder::NONE) {
        PathAccess::Allowed(path) => Ok(path),
        PathAccess::Protected => Err(deny(thread, Denied::MacOsGuarded, GUARDED.into())),
        PathAccess::Unresolved => Err(why_not(ExportError::NotFound)),
    }
}

fn account_subdir_of(harness: Harness) -> Option<PathBuf> {
    if !Harness::IN_MEH.contains(&harness) {
        return None;
    }
    let probe = Path::new("accounts");
    let own = on_device(harness).folder_of_mehs_own(probe)?;
    let rel = own.strip_prefix(probe).ok()?;
    let mut parts = rel.components();
    let _account = parts.next();
    let sub: PathBuf = parts.collect();
    (!sub.as_os_str().is_empty()).then_some(sub)
}

fn dir_matches_prefix(first: &str, prefix: &str) -> bool {
    first == prefix
        || first
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('-'))
}

fn owner_by_name(first: &str, known: &[Harness]) -> Option<Harness> {
    if let Some(&exact) = known
        .iter()
        .find(|&&harness| first == harness.slug() || first == crate::install::kept_as(harness))
    {
        return Some(exact);
    }
    known
        .iter()
        .filter_map(|&harness| {
            let slug = harness.slug();
            let kept = crate::install::kept_as(harness);
            let best = [slug, kept.as_str()]
                .into_iter()
                .filter(|prefix| dir_matches_prefix(first, prefix))
                .map(str::len)
                .max()?;
            Some((best, harness))
        })
        .max_by_key(|(len, _)| *len)
        .map(|(_, harness)| harness)
}

fn matches_artifact_pattern(
    accounts: &Path,
    real_accounts: &Path,
    parts: &[&OsStr],
    prefix_len: usize,
    pattern: &str,
) -> Option<bool> {
    let pat: Vec<&str> = pattern.split('/').collect();
    let suffix = parts.get(prefix_len..)?;
    if suffix.len() <= pat.len() {
        return None;
    }
    for (seg, expected) in suffix.iter().zip(&pat) {
        if *expected == "*" {
            if is_hidden_component(seg) {
                return None;
            }
        } else if *seg != OsStr::new(expected) {
            return None;
        }
    }
    let root_len = prefix_len + pat.len();
    let mut rel_root = PathBuf::new();
    for seg in &parts[..root_len] {
        rel_root.push(seg);
    }
    let root = accounts.join(&rel_root);
    let Ok(real_root) = root.canonicalize() else {
        return None;
    };
    if real_root != real_accounts.join(&rel_root) {
        return None;
    }
    let has_hidden = parts[root_len..].iter().any(|seg| is_hidden_component(seg));
    Some(!has_hidden)
}

impl LocalDevice {
    fn reference_candidates(&self, thread: ThreadId, path: &str) -> Vec<String> {
        let mut out = vec![];
        let mut push = |candidate: String| {
            if !candidate.is_empty() && !out.contains(&candidate) {
                out.push(candidate);
            }
        };
        push(path.to_owned());
        let on_it = windows_to_wsl_path(path).unwrap_or_else(|| path.to_owned());
        push(on_it.clone());
        let sandbox_home =
            self.worker()
                .local(thread)
                .ok()
                .and_then(|local| match local.lives_in {
                    crate::habitat::HabitatLocation::Sandbox(instance) => {
                        Some(instance.layout.home_dir())
                    }
                    _ => None,
                });
        if let Some(home) = &sandbox_home {
            let expanded = expand_home(Some(home), &on_it);
            push(expanded.to_string_lossy().into_owned());
            if let Ok(rel) = expanded.strip_prefix(home)
                && !rel.as_os_str().is_empty()
            {
                push(format!("~/{}", rel.to_string_lossy().replace('\\', "/")));
            }
            if let Ok(real_home) = home.canonicalize() {
                let real_expanded = expand_home(Some(&real_home), &on_it);
                push(real_expanded.to_string_lossy().into_owned());
                if let Ok(rel) = real_expanded.strip_prefix(&real_home)
                    && !rel.as_os_str().is_empty()
                {
                    push(format!("~/{}", rel.to_string_lossy().replace('\\', "/")));
                }
            }
        }
        let expanded = expand_home(Some(&self.0.user), &on_it);
        push(expanded.to_string_lossy().into_owned());
        if let Ok(rel) = expanded.strip_prefix(&self.0.user)
            && !rel.as_os_str().is_empty()
        {
            push(format!("~/{}", rel.to_string_lossy().replace('\\', "/")));
        }
        let can_inspect = !cfg!(target_os = "macos")
            || matches!(
                FolderGuard::for_home(&self.0.user).resolve(&expanded, &AllowedFolder::NONE),
                PathAccess::Allowed(_)
            );
        if can_inspect && let Ok(canonical) = expanded.canonicalize() {
            push(canonical.to_string_lossy().into_owned());
            if let Ok(real_user) = self.0.user.canonicalize()
                && let Ok(rel) = canonical.strip_prefix(&real_user)
                && !rel.as_os_str().is_empty()
            {
                push(format!("~/{}", rel.to_string_lossy().replace('\\', "/")));
            }
            if cfg!(target_os = "macos")
                && let Ok(rest) = canonical.strip_prefix("/private")
                && (rest.starts_with("tmp") || rest.starts_with("var"))
            {
                push(format!("/{}", rest.to_string_lossy()));
            }
        }
        out
    }

    pub(super) async fn linked(&self, thread: ThreadId, link: &str) -> Result<Linked, RpcError> {
        let whole = std::iter::once((link, None));
        let ways = whole.chain(strip_line_suffix(link).map(|(path, line)| (path, Some(line))));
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
            if self.is_resource_snapshot_path(thread, path) {
                let place = place(path, *line);
                let is = Is::ResourceSnapshot;
                return Ok(Linked { place, is });
            }
        }
        let local = self.worker().local(thread).map_err(error_string)?;
        let is_sandboxed = matches!(local.lives_in, crate::habitat::HabitatLocation::Sandbox(_));
        if !local.removed {
            let habitat = self.worker().habitat_of(thread, &local);
            let try_in_folder = match is_sandboxed {
                true => true,
                false => {
                    let folder = habitat.work_dir();
                    let local_device = self.clone();
                    let candidate = link.to_owned();
                    meh_telemetry::blocking(move || {
                        local_device.preflight_in_folder_link(thread, &folder, &candidate)
                    })
                    .await
                    .map_err(error_string)??
                }
            };
            if try_in_folder {
                let link = link.to_owned();
                let found = habitat
                    .query(HabitatQuery::Folder(Look::Find { link }))
                    .await;
                let found: Option<Place> =
                    serde_json::from_value(found.map_err(error_string)?).map_err(error_string)?;
                if let Some(place) = found {
                    let is = Is::InTheFolder;
                    return Ok(Linked { place, is });
                }
            }
        }
        let folder = self.worker().habitat_of(thread, &local).work_dir();
        let safe_meh_folder = self.is_safe_meh_folder(thread, &folder);
        for (path, line) in ways.iter().rev() {
            if !is_external_spelling(path) {
                continue;
            }
            let candidates = self.reference_candidates(thread, path);
            let is_named = self
                .worker()
                .names(thread, &candidates)
                .map_err(error_string)?;
            let home_in_parent_folder =
                !safe_meh_folder && is_under(Path::new(path), &self.home().0);
            if is_named && (!Path::new(path).starts_with(&folder) || home_in_parent_folder) {
                let place = place(path, *line);
                let is = Is::Named;
                return Ok(Linked { place, is });
            }
        }
        Err(match local.removed {
            true => RpcError::new(RpcErrorKind::Gone, "its folder is gone"),
            false => deny(thread, Denied::NotReferenced, OUTSIDE.into()),
        })
    }

    fn is_in_sandboxed_worktree(&self, canonical: &Path) -> bool {
        let Ok(worktrees) = self.worker().look_up(|reads| reads.sandboxed_worktrees()) else {
            return true;
        };
        worktrees.iter().any(|tree| is_under(canonical, tree))
    }

    pub(super) fn thread_artifact_folders(&self, thread: ThreadId) -> Vec<String> {
        let Ok(summary) = self.worker().summary(thread) else {
            return vec![];
        };
        let state = self.state();
        let Some(profile) = state.profiles.get(&summary.profile) else {
            return vec![];
        };
        self.artifact_folders_for(profile.harness)
    }

    pub(super) fn artifact_folders_for(&self, harness: Harness) -> Vec<String> {
        if let Some(agent) = Agent::built_in(harness) {
            return agent.artifact_folders().to_vec();
        }
        let state = self.state();
        let used = self.0.installed_extensions.in_use(&state);
        let Some(package) = used.get(harness.slug()) else {
            return vec![];
        };
        ours_in(&package.manifest)
            .ok()
            .and_then(|ours| ours.agent)
            .map(|agent| agent.artifact_folders().to_vec())
            .unwrap_or_default()
    }

    fn all_known_harnesses(&self) -> Vec<Harness> {
        let mut known: Vec<Harness> = Harness::IN_MEH.into_iter().collect();
        let state = self.state();
        for harness in state.agents() {
            if !known.contains(&harness) {
                known.push(harness);
            }
        }
        for profile in state.profiles.values() {
            if !known.contains(&profile.harness) {
                known.push(profile.harness);
            }
        }
        let held = self.0.held.lock().unwrap();
        for place in &held.places {
            if !known.contains(&place.harness) {
                known.push(place.harness);
            }
        }
        known
    }

    fn owner_of_account_dir(&self, first: &str, accounts: &Path) -> Option<Harness> {
        let state = self.state();
        if let Some(profile) = state.profiles.values().find(|profile| {
            meh_daemon_common::secrets::account_name(profile).as_deref() == Some(first)
        }) {
            return Some(profile.harness);
        }
        let candidate = accounts.join(first);
        {
            let held = self.0.held.lock().unwrap();
            if let Some(place) = held.places.iter().find(|place| {
                place
                    .folder
                    .as_deref()
                    .is_some_and(|folder| is_under(folder, &candidate))
            }) {
                return Some(place.harness);
            }
        }
        let known = self.all_known_harnesses();
        owner_by_name(first, &known)
    }

    fn check_artifact_path(&self, canonical: &Path) -> Option<Result<(), Denied>> {
        let accounts = self.home().accounts();
        let real_accounts = accounts.canonicalize().ok()?;
        let rel = canonical.strip_prefix(&real_accounts).ok()?;
        let parts: Vec<&OsStr> = rel
            .components()
            .map(|part| match part {
                Component::Normal(name) => Some(name),
                _ => None,
            })
            .collect::<Option<_>>()?;
        let first = *parts.first()?;
        if first == OsStr::new("sandboxes") || is_hidden_component(first) {
            return None;
        }
        let first_str = first.to_str()?;
        let owner = self.owner_of_account_dir(first_str, &accounts)?;
        let patterns = self.artifact_folders_for(owner);
        if patterns.is_empty() {
            return None;
        }
        let mut prefixes = vec![1_usize];
        if let Some(sub) = account_subdir_of(owner) {
            let sub_parts: Vec<&OsStr> = sub
                .components()
                .filter_map(|part| match part {
                    Component::Normal(name) => Some(name),
                    _ => None,
                })
                .collect();
            let end = 1 + sub_parts.len();
            if parts.len() > end && parts[1..end] == sub_parts[..] {
                prefixes.push(end);
            }
        }
        let mut saw_hidden = false;
        for pattern in &patterns {
            for &prefix_len in &prefixes {
                match matches_artifact_pattern(
                    &accounts,
                    &real_accounts,
                    &parts,
                    prefix_len,
                    pattern,
                ) {
                    Some(true) => return Some(Ok(())),
                    Some(false) => saw_hidden = true,
                    None => {}
                }
            }
        }
        saw_hidden.then_some(Err(Denied::HiddenArtifact))
    }

    fn is_uncommitted_skill_link(&self, path: &Path) -> bool {
        let skills = self.home().skills_laid_out();
        let real_skills = skills.canonicalize().ok();
        let rel = path.strip_prefix(&skills).ok().or_else(|| {
            real_skills
                .as_deref()
                .and_then(|r| path.strip_prefix(r).ok())
        });
        rel.and_then(|rel| rel.components().next())
            .and_then(|part| part.as_os_str().to_str())
            .is_some_and(|first| first.starts_with("uncommitted-"))
    }

    fn is_in_its_space(&self, thread: ThreadId, canonical: &Path) -> bool {
        let sandboxed = self.worker().is_sandboxed(thread).unwrap_or(true);
        let mut cur = thread;
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..meh_link::api::artifacts::MAX_ROOT_DEPTH {
            if !seen.insert(cur) {
                break;
            }
            if cur != thread && sandboxed {
                break;
            }
            if let Ok(target) = self.worker().target(cur)
                && let Some(id) = target.space()
            {
                let folder = self.home().spaces().join(id.to_string());
                if is_within_safe_root(canonical, &self.home().0, &folder) {
                    if sandboxed
                        && is_within_safe_root(canonical, &self.home().0, &folder.join("artifacts"))
                    {
                        return false;
                    }
                    return true;
                }
            }
            match self.worker().summary(cur).ok().and_then(|s| s.parent) {
                Some(parent) => cur = parent,
                None => break,
            }
        }
        false
    }

    fn is_in_thread_artifacts(&self, thread: ThreadId, canonical: &Path) -> bool {
        if self.worker().is_sandboxed(thread).unwrap_or(true) {
            return false;
        }
        let is_of = |owner: ThreadId| {
            let folder = self.home().thread_artifacts().join(owner.to_string());
            is_within_safe_root(canonical, &self.home().0, &folder)
        };
        self.thread_and_those_above(thread).into_iter().any(is_of) && !has_git_component(canonical)
    }

    fn check_meh_home_path(&self, thread: ThreadId, canonical: &Path) -> Result<(), Denied> {
        let home = &self.home().0;
        let files_of_thread = self.home().files().of(thread);
        if is_within_safe_root(canonical, home, &files_of_thread) {
            return Ok(());
        }
        if self.is_in_its_space(thread, canonical) {
            if has_git_component(canonical) {
                return Err(Denied::GitInternal);
            }
            return Ok(());
        }
        if self.is_in_thread_artifacts(thread, canonical) {
            return Ok(());
        }
        let skills = self.home().skills_laid_out();
        if is_within_safe_root(canonical, home, &skills) {
            let rel = canonical.strip_prefix(skills.canonicalize().unwrap_or(skills));
            if rel.is_ok_and(|rel| !has_git_component(rel)) {
                return Ok(());
            }
            return Err(Denied::GitInternal);
        }
        let worktrees = self.home().worktrees();
        if is_within_safe_root(canonical, home, &worktrees) {
            let rel = canonical.strip_prefix(worktrees.canonicalize().unwrap_or(worktrees));
            if rel.is_err() || rel.is_ok_and(has_git_component) {
                return Err(Denied::GitInternal);
            }
            if self.is_in_sandboxed_worktree(canonical) {
                return Err(Denied::SandboxedWorktree);
            }
            return Ok(());
        }
        let chats = self.home().chats();
        if is_within_safe_root(canonical, home, &chats) {
            if is_under(canonical, &self.home().chat_repositories()) {
                return Err(Denied::GitInternal);
            }
            let rel = canonical.strip_prefix(chats.canonicalize().unwrap_or(chats));
            if rel.is_err() || rel.is_ok_and(has_git_component) {
                return Err(Denied::GitInternal);
            }
            if self.is_in_sandboxed_worktree(canonical) {
                return Err(Denied::SandboxedWorktree);
            }
            return Ok(());
        }
        if let Some(checked) = self.check_artifact_path(canonical) {
            return checked;
        }
        Err(Denied::OutsideMehHome)
    }

    fn is_safe_meh_folder(&self, thread: ThreadId, folder: &Path) -> bool {
        let Ok(real) = folder.canonicalize() else {
            return false;
        };
        if self.is_in_its_space(thread, &real) {
            return !has_git_component(&real);
        }
        if self.is_in_thread_artifacts(thread, &real) {
            return true;
        }
        let home = &self.home().0;
        let worktrees = self.home().worktrees();
        if is_within_safe_root(&real, home, &worktrees) {
            let root = worktrees.canonicalize().unwrap_or(worktrees);
            if let Ok(rel) = real.strip_prefix(&root)
                && !rel.as_os_str().is_empty()
                && !has_git_component(rel)
                && !self.is_in_sandboxed_worktree(&real)
            {
                return true;
            }
        }
        let chats = self.home().chats();
        if is_within_safe_root(&real, home, &chats)
            && !is_under(&real, &self.home().chat_repositories())
        {
            let root = chats.canonicalize().unwrap_or(chats);
            if let Ok(rel) = real.strip_prefix(&root)
                && !rel.as_os_str().is_empty()
                && !has_git_component(rel)
                && !self.is_in_sandboxed_worktree(&real)
            {
                return true;
            }
        }
        false
    }

    fn preflight_in_folder_link(
        &self,
        thread: ThreadId,
        folder: &Path,
        link: &str,
    ) -> Result<bool, RpcError> {
        let Some((rel, _)) = resolve_in_folder(folder, link).map_err(RpcError::from)? else {
            return Ok(false);
        };
        let full = folder.join(&rel);
        let canonical = full.canonicalize().ok();
        let home = &self.home().0;
        let touches_home = is_under(&full, home)
            || canonical
                .as_deref()
                .is_some_and(|path| is_under(path, home));
        if is_external_spelling(link) && !self.is_safe_meh_folder(thread, folder) && touches_home {
            return Ok(false);
        }
        self.check_in_folder_path(thread, folder, &rel, true)?;
        Ok(true)
    }

    pub(super) fn check_in_folder_path(
        &self,
        thread: ThreadId,
        folder: &Path,
        rel: &str,
        allow_ancestor_dir: bool,
    ) -> Result<(), RpcError> {
        let full = folder.join(rel);
        let canonical = full.canonicalize().ok();
        let home = &self.home().0;
        let is_dir = canonical.as_deref().unwrap_or(&full).is_dir();
        let is_above_home =
            allow_ancestor_dir && is_dir && !is_under(&full, home) && is_under(home, &full);
        for path in std::iter::once(full.as_path()).chain(canonical.as_deref()) {
            if !is_above_home && self.holds_a_secret_at(path) {
                return Err(deny(
                    thread,
                    Denied::Secret,
                    why_not(ExportError::SecretPath),
                ));
            }
            if is_procfs(path) {
                return Err(deny(thread, Denied::Procfs, OUTSIDE.into()));
            }
            if self.is_denied_host_path(path) {
                return Err(deny(thread, Denied::HostPath, OUTSIDE.into()));
            }
        }
        let touches_home = is_under(&full, home)
            || canonical
                .as_deref()
                .is_some_and(|path| is_under(path, home));
        if touches_home && !self.is_safe_meh_folder(thread, folder) {
            return Err(deny(thread, Denied::OutsideMehHome, OUTSIDE.into()));
        }
        Ok(())
    }

    fn is_denied_host_path(&self, path: &Path) -> bool {
        let user = &self.0.user;
        let harness_denied = Harness::IN_MEH
            .into_iter()
            .flat_map(|harness| on_device(harness).denied_home_paths().iter().copied());
        if DENIED_HOME_PATHS
            .iter()
            .copied()
            .chain(harness_denied)
            .any(|denied| is_under(path, &user.join(denied)))
        {
            return true;
        }
        let state = self.state();
        state.extensions.values().any(|kept| {
            let Ok(ours) = ours_in(&kept.manifest) else {
                return false;
            };
            ours.agent
                .and_then(|agent| agent.local)
                .filter(|local| !local.home.is_empty())
                .is_some_and(|local| is_under(path, &user.join(&local.home)))
        })
    }

    pub(super) fn file_at(
        &self,
        thread: ThreadId,
        path: PathBuf,
    ) -> Result<ExportedFile, RpcError> {
        if self.holds_a_secret_at(&path) {
            return Err(deny(
                thread,
                Denied::Secret,
                why_not(ExportError::SecretPath),
            ));
        }
        if is_procfs(&path) {
            return Err(deny(thread, Denied::Procfs, OUTSIDE.into()));
        }
        if self.is_denied_host_path(&path) {
            return Err(deny(thread, Denied::HostPath, OUTSIDE.into()));
        }
        let canonical = path
            .canonicalize()
            .map_err(|_| why_not(ExportError::NotFound))?;
        if self.holds_a_secret_at(&canonical) {
            return Err(deny(
                thread,
                Denied::Secret,
                why_not(ExportError::SecretPath),
            ));
        }
        if is_procfs(&canonical) {
            return Err(deny(thread, Denied::Procfs, OUTSIDE.into()));
        }
        if self.is_denied_host_path(&canonical) {
            return Err(deny(thread, Denied::HostPath, OUTSIDE.into()));
        }
        let in_meh_canonical = is_under(&canonical, &self.home().0);
        let in_meh_written = is_under(&path, &self.home().0);
        let allowed_uncommitted_skill = !in_meh_canonical
            && self.is_uncommitted_skill_link(&path)
            && !has_git_component(&canonical);
        if (in_meh_canonical || (in_meh_written && !allowed_uncommitted_skill))
            && let Err(reason) = self.check_meh_home_path(thread, &canonical)
        {
            return Err(deny(thread, reason, OUTSIDE.into()));
        }
        is_a_file(thread, canonical)
    }

    pub(crate) fn is_valid_resource_snapshot(&self, thread: ThreadId, path: &Path) -> bool {
        let Ok(canonical) = path.canonicalize() else {
            return false;
        };
        let resources = self.home().files().resources(thread);
        !self.holds_a_secret_at(&canonical)
            && is_within_safe_root(&canonical, &self.home().0, &resources)
            && canonical.metadata().is_ok_and(|meta| meta.is_file())
    }

    fn is_resource_snapshot_path(&self, thread: ThreadId, path: &str) -> bool {
        let on_it = windows_to_wsl_path(path).unwrap_or_else(|| path.to_owned());
        let candidate = Path::new(&on_it);
        if !candidate.is_absolute()
            || candidate
                .components()
                .any(|part| matches!(part, Component::ParentDir))
        {
            return false;
        }
        let resources = self.home().files().resources(thread);
        if candidate.starts_with(&resources) && candidate != resources {
            return true;
        }
        candidate.canonicalize().is_ok_and(|canonical| {
            is_within_safe_root(&canonical, &self.home().0, &resources)
                && resources
                    .canonicalize()
                    .is_ok_and(|real_root| canonical != real_root)
        })
    }

    pub fn check_local_resource_uri(&self, thread: ThreadId, uri: &str) -> Result<(), RpcError> {
        if self.worker().is_sandboxed(thread).map_err(error_string)? {
            return Err(deny(thread, Denied::HostPath, OUTSIDE.into()));
        }
        let parsed = Url::parse(uri).map_err(|_| deny(thread, Denied::HostPath, OUTSIDE.into()))?;
        if !parsed.scheme().eq_ignore_ascii_case("file") {
            return Ok(());
        }
        match parsed.host_str() {
            None | Some("") | Some("localhost") => {}
            Some(_) => return Err(deny(thread, Denied::HostPath, OUTSIDE.into())),
        }
        let path = parsed
            .to_file_path()
            .map_err(|()| deny(thread, Denied::HostPath, OUTSIDE.into()))?;
        if cfg!(target_os = "macos")
            && matches!(
                FolderGuard::for_home(&self.0.user).resolve(&path, &AllowedFolder::NONE),
                PathAccess::Protected
            )
        {
            return Err(deny(thread, Denied::MacOsGuarded, GUARDED.into()));
        }
        let canonical = path.canonicalize().ok();
        for candidate in std::iter::once(path.as_path()).chain(canonical.as_deref()) {
            if self.holds_a_secret_at(candidate) {
                return Err(deny(
                    thread,
                    Denied::Secret,
                    why_not(ExportError::SecretPath),
                ));
            }
            if is_procfs(candidate) {
                return Err(deny(thread, Denied::Procfs, OUTSIDE.into()));
            }
            if self.is_denied_host_path(candidate) {
                return Err(deny(thread, Denied::HostPath, OUTSIDE.into()));
            }
            if has_git_component(candidate) {
                return Err(deny(thread, Denied::GitInternal, OUTSIDE.into()));
            }
            if is_under(candidate, &self.home().0)
                && let Err(reason) = self.check_meh_home_path(thread, candidate)
            {
                return Err(deny(thread, reason, OUTSIDE.into()));
            }
        }
        Ok(())
    }

    pub(super) fn holds_a_secret_at(&self, path: &Path) -> bool {
        self.home().files().holds_a_secret_at(path)
    }

    fn was_given(&self, thread: ThreadId, path: &str) -> Result<bool, RpcError> {
        let path = windows_to_wsl_path(path).unwrap_or_else(|| path.to_owned());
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
    ) -> Result<Result<ExportedFile, ExportError>, RpcError> {
        let path = &linked.place.path;
        let on_it = windows_to_wsl_path(path).unwrap_or_else(|| path.clone());
        if linked.is == Is::Given {
            let user = self.0.user.clone();
            let local_device = self.clone();
            let given = PathBuf::from(on_it);
            let opened = move || {
                let resolved = openable(thread, &user, &given)?;
                local_device.file_at(thread, resolved)
            };
            return meh_telemetry::blocking(opened)
                .await
                .map_err(error_string)?
                .map(Ok);
        }
        if linked.is == Is::ResourceSnapshot {
            let local_device = self.clone();
            let given = PathBuf::from(on_it);
            let opened = move || {
                let exported = local_device.file_at(thread, given)?;
                let resources = local_device.home().files().resources(thread);
                if !is_within_safe_root(exported.path(), &local_device.home().0, &resources) {
                    return Err(deny(thread, Denied::OutsideMehHome, OUTSIDE.into()));
                }
                Ok(exported)
            };
            return meh_telemetry::blocking(opened)
                .await
                .map_err(error_string)?
                .map(Ok);
        }
        let is_sandboxed = self.worker().is_sandboxed(thread).map_err(error_string)?;
        if linked.is == Is::Named && !is_sandboxed {
            let user = self.0.user.clone();
            let folder = self
                .worker()
                .habitat(thread)
                .map_err(error_string)?
                .work_dir();
            let expanded = expand_home(Some(&user), &on_it);
            let path = match expanded.is_absolute() {
                true => expanded,
                false => folder.join(expanded),
            };
            let local_device = self.clone();
            let opened = move || {
                let resolved = openable(thread, &user, &path)?;
                let in_worktree =
                    is_under(&resolved, &folder) && !is_under(&resolved, &local_device.home().0);
                if in_worktree {
                    let root = folder.canonicalize().unwrap_or_else(|_| folder.clone());
                    let rel = resolved
                        .strip_prefix(&folder)
                        .or_else(|_| resolved.strip_prefix(&root))
                        .ok()
                        .and_then(|rel| rel.to_str());
                    match rel {
                        Some(rel) => resolve_within_root(&folder, rel).map_err(|_| {
                            let reason = match has_git_component(Path::new(rel)) {
                                true => Denied::GitInternal,
                                false => Denied::OutsideWorktree,
                            };
                            deny(thread, reason, RpcError::from(OUTSIDE))
                        })?,
                        None => return Err(deny(thread, Denied::OutsideWorktree, OUTSIDE.into())),
                    };
                }
                local_device.file_at(thread, resolved)
            };
            return meh_telemetry::blocking(opened)
                .await
                .map_err(error_string)?
                .map(Ok);
        }
        let limits = ExportLimits::file(most_bytes);
        Ok(self.export_file(thread, &on_it, limits).await?)
    }

    pub(super) async fn finds(&self, thread: ThreadId, link: &str) -> Result<Place, RpcError> {
        let linked = self.linked(thread, link).await?;
        if linked.is == Is::InTheFolder {
            return Ok(linked.place);
        }
        let (saves, mime) = match self.take(thread, &linked, MAX_INLINE_FILE_BYTES).await? {
            Ok(exported) => {
                let looks = move || {
                    (
                        unpreviewable_file_size(exported.path()),
                        sniff_mime(exported.path()),
                    )
                };
                meh_telemetry::blocking(looks).await.map_err(error_string)?
            }
            Err(ExportError::TooLarge { bytes, .. }) => {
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
    ) -> Result<Option<(File, Option<String>)>, RpcError> {
        let linked = self.linked(thread, path).await?;
        if linked.is == Is::InTheFolder {
            return Ok(None);
        }
        Ok(Some(
            match self.take(thread, &linked, MAX_INLINE_FILE_BYTES).await? {
                Ok(exported) => {
                    let read = meh_telemetry::blocking(move || {
                        let file = read_file(exported.path())?;
                        let stamp = (!matches!(file, File::Text(_)))
                            .then(|| {
                                crate::habitat::file_stamp(exported.path(), exported.is_copy())
                            })
                            .flatten();
                        Ok::<_, String>((file, stamp))
                    });
                    read.await.map_err(error_string)??
                }
                Err(ExportError::TooLarge { bytes, .. }) => (
                    File::TooBig(true),
                    Some(meh_link::api::views::mark_of(&bytes)),
                ),
                Err(why) => return Err(why_not(why)),
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_by_name_prefers_exact_and_longest_match_across_all_known_agents() {
        let acme = Harness::added("acme").unwrap();
        let acme_beta = Harness::added("acme-beta").unwrap();
        let claude_beta = Harness::added("claude-beta").unwrap();
        let known = [
            Harness::Antigravity,
            Harness::ClaudeCode,
            Harness::Codex,
            acme,
            acme_beta,
            claude_beta,
        ];
        assert_eq!(owner_by_name("with-acme-beta", &known), Some(acme_beta));
        assert_eq!(
            owner_by_name("with-acme-beta-1234", &known),
            Some(acme_beta)
        );
        assert_eq!(owner_by_name("with-acme-1234", &known), Some(acme));
        assert_eq!(
            owner_by_name("claude-beta-with-k1", &known),
            Some(claude_beta)
        );
        assert_eq!(
            owner_by_name("claude-with-k1", &known),
            Some(Harness::ClaudeCode)
        );
        assert_eq!(
            owner_by_name("antigravity-cloud-demo", &known),
            Some(Harness::Antigravity)
        );
    }
}
