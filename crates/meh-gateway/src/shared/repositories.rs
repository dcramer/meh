use super::{
    error::Error,
    github::{KnownRepository, LookError, github_id, sources},
};
use crate::{
    Gateway, GatewayError, Keep, Result, Step, View, While,
    base::{
        db::{Stored, parse, text},
        stored_values::{self, ValueKind},
        work::{Failed, Next, Then},
    },
    now_ms,
};
use meh_daemon_common::git_credentials::CredentialSource;
use meh_link::{
    api::{
        background_jobs::{JobKey, JobKind},
        extensions::AddRepository,
        settings::Change,
    },
    shared::{self, SignInUse},
};
use rusqlite::{Connection, OptionalExtension as _};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};
use tokio::sync::Mutex as AsyncMutex;

pub const READ_WITH_THE_SIGN_IN: &str = "INSERT OR IGNORE INTO kept (kind, id, held)
    SELECT 'repository', id, json_object(
        'id', held ->> '$.at.id', 'github_id', held ->> '$.at.id', 'name', held ->> '$.at.name',
        'commit', held ->> '$.at.commit', 'source', 'sign_in')
    FROM kept WHERE kind = 'skill source'
        AND CASE WHEN json_valid(held) THEN held ->> '$.at.is_private' END;";
const SHARED_FOR_MS: u64 = 2 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reader {
    Skills,
    Extensions,
}

impl Reader {
    fn key(self, listed: &str) -> JobKey {
        let of = match self {
            Self::Skills => JobKind::Skills,
            Self::Extensions => JobKind::ExtensionRepositories,
        };
        JobKey::new(of, listed)
    }
}

#[derive(Clone, Debug, Default)]
pub struct LastRead {
    pub id: u64,
    pub name: String,
    pub commit: String,
    pub needed_sign_in: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head {
    pub id: u64,
    pub name: String,
    pub commit: String,
    pub source: CredentialSource,
    pub looked_ms: u64,
}

impl Head {
    pub fn needs_sign_in(&self) -> bool {
        self.source == CredentialSource::SignIn
    }
}

struct Look {
    said: std::result::Result<KnownRepository, LookError>,
    began_ms: u64,
    sign_in: SignInUse,
    read_by: Vec<Reader>,
}

impl Look {
    fn serves(
        &self,
        reader: Reader,
        sign_in: SignInUse,
        asked_ms: Option<u64>,
        now_ms: u64,
    ) -> bool {
        !self.read_by.contains(&reader)
            && self.sign_in == sign_in
            && match asked_ms {
                Some(asked_ms) => self.began_ms >= asked_ms,
                None => now_ms.saturating_sub(self.began_ms) < SHARED_FOR_MS,
            }
    }
}

type LastLook = Arc<AsyncMutex<Option<Look>>>;

#[derive(Default)]
pub struct Looks {
    last: Mutex<BTreeMap<String, LastLook>>,
    listed: Mutex<BTreeSet<String>>,
}

impl Looks {
    pub fn is_broken(&self) -> bool {
        self.last.is_poisoned() || self.listed.is_poisoned()
    }

    fn of(&self, listed: &str) -> LastLook {
        let mut all = self.last.lock().unwrap();
        all.entry(listed.to_owned()).or_default().clone()
    }

    fn forget(&self, listed: &str) {
        self.last.lock().unwrap().remove(listed);
    }

    fn forget_all(&self) {
        self.last.lock().unwrap().clear();
    }

