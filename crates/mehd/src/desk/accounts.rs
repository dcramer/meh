use super::{Desk, Held};
use crate::{
    adapter::sessions::{self, Search},
    harness::{
        AlsoTakes, SignOfASignIn, has_an_adapter, model_service::GetsToItsModels, on_device,
        one_that_takes,
    },
    log_error, repository,
    runner::{Cloud, ProviderSpec, SignInSpec, says_its_session},
    secrets::{
        account_name, chatgpt_name, cloud_name, is_chatgpt, is_profile_key, is_provider_key,
        key_name, key_of, provider_key,
    },
    store::tidying::OpenThread,
    words::say,
};
use meh_link::{
    api::{
        AgentFailure, AgentsThere, FoundAccount, Lent, OwnSignIn, ProjectsThere, Report,
        WorkerInfo, order::Lend,
    },
    shared::{Profile, State},
};
use meh_proto::{
    extension::{OfferedModel, Provider},
    id::{ProfileId, ProjectId},
    profile::{Account, Harness, Model, Organization},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Place {
    pub(super) harness: Harness,
    pub(super) folder: Option<PathBuf>,
    pub(super) account: Option<Account>,
    pub(super) models: Vec<Model>,
    #[serde(default)]
    pub(super) agent: String,
    #[serde(default)]
    pub(super) refused: bool,
    #[serde(default)]
    pub(super) as_it_is: bool,
}

impl Place {
    pub(super) fn new(harness: Harness, folder: Option<PathBuf>) -> Self {
        Self {
            harness,
            folder,
            account: None,
            models: vec![],
            agent: String::new(),
            refused: false,
            as_it_is: false,
        }
    }

    pub(super) fn as_it_is(of: Harness) -> Self {
        Self {
            as_it_is: true,
            ..Self::new(of, None)
        }
    }

    pub(super) fn usual(of: Harness, accounts: &Path) -> Self {
        Self::new(of, on_device(of).folder_of_mehs_own(accounts))
    }

    pub(super) fn is_where_it_belongs(&self) -> bool {
        let is_the_persons = self.folder.is_none() && !self.as_it_is;
        !is_the_persons
            || on_device(self.harness)
                .folder_of_mehs_own(Path::new(""))
                .is_none()
    }

    pub(super) fn is_same(&self, other: &Self) -> bool {
        self.harness == other.harness
            && self.folder == other.folder
            && self.as_it_is == other.as_it_is
    }

    pub(super) fn is_for(&self, profile: &Profile) -> bool {
        let account = self.account.as_ref();
        self.harness == profile.harness && account.is_some_and(|found| found.is(&profile.account))
    }

    fn sign_in(&self, state: &State) -> SignInSpec {
        let pays_per_use = |its: &Account| state.ways(self.harness).pays_per_use(its);
        SignInSpec {
            home: self.folder.clone(),
            cloud: self.account.as_ref().and_then(Cloud::of),
            as_it_is: self.as_it_is,
            on_plan: self.account.as_ref().is_some_and(|its| !pays_per_use(its)),
            ..SignInSpec::default()
        }
    }
}

pub(super) fn provider_of(state: &State, account: &Account) -> Option<Provider> {
    let kept = state.extensions.get(account.provider()?)?;
    kept.provider()
}

fn is_asked_for(name: &str) -> bool {
    is_chatgpt(name) || is_provider_key(name)
}

fn at_its_provider(state: &State, profile: &Profile) -> Option<ProviderSpec> {
    let account = &profile.account;
    let provider = provider_of(state, account)?;
    let id = account.provider()?;
    let key = state.keys.get(&account.provider_key()?);
    if has_an_adapter(profile.harness) {
        let agent = state
            .extensions
            .get(profile.harness.slug())?
            .agent_with_an_adapter()?;
        let its = provider.apis.iter().filter(|(api, _)| agent.speaks(**api));
        let apis: BTreeMap<_, _> = its.map(|(api, at)| (*api, at.over_https())).collect();
        return Some(ProviderSpec {
            id: id.to_owned(),
            name: state.provider_name(id),
            api: apis.values().next()?.clone(),
            models: key.map(|key| key.models.clone()).unwrap_or_default(),
            apis,
            ..ProviderSpec::default()
        });
    }
    let its = on_device(profile.harness).gets_to_its_models(account, Some(&provider))?;
    let GetsToItsModels::ThroughMeh { service, .. } = its else {
        return None;
    };
    Some(ProviderSpec {
        name: state.provider_name(id),
        api: service.over_https(),
        models: key.map(|key| key.models.clone()).unwrap_or_default(),
        ..ProviderSpec::default()
    })
}

fn organizations_missing(held: &Held) -> BTreeMap<ProfileId, Organization> {
    let profiles = held.state.profiles.iter();
    let lack_one = profiles.filter(|(_, its)| its.account.organization().is_none());
    let found = lack_one.filter_map(|(id, profile)| {
        let place = held.places.iter().find(|place| place.is_for(profile))?;
        Some((*id, place.account.as_ref()?.organization()?.clone()))
    });
    found.collect()
}

pub type SignsOfSignIns = Vec<(Harness, Option<PathBuf>, SignOfASignIn)>;

impl Desk {
    pub fn signs_of_sign_ins(&self) -> SignsOfSignIns {
        let (places, described) = {
            let held = self.0.held.lock().unwrap();
            let own = held.places.iter().filter(|place| !place.as_it_is);
            let own = own.map(|place| (place.harness, place.folder.clone()));
            (own.collect::<Vec<_>>(), held.described.clone())
        };
        let signs = places.into_iter().map(|(harness, folder)| {
            let sign = described.accounts(harness);
            let sign = sign.sign_of_a_sign_in(folder.as_deref());
            (harness, folder, sign)
        });
        signs.collect()
    }

    fn own_sign_ins(&self, held: &Held) -> Option<BTreeMap<String, OwnSignIn>> {
        let asked = held.asked.as_ref()?;
        let about = |of: Harness| {
            let its = held.places.iter().filter(|place| place.harness == of);
            let found: Vec<_> = its.filter(|place| place.account.is_some()).collect();
            let has_a_profile = |place: &&&Place| {
                let mut profiles = held.state.profiles.values();
                profiles.any(|profile| place.is_for(profile))
            };
            let known: Vec<_> = found.iter().filter(has_a_profile).collect();
            if found.is_empty() {
                OwnSignIn::Nobody
            } else if known.is_empty() {
                OwnSignIn::WithoutAProfile
            } else if known.iter().all(|place| place.refused) {
                OwnSignIn::Refused
            } else {
                OwnSignIn::WithAProfile
            }
        };
        let used = self.used(held);
        let all = asked.intersection(&used);
        Some(
            all.map(|of| (of.reported_as().to_owned(), about(*of)))
                .collect(),
        )
    }

    pub(super) fn may_ask(&self, held: &Held, of: Harness) -> bool {
        let agents = self.0.catalog.agents();
        held.described.has(of)
            && agents.is_none_or(|agents| agents.installed.contains(&of))
            && (held.chosen.get(&of) != Some(&false) || held.state.wants_agent(of))
            && !held.state.agent_is_off(of)
    }

    pub async fn look_for_accounts(&self) -> Vec<FoundAccount> {
        let places = {
            let held = self.0.held.lock().unwrap();
            let all = held.places.iter();
            let asks = all.filter(|place| self.may_ask(&held, place.harness));
            asks.cloned().collect()
        };
        self.look_at(places).await
    }

    pub(super) async fn asks_who(&self, place: &mut Place) -> Result<(), String> {
        let sign_in = place.sign_in(&self.0.held.lock().unwrap().state);
        let (account, models) = self.0.catalog.inspect(place.harness, &sign_in).await?;
        (place.account, place.models) = (account, models);
        place.agent = self.version_of(place.harness);
        Ok(())
    }

    pub(super) async fn look_at(&self, mut places: Vec<Place>) -> Vec<FoundAccount> {
        let mut asked = BTreeSet::new();
        for place in &mut places {
            match self.asks_who(place).await {
                Ok(()) => {
                    asked.insert(place.harness);
                }
                Err(error) => tracing::warn!(
                    "exception.message" = %error,
                    "gen_ai.agent.name" = place.harness.name(),
                    "couldn't ask an agent who's signed in"
                ),
            }
        }
        self.has_looked_at(places, asked)
    }

    fn brings_memory(&self, to: &Place, from: &Path) -> io::Result<()> {
        let is_the_usual = to.is_same(&Place::usual(to.harness, &self.0.home.accounts()));
        let Some(folder) = to.folder.as_ref().filter(|_| is_the_usual) else {
            return Ok(());
        };
        let _one = self.0.bringing_memory.lock().unwrap();
        let has_come = folder.with_extension("has-its-memory");
        if to.account.is_none() || has_come.exists() {
            return Ok(());
        }
        let its = on_device(to.harness);
        let home = &self.0.home;
        for repositories in [home.repositories(), home.chat_repositories()] {
            let search = Search::default();
            let memories = its.memories(&search, from, &repositories);
            search.trouble().map_err(io::Error::other)?;
            for memory in memories {
                let within = memory.strip_prefix(from).map_err(io::Error::other)?;
                sessions::is_copied(&memory, &folder.join(within))?;
            }
        }
        std::fs::write(has_come, "")
    }

    pub(super) fn has_looked_at(
        &self,
        places: Vec<Place>,
        asked: BTreeSet<Harness>,
    ) -> Vec<FoundAccount> {
        self.brings_memories(&places);
        self.saw(&mut self.0.held.lock().unwrap(), places, asked)
    }

    pub(super) fn brings_memories<'a>(&self, places: impl IntoIterator<Item = &'a Place>) {
        let described = self.0.held.lock().unwrap().described.clone();
        for place in places {
            let from = described.accounts(place.harness).settings_folder();
            log_error(
                "couldn't bring an agent's memory",
                self.brings_memory(place, &from),
            );
        }
    }

    pub(super) fn saw(
        &self,
        held: &mut Held,
        mut places: Vec<Place>,
        asked: BTreeSet<Harness>,
    ) -> Vec<FoundAccount> {
        let signed_in = self.how_sign_ins_ended(held, &places);
        self.takes_sign_ins_for_sandboxes(held);
        held.asked.get_or_insert_default().extend(asked);
        for place in &mut places {
            let same = |held: &&mut Place| held.is_same(place);
            if let Some(held) = held.places.iter_mut().find(same) {
                let is_new =
                    place.as_it_is || signed_in.contains(&(place.harness, place.folder.clone()));
                place.refused = held.refused && !is_new;
                if held.account != place.account {
                    tracing::info!(
                        "gen_ai.agent.name" = place.harness.name(),
                        is_signed_in = place.account.is_some(),
                        "an agent's sign-in changed"
                    );
                }
                held.clone_from(place);
            }
        }
        log_error(
            "couldn't save accounts",
            self.0.worker.set_setting("places", &held.places),
        );
        self.match_up(held);
        let found = places.into_iter().filter_map(|place| {
            let account = place.account?;
            if place.refused || matches!(account, Account::ApiKey { .. }) {
                return None;
            }
            Some(FoundAccount {
                harness: place.harness,
                account,
                models: place.models,
            })
        });
        found.collect()
    }

    pub fn used_agents(&self) -> BTreeSet<Harness> {
        self.used(&self.0.held.lock().unwrap())
    }

    pub(super) fn runs_threads(&self, state: &State) -> bool {
        let own = state.devices.get(&self.0.own);
        own.is_none_or(|device| !device.no_threads)
    }

    fn used(&self, held: &Held) -> BTreeSet<Harness> {
        if !self.runs_threads(&held.state) {
            return BTreeSet::new();
        }
        let used = |of: &Harness| held.state.wants_agent(*of) || self.is_used_here(held, *of);
        held.state.agents_on().filter(used).collect()
    }

    fn is_used_here(&self, held: &Held, of: Harness) -> bool {
        let signed_in = |of: Harness| {
            let place = |place: &Place| place.harness == of && place.account.is_some();
            let lent = |(id, profile): (&ProfileId, &Profile)| {
                profile.harness == of
                    && profile.account.is_shared()
                    && held.state.is_on(*id)
                    && self
                        .sign_in(&held.state, &held.places, *id, profile)
                        .is_some()
            };
            let is_kept = |place: &Place| {
                let folder = place.folder.as_deref();
                place.harness == of
                    && folder.is_some_and(|own| {
                        let its = held.described.accounts(of);
                        its.sign_of_a_sign_in(Some(own)).is_kept
                    })
            };
            held.places.iter().any(|its| place(its) || is_kept(its))
                || held.state.profiles.iter().any(lent)
                || held.described.accounts(of).seems_signed_in()
        };
        let has_a_profile = |of: Harness| {
            let mut on = held.state.profiles_on();
            on.any(|(_, profile)| profile.harness == of)
        };
        match held.chosen.get(&of) {
            Some(is_chosen) if on_device(of).waits_for_its_first_use() => {
                *is_chosen && (has_a_profile(of) || self.is_signing_in_to(held, of))
            }
            Some(is_chosen) => *is_chosen,
            None => !on_device(of).waits_for_its_first_use() && signed_in(of),
        }
    }

    pub(super) fn makes_places_for_added_agents(&self, held: &mut Held) {
        let signs_in = held.described.that_sign_in();
        let signs_in = signs_in.map(|of| Place::usual(of, &self.0.home.accounts()));
        let as_it_is = held.described.that_run_as_it_is().map(Place::as_it_is);
        let places = &held.places;
        let is_new = |its: &Place| !places.iter().any(|known| known.is_same(its));
        let new: Vec<_> = signs_in.chain(as_it_is).filter(is_new).collect();
        if new.is_empty() {
            return;
        }
        for folder in new.iter().filter_map(|its| its.folder.as_ref()) {
            let made = std::fs::create_dir_all(folder);
            log_error("couldn't make a folder for an agent's sign-in", made);
        }
        held.places.extend(new);
        let saved = self.0.worker.set_setting("places", &held.places);
        log_error("couldn't save accounts", saved);
    }

    pub fn use_agent(&self, harness: Harness, on: bool) {
        let mut held = self.0.held.lock().unwrap();
        if held.chosen.insert(harness, on) != Some(on) {
            let saved = self.0.worker.set_setting("agents", &held.chosen);
            log_error("couldn't save which agents are used", saved);
        }
        self.match_up(&mut held);
        self.0.agents.notify_one();
    }

    pub fn lets_go_of(&self, harness: Harness) {
        if !self.is_signing_in(harness) {
            self.use_agent(harness, false);
        }
    }

    pub fn used_agent(&self, harness: Harness) {
        let mut held = self.0.held.lock().unwrap();
        let is_off = held.state.agent_is_off(harness);
        if held.chosen.contains_key(&harness) || is_off || !self.is_used_here(&held, harness) {
            return;
        }
        held.chosen.insert(harness, true);
        let saved = self.0.worker.set_setting("agents", &held.chosen);
        log_error("couldn't save which agents are used", saved);
    }

    pub(super) fn tries_agent_again(&self, harness: Harness) {
        if self.used_agents().contains(&harness) {
            self.0.catalog.tries_again(harness);
        }
    }

    pub(super) async fn need_agent(&self, harness: Harness) -> Result<(), String> {
        self.use_agent(harness, true);
        self.0.catalog.install(harness).await
    }

    pub async fn agents_changed(&self) {
        self.0.agents.notified().await;
    }

    pub fn is_agent_open(&self, harness: Harness) -> bool {
        self.0.runtime.open_harnesses().contains(&harness) || self.has_a_turn(harness)
    }

    pub fn has_a_turn(&self, harness: Harness) -> bool {
        let open = self.0.worker.look_up(|reads| reads.open_threads());
        open.unwrap_or_default()
            .iter()
            .any(|OpenThread { summary, .. }| {
                summary.now().is_running()
                    && self.0.catalog.harness(summary.profile) == Some(harness)
            })
    }

    pub fn show_agents(&self) {
        self.match_up(&mut self.0.held.lock().unwrap());
    }

    pub fn set_trouble(&self, trouble: Vec<String>) {
        let mut held = self.0.held.lock().unwrap();
        held.trouble = trouble;
        self.match_up(&mut held);
    }

    pub(super) fn lent_to(&self, id: ProfileId, profile: &Profile) -> Option<String> {
        let lent = &self.0.lent.lock().unwrap().lent.0;
        let by_an_older_gateway = || {
            let mut names = lent.keys();
            let is_one = !names.any(|name| is_profile_key(name));
            is_one.then(|| account_name(profile)).flatten()
        };
        let mut names = key_of(id, profile).into_iter();
        let name = names.find(|name| lent.contains_key(name));
        let name = name.or_else(by_an_older_gateway)?;
        lent.get(&name).cloned()
    }

    fn offers_of(&self, key: &str, state: &State, of: Harness) -> Vec<OfferedModel> {
        let Some(agent) = state.extensions.get(of.slug()) else {
            return vec![];
        };
        let lent = self.0.lent.lock().unwrap();
        let all = lent.offers.get(key).into_iter().flatten();
        let its = all.filter(|its| agent.runs(&its.apis, its.maker()));
        its.cloned().collect()
    }

    pub(super) fn sign_in(
        &self,
        state: &State,
        places: &[Place],
        id: ProfileId,
        profile: &Profile,
    ) -> Option<SignInSpec> {
        if let Some(key) = profile.account.provider_key() {
            let its = at_its_provider(state, profile)?;
            let session = provider_of(state, &profile.account)?.session_header;
            let headers = session.map(|header| says_its_session(&header, &id.to_string()));
            let lent_as = provider_key(key);
            let offers = match has_an_adapter(profile.harness) {
                true => self.offers_of(&lent_as, state, profile.harness),
                false => vec![],
            };
            return Some(SignInSpec {
                home: Some(self.0.home.accounts().join(account_name(profile)?)),
                provider: Some(ProviderSpec {
                    key: self.lent_to(id, profile)?,
                    lent_as,
                    offers,
                    headers: headers.unwrap_or_default(),
                    ..its
                }),
                ..SignInSpec::default()
            });
        }
        if let Some(name) = account_name(profile) {
            let lent = self.lent_to(id, profile)?;
            let (api_key, plan) = if is_chatgpt(&name) {
                (None, Some(self.0.catalog.plan(&name)))
            } else {
                (Some(lent), None)
            };
            return Some(SignInSpec {
                home: Some(self.0.home.accounts().join(name)),
                api_key,
                plan,
                ..SignInSpec::default()
            });
        }
        let place = places.iter().find(|place| place.is_for(profile))?;
        Some(SignInSpec {
            who: Some(profile.account.clone()),
            ..place.sign_in(state)
        })
    }

    pub(super) fn is_refused(&self, held: &Held, id: ProfileId, profile: &Profile) -> bool {
        if profile.account.is_shared() {
            let lent = self.lent_to(id, profile);
            return lent.is_some_and(|key| held.refused_keys.contains(&key));
        }
        let place = held.places.iter().find(|place| place.is_for(profile));
        place.is_some_and(|place| place.refused)
    }

    pub fn sign_in_changed(&self, id: ProfileId, works: bool) {
        let mut held = self.0.held.lock().unwrap();
        let Some(profile) = held.state.profiles.get(&id).cloned() else {
            return;
        };
        if profile.account.is_shared() {
            if let Some(key) = self.lent_to(id, &profile) {
                match works {
                    true => held.refused_keys.remove(&key),
                    false => held.refused_keys.insert(key),
                };
            }
        } else if let Some(place) = held.places.iter_mut().find(|place| place.is_for(&profile)) {
            place.refused = !works;
            let saved = self.0.worker.set_setting("places", &held.places);
            log_error("couldn't save accounts", saved);
        }
        self.match_up(&mut held);
    }

    pub(super) fn sign_in_of_sandboxes_changed(&self, id: ProfileId, works: bool) {
        let mut held = self.0.held.lock().unwrap();
        let its = held.state.profiles.get(&id);
        if its.is_some_and(|its| its.account.is_shared()) {
            drop(held);
            return self.sign_in_changed(id, works);
        }
        match works {
            true => held.refused_in_sandboxes.remove(&id),
            false => held.refused_in_sandboxes.insert(id),
        };
        self.match_up(&mut held);
    }

    pub(super) fn match_up(&self, held: &mut Held) {
        let (mut profiles, mut refused) = (BTreeSet::new(), BTreeSet::new());
        let mut sign_outs = BTreeMap::new();
        for (id, profile) in &held.state.profiles {
            if let Some(sign_in) = self.sign_in(&held.state, &held.places, *id, profile) {
                let is_its_own =
                    !profile.account.is_shared() && sign_in.cloud.is_none() && !sign_in.as_it_is;
                if is_its_own {
                    let folder = sign_in.home.as_deref();
                    let command = self.0.catalog.sign_out(profile.harness, folder);
                    sign_outs.extend(command.map(|command| (*id, command)));
                }
                if let Some(folder) = &sign_in.home
                    && let Err(error) = std::fs::create_dir_all(folder)
                {
                    meh_telemetry::report!(error, "couldn't make a profile's folder");
                    continue;
                }
                self.0.catalog.set_profile(*id, profile.harness, sign_in);
                match self.is_refused(held, *id, profile) {
                    true => refused.insert(*id),
                    false => profiles.insert(*id),
                };
            } else if profile.account.is_signed_in_on_each_device() {
                let sign_in = SignInSpec {
                    home: Place::usual(profile.harness, &self.0.home.accounts()).folder,
                    who: Some(profile.account.clone()),
                    ..SignInSpec::default()
                };
                let catalog = &self.0.catalog;
                catalog.expect_sign_in(*id, profile.harness, sign_in);
            }
        }
        let organizations = organizations_missing(held);
        let here = |id: &&ProjectId| held.checkouts.get(id).is_some_and(|path| path.is_dir());
        let mut projects: BTreeSet<_> = held.state.projects.keys().filter(here).copied().collect();
        let unknown = projects.iter().filter(|id| {
            let project = &held.state.projects[id];
            project.remote.is_none() && !project.is_folder
        });
        let remotes = unknown
            .filter_map(|id| Some((*id, repository::remote(&held.checkouts[id])?)))
            .collect();
        projects.extend(held.state.chats());
        let mut info = WorkerInfo {
            is_getting_ready: !(held.has_heard_the_state && held.has_been_lent),
            projects: ProjectsThere {
                has: projects,
                remotes,
                folders: self.project_folders(held),
                setups_failed: self.failed_setups(held),
                ..held.info.clone().projects
            },
            agents: AgentsThere {
                profiles,
                refused,
                sign_outs,
                organizations,
                own_sign_ins: self.own_sign_ins(held),
                ..held.info.clone().agents
            },
            ..held.info.clone()
        };
        if let Some(agents) = self.0.catalog.agents() {
            let used = self.used(held);
            let names = |some: &BTreeSet<Harness>| {
                some.intersection(&used)
                    .map(|of| of.reported_as().to_owned())
                    .collect()
            };
            info.agents.installed = names(&agents.installed);
            let versions = agents.versions.iter().filter(|(of, _)| used.contains(of));
            info.agents.versions = versions
                .map(|(of, version)| (of.reported_as().to_owned(), version.clone()))
                .collect();
            let coming = used.difference(&agents.installed).copied().collect();
            info.agents.installing = Some(names(&coming));
            let failed = agents.failed.iter().filter(|(of, _)| used.contains(of));
            let failed = failed.map(|(of, error)| {
                let failure = AgentFailure {
                    why: error.clone(),
                    is_outdated: agents.outdated.contains(of),
                    is_given: agents.are_given,
                };
                (of.reported_as().to_owned(), failure)
            });
            info.agents.failed_agents = Some(failed.collect());
            info.problems = held.trouble.clone();
        }
        info.habitats = self.habitats(held);
        let (now, before) = (&info.habitats, &held.info.habitats);
        let inside = now.signed_in_for_sandboxes.iter();
        let inside = inside.filter(|id| !before.signed_in_for_sandboxes.contains(id));
        let back = info.agents.profiles.difference(&held.info.agents.profiles);
        let back: BTreeSet<_> = back.chain(inside).copied().collect();
        if info != held.info {
            held.info = info.clone();
            self.report(Report::Info { info });
        }
        if !back.is_empty() {
            self.0.limits_due.add(back.iter().copied());
            self.0.worker.signed_in(back);
        }
        self.say_models(held);
    }

    pub fn forget_lent(&self) {
        self.0.held.lock().unwrap().has_been_lent = false;
        self.lends(Lend::nothing());
    }

    #[cfg(test)]
    pub(super) fn is_lent(&self, keys: BTreeMap<String, String>) {
        self.set_lent(Lend {
            lent: Lent(keys),
            ..Lend::nothing()
        });
    }

    pub(super) fn set_lent(&self, lend: Lend) {
        self.0.held.lock().unwrap().has_been_lent = true;
        self.lends(lend);
    }

    fn lends(&self, lend: Lend) {
        let mut held = self.0.held.lock().unwrap();
        let is_lent = |key: &String| lend.lent.0.values().any(|lent| lent == key);
        held.refused_keys.retain(is_lent);
        *self.0.lent.lock().unwrap() = lend;
        self.match_up(&mut held);
        drop(held);
        self.0.runtime.set_tokens(self.tokens());
        self.0.agents.notify_one();
    }

    async fn sign_in_of_its_own(&self, harness: Harness, name: &str) -> Result<SignInSpec, String> {
        self.need_agent(harness).await?;
        let home = self.0.home.accounts().join(name);
        std::fs::create_dir_all(&home).map_err(say)?;
        Ok(SignInSpec {
            home: Some(home),
            ..SignInSpec::default()
        })
    }

    pub(super) async fn try_key(
        &self,
        harness: Harness,
        key: &str,
    ) -> Result<FoundAccount, String> {
        let Account::ApiKey { ends, .. } = Account::key(key) else {
            unreachable!()
        };
        if ends.len() < 4 {
            return Err("that isn't an API key".to_owned());
        }
        self.0.catalog.check_key(harness, key).await?;
        let sign_in = SignInSpec {
            api_key: Some(key.to_owned()),
            ..self
                .sign_in_of_its_own(harness, &key_name(harness, &ends))
                .await?
        };
        let (_, models) = self.0.catalog.inspect(harness, &sign_in).await?;
        let account = Account::key(key);
        let mut held = self.0.held.lock().unwrap();
        held.refused_keys.remove(key);
        self.match_up(&mut held);
        Ok(FoundAccount {
            harness,
            account,
            models,
        })
    }

    pub(super) async fn try_agent_platform(&self, cloud: Cloud) -> Result<FoundAccount, String> {
        let harness = one_that_takes(AlsoTakes::CloudProject);
        let own = self
            .sign_in_of_its_own(harness, &cloud_name(&cloud))
            .await?;
        let sign_in = SignInSpec {
            cloud: Some(cloud),
            ..own
        };
        let asked = self.0.catalog.inspect(harness, &sign_in).await;
        let refused = |error: String| {
            format!(
                "Google Cloud didn't let this device in: {error}. Run gcloud auth \
                 application-default login on it, then try again"
            )
        };
        let (account, models) = asked.map_err(refused)?;
        let account = account.ok_or_else(|| refused("it isn't signed in".to_owned()))?;
        let mut held = self.0.held.lock().unwrap();
        held.places.retain(|place| place.folder != sign_in.home);
        held.places.push(Place {
            harness,
            folder: sign_in.home,
            account: Some(account.clone()),
            models: models.clone(),
            agent: self.version_of(harness),
            ..Place::new(harness, None)
        });
        let saved = self.0.worker.set_setting("places", &held.places);
        log_error("couldn't save accounts", saved);
        self.match_up(&mut held);
        Ok(FoundAccount {
            harness,
            account,
            models,
        })
    }

    pub(super) async fn try_chatgpt(
        &self,
        account: Account,
        lent: Lent,
    ) -> Result<FoundAccount, String> {
        let Account::ChatGpt { id, .. } = &account else {
            return Err("that isn't a ChatGPT plan".to_owned());
        };
        let name = chatgpt_name(id);
        self.0.lent.lock().unwrap().lent.0.extend(lent.0);
        self.0.runtime.set_tokens(self.tokens());
        let harness = one_that_takes(AlsoTakes::ChatGptPlan);
        let sign_in = SignInSpec {
            plan: Some(self.0.catalog.plan(&name)),
            ..self.sign_in_of_its_own(harness, &name).await?
        };
        let (_, models) = self.0.catalog.inspect(harness, &sign_in).await?;
        Ok(FoundAccount {
            harness,
            account,
            models,
        })
    }

    pub fn token(&self, name: &str) -> Option<String> {
        let lent = &self.0.lent.lock().unwrap().lent;
        is_asked_for(name).then(|| lent.0.get(name).cloned())?
    }

    pub fn tokens(&self) -> BTreeMap<String, String> {
        let lent = &self.0.lent.lock().unwrap().lent;
        let its = lent.0.iter().filter(|(name, _)| is_asked_for(name));
        its.map(|(name, token)| (name.clone(), token.clone()))
            .collect()
    }

    pub fn model_name(&self, harness: Harness, id: &str) -> String {
        let held = self.0.held.lock().unwrap();
        let mut its = held.places.iter().filter(|place| place.harness == harness);
        its.find_map(|place| place.models.iter().find(|model| model.id == id))
            .map_or_else(|| id.to_owned(), |model| model.name.clone())
    }

    pub(super) async fn models(&self, id: ProfileId) -> Result<Vec<Model>, String> {
        let (profile, sign_in) = {
            let held = self.0.held.lock().unwrap();
            let profile = held
                .state
                .profiles
                .get(&id)
                .ok_or("no such profile")?
                .clone();
            let sign_in = self.sign_in(&held.state, &held.places, id, &profile);
            (
                profile,
                sign_in.ok_or("this profile isn't signed in on this device")?,
            )
        };
        let (_, models) = self.0.catalog.inspect(profile.harness, &sign_in).await?;
        Ok(models)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        adapter::{Catalog, Command, Inspected, Launch, NotStarted, Prepared, Reply},
        desk::{KNOWN_PROFILES, signing_in},
        no_agents,
    };
    use meh_link::shared::ProviderKey;
    use meh_proto::{
        extension::{Kept, Package},
        id::KeyId,
    };
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Folders(Mutex<Vec<(Harness, Option<PathBuf>)>>);

    impl Catalog for Folders {
        fn prepare(&self, _: Launch) -> Reply<'_, Prepared, NotStarted> {
            unreachable!()
        }
        fn set_profile(&self, _: ProfileId, _: Harness, _: SignInSpec) {}
        fn inspect<'a>(&'a self, of: Harness, sign_in: &'a SignInSpec) -> Reply<'a, Inspected> {
            if !sign_in.as_it_is {
                let is_there = sign_in.home.as_ref().is_none_or(|home| home.is_dir());
                assert!(is_there, "{of:?} fails without its folder");
                self.0.lock().unwrap().push((of, sign_in.home.clone()));
            }
            Box::pin(async { Ok((None, vec![])) })
        }
        fn sign_in(&self, _: Harness, _: Option<&Path>) -> Result<Command, String> {
            unreachable!()
        }
    }

    #[tokio::test]
    async fn an_agent_that_cant_leave_your_setup_out_runs_in_a_folder_of_mehs_own() {
        let folder = meh_testing::Folder::new();
        let catalog = Arc::new(Folders::default());
        let desk = no_agents::desk_with(&folder, catalog.clone());
        desk.look_for_accounts().await;
        let accounts = desk.0.home.accounts();
        assert_eq!(
            *catalog.0.lock().unwrap(),
            [
                (Harness::ClaudeCode, Some(accounts.join("claude"))),
                (Harness::Codex, Some(accounts.join("codex"))),
                (
                    Harness::Antigravity,
                    Some(accounts.join("antigravity/.gemini"))
                ),
            ]
        );
    }

    #[test]
    fn a_sign_in_from_your_own_folder_is_let_go_of_and_what_you_set_up_there_stays() {
        let belongs = |of: Harness, folder: Option<&str>, as_it_is: bool| {
            let place = Place {
                as_it_is,
                ..Place::new(of, folder.map(PathBuf::from))
            };
            place.is_where_it_belongs()
        };
        for of in Harness::IN_MEH {
            assert!(!belongs(of, None, false), "{of:?}");
            assert!(belongs(of, Some("/accounts/second"), false), "{of:?}");
        }
        for of in [Harness::ClaudeCode, Harness::Codex] {
            assert!(belongs(of, None, true), "such as {of:?} with Bedrock");
        }
    }

    #[test]
    fn what_threads_remember_comes_along_once_someone_signed_in() {
        let folder = meh_testing::Folder::new();
        let desk = no_agents::desk(&folder);
        let theirs = folder.join("theirs");
        let inside = |repositories: PathBuf| {
            std::fs::create_dir_all(&repositories).unwrap();
            let path = repositories.canonicalize().unwrap().join("api");
            let name = path.to_string_lossy();
            name.replace(|c: char| !c.is_ascii_alphanumeric(), "-")
        };
        let home = &desk.0.home;
        let ours = [home.repositories(), home.chat_repositories()].map(inside);
        for project in ours.iter().map(|name| &**name).chain(["-home-dana-rts"]) {
            let project = theirs.join("projects").join(project);
            std::fs::create_dir_all(project.join("memory")).unwrap();
            std::fs::write(project.join("memory/MEMORY.md"), "Dense").unwrap();
            std::fs::write(project.join("one.jsonl"), "{}").unwrap();
        }
        let mut place = Place::usual(Harness::ClaudeCode, &home.accounts());
        let projects = place.folder.as_ref().unwrap().join("projects");
        desk.brings_memory(&place, &theirs).unwrap();
        assert!(!projects.exists(), "nobody signed in");

        place.account = Some(Account::Subscription {
            email: None,
            plan: None,
            organization: None,
        });
        desk.brings_memory(&place, &theirs).unwrap();
        let brought = std::fs::read_dir(&projects).unwrap();
        let brought: BTreeSet<_> = brought.map(|entry| entry.unwrap().file_name()).collect();
        assert_eq!(brought, ours.iter().map(Into::into).collect());
        let memory = projects.join(&ours[0]).join("memory");
        assert!(memory.join("MEMORY.md").is_file());
        assert!(!projects.join(&ours[0]).join("one.jsonl").exists());
        assert!(
            theirs
                .join("projects")
                .join(&ours[0])
                .join("memory/MEMORY.md")
                .is_file()
        );

        std::fs::remove_dir_all(&memory).unwrap();
        desk.brings_memory(&place, &theirs).unwrap();
        assert!(!memory.exists(), "someone cleared it");
    }

    #[test]
    fn a_sign_in_kept_in_mehs_folder_means_its_agent_is_used() {
        let folder = meh_testing::Folder::new();
        let desk = no_agents::desk(&folder);
        assert!(!desk.used_agents().contains(&Harness::Codex));
        let kept = desk.0.home.accounts().join("codex/auth.json");
        std::fs::write(kept, "{}").unwrap();
        assert!(desk.used_agents().contains(&Harness::Codex));
    }

    #[test]
    fn a_profile_without_its_organization_gets_the_one_found_here() {
        let folder = meh_testing::Folder::new();
        let desk = no_agents::desk(&folder);
        let id = ProfileId::made_at(1);
        let account = |organization| Account::Subscription {
            email: Some("dana@acme.dev".into()),
            plan: None,
            organization,
        };
        let in_one = |id: &str| Organization {
            id: id.into(),
            name: "Acme".into(),
        };
        let found = Place {
            account: Some(account(Some(in_one("1")))),
            ..Place::new(Harness::ClaudeCode, None)
        };
        desk.0.held.lock().unwrap().places = vec![found].into();
        let says = |organization| {
            let profile = Profile {
                name: "Claude".into(),
                harness: Harness::ClaudeCode,
                account: account(organization),
                group: None,
            };
            let mut state = State::default();
            state.profiles.insert(id, profile);
            desk.set_state(state);
            let agents = desk.info().agents;
            (agents.organizations, agents.profiles.contains(&id))
        };
        assert!(desk.info().is_getting_ready);
        assert_eq!(says(None), ([(id, in_one("1"))].into(), true));
        assert!(desk.info().is_getting_ready, "a key may still come");
        desk.forget_lent();
        assert!(desk.info().is_getting_ready, "it was turned away");
        desk.set_lent(Lend::nothing());
        assert!(!desk.info().is_getting_ready);
        assert_eq!(says(Some(in_one("1"))), ([].into(), true));
        assert_eq!(says(Some(in_one("2"))), ([].into(), false), "another one's");
    }

    #[test]
    fn what_a_later_meh_saved_here_doesnt_stop_an_older_one_and_stays() {
        let folder = meh_testing::Folder::new();
        let desk = no_agents::desk(&folder);
        let worker = desk.worker().clone();
        let place = json!({"harness": "from_later", "folder": "/accounts/later", "account": null, "models": []});
        let profile =
            json!({"name": "Later", "harness": "from_later", "account": {"type": "api_key"}});
        let saved = [
            ("places", json!([place])),
            ("agents", json!({"from_later": true})),
            (
                KNOWN_PROFILES,
                json!({ProfileId::made_at(1).to_string(): profile}),
            ),
            (
                signing_in::KEPT,
                json!([{"id": 1, "harness": "from_later"}]),
            ),
        ];
        for (key, its) in &saved {
            worker.set_setting(key, its).unwrap();
        }
        let desk = no_agents::after_a_restart(&desk);
        desk.use_agent(Harness::Codex, true);
        let held = desk.0.held.lock().unwrap();
        worker.set_setting("places", &held.places).unwrap();
        drop(held);
        let kept = |key| worker.setting::<Value>(key).unwrap();
        assert_eq!(kept("agents"), json!({"codex": true, "from_later": true}));
        assert!(kept("places").as_array().unwrap().contains(&place));
    }

    #[test]
    fn each_profile_gets_its_own_key_also_from_an_older_gateway() {
        let folder = meh_testing::Folder::new();
        let desk = no_agents::desk(&folder);
        let harness = Harness::Codex;
        let with = |key: &str| Profile {
            name: "Codex".into(),
            harness,
            account: Account::key(key),
            group: None,
        };
        let [one, two] = [1, 2].map(ProfileId::made_at);
        let (first, second) = (with("sk-one-4f2a"), with("sk-two-4f2a"));
        let lends = |keys: &[(String, &str)]| {
            let keys = keys
                .iter()
                .map(|(name, key)| (name.clone(), (*key).to_owned()));
            desk.is_lent(keys.collect());
        };
        let has =
            |id, profile: &Profile| desk.sign_in(&State::default(), &[], id, profile)?.api_key;
        let older = || key_name(harness, "4f2a");
        let own = |id: ProfileId| format!("key/{id}");

        lends(&[(older(), "sk-one-4f2a")]);
        assert_eq!(has(one, &first).as_deref(), Some("sk-one-4f2a"));

        lends(&[(own(one), "sk-one-4f2a"), (own(two), "sk-two-4f2a")]);
        assert_eq!(has(one, &first).as_deref(), Some("sk-one-4f2a"));
        assert_eq!(has(two, &second).as_deref(), Some("sk-two-4f2a"));

        lends(&[(own(one), "sk-one-4f2a"), (older(), "sk-one-4f2a")]);
        assert_eq!(has(two, &second), None, "it's another one's");
    }

    #[test]
    fn a_shared_key_goes_with_where_it_may_be_sent_and_the_models_that_are_on() {
        let folder = meh_testing::Folder::new();
        let desk = no_agents::desk(&folder);
        let place = |at: &str| json!({"url": format!("https://acme.dev/{at}")});
        let its = json!({"api": 11, "name": "Acme", "icon": "box", "provider": {
            "apis": {"messages": place("api"), "responses": place("api/v1")},
            "models": place("models"), "check": place("key"),
        }});
        let manifest = json!({"name": "acme", "extensions": {"tools.meh": its}}).to_string();
        let kept = Kept::without_files(&Package::new(manifest, ""));
        let mut state = State::default();
        state.extensions.insert("acme".to_owned(), kept);
        let key = KeyId::made_at(1);
        let models = BTreeSet::from(["openai/gpt-5.5".to_owned()]);
        let its = ProviderKey {
            models: models.clone(),
            ..ProviderKey::default()
        };
        state.keys.insert(key, its);
        let with = |harness| Profile {
            name: "Acme".into(),
            harness,
            account: Account::at_provider("acme", key, "sk-acme-4f2a"),
            group: None,
        };
        let id = ProfileId::made_at(1);
        let has = |state: &State, of| desk.sign_in(state, &[], id, &with(of));
        assert_eq!(has(&state, Harness::Codex), None, "it isn't lent yet");

        let name = provider_key(key);
        desk.is_lent([(name.clone(), "sk-acme-4f2a".to_owned())].into());
        assert_eq!(desk.token(&name).as_deref(), Some("sk-acme-4f2a"));
        for (of, api) in [
            (Harness::ClaudeCode, "https://acme.dev/api"),
            (Harness::Codex, "https://acme.dev/api/v1"),
        ] {
            let its = has(&state, of).unwrap();
            assert_eq!(its.api_key, None, "its maker never gets it");
            let expected = ProviderSpec {
                name: "Acme".to_owned(),
                api: api.to_owned(),
                key: "sk-acme-4f2a".to_owned(),
                lent_as: name.clone(),
                models: models.clone(),
                ..ProviderSpec::default()
            };
            assert_eq!(its.provider, Some(expected));
        }
        assert_eq!(has(&state, Harness::Antigravity), None);
        state.extensions.clear();
        assert_eq!(has(&state, Harness::Codex), None, "nobody says where to");
    }

    #[test]
    fn an_added_agent_is_only_got_once_someone_uses_it_and_goes_with_its_last_profile() {
        let folder = meh_testing::Folder::new();
        let desk = no_agents::desk(&folder);
        let pi = Harness::added("pi").unwrap();
        let kept = |id: &str, manifest: &str| {
            let package = Package::new(manifest.to_owned(), "");
            (id.to_owned(), Kept::without_files(&package))
        };
        let mut state = State::default();
        state.extensions.extend([
            kept("pi", meh_bundle::manifest("pi")),
            kept("openrouter", meh_bundle::manifest("openrouter")),
        ]);
        let (key, ids) = (KeyId::made_at(1), [1, 2].map(ProfileId::made_at));
        let its = [Harness::Codex, pi].map(|harness| Profile {
            name: "OpenRouter".into(),
            harness,
            account: Account::at_provider("openrouter", key, "sk-or-4f2a"),
            group: None,
        });
        state.profiles.extend(ids.into_iter().zip(its));
        state.keys.insert(key, ProviderKey::default());
        let used = || {
            let its = desk.used_agents();
            [Harness::Codex, pi].map(|of| its.contains(&of))
        };
        assert!(!desk.knows_whats_used());
        desk.is_lent([(provider_key(key), "sk-or-4f2a".to_owned())].into());
        desk.set_state(state.clone());
        assert!(desk.knows_whats_used());
        assert_eq!(used(), [true, false]);
        desk.used_agent(pi);
        assert_eq!(used(), [true, false], "only a first use counts");
        desk.use_agent(pi, true);
        assert_eq!(used(), [true, true]);
        let off = &mut state.keys.get_mut(&key).unwrap().off;
        off.extend(ids);
        desk.set_state(state);
        assert_eq!(used(), [false, false]);
    }

    #[test]
    fn an_agent_someone_asked_for_is_there_until_its_let_go_also_after_a_restart() {
        let folder = meh_testing::Folder::new();
        let desk = no_agents::desk(&folder);
        let pi = Harness::added("pi").unwrap();
        let mut state = State::default();
        for id in ["pi", "codex"] {
            let package = Package::new(meh_bundle::manifest(id).to_owned(), "");
            let kept = Kept::without_files(&package);
            state.extensions.insert(id.to_owned(), kept);
        }
        let both = [Harness::Codex, pi];
        let used = |desk: &Desk| {
            let its = desk.used_agents();
            both.map(|of| its.contains(&of))
        };
        let nothing = state.clone();
        desk.set_state(state.clone());
        assert_eq!(used(&desk), [false, false]);
        for of in both {
            desk.lets_go_of(of);
        }
        state.agents_wanted = ["pi", "codex"].map(str::to_owned).into();
        desk.set_state(state.clone());
        assert_eq!(used(&desk), [true, true], "it wins over what was let go");

        let mut off = state.clone();
        off.extensions_off.insert("pi".to_owned());
        desk.set_state(off.clone());
        assert_eq!(used(&desk), [true, false]);
        desk.used_agent(pi);
        desk.set_state(nothing.clone());
        for of in both {
            desk.used_agent(of);
        }
        let desk = no_agents::after_a_restart(&desk);
        desk.set_state(nothing);
        assert_eq!(used(&desk), [false, false], "a late install is no use");
    }

    #[test]
    fn trying_again_what_was_asked_for_chooses_nothing_on_the_device() {
        let folder = meh_testing::Folder::new();
        let desk = no_agents::desk(&folder);
        let pi = Harness::added("pi").unwrap();
        let mut state = State::default();
        let package = Package::new(meh_bundle::manifest("pi").to_owned(), "");
        let kept = Kept::without_files(&package);
        state.extensions.insert("pi".to_owned(), kept);
        state.agents_wanted.insert("pi".to_owned());
        desk.set_state(state.clone());
        desk.tries_agent_again(pi);
        assert!(desk.used_agents().contains(&pi));
        state.agents_wanted.clear();
        desk.set_state(state.clone());
        desk.tries_agent_again(pi);
        assert!(desk.used_agents().is_empty(), "it was removed meanwhile");
        let desk = no_agents::after_a_restart(&desk);
        desk.set_state(state);
        assert!(desk.used_agents().is_empty());
    }
}
