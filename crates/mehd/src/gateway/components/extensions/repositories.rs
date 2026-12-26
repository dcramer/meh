pub(super) mod reading;

use super::{
    State,
    keeping::{CHANGED, keep, refused, remove_same_name_from_elsewhere, turn_on},
    offers::Offer,
    shown::{Agreed, Wants, agreed_to},
    store,
};
use crate::{
    gateway::{
        Gateway, GatewayError, Keep, Result, Step, View, While,
        base::work::{Asking, Did, Every, Failed, Job, Next, Then},
        shared::github::Head,
    },
    now_ms,
};
use meh_link::{
    api::{
        News,
        extensions::{AddFromRepository, RemoveRepository, Yours},
        settings::Change,
        work::{Key, Kind},
    },
    icons::sum_of,
    release::Version,
    shared::{self, setting::CantSet},
};
use meh_proto::extension::{GitSource, Kept, Origin, Package, ours_in, own_id};
use reading::{Reading, Unreadable, read};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

const OPEN: Duration = Duration::from_secs(5 * 60);
const CLOSED: Duration = Duration::from_secs(60 * 60);
const LONGEST_LOOK: Duration = Duration::from_secs(15 * 60);
const ISNT_THERE: &str = "that isn't in its repository any more. Look again";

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
    pub refused: Option<RefusedCommit>,
    pub entries: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefusedCommit {
    pub commit: String,
    pub why: String,
}

pub type Catalogs = BTreeMap<String, Arc<Catalog>>;

impl Catalog {
    fn is_newest(&self, head: &Head) -> bool {
        let read_by = Version::own().to_string();
        let refused = self.refused.as_ref().map(|its| &its.commit);
        *refused.unwrap_or(&self.commit) == head.commit && self.read_by == read_by
    }

    fn has_its_packages(&self, state: &State) -> bool {
        let mut usable = self.entries.iter().filter(|its| !its.mark.is_empty());
        usable.all(|its| state.packages.contains_key(&its.mark))
    }

    pub fn entry(&self, extension: &str) -> Option<&Entry> {
        self.entries
            .iter()
            .find(|its| !its.name.is_empty() && own_id(&its.name) == extension)
    }

    fn source(&self, folder: &str) -> GitSource {
        GitSource {
            id: self.id,
            repository: self.name.clone(),
            commit: self.commit.clone(),
            folder: folder.to_owned(),
        }
    }
}

pub fn all_listed(settings: &shared::State) -> BTreeSet<&String> {
    let all = settings.extension_repositories.keys();
    all.chain(settings.skills.keys()).collect()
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
            let loaded = state.packages.get(&its.mark)?;
            let source = catalog.source(&its.folder);
            Some(Offer::from_repository(&its.name, &its.mark, loaded, source))
        })
    });
    let mut seen = BTreeSet::new();
    all.filter(|offer| seen.insert((offer.id.clone(), offer.repository())))
        .collect()
}

fn needs_a_review(offer: &Offer, had: &Kept) -> bool {
    let may_say = |kept: &Kept| ours_in(&kept.manifest).is_ok_and(|ours| ours.scopes.say);
    offer.kept.runs_a_program()
        || may_say(&offer.kept)
        || !Wants::allows(&offer.id, had, &offer.kept)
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

fn key(repository: &str) -> Key {
    Key::new(Kind::ExtensionRepositories, repository)
}

pub fn trouble<'a>(work: &'a meh_link::api::work::Work, repository: &str) -> Option<&'a String> {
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
        work.keep_only(Kind::ExtensionRepositories, &wanted);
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

