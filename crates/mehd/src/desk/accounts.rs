use super::{Desk, Held, SigningIn, sandboxes::signs_in_apart};
use crate::{
    harness::{AlsoTakes, SignOfASignIn, on_device, one_that_takes},
    log_error, now_ms, repository,
    runner::{Cloud, SignInSpec, TerminalSpec},
    search_path,
    secrets::{
        account_name, chatgpt_name, cloud_name, is_chatgpt, is_profile_key, key_name, key_of,
    },
    words::say,
};
use meh_link::{
    api::{
        AgentFailure, AgentsThere, FoundAccount, Lent, OwnSignIn, ProjectsThere, Report, WorkerInfo,
    },
    habitat::HabitatKind,
    shared::{Profile, State},
};
use meh_proto::{
    id::{ProfileId, ProjectId},
    profile::{Account, Harness, Model},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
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

    fn sign_in(&self) -> SignInSpec {
        SignInSpec {
            home: self.folder.clone(),
            cloud: self.account.as_ref().and_then(Cloud::of),
            as_it_is: self.as_it_is,
            on_plan: self.account.as_ref().is_some_and(|its| !its.pays_per_use()),
            ..SignInSpec::default()
        }
    }
}

pub type SignsOfSignIns = Vec<(Harness, Option<PathBuf>, SignOfASignIn)>;

