pub(super) mod reading;

use super::{
    State,
    catalog::Offer,
    storage::{CHANGED, keep, refused},
    store,
    view_model::RequestedPermissions,
};
use crate::{
    Gateway, GatewayError, Keep, Result, Step, View, While,
    base::work::{Asking, Did, Every, Failed, Job, Next, Then},
    now_ms,
    shared::{
        error,
        github::{KnownRepository, Visited, github_id},
        permissions::Moot,
        repositories::{self as shared_repositories, Head, LastRead, Reader, all_listed},
    },
};
use meh_link::{
    api::{
        News,
        background_jobs::{JobKey, JobKind},
        extensions::{AddRepository, RemoveRepository, Yours},
        settings::Change,
    },
    icons::sum_of,
    release::Version,
    shared::{self, ExtensionRepository, SignInUse, setting::CantSet},
    text_sanitize::on_one_line,
};
use meh_proto::{
    extension::{GitSource, InstalledExtension, Origin, Package, is_name, ours_in, own_id},
    id::ProjectId,
};
use reading::{Reading, RunsSql, Unreadable, read};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

const OPEN: Duration = Duration::from_secs(5 * 60);
const CLOSED: Duration = Duration::from_secs(60 * 60);
const LONGEST_LOOK: Duration = Duration::from_secs(15 * 60);
const PROJECT_IS_GONE: &str = "the project it was asked in is gone";
pub(super) const ISNT_THERE: &str = "that isn't in its repository any more. Look again";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub folder: String,
    pub name: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub needs_a_newer_meh: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub mark: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unusable: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Catalog {
    pub id: u64,
    pub name: String,
    pub commit: String,
    pub read_by: String,
    pub looked_ms: u64,
    pub had_skills: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skills_group: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refused: Option<RefusedCommit>,
    pub entries: Vec<Entry>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub installed_newer: BTreeMap<String, u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefusedCommit {
    pub commit: String,
    pub why: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SkillsListing {
    pub group: Option<String>,
}

impl SkillsListing {
    pub fn whose(&self) -> String {
        match &self.group {
            Some(group) => format!("for projects in {}", on_one_line(group)),
            None => "for every project".to_owned(),
        }
    }
}

pub type Catalogs = BTreeMap<String, Arc<Catalog>>;

impl Catalog {
    fn is_newest(&self, head: &Head) -> bool {
        let read_by = Version::own().to_string();
        *self.last_commit() == head.commit && self.read_by == read_by
    }

    fn last_commit(&self) -> &String {
        let refused = self.refused.as_ref().map(|its| &its.commit);
        refused.unwrap_or(&self.commit)
    }

    fn has_its_packages(&self, state: &State) -> bool {
        let mut usable = self.entries.iter().filter(|its| !its.mark.is_empty());
        usable.all(|its| state.packages.contains_key(&its.mark))
    }

    pub(super) fn is_outdated_by(
        &self,
        kept: &InstalledExtension,
        extension: &str,
        mark: &str,
    ) -> bool {
        let is_newer = self.installed_newer.contains_key(extension);
        is_newer && kept.origin() == Origin::Repository(self.id) && kept.mark != mark
    }

    fn carry_over(&mut self, before: &Self) {
        self.skills_group.clone_from(&before.skills_group);
        let newer = before.installed_newer.iter();
        let newer = newer.filter(|(_, asked_ms)| **asked_ms > self.looked_ms);
        self.installed_newer = newer.map(|(id, at)| (id.clone(), *at)).collect();
    }

    pub fn entry(&self, extension: &str) -> Option<&Entry> {
        self.entries
            .iter()
            .find(|its| !its.name.is_empty() && own_id(&its.name) == extension)
    }

    pub fn source(&self, folder: &str) -> GitSource {
        GitSource {
            id: self.id,
            repository: self.name.clone(),
            commit: self.commit.clone(),
            folder: folder.to_owned(),
        }
    }
}

pub fn sum(catalogs: &Catalogs) -> String {
    let all = catalogs.iter().map(|(repository, its)| {
        let shown = Catalog {
            looked_ms: 0,
            ..Catalog::clone(its)
        };
        (repository, shown)
    });
    let all: BTreeMap<_, _> = all.collect();
    match all.is_empty() {
        true => String::new(),
        false => sum_of(&serde_json::to_vec(&all).expect("a catalog always serializes")),
    }
}

pub fn offers(state: &State, settings: &shared::State) -> Vec<Offer> {
    let listed = all_listed(settings);
    let catalogs = state.catalogs.iter();
    let catalogs = catalogs.filter(|(repository, _)| listed.contains(repository));
    let all = catalogs.flat_map(|(_, catalog)| {
        let usable = catalog.entries.iter().filter(|its| !its.mark.is_empty());
        usable.filter_map(|its| {
            let id = own_id(&its.name);
            let kept = settings.extensions.get(&id);
            let kept = kept.filter(|_| settings.has_on(&id));
            if kept.is_some_and(|kept| catalog.is_outdated_by(kept, &id, &its.mark)) {
                return None;
            }
            let loaded = state.packages.get(&its.mark)?;
            let source = catalog.source(&its.folder);
            Some(Offer::from_repository(&its.name, &its.mark, loaded, source))
        })
    });
    let mut seen = BTreeSet::new();
    all.filter(|offer| seen.insert((offer.id.clone(), offer.repository())))
        .collect()
}

fn needs_a_review(offer: &Offer, had: &InstalledExtension) -> bool {
    let may_say =
        |kept: &InstalledExtension| ours_in(&kept.manifest).is_ok_and(|ours| ours.scopes.say);
    offer.kept.runs_a_program()
        || may_say(&offer.kept)
        || !RequestedPermissions::allows_update(&offer.id, had, &offer.kept)
}

pub fn yours(settings: &shared::State, offer: &Offer) -> Yours {
    let kept = settings.extensions.get(&offer.id);
    let Some(kept) = kept.filter(|_| settings.has_on(&offer.id)) else {
        return Yours::Nothing;
    };
    if kept.origin() != offer.origin() {
        return Yours::Own;
    }
    match kept.mark == offer.mark {
        true => Yours::Current,
        false => Yours::Older {
            wants_more: needs_a_review(offer, kept),
        },
    }
}

pub fn due(state: &State, settings: &shared::State) -> Vec<Offer> {
    let mut all = offers(state, settings);
    let is_due = |offer: &Offer| yours(settings, offer) == Yours::Older { wants_more: false };
    all.retain(is_due);
    all
}

fn key(repository: &str) -> JobKey {
    JobKey::new(JobKind::ExtensionRepositories, repository)
}

pub fn trouble<'a>(
    work: &'a meh_link::api::background_jobs::JobStates,
    repository: &str,
) -> Option<&'a String> {
    work.get(&key(repository))?.trouble.as_ref()
}