    fn lists(&self, listed: BTreeSet<String>) -> bool {
        self.last
            .lock()
            .unwrap()
            .retain(|its, _| listed.contains(its));
        let mut before = self.listed.lock().unwrap();
        let has_removed = !before.is_subset(&listed);
        *before = listed;
        has_removed
    }
}

pub fn all_listed(settings: &shared::State) -> BTreeSet<&String> {
    let all = settings.extension_repositories.keys();
    all.chain(settings.skills.keys()).collect()
}

fn stored(db: &Connection, listed: &str) -> Stored<Option<KnownRepository>> {
    let one = "SELECT held FROM kept WHERE kind = ?1 AND id = ?2";
    let kind = ValueKind::Repository.name();
    let held = db.query_row(one, [kind, listed], |row| text(row, 0));
    Ok(held.optional()?.and_then(|held| parse(&held).ok()))
}

pub fn has_removed(view: &View) -> bool {
    let listed = all_listed(&view.index().state).into_iter().cloned();
    view.github().looks().lists(listed.collect())
}

pub fn known_ids(view: &View) -> Result<BTreeSet<u64>> {
    let listed = all_listed(&view.index().state);
    let known = |listed: &String| view.read(|db| stored(db, listed));
    let known = listed.into_iter().map(known);
    let known: Vec<_> = known.collect::<Result<_>>()?;
    Ok(known.into_iter().flatten().map(|its| its.id).collect())
}

pub fn is_same_content(one_id: u64, one_commit: &str, other_id: u64, other_commit: &str) -> bool {
    let are_known = github_id(one_id).is_some() && github_id(other_id).is_some();
    one_id == other_id || (!are_known && !one_commit.is_empty() && one_commit == other_commit)
}

pub fn keep(step: &Step, listed: &str, known: &KnownRepository) -> Result<()> {
    if all_listed(step.settings()).contains(&listed.to_owned()) {
        stored_values::set(step.tx(), ValueKind::Repository, &listed, Some(known))?;
    }
    Ok(())
}

impl KnownRepository {
    fn may_be_another(&self, now: &Self) -> bool {
        match (self.github_id, now.github_id) {
            (Some(before), Some(now)) => before != now,
            (Some(_), None) => self.id != now.id,
            (None, _) if self.commit.is_empty() => false,
            _ => self.id != now.id && self.commit != now.commit,
        }
    }
}

pub fn known_in(db: &Connection, listed: &str) -> Stored<Option<KnownRepository>> {
    stored(db, listed)
}

pub fn known_as(view: &View, listed: &str) -> Result<Option<KnownRepository>> {
    view.read(|db| known_in(db, listed))
}

pub fn may_be_another(db: &Connection, listed: &str, now: &KnownRepository) -> Stored<bool> {
    may_be_another_than(db, listed, None, now)
}

pub fn may_be_another_than(
    db: &Connection,
    listed: &str,
    fallback: Option<&LastRead>,
    now: &KnownRepository,
) -> Stored<bool> {
    let stored = stored(db, listed)?;
    let fallback_known = fallback.map(|its| KnownRepository::from(its.clone()));
    match (stored, fallback_known) {
        (Some(mut known), fallback) => {
            if known.github_id.is_none() {
                known.github_id = fallback.as_ref().and_then(|its| its.github_id);
            }
            let conflicts_with_fallback = fallback.is_some_and(|its| {
                its.github_id.is_some()
                    && its.github_id != known.github_id
                    && its.may_be_another(now)
            });
            Ok(known.may_be_another(now) || conflicts_with_fallback)
        }
        (None, Some(known)) => Ok(known.may_be_another(now)),
        (None, None) => Ok(false),
    }
}

pub fn keep_listed(step: &Step, listed: &str, now: &KnownRepository) -> Result<()> {
    let known = match stored(step.tx(), listed)? {
        None => now.clone(),
        Some(before) if now.source.is_none() => KnownRepository {
            github_id: before.github_id.or(now.github_id),
            ..before
        },
        Some(before) => KnownRepository {
            id: match before.id {
                0 => now.id,
                id => id,
            },
            github_id: before.github_id.or(now.github_id),
            name: now.name.clone(),
            commit: now.commit.clone(),
            source: match now.source {
                None | Some(CredentialSource::Anonymous) => before.source.or(now.source),
                signs_in => signs_in,
            },
            unproven_commit: None,
        },
    };
    keep(step, listed, &known)
}

pub fn keep_access(step: &Step, listed: &str, now: &KnownRepository) -> Result<()> {
    let known = match stored(step.tx(), listed)? {
        Some(before) => KnownRepository {
            source: match now.source {
                None | Some(CredentialSource::Anonymous) => before.source,
                signs_in => signs_in,
            },
            ..before
        },
        None => now.clone(),
    };
    keep(step, listed, &known)
}

pub fn fit(step: &Step) -> Result<()> {
    if step.has_unread_extensions() {
        return Ok(());
    }
    let listed = all_listed(step.settings());
    let all: BTreeMap<String, KnownRepository> =
        stored_values::load_all(step.tx(), ValueKind::Repository)?;
    for gone in all.keys().filter(|its| !listed.contains(its)) {
        stored_values::set(step.tx(), ValueKind::Repository, gone, None::<&()>)?;
    }
    Ok(())
}

pub fn source_of(view: &View, listed: &str, name: &str) -> Result<Option<CredentialSource>> {
    let known = view.read(|db| stored(db, listed))?;
    let source = known.and_then(|known| known.source);
    Ok(source.map(|source| allowed_source(view, (listed, name), source)))
}

pub fn allowed_source(
    view: &View,
    (listed, name): (&str, &str),
    source: CredentialSource,
) -> CredentialSource {
    let sign_in = view.index().state.sign_in_use(listed);
    let mut allowed = sources(sign_in, listed, name).iter();
    let its = allowed.find(|its| **its == source);
    its.copied().unwrap_or(CredentialSource::Anonymous)
}

pub fn accept_unproven(step: &Step, listed: &str) -> Result<bool> {
    let Some(known) = stored(step.tx(), listed)? else {
        return Ok(false);
    };
    let Some(commit) = known.unproven_commit else {
        return Ok(false);
    };
    let accepted = KnownRepository {
        commit,
        source: Some(CredentialSource::Anonymous),
        unproven_commit: None,
        ..known
    };
    keep(step, listed, &accepted)?;
    Ok(true)
}

pub fn list_skills(
    step: &mut Step,
    repository: &str,
    group: Option<String>,
    sign_in: SignInUse,
    raises: bool,
) -> Result<bool> {
    let settings = step.settings();
    let is_new = !settings.skills.contains_key(repository);
    if is_new {
        let before = settings
            .extension_repositories
            .contains_key(repository)
            .then(|| settings.sign_in_use(repository));
        step.set(&Change::AddSkills {
            repository: repository.to_owned(),
            group,
        })?;
        step.edit(|state| {
            if let Some(its) = state.skills.get_mut(repository) {
                its.sign_in = before.unwrap_or(sign_in);
            }
            Ok(())
        })?;
    }
    if raises {
        step.edit(|state| {
            state.allows_sign_in(repository, sign_in);
            Ok(())
        })?;
    }
    Ok(is_new)
}

pub fn list_extensions(
    step: &mut Step,
    repository: &str,
    sign_in: SignInUse,
    raises: bool,
) -> Result<bool> {
    let settings = step.settings();
    let is_new = !settings.extension_repositories.contains_key(repository);
    if is_new {
        let before = settings
            .skills
            .contains_key(repository)
            .then(|| settings.sign_in_use(repository));
        step.set(&AddRepository {
            repository: repository.to_owned(),
        })?;
        step.edit(|state| {
            if let Some(its) = state.extension_repositories.get_mut(repository) {
                its.sign_in = before.unwrap_or(sign_in);
            }
            Ok(())
        })?;
    }
    if raises {
        step.edit(|state| {
            state.allows_sign_in(repository, sign_in);
            Ok(())
        })?;
    }
    Ok(is_new)
}

pub fn accept_manual_add(
    step: &mut Step,
    repository: &str,
    was_listed: bool,
    before_sign_in: SignInUse,
    may_accept_unproven: bool,
) -> Result<bool> {
    let is_allowed_more = was_listed && before_sign_in != step.settings().sign_in_use(repository);
    let is_accepted = match may_accept_unproven {
        true => accept_unproven(step, repository)?,
        false => false,
    };
    if is_accepted {
        step.log(format!("went on with the repository {repository}"));
    }
    Ok(is_accepted || is_allowed_more)
}

pub fn look_again(view: &mut View, listed: &str) {
    view.github().looks().forget(listed);
    let both = [Reader::Skills, Reader::Extensions];
    view.work(|work| both.iter().for_each(|its| work.again(&its.key(listed))));
}

pub fn github_changed(view: &View) {
    view.github().looks().forget_all();
}

fn failed(
    error: LookError,
    (listed, sign_in, is_extension_repo): (&str, SignInUse, bool),
    looked_ms: u64,
) -> Failed {
    let where_to_add = match is_extension_repo {
        true => "Settings > Extensions",
        false => "Settings > Skills",
    };
    let why = match error {
        LookError::Error(Error::NotFound(_)) if sign_in != SignInUse::Always => format!(
            "{listed} can't be read any more with what you allowed for it. To use your sign-in \
             for it, add it again under {where_to_add}"
        ),
        LookError::Moved(to) => format!(
            "{listed} now redirects to {to}, and your sign-in is only allowed for {listed}. If \
             that's expected, add {listed} again under {where_to_add}"
        ),
        LookError::Error(error) => return error.into(),
        LookError::AnotherRepository(name) => format!("another repository is called {name} now"),
        LookError::Unproven { name, .. } => {
            let what = match name.eq_ignore_ascii_case(listed) {
                true => "it",
                false => listed,
            };
            format!(
                "{name} may be another repository than before, so nothing from it was updated. If \
                 it's the right one, add {what} again under {where_to_add}"
            )
        }
    };
    Failed {
        why: why.into(),
        then: Then::Next(Next::UsualSince(looked_ms)),
    }
}

impl From<LastRead> for KnownRepository {
    fn from(last_read: LastRead) -> Self {
        let LastRead {
            id,
            name,
            commit,
            needed_sign_in,
        } = last_read;
        Self {
            id,
            github_id: github_id(id),
            name,
            commit,
            source: github_id(id).map(|_| match needed_sign_in {
                true => CredentialSource::SignIn,
                false => CredentialSource::Anonymous,
            }),
            unproven_commit: None,
        }
    }
}

async fn look_now(
    gateway: &Gateway,
    listed: &str,
    last_read: &LastRead,
    (sign_in, is_asked): (SignInUse, bool),
) -> Result<std::result::Result<KnownRepository, LookError>> {
    let (github, before) = gateway.with(|core| {
        let view = core.view();
        let known = view.read(|db| stored(db, listed))?;
        Ok::<_, GatewayError>((view.github().clone(), known))
    })?;
    let mut known = before.clone().unwrap_or_else(|| last_read.clone().into());
    known.github_id = known.github_id.or_else(|| github_id(last_read.id));
    let said = github.look(listed, &known, sign_in, is_asked).await;
    let now = match &said {
        Ok(now) => Some(now.clone()),
        Err(LookError::Unproven { commit, .. }) => Some(KnownRepository {
            unproven_commit: Some(commit.clone()),
            ..known
        }),
        Err(_) => None,
    };
    if let Some(now) = now.filter(|now| before.as_ref() != Some(now)) {
        gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::Soon, |step| {
                match stored(step.tx(), listed)? == before {
                    true => keep(step, listed, &now),
                    false => Ok(()),
                }
            })
        })?;
    }
    Ok(said)
}

