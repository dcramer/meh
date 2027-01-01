use super::{host::SignedIn, html_page::threads_revision};
use crate::{
    Result, View,
    components::{
        artifacts,
        extensions::{self, AccountCacheAccess},
        views::{self, Now, PageIdentity, RestsOn, Trial},
    },
    shared::{access::Asker, account, api::where_it_runs},
};
use meh_extensions::{
    Account, Artifact, ArtifactAccount, Extension, InAccount, Project, SendsTo, Thread,
    ThreadInList,
};
use meh_link::{
    api::{
        Index, Listed, Scope,
        extensions::GetAccountUser,
        threads_below, threads_in,
        views::{GetArtifactGlances, GetPanels, Inside, PageOf, What, mark_of},
    },
    legacy_chats::as_project,
    rpc::{RpcError, RpcErrorKind},
    shared::State as Settings,
};
use meh_proto::{
    artifact::ArtifactSummary,
    extension::{
        ExtensionId, Origin, Package, PageId, PageOf as ManifestPageOf, ours_in, scopes_in,
    },
    folder::Watched,
    id::{ArtifactId, ProjectId, ThreadId},
    thread::ThreadTarget,
    ui::{MEHS_PANELS, PageKey},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Of {
    Thread(ThreadId),
    Artifact(ArtifactId),
    Project(ProjectId, Option<PageId>),
    Account(Option<PageId>),
    Settings,
}

impl Of {
    pub fn of_page(of: PageOf, page: Option<PageId>) -> Self {
        match of {
            PageOf::Project { project } => Self::Project(project, page),
            PageOf::Account => Self::Account(page),
        }
    }

    pub fn page(self) -> Option<PageId> {
        match self {
            Self::Project(_, page) | Self::Account(page) => page,
            Self::Thread(_) | Self::Artifact(_) | Self::Settings => None,
        }
    }

    pub fn inside(self) -> Inside {
        match self {
            Self::Thread(_) => Inside::Thread,
            Self::Artifact(_) => Inside::Artifact,
            Self::Project(_, _) => Inside::Project,
            Self::Account(_) => Inside::Account,
            Self::Settings => Inside::Settings,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum About {
    Thread(Box<Thread>),
    Artifact(Box<Artifact>),
    Project(Project),
    Account(InAccount),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tried {
    pub thread: ThreadId,
    pub package: std::result::Result<Package, String>,
    pub files: Vec<Watched>,
    pub manifest: Arc<str>,
    pub newest: Option<String>,
    pub is_older: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Given {
    pub id: String,
    pub from: String,
    pub who: String,
    pub tried: Option<Tried>,
    pub about: About,
    pub artifact_pin: Option<(u64, u64)>,
    pub listed: Vec<ThreadInList>,
    pub signed_in: Option<SignedIn>,
    pub cache_access: Option<AccountCacheAccess>,
    pub page_identity: Option<PageIdentity>,
    pub resources: BTreeMap<String, String>,
}

pub fn page_key(id: &str, of: Of) -> Option<PageKey> {
    let extension = id.parse::<ExtensionId>().ok()?;
    match of {
        Of::Account(page) => Some(PageKey::Account { extension, page }),
        Of::Project(project, page) => Some(PageKey::Project {
            project,
            extension,
            page,
        }),
        Of::Thread(_) | Of::Artifact(_) | Of::Settings => None,
    }
}

pub fn target_of(view: &View, of: Of) -> Option<ThreadTarget> {
    match of {
        Of::Thread(thread) => index_of(view, thread).map(|its| its.target),
        Of::Artifact(_) | Of::Project(..) | Of::Account(_) | Of::Settings => None,
    }
}

pub fn resources_of(view: &View, id: &str, of: Of) -> Option<BTreeMap<String, String>> {
    let state = &view.index().state;
    target_of(view, of).map_or_else(
        || Some(BTreeMap::new()),
        |target| state.panel_resources(id, target),
    )
}

fn isnt_there(id: &str) -> RpcError {
    let name = meh_proto::extension::name_of(id);
    RpcError::new(RpcErrorKind::Gone, format!("{name} shows nothing here"))
}

pub fn who_tries(trial: &Trial) -> String {
    mark_of(&("tries", &trial.folder, trial.since))
}

pub fn may_see_trials(view: &View, asker: &Asker, thread: ThreadId) -> bool {
    let its_device = index_of(view, thread).map(|its| its.worker);
    its_device.is_some_and(|its| its == asker.device() || asker.may(view, Scope::Admin))
}

fn trial_for(view: &View, asker: &Asker, thread: ThreadId) -> Option<Trial> {
    views::trial(view, thread).filter(|_| may_see_trials(view, asker, thread))
}

fn first_project_page(manifest: &str) -> Option<Option<PageId>> {
    let ours = ours_in(manifest).ok()?;
    if ours.panel.is_some() {
        return None;
    }
    ours.all_pages()
        .find(|(_, page)| page.of == ManifestPageOf::Project)
        .map(|(id, _)| id)
}

impl Given {
    pub fn now(view: &View, id: &str, of: Of) -> Result<Self> {
        let state = &view.index().state;
        let kept = state.extensions.get(id);
        let manifest = kept.map(|kept| &*kept.manifest).unwrap_or_default();
        if let Of::Project(_, page) | Of::Account(page) = of {
            let expected = match of {
                Of::Project(_, _) => ManifestPageOf::Project,
                Of::Account(_) => ManifestPageOf::Account,
                _ => unreachable!(),
            };
            let declared = ours_in(manifest)
                .ok()
                .and_then(|ours| ours.page_by_id(page).map(|its| its.of));
            if declared != Some(expected) {
                return Err(isnt_there(id).into());
            }
        }
        let from = state.who_answers(id, of.inside(), of.page());
        let from = from.ok_or_else(|| isnt_there(id))?;
        if let Some(target) = target_of(view, of)
            && !state.shows_panel_in(id, target)
        {
            return Err(isnt_there(id).into());
        }
        let resources = resources_of(view, id, of).ok_or_else(|| isnt_there(id))?;
        Ok(Self {
            resources,
            ..Self::that(view, (id, manifest, from), of)?
        })
    }

    pub fn tried(view: &View, (thread, trial): (ThreadId, &Trial), of: Of) -> Result<Self> {
        Self::tried_as(view, (thread, trial), &trial.manifest, of)
    }

    pub fn tried_as(
        view: &View,
        (thread, trial): (ThreadId, &Trial),
        manifest: &Arc<str>,
        of: Of,
    ) -> Result<Self> {
        let who = who_tries(trial);
        let its = Self::that(view, (&trial.extension, manifest, who), of)?;
        let its = Self {
            tried: Some(Tried {
                thread,
                package: Err("it hasn't been read yet".to_owned()),
                files: vec![],
                manifest: manifest.clone(),
                newest: trial.now.clone(),
                is_older: false,
            }),
            page_identity: None,
            ..its
        };
        Ok(its.with_what_its_trial_keeps(view, trial))
    }

    pub fn keeps_apart(&self, view: &View) -> bool {
        let state = &view.index().state;
        let replaces = || state.same_name_from_elsewhere(&self.id, Origin::Own);
        self.tried.is_some() && !replaces().is_empty()
    }

    fn with_what_its_trial_keeps(mut self, view: &View, trial: &Trial) -> Self {
        if !self.keeps_apart(view) {
            return self;
        }
        match &mut self.about {
            About::Thread(its) => {
                let kept = &trial.kept;
                for (all, value) in [
                    (&mut its.notes, &kept.note),
                    (&mut its.choices, &kept.choice),
                ] {
                    match value {
                        Some(value) => drop(all.insert(self.id.clone(), value.clone())),
                        None => drop(all.remove(&self.id)),
                    }
                }
                for value in its.options.values_mut() {
                    *value = false;
                }
            }
            About::Project(its) => {
                for value in its.options.values_mut() {
                    *value = false;
                }
            }
            About::Account(its) => {
                for value in its.options.values_mut() {
                    *value = false;
                }
            }
            About::Artifact(_) => {}
        }
        self
    }

    pub fn trial(&self, view: &View) -> Option<Trial> {
        let trial = views::trial(view, self.tried.as_ref()?.thread);
        trial.filter(|trial| who_tries(trial) == self.who)
    }

    pub fn may_be_clicked(&self, view: &View, of: Of) -> bool {
        match (&self.tried, self.trial(view)) {
            (Some(its), Some(trial)) => its.newest == trial.now && (!its.is_older || trial.fails),
            _ => self.is_still(view, of),
        }
    }

    pub fn is_still(&self, view: &View, of: Of) -> bool {
        match &self.tried {
            Some(_) => self.trial(view).is_some(),
            None => {
                let from = view
                    .index()
                    .state
                    .who_answers(&self.id, of.inside(), of.page());
                if let Some(target) = target_of(view, of)
                    && !view.index().state.shows_panel_in(&self.id, target)
                {
                    return false;
                }
                let resources = resources_of(view, &self.id, of);
                if from.as_ref() != Some(&self.from) || resources.as_ref() != Some(&self.resources)
                {
                    return false;
                }
                if let Some(expected) = &self.cache_access {
                    return extensions::validate_account_cache_access(view, expected).is_ok();
                }
                true
            }
        }
    }

    pub fn package(&self, view: &View) -> Result<std::result::Result<Package, String>> {
        match &self.tried {
            Some(its) => Ok(its.package.clone()),
            None => {
                let package = extensions::package(view, &self.id);
                Ok(Ok(package.ok_or_else(|| isnt_there(&self.id))?))
            }
        }
    }

    pub fn loads(&self, package: &Package) -> std::result::Result<Extension, String> {
        match &self.tried {
            Some(_) => Extension::tried(package),
            None => Extension::kept(&self.id, package),
        }
    }

    fn that(view: &View, (id, manifest, from): (&str, &str, String), of: Of) -> Result<Self> {
        let index = view.index();
        let state = &index.state;
        let options = options_for(state, id, manifest);
        let mut artifact_pin = None;
        let (about, listed) = match of {
            Of::Thread(thread) => {
                where_it_runs(view, thread)?;
                let mut its = Thread::from_listed_for_extension(
                    thread,
                    &index.threads[&thread],
                    state,
                    Some(id),
                );
                its.options = options;
                (About::Thread(Box::new(its)), threads_of(index, of))
            }
            Of::Artifact(artifact) => {
                let summary = index
                    .artifacts
                    .get(&artifact)
                    .ok_or_else(|| RpcError::new(RpcErrorKind::Gone, "artifact not found"))?;
                artifact_pin = Some((summary.latest_version, summary.ownership_generation));
                let saved =
                    view.read(|db| Ok(artifacts::load_extension_note(db, artifact, id)))??;
                let its = artifact_for_extension(state, id, summary, saved);
                (About::Artifact(Box::new(its)), vec![])
            }
            Of::Project(project, _) => {
                let name = state.target_name(state.resolve_target(project));
                let name = name.ok_or_else(|| isnt_there(id))?.into_owned();
                let its = Project {
                    id: project,
                    name,
                    options,
                };
                (About::Project(its), threads_of(index, of))
            }
            Of::Account(_) | Of::Settings => {
                (About::Account(in_account(view, id, of, options)?), vec![])
            }
        };
        let signed_in = match &about {
            About::Account(its) if its.account.signed_in => Some(SignedIn {
                extension: named(id)?,
                drawn_for: its.sign_in.clone(),
            }),
            _ => None,
        };
        let cache_access = match of {
            Of::Account(_) => Some(extensions::account_cache_access(view, named(id)?)?),
            _ => None,
        };
        let listed = match scopes_in(manifest).is_ok_and(|scopes| scopes.threads) {
            true => ThreadInList::from_ids(listed, &index.threads),
            false => vec![],
        };
        let page_identity = page_key(id, of).and_then(|key| views::page_identity(view, key));
        Ok(Self {
            id: id.to_owned(),
            who: from.clone(),
            from,
            tried: None,
            about,
            artifact_pin,
            listed,
            signed_in,
            cache_access,
            page_identity,
            resources: BTreeMap::new(),
        })
    }

    pub fn mark(&self) -> String {
        let about = match &self.about {
            About::Thread(its) => {
                json!([its, its.notes.get(&self.id), its.choices.get(&self.id)])
            }
            About::Artifact(its) => json!(its),
            About::Project(its) => json!(its),
            About::Account(its) => json!(its),
        };
        let cache = self
            .cache_access
            .as_ref()
            .map(|its| (&its.installation, &its.generation));
        mark_of(&(&self.who, about, &self.listed, cache, &self.resources))
    }
}

pub fn artifact_for_extension(
    state: &Settings,
    id: &str,
    summary: &ArtifactSummary,
    saved: Option<Value>,
) -> Artifact {
    let kept = state.extensions.get(id);
    let account = id.parse().ok();
    let account = account.and_then(|id| state.is_signed_in_to_resource(id));
    Artifact {
        id: summary.id,
        name: summary.name.clone(),
        icon: summary.icon.clone(),
        version: summary.latest_version,
        state_rev: summary.state_rev,
        updated_at_ms: summary.updated_at_ms,
        scope: "thread".to_owned(),
        archived: summary.archived_at_ms.is_some(),
        is_sandboxed: summary.is_sandboxed,
        hosts: kept.map(|kept| kept.hosts()).unwrap_or_default(),
        account: account.map(|signed_in| ArtifactAccount { signed_in }),
        saved,
        idempotency_key: None,
    }
}

pub fn threads_of(index: &Index, of: Of) -> Vec<ThreadId> {
    match of {
        Of::Thread(thread) => {
            let its = |id: &ThreadId| index.threads.get(id).map(|its| its.target);
            let mut below = threads_below(&index.threads, thread);
            below.retain(|id| its(id) == its(&thread));
            below
        }
        Of::Project(project, _) => threads_in(index, index.state.resolve_target(project)),
        Of::Artifact(_) | Of::Account(_) | Of::Settings => vec![],
    }
}

pub struct ArtifactViews {
    pub given: Vec<Given>,
    pub now: Now,
}

pub fn artifact_views(view: &View, asked: &GetArtifactGlances) -> Result<ArtifactViews> {
    let artifact = asked.artifact;
    if !view.index().artifacts.contains_key(&artifact) {
        return Err(RpcError::new(RpcErrorKind::Gone, "artifact not found").into());
    }
    let places = view
        .index()
        .state
        .views(&BTreeMap::new())
        .into_iter()
        .filter(|its| its.inside == Inside::Artifact);
    let given: Vec<Given> = places
        .map(|its| Given::now(view, &its.extension, Of::Artifact(artifact)))
        .collect::<Result<_>>()?;
    let marks: Vec<_> = given.iter().map(Given::mark).collect();
    let now = Now {
        given: mark_of(&marks),
        seq: None,
    };
    Ok(ArtifactViews { given, now })
}

pub fn is_mehs(view: &View, panel: &str) -> bool {
    !view.index().state.extensions.contains_key(panel) && MEHS_PANELS.contains(&panel)
}

pub struct Tabs {
    pub is_away: bool,
    pub has_mehs: bool,
    pub given: Vec<Given>,
    pub now: Now,
}

pub fn tabs(view: &View, asker: &Asker, asked: &GetPanels) -> Result<Tabs> {
    let thread = asked.thread;
    let is_away = !view.is_linked(where_it_runs(view, thread)?);
    let is_wanted = |id: &str| asked.only.as_deref().is_none_or(|only| only == id);
    let state = &view.index().state;
    let has_mehs = asker.may(view, Scope::Admin) && MEHS_PANELS.into_iter().any(is_wanted);
    let all = state.views(&BTreeMap::new()).into_iter();
    let trial = trial_for(view, asker, thread);
    let target = target_of(view, Of::Thread(thread));
    let is_shown = |id: &str| target.is_none_or(|target| state.shows_panel_in(id, target));
    let is_tried = |id: &str| trial.as_ref().is_some_and(|its| its.extension == id);
    let all = all.filter(|its| {
        let id = &its.extension;
        its.inside == Inside::Thread && is_wanted(id) && !is_tried(id) && is_shown(id)
    });
    let given = all.map(|its| Given::now(view, &its.extension, Of::Thread(thread)));
    let mut given: Vec<_> = given.collect::<Result<_>>()?;
    if let Some(trial) = trial.as_ref().filter(|its| is_wanted(&its.extension)) {
        given.push(Given::tried(view, (thread, trial), Of::Thread(thread))?);
    }
    let is_trying = may_see_trials(view, asker, thread)
        && index_of(view, thread).is_some_and(|its| its.summary.trying.is_some());
    let marks: Vec<_> = given.iter().map(Given::mark).collect();
    let now = Now {
        given: mark_of(&(is_away, has_mehs, is_trying, marks)),
        seq: has_mehs.then(|| seq(view, thread)),
    };
    Ok(Tabs {
        is_away,
        has_mehs,
        given,
        now,
    })
}

fn index_of<'a>(view: &'a View, thread: ThreadId) -> Option<&'a Listed> {
    view.index().threads.get(&thread)
}

fn seq(view: &View, thread: ThreadId) -> u64 {
    index_of(view, thread).map_or(0, |its| its.summary.seq)
}

pub fn where_a_trial_shows(view: &View, thread: ThreadId, manifest: &str) -> Of {
    let project = index_of(view, thread).and_then(|its| as_project(its.target).project());
    match project.zip(first_project_page(manifest)) {
        Some((project, page)) => Of::Project(project, page),
        None => Of::Thread(thread),
    }
}

pub fn now_of_mehs(view: &View, thread: ThreadId) -> Result<Now> {
    where_it_runs(view, thread)?;
    let index = view.index();
    let summary = &index.threads[&thread].summary;
    let cards = summary.pull_requests().map(|pr| index.card_of(pr));
    Ok(Now {
        given: mark_of(&(
            cards.collect::<Vec<_>>(),
            index.state.advanced.completed_hours,
            summary.parent.is_some(),
        )),
        seq: Some(seq(view, thread)),
    })
}

pub fn now(view: &View, asker: &Asker, what: &What, was: &RestsOn) -> Result<Now> {
    let (id, of) = match what {
        What::Panels(asked) => return Ok(tabs(view, asker, asked)?.now),
        What::Panel(its) if is_mehs(view, &its.panel) => return now_of_mehs(view, its.thread),
        What::Panel(its) => (&its.panel, Of::Thread(its.thread)),
        What::Page(its) => (&its.extension, Of::of_page(its.of, its.page)),
        What::Artifact(its) => (&its.extension, Of::Artifact(its.artifact)),
        What::ArtifactGlances(asked) => return Ok(artifact_views(view, asked)?.now),
    };
    let trial = match of {
        Of::Thread(thread) => trial_for(view, asker, thread).map(|trial| (thread, trial)),
        _ => None,
    };
    let given = match trial.filter(|(_, trial)| trial.extension == *id) {
        Some((thread, trial)) => {
            let manifest = was.tried_as.as_ref().unwrap_or(&trial.manifest);
            let of = where_a_trial_shows(view, thread, manifest);
            Given::tried_as(view, (thread, &trial), manifest, of)?.mark()
        }
        None => Given::now(view, id, of)?.mark(),
    };
    let threads = was.threads.as_ref();
    let seq = threads.map(|threads| threads_revision(view, threads));
    Ok(Now { given, seq })
}

fn named(id: &str) -> Result<ExtensionId> {
    let id = id.parse::<ExtensionId>();
    Ok(id.map_err(|_| RpcError::from("that isn't an extension"))?)
}

fn options_for(state: &Settings, id: &str, manifest: &str) -> BTreeMap<String, bool> {
    let Ok(ours) = ours_in(manifest) else {
        return BTreeMap::new();
    };
    ours.options
        .keys()
        .map(|key| (key.clone(), state.has_option_on(id, key)))
        .collect()
}

fn in_account(view: &View, id: &str, of: Of, options: BTreeMap<String, bool>) -> Result<InAccount> {
    let state = &view.index().state;
    let extension = named(id)?;
    let sign_in = state.drawn_for(extension);
    if sign_in.is_none() && matches!(of, Of::Account(_)) {
        return Err(account::refused("sign in first"));
    }
    let user_id = sign_in.clone().and_then(|drawn_for| {
        let asked = GetAccountUser {
            extension,
            drawn_for,
        };
        account::user(view, &asked).ok()?.user_id
    });
    let account = state.extensions.get(id).and_then(|kept| kept.account());
    let site = account.map(|its| its.site()).unwrap_or_default();
    let sends_to = state.destinations.get(&extension);
    let sends_to = sends_to.map(|to| SendsTo {
        label: to.label.clone(),
        value: to.value.clone(),
    });
    Ok(InAccount {
        account: Account {
            signed_in: sign_in.is_some(),
            site,
            user_id,
        },
        sign_in: sign_in.unwrap_or_default(),
        sends_to,
        options,
    })
}