pub fn follow(view: &mut View) {
    let index = view.index();
    let every = Every {
        open: Some(match index.github.is_signed_in() {
            true => OPEN,
            false => CLOSED,
        }),
        closed: Some(CLOSED),
    };
    let catalogs = &view.mine::<State>().catalogs;
    let jobs = all_listed(&index.state).into_iter().map(|repository| {
        let catalog = catalogs.get(repository);
        let looked = catalog
            .filter(|its| its.refused.is_none() && its.read_by == Version::own().to_string());
        Job {
            key: key(repository),
            every,
            last_ms: looked.map(|its| its.looked_ms),
            limit: LONGEST_LOOK,
            is_shown: true,
        }
    });
    let jobs: Vec<_> = jobs.collect();
    let wanted = jobs.iter().map(|job| job.key.clone()).collect();
    view.work(|work| {
        work.keep_only(JobKind::ExtensionRepositories, &wanted);
        for job in jobs {
            work.want(job, look);
        }
    });
}

pub fn look_now(view: &mut View) -> Vec<Asking> {
    let all = all_listed(&view.index().state);
    let all: Vec<_> = all.into_iter().map(|its| key(its)).collect();
    let now_ms = now_ms();
    view.work(|work| all.iter().map(|key| work.now(key, now_ms)).collect())
}

pub fn look_again(view: &mut View) {
    let all = all_listed(&view.index().state);
    let all: Vec<_> = all.into_iter().map(|its| key(its)).collect();
    view.work(|work| all.iter().for_each(|key| work.again(key)));
}

fn as_long_as_its_this(why: String, looked_ms: u64) -> Failed {
    Failed {
        why: why.into(),
        then: Then::Next(Next::UsualSince(looked_ms)),
    }
}