impl Desk {
    pub fn signs_of_sign_ins(&self) -> SignsOfSignIns {
        let places: Vec<_> = {
            let held = self.0.held.lock().unwrap();
            let own = held.places.iter().filter(|place| !place.as_it_is);
            own.map(|place| (place.harness, place.folder.clone()))
                .collect()
        };
        let signs = places.into_iter().map(|(harness, folder)| {
            let sign = on_device(harness).sign_of_a_sign_in(folder.as_deref());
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
        Some(all.map(|of| (of.name().to_owned(), about(*of))).collect())
    }

    pub(super) fn may_ask(&self, held: &Held, of: Harness) -> bool {
        let agents = self.0.catalog.agents();
        agents.is_none_or(|agents| agents.installed.contains(&of))
            && held.chosen.get(&of) != Some(&false)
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

    pub(super) async fn look_at(&self, mut places: Vec<Place>) -> Vec<FoundAccount> {
        let mut asked = BTreeSet::new();
        for place in &mut places {
            match self
                .0
                .catalog
                .inspect(place.harness, &place.sign_in())
                .await
            {
                Ok((account, models)) => {
                    (place.account, place.models) = (account, models);
                    place.agent = self.version_of(place.harness);
                    asked.insert(place.harness);
                }
                Err(error) => tracing::warn!(
                    "exception.message" = %error,
                    "gen_ai.agent.name" = place.harness.name(),
                    "couldn't ask an agent who's signed in"
                ),
            }
        }
        let mut held = self.0.held.lock().unwrap();
        let signed_in = self.take_finished_sign_ins(&mut held, &places);
        self.takes_sign_ins_for_sandboxes(&mut held);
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
        self.match_up(&mut held);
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
        let signed_in = |of: Harness| {
            let place = |place: &Place| place.harness == of && place.account.is_some();
            let lent = |(id, profile): (&ProfileId, &Profile)| {
                profile.harness == of
                    && profile.account.is_shared()
                    && self.sign_in(&held.places, *id, profile).is_some()
            };
            let is_kept = |place: &Place| {
                let folder = place.folder.as_deref();
                place.harness == of
                    && folder.is_some_and(|own| on_device(of).sign_of_a_sign_in(Some(own)).is_kept)
            };
            held.places.iter().any(|its| place(its) || is_kept(its))
                || held.state.profiles.iter().any(lent)
                || on_device(of).seems_signed_in()
        };
        let used = |of: &Harness| {
            held.chosen
                .get(of)
                .copied()
                .unwrap_or_else(|| signed_in(*of))
        };
        Harness::ALL.into_iter().filter(used).collect()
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

    fn is_signing_in(&self, harness: Harness) -> bool {
        let held = self.0.held.lock().unwrap();
        let mut its = held.signing_in.iter().filter(|its| its.harness == harness);
        its.any(|its| {
            self.0.runtime.is_terminal_open(&its.id)
                || self.0.runtime.has_terminal_succeeded(&its.id)
        })
    }

    pub fn used_agent(&self, harness: Harness) {
        let mut held = self.0.held.lock().unwrap();
        if held.chosen.contains_key(&harness) {
            return;
        }
        held.chosen.insert(harness, true);
        let saved = self.0.worker.set_setting("agents", &held.chosen);
        log_error("couldn't save which agents are used", saved);
    }

    async fn need_agent(&self, harness: Harness) -> Result<(), String> {
        self.use_agent(harness, true);
        self.0.catalog.install(harness).await
    }

    pub async fn agents_changed(&self) {
        self.0.agents.notified().await;
    }

    pub fn is_working(&self, harness: Harness) -> bool {
        if self.0.runtime.working_harnesses().contains(&harness) {
            return true;
        }
        let all = self.0.worker.all().unwrap_or_default();
        all.values().any(|(_, summary)| {
            summary.now().is_running() && self.0.catalog.harness(summary.profile) == Some(harness)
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
        let lent = &self.0.lent.lock().unwrap().0;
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

    pub(super) fn sign_in(
        &self,
        places: &[Place],
        id: ProfileId,
        profile: &Profile,
    ) -> Option<SignInSpec> {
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
        Some(place.sign_in())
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

    fn take_finished_sign_ins(
        &self,
        held: &mut Held,
        looked_at: &[Place],
    ) -> Vec<(Harness, Option<PathBuf>)> {
        let mut done = vec![];
        held.signing_in.retain(|its| {
            let SigningIn {
                id,
                harness,
                folder,
                ..
            } = its;
            let is_its = |place: &Place| place.harness == *harness && place.folder == *folder;
            if !looked_at.iter().any(is_its) {
                return true;
            }
            if self.0.runtime.take_terminal_success(id) {
                done.push((*harness, folder.clone()));
                return false;
            }
            self.0.runtime.is_terminal_open(id)
        });
        done
    }

    pub(super) fn match_up(&self, held: &mut Held) {
        let (mut profiles, mut refused) = (BTreeSet::new(), BTreeSet::new());
        let mut sign_outs = BTreeMap::new();
        for (id, profile) in &held.state.profiles {
            if let Some(sign_in) = self.sign_in(&held.places, *id, profile) {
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
                self.0.catalog.expect_sign_in(*id, profile.harness);
            }
        }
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
            projects: ProjectsThere {
                has: projects,
                remotes,
                folders: self.project_folders(held),
                ..held.info.clone().projects
            },
            agents: AgentsThere {
                profiles,
                refused,
                sign_outs,
                own_sign_ins: self.own_sign_ins(held),
                ..held.info.clone().agents
            },
            ..held.info.clone()
        };
        if let Some(agents) = self.0.catalog.agents() {
            let used = self.used(held);
            let names = |some: &BTreeSet<Harness>| {
                some.intersection(&used)
                    .map(|of| of.name().to_owned())
                    .collect()
            };
            info.agents.installed = names(&agents.installed);
            let versions = agents.versions.iter().filter(|(of, _)| used.contains(of));
            info.agents.versions = versions
                .map(|(of, version)| (of.name().to_owned(), version.clone()))
                .collect();
            let coming = used.difference(&agents.installed).copied().collect();
            info.agents.installing = Some(names(&coming));
            let failed = agents.failed.iter().filter(|(of, _)| used.contains(of));
            let failed = failed.map(|(of, error)| {
                let failure = AgentFailure {
                    why: error.clone(),
                    is_outdated: agents.outdated.contains(of),
                };
                (of.name().to_owned(), failure)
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
        self.set_lent(Lent::default());
    }

    pub(super) fn set_lent(&self, lent: Lent) {
        let mut held = self.0.held.lock().unwrap();
        let is_lent = |key: &String| lent.0.values().any(|lent| lent == key);
        held.refused_keys.retain(is_lent);
        *self.0.lent.lock().unwrap() = lent;
        self.match_up(&mut held);
        drop(held);
        self.0.runtime.set_tokens(self.chatgpt_tokens());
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
        self.remember_lent_models(&mut held, harness, &account, &models);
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
        self.0.lent.lock().unwrap().0.extend(lent.0);
        self.0.runtime.set_tokens(self.chatgpt_tokens());
        let harness = one_that_takes(AlsoTakes::ChatGptPlan);
        let sign_in = SignInSpec {
            plan: Some(self.0.catalog.plan(&name)),
            ..self.sign_in_of_its_own(harness, &name).await?
        };
        let (_, models) = self.0.catalog.inspect(harness, &sign_in).await?;
        let mut held = self.0.held.lock().unwrap();
        self.remember_lent_models(&mut held, harness, &account, &models);
        Ok(FoundAccount {
            harness,
            account,
            models,
        })
    }

    pub fn chatgpt_token(&self, name: &str) -> Option<String> {
        let lent = self.0.lent.lock().unwrap();
        is_chatgpt(name).then(|| lent.0.get(name).cloned())?
    }

    pub fn chatgpt_tokens(&self) -> BTreeMap<String, String> {
        let lent = self.0.lent.lock().unwrap();
        lent.0
            .iter()
            .filter(|(name, _)| is_chatgpt(name))
            .map(|(name, token)| (name.clone(), token.clone()))
            .collect()
    }

    pub(super) async fn begin_sign_in(
        &self,
        harness: Harness,
        profile: Option<ProfileId>,
        habitat: Option<HabitatKind>,
    ) -> Result<String, String> {
        let agents = self.0.catalog.agents();
        let is_new = agents.is_some_and(|agents| !agents.installed.contains(&harness));
        self.need_agent(harness).await?;
        if is_new {
            self.look_for_accounts().await;
        }
        let id = format!("sign-in-{}", now_ms());
        let for_sandboxes = profile.filter(|id| {
            let held = self.0.held.lock().unwrap();
            let its = held.state.profiles.get(id);
            habitat == Some(HabitatKind::Sandbox) && its.is_some_and(signs_in_apart)
        });
        let started = self.run_sign_in(harness, profile, for_sandboxes, &id).await;
        if started.is_err() {
            self.didnt_begin(&id);
        }
        started.map(|()| id)
    }

    async fn run_sign_in(
        &self,
        harness: Harness,
        profile: Option<ProfileId>,
        for_sandboxes: Option<ProfileId>,
        id: &str,
    ) -> Result<(), String> {
        let the_usual = Place::usual(harness, &self.0.home.accounts());
        if let Some(profile) = profile {
            let mut held = self.0.held.lock().unwrap();
            held.took_for_sandboxes.remove(&profile);
        }
        let folder = if for_sandboxes.is_some() {
            Some(self.new_sign_in_for_sandboxes(id))
        } else {
            let mut held = self.0.held.lock().unwrap();
            let again = profile.and_then(|id| held.state.profiles.get(&id));
            let own =
                again.and_then(|profile| held.places.iter().find(|place| place.is_for(profile)));
            let is_free = |place: &&Place| place.is_same(&the_usual) && place.account.is_none();
            let known = own.or_else(|| held.places.iter().find(is_free));
            let has_one_account_a_device = on_device(harness).has_one_account_a_device();
            let usual = |place: &&Place| place.is_same(&the_usual);
            let known = known.or_else(|| {
                let mut places = held.places.iter();
                places.find(usual).filter(|_| has_one_account_a_device)
            });
            if let Some(place) = known {
                place.folder.clone()
            } else {
                let name = format!("{}-{}", harness.slug(), now_ms());
                let folder = self.0.home.accounts().join(name);
                std::fs::create_dir_all(&folder).map_err(say)?;
                held.places.push(Place::new(harness, Some(folder.clone())));
                self.0
                    .worker
                    .set_setting("places", &held.places)
                    .map_err(say)?;
                Some(folder)
            }
        };
        self.0.held.lock().unwrap().signing_in.push(SigningIn {
            id: id.to_owned(),
            harness,
            folder: folder.clone(),
            for_sandboxes,
        });
        let (command, mut environment) = match folder.as_deref() {
            Some(folder) if for_sandboxes.is_some() => {
                self.signs_in_for_sandboxes(harness, folder)?
            }
            folder => self.0.catalog.sign_in(harness, folder)?,
        };
        environment.extend(search_path::latest());
        let at = self.0.user.clone();
        self.0
            .runtime
            .start_terminal(TerminalSpec {
                id: id.to_owned(),
                command,
                folder: at,
                environment,
            })
            .await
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
            let sign_in = self.sign_in(&held.places, id, &profile);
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
        no_agents,
    };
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
                (Harness::ClaudeCode, None),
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
        for of in [Harness::Codex, Harness::Antigravity] {
            assert!(!belongs(of, None, false), "{of:?}");
            assert!(belongs(of, Some("/accounts/second"), false), "{of:?}");
        }
        assert!(belongs(Harness::Codex, None, true), "such as Bedrock");
        assert!(belongs(Harness::ClaudeCode, None, false));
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
            desk.set_lent(Lent(keys.collect()));
        };
        let has = |id, profile: &Profile| desk.sign_in(&[], id, profile)?.api_key;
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
}