fn as_long_as_its_this(why: impl Into<String>) -> Failed {
    let why: String = why.into();
    Failed {
        why: why.into(),
        then: Then::Next(Next::Usual),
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
    let name = match known.name.is_empty() {
        true => &repository,
        false => &known.name,
    };
    let head = github.head(name).await?;
    if known.id != 0 && head.id != known.id {
        let why = format!("another repository is called {name} now");
        return Err(as_long_as_its_this(why));
    }
    let (reading, refused) = match has_its_packages && known.is_newest(&head) {
        true => (None, known.refused.as_ref().map(|its| its.why.clone())),
        false => {
            let clone = github.clone_of(head.id, &head.name).await;
            let read = match clone.map_err(Unreadable::from) {
                Ok(clone) => read(&clone, &head).await,
                Err(error) => Err(error),
            };
            match read {
                Ok(reading) => (Some(reading), None),
                Err(Unreadable::AsLongAsItsThis(why)) => (None, Some(why)),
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
        ..Catalog::clone(&known)
    };
    has_looked(&gateway, &repository, catalog, reading)?;
    match refused {
        Some(why) => Err(as_long_as_its_this(why)),
        None => Ok(Next::Usual),
    }
}

fn has_looked(
    gateway: &Gateway,
    repository: &str,
    mut catalog: Catalog,
    reading: Option<Reading>,
) -> Result<()> {
    gateway.with(|core| {
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            if !all_listed(step.settings()).contains(&repository.to_owned()) {
                return Ok(());
            }
            catalog.looked_ms = step.now_ms();
            if let Some(reading) = reading {
                for (mark, package) in &reading.packages {
                    super::keeping::put_package(step, mark, package)?;
                }
                if reading.has_skills && !catalog.had_skills {
                    add_its_skills(step, repository)?;
                }
                catalog.had_skills |= reading.has_skills;
                catalog.entries = reading.entries;
            }
            put(step, repository, catalog)?;
            super::fit(step)
        })?;
        super::follow(&mut core.view());
        Ok(())
    })
}

fn add_its_skills(step: &mut Step, repository: &str) -> Result<()> {
    let settings = step.settings();
    let is_for_both = settings.extension_repositories.contains_key(repository);
    if !is_for_both || settings.skills.contains_key(repository) {
        return Ok(());
    }
    let adds = Change::AddSkills {
        repository: repository.to_owned(),
        group: None,
    };
    match step.set(&adds) {
        Err(GatewayError::CantSet(why)) => {
            tracing::warn!("exception.message" = %why, "couldn't add a repository's skills");
            Ok(())
        }
        set => set,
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

pub fn package(step: &Step, offer: &Offer) -> Result<Package> {
    let package = store::package(step.tx(), &offer.mark)?;
    package.ok_or_else(|| refused(ISNT_THERE))
}

pub fn add(step: &mut Step, asked: &AddFromRepository) -> Result<Agreed> {
    let AddFromRepository {
        repository,
        extension,
        mark,
        agrees_to,
    } = asked;
    let origin = Origin::Repository(*repository);
    let settings = step.settings();
    let kept = settings.extensions.get(extension);
    let is_done = |kept: &Kept| kept.mark == *mark && kept.origin() == origin;
    if settings.has_on(extension) && kept.is_some_and(is_done) {
        return Ok(Agreed::Yes);
    }
    let offers = offers(step.mine(), settings);
    let offer = offers
        .into_iter()
        .find(|its| its.id == *extension && its.origin() == origin);
    let offer = offer.ok_or_else(|| refused(ISNT_THERE))?;
    if offer.mark != *mark || agreed_to(settings, extension, mark) != *agrees_to {
        return Ok(Agreed::ToAnother);
    }
    remove_same_name_from_elsewhere(step, extension, origin)?;
    keep_offer(step, &offer)?;
    turn_on(step, extension)?;
    let of = step.mine::<State>().catalogs.iter();
    let of = of.filter(|(_, catalog)| catalog.id == *repository);
    let of: Vec<_> = of.map(|(of, _)| of.clone()).collect();
    step.edit(|state| {
        for repository in of {
            let all = &mut state.extension_repositories;
            all.entry(repository).or_default();
        }
        Ok(())
    })?;
    Ok(Agreed::Yes)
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