pub(super) async fn look(gateway: Gateway, repository: String) -> Did {
    let (github, known, has_its_packages) = gateway.with(|core| {
        let view = core.view();
        let state = view.mine::<State>();
        let known = state.catalogs.get(&repository).cloned().unwrap_or_default();
        let has_its_packages = known.has_its_packages(state);
        (view.github().clone(), known, has_its_packages)
    });
    let last_read = LastRead {
        id: known.id,
        name: known.name.clone(),
        commit: known.last_commit().clone(),
        needed_sign_in: false,
    };
    let reader = Reader::Extensions;
    let head = shared_repositories::look(&gateway, &repository, reader, last_read).await?;
    let looked_ms = head.looked_ms;
    let (reading, has_skills, refused) = match has_its_packages && known.is_newest(&head) {
        true => {
            let refused = known.refused.as_ref().map(|its| its.why.clone());
            (None, false, refused)
        }
        false => {
            let clone = github.clone_of(head.id, &head.name, head.source).await;
            let read = match clone.map_err(Unreadable::from) {
                Ok(clone) => {
                    let its = (&*head.name, &*head.commit);
                    read(&clone, its, RunsSql::InMemory).await
                }
                Err(error) => Err(error),
            };
            match read {
                Ok(reading) => {
                    let has_skills = reading.has_skills;
                    (Some(reading), has_skills, None)
                }
                Err(Unreadable::AsLongAsItsThis { why, has_skills }) => {
                    (None, has_skills, Some(why))
                }
                Err(Unreadable::ForNow(trouble)) => return Err(trouble.into()),
            }
        }
    };
    let (commit, refused_commit) = match &refused {
        None => (head.commit, None),
        Some(why) => {
            let (commit, why) = (head.commit, why.clone());
            (known.commit.clone(), Some(RefusedCommit { commit, why }))
        }
    };
    let catalog = Catalog {
        id: head.id,
        name: head.name,
        commit,
        read_by: Version::own().to_string(),
        refused: refused_commit,
        looked_ms,
        ..Catalog::clone(&known)
    };
    has_looked(&gateway, &repository, catalog, (reading, has_skills))?;
    match refused {
        Some(why) => Err(as_long_as_its_this(why, looked_ms)),
        None => Ok(Next::UsualSince(looked_ms)),
    }
}

fn has_looked(
    gateway: &Gateway,
    repository: &str,
    mut catalog: Catalog,
    (reading, has_skills): (Option<Reading>, bool),
) -> Result<()> {
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            if !all_listed(step.settings()).contains(&repository.to_owned()) {
                return Ok(());
            }
            let now = step.mine::<State>().catalogs.get(repository);
            if now.is_some_and(|now| now.id != catalog.id) {
                return Ok(());
            }
            if let Some(now) = now {
                catalog.carry_over(now);
            }
            if let Some(reading) = reading {
                for (mark, package) in &reading.packages {
                    super::storage::put_package(step, mark, package)?;
                }
                catalog.entries = reading.entries;
            }
            if has_skills && !catalog.had_skills {
                let group = catalog.skills_group.clone();
                catalog.had_skills = add_its_skills(step, repository, group)?;
            }
            put(step, repository, catalog)?;
            super::fit(step)
        })?;
        super::follow(&mut core.view());
        Ok(())
    })
}

fn add_its_skills(step: &mut Step, repository: &str, group: Option<String>) -> Result<bool> {
    let settings = step.settings();
    if settings.skills.contains_key(repository) {
        return Ok(true);
    }
    if !settings.extension_repositories.contains_key(repository) {
        return Ok(false);
    }
    let sign_in = settings.sign_in_use(repository);
    let adds = Change::AddSkills {
        repository: repository.to_owned(),
        group,
    };
    let added = step.set(&adds).and_then(|()| {
        step.edit(|state| {
            let its = state.skills.get_mut(repository);
            its.into_iter().for_each(|its| its.sign_in = sign_in);
            Ok(())
        })
    });
    match added {
        Err(GatewayError::CantSet(why)) => {
            tracing::warn!("exception.message" = %why, "couldn't add a repository's skills");
            Ok(false)
        }
        set => set.map(|()| true),
    }
}

fn put(step: &mut Step, repository: &str, catalog: Catalog) -> Result<()> {
    store::put_catalog(step.tx(), repository, Some(&catalog))?;
    let repository = repository.to_owned();
    step.change(move |state: &mut State| {
        state.catalogs.insert(repository, Arc::new(catalog));
    });
    Ok(())
}

pub fn fit(step: &mut Step) -> Result<Catalogs> {
    let listed = all_listed(step.settings());
    let mut catalogs = store::catalogs(step.tx())?;
    let gone = catalogs.keys().filter(|its| !listed.contains(its));
    let gone: Vec<_> = gone.cloned().collect();
    for repository in &gone {
        catalogs.remove(repository);
        store::put_catalog(step.tx(), repository, None)?;
    }
    let mark = sum(&catalogs);
    if step.index().extension_catalogs != mark {
        step.show(News::ExtensionCatalogs { mark });
    }
    let now = catalogs.clone();
    step.change(move |state: &mut State| state.catalogs = now);
    Ok(catalogs)
}