pub async fn look(
    gateway: &Gateway,
    listed: &str,
    reader: Reader,
    last_read: LastRead,
) -> std::result::Result<Head, Failed> {
    let (last, asked_ms, sign_in, is_extension_repo) = gateway.with(|core| {
        let mut view = core.view();
        let asked_ms = view.work(|work| work.asked_ms(&reader.key(listed)));
        let state = &view.index().state;
        let sign_in = state.sign_in_use(listed);
        let is_extension_repo = state.extension_repositories.contains_key(listed);
        (
            view.github().looks().of(listed),
            asked_ms,
            sign_in,
            is_extension_repo,
        )
    });
    let mut last = last.lock().await;
    let shared = last
        .as_mut()
        .filter(|look| look.serves(reader, sign_in, asked_ms, now_ms()));
    let (said, looked_ms) = match shared {
        Some(look) => {
            look.read_by.push(reader);
            (look.said.clone(), look.began_ms)
        }
        None => {
            let began_ms = now_ms();
            let how = (sign_in, asked_ms.is_some());
            let said = look_now(gateway, listed, &last_read, how).await?;
            *last = Some(Look {
                said: said.clone(),
                began_ms,
                sign_in,
                read_by: vec![reader],
            });
            (said, began_ms)
        }
    };
    let known =
        said.map_err(|error| failed(error, (listed, sign_in, is_extension_repo), looked_ms))?;
    let before = github_id(last_read.id);
    if before.is_some() && known.github_id.is_some_and(|now| Some(now) != before) {
        let another = LookError::AnotherRepository(known.name);
        return Err(failed(
            another,
            (listed, sign_in, is_extension_repo),
            looked_ms,
        ));
    }
    let source = known.source.unwrap_or(CredentialSource::Anonymous);
    let source = gateway.with(|core| {
        let its = (listed, known.name.as_str());
        allowed_source(&core.view(), its, source)
    });
    Ok(Head {
        id: match last_read.id {
            0 => known.id,
            id => id,
        },
        source,
        name: known.name,
        commit: known.commit,
        looked_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_points_to_where_the_repository_is_listed() {
        let moved = || LookError::Moved("other/repo".into());
        let unproven = || LookError::Unproven {
            name: "other/repo".into(),
            commit: "abc".into(),
        };
        let skills_moved = failed(moved(), ("acme/skills", SignInUse::ForThisName, false), 1);
        assert!(
            skills_moved
                .why
                .words
                .contains("add acme/skills again under Settings > Skills")
        );
        let skills_unproven = failed(unproven(), ("acme/skills", SignInUse::Never, false), 1);
        assert!(
            skills_unproven
                .why
                .words
                .contains("add acme/skills again under Settings > Skills")
        );
        let ext_moved = failed(moved(), ("acme/tools", SignInUse::ForThisName, true), 1);
        assert!(
            ext_moved
                .why
                .words
                .contains("add acme/tools again under Settings > Extensions")
        );
        let ext_unproven = failed(unproven(), ("acme/tools", SignInUse::Never, true), 1);
        assert!(
            ext_unproven
                .why
                .words
                .contains("add acme/tools again under Settings > Extensions")
        );
    }
}