pub fn add_listed(step: &mut Step, asked: &AddRepository) -> Result<bool> {
    let repository = &asked.repository;
    let is_listed = all_listed(step.settings()).contains(repository);
    let before = step.settings().sign_in_use(repository);
    step.set(asked)?;
    let is_allowed_more = is_listed && before != step.settings().sign_in_use(repository);
    let is_accepted = shared_repositories::accept_unproven(step, repository)?;
    if is_accepted {
        step.log(format!("went on with the repository {repository}"));
    }
    Ok(is_accepted || is_allowed_more)
}

pub fn has_skills(state: &State, id: u64) -> bool {
    let mut all = state.catalogs.values();
    all.any(|its| its.id == id && its.had_skills)
}

pub struct ToList {
    pub known: KnownRepository,
    pub has_skills: bool,
    pub entries: Vec<Entry>,
    pub packages: BTreeMap<String, Package>,
    pub refused: Option<String>,
}

impl ToList {
    pub async fn read(Visited { known, clone, .. }: &Visited) -> error::Result<Self> {
        let its = (&*known.name, &*known.commit);
        let (reading, refused) = match read(clone, its, RunsSql::Never).await {
            Ok(reading) => (reading, None),
            Err(Unreadable::AsLongAsItsThis { why, has_skills }) => {
                let nothing = Reading {
                    has_skills,
                    ..Reading::default()
                };
                (nothing, Some(why))
            }
            Err(Unreadable::ForNow(trouble)) => return Err(trouble),
        };
        Ok(Self {
            known: known.clone(),
            has_skills: reading.has_skills,
            entries: reading.entries,
            packages: reading.packages,
            refused,
        })
    }

    pub fn names(&self, is_usable: bool) -> String {
        let all = self.entries.iter().filter(|its| !its.name.is_empty());
        let all = all.filter(|its| its.unusable.is_none() == is_usable);
        let names: BTreeSet<_> = all.map(|its| on_one_line(&its.name)).collect();
        names.into_iter().collect::<Vec<_>>().join(", ")
    }

    pub fn with_one(source: &GitSource, has_skills: bool, package: &Package) -> Result<Self> {
        let kept = InstalledExtension::without_files(package);
        let name = package.name().map_err(|why| refused(&why))?;
        let entry = Entry {
            folder: source.folder.clone(),
            title: kept.name().unwrap_or_else(|| name.clone()),
            icon: kept.icon().filter(|icon| is_name(icon)),
            mark: package.mark(),
            name,
            ..Entry::default()
        };
        Ok(Self {
            known: KnownRepository {
                id: source.id,
                github_id: github_id(source.id),
                name: source.repository.clone(),
                commit: source.commit.clone(),
                ..KnownRepository::default()
            },
            has_skills,
            entries: vec![entry],
            packages: BTreeMap::new(),
            refused: None,
        })
    }
}

fn lists(step: &mut Step, repository: &str, sign_in: SignInUse) -> Result<()> {
    let settings = step.settings();
    if !settings.extension_repositories.contains_key(repository) {
        let has_skills = settings.skills.contains_key(repository);
        let before = has_skills.then(|| settings.sign_in_use(repository));
        step.set(&AddRepository {
            repository: repository.to_owned(),
        })?;
        step.edit(|state| {
            let its = ExtensionRepository {
                sign_in: before.unwrap_or(sign_in),
            };
            let all = &mut state.extension_repositories;
            all.insert(repository.to_owned(), its);
            Ok(())
        })?;
    }
    step.edit(|state| {
        state.allows_sign_in(repository, sign_in);
        Ok(())
    })
}

pub fn skills_listing(
    state: &State,
    settings: &shared::State,
    repository: &str,
    asked_in: Option<ProjectId>,
) -> std::result::Result<Option<SkillsListing>, Moot> {
    let project = asked_in.map(|project| {
        let project = settings.projects.get(&project);
        project.ok_or_else(|| Moot::Gone(PROJECT_IS_GONE.to_owned()))
    });
    let asked_for = project.transpose()?.and_then(|its| its.group.clone());
    if settings.skills.contains_key(repository) {
        return Ok(None);
    }
    let is_listed = settings.extension_repositories.contains_key(repository);
    let group = match state.catalogs.get(repository) {
        Some(catalog) => catalog.skills_group.clone(),
        None => asked_for.filter(|_| !is_listed),
    };
    Ok(Some(SkillsListing { group }))
}

pub fn list(
    step: &mut Step,
    repository: &str,
    (sign_in, asked_in): (SignInUse, Option<ProjectId>),
    its: ToList,
) -> Result<()> {
    let ToList {
        known,
        has_skills,
        entries,
        packages,
        refused: unreadable,
    } = its;
    let listing = skills_listing(step.mine(), step.settings(), repository, asked_in);
    let listing = listing.map_err(|_| refused(PROJECT_IS_GONE))?;
    let skills_group = listing.and_then(|its| its.group);
    lists(step, repository, sign_in)?;
    let before = step.mine::<State>().catalogs.get(repository).cloned();
    let before = before.as_deref();
    let is_same = |its: &Catalog| {
        shared_repositories::is_same(step, repository, &known).map(|is| is || its.id == known.id)
    };
    if !before.map_or(Ok(true), is_same)? || before.is_some_and(|its| its.commit == known.commit) {
        return Ok(());
    }
    for (mark, package) in &packages {
        super::storage::put_package(step, mark, package)?;
    }
    let has_its_skills = has_skills && add_its_skills(step, repository, skills_group.clone())?;
    shared_repositories::keep(step, repository, &known)?;
    let (commit, entries, refused) = match unreadable {
        Some(why) => {
            let commit = known.commit;
            let refused = Some(RefusedCommit { commit, why });
            let last = before.map(|its| (its.commit.clone(), its.entries.clone()));
            let (commit, entries) = last.unwrap_or_default();
            (commit, entries, refused)
        }
        None => (known.commit, entries, None),
    };
    let mut catalog = Catalog {
        id: before.map_or(known.id, |its| its.id),
        name: known.name,
        commit,
        refused,
        had_skills: has_its_skills || before.is_some_and(|its| its.had_skills),
        skills_group,
        entries,
        ..Catalog::default()
    };
    if let Some(before) = before {
        catalog.carry_over(before);
    }
    put(step, repository, catalog)
}

pub fn is_installed(step: &mut Step, (id, extension): (u64, &str), asked_ms: u64) -> Result<()> {
    let catalogs = step.mine::<State>().catalogs.iter();
    let older = catalogs.filter(|(_, its)| its.id == id && its.looked_ms < asked_ms);
    let older: Vec<_> = older
        .map(|(listed, its)| (listed.clone(), Catalog::clone(its)))
        .collect();
    for (listed, mut catalog) in older {
        catalog
            .installed_newer
            .insert(extension.to_owned(), asked_ms);
        put(step, &listed, catalog)?;
    }
    Ok(())
}

pub fn package(step: &Step, offer: &Offer) -> Result<Package> {
    let package = store::package(step.tx(), &offer.mark)?;
    package.ok_or_else(|| refused(ISNT_THERE))
}

pub fn keep_offer(step: &mut Step, offer: &Offer) -> Result<()> {
    let package = package(step, offer)?;
    keep(step, offer.id.clone(), package, offer.source.clone())
}

pub fn its_extensions(
    settings: &shared::State,
    id: Option<u64>,
    repository: &str,
) -> BTreeSet<String> {
    let all = settings.extensions.iter().filter(|(_, kept)| {
        let source = kept.source.as_ref();
        source.is_some_and(|its| match id {
            Some(id) => its.id == id,
            None => its.repository.eq_ignore_ascii_case(repository),
        })
    });
    all.map(|(extension, _)| extension.clone()).collect()
}

pub fn remove(step: &mut Step, asked: &RemoveRepository) -> Result<()> {
    let repository = &asked.repository;
    if !all_listed(step.settings()).contains(repository) {
        return Err(CantSet::Gone("repository").into());
    }
    let catalogs = &step.mine::<State>().catalogs;
    let id = catalogs.get(repository).map(|its| its.id);
    let extensions = its_extensions(step.settings(), id, repository);
    if extensions != asked.extensions {
        return Err(refused(CHANGED));
    }
    let now_ms = step.now_ms();
    step.edit(|state| {
        for extension in &extensions {
            state.remove_extension(extension, now_ms)?;
        }
        state.extension_repositories.remove(repository);
        state.skills.remove(repository);
        Ok(())
    })?;
    step.log(format!("removed the repository {repository}"));
    Ok(())
}
