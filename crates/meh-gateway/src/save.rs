use super::{
    Core, Gateway, Result, StoreError,
    base::{
        Keep, Subscriptions, Tx, Work,
        db::Stored,
        log,
        secrets::{self, Secrets, StagedSecrets},
        subscriptions::ClientUpdate,
    },
    components::{
        agents, connectors, exports, extensions, github, members, notifications, programs,
        projects, skills, threads, todos, updates, usage, views,
    },
    links::Links,
    shared::{
        access::{Access, Authenticated, Caller, Moving, is_in, may_answer, not_suspended},
        account,
        api::Room,
        devices::Devices,
        flags,
        github::GitHub,
        permissions::{self, Applied, Approval, GuardedAction},
        settings::{self, Id, StagedSettings},
        sign_ins, streams,
    },
    store::Store,
    workflows::{fit, follow, threads::starts_what_waits},
};
use crate::now_ms;
use meh_daemon_common::blocking_mutex::block_in_place;
use meh_link::{
    api::{
        Endpoint, GatewayRequest, Hidden, Index, News, Scope, Threads, gateway_rpc, mcp,
        members::{ReplaceDevice, SignIn},
    },
    pairing::Bytes,
    shared::{self, ToolOwner, setting::Setting},
    thread_search::with_those_above,
};
use meh_proto::id::{DeviceId, KeyId, ProfileId, ProjectId, ThreadId};
use rusqlite::Connection;
use std::{collections::BTreeSet, time::Duration};
use tokio::sync::{OwnedSemaphorePermit, broadcast::Receiver, watch};

pub struct Components {
    pub(super) account: account::State,
    pub(super) agents: agents::State,
    pub(super) connectors: connectors::State,
    pub(super) exports: exports::State,
    pub(super) extensions: extensions::State,
    pub(super) github: github::State,
    pub(super) members: members::State,
    pub(super) flags: flags::State,
    pub(super) notifications: notifications::State,
    pub(super) programs: programs::State,
    pub(super) projects: projects::State,
    pub(super) sign_ins: sign_ins::State,
    pub(super) skills: skills::State,
    pub(super) streams: streams::State,
    pub(super) threads: threads::State,
    pub(super) updates: updates::State,
    pub(super) usage: usage::Book,
    pub(super) todos: todos::State,
    pub(super) views: views::State,
}

pub trait Part: Sized + 'static {
    fn of(all: &Components) -> &Self;
    fn of_mut(all: &mut Components) -> &mut Self;
}

impl Part for account::State {
    fn of(all: &Components) -> &Self {
        &all.account
    }

    fn of_mut(all: &mut Components) -> &mut Self {
        &mut all.account
    }
}

impl Part for agents::State {
    fn of(all: &Components) -> &Self {
        &all.agents
    }

    fn of_mut(all: &mut Components) -> &mut Self {
        &mut all.agents
    }
}

impl Part for connectors::State {
    fn of(all: &Components) -> &Self {
        &all.connectors
    }

    fn of_mut(all: &mut Components) -> &mut Self {
        &mut all.connectors
    }
}

impl Part for exports::State {
    fn of(all: &Components) -> &Self {
        &all.exports
    }

    fn of_mut(all: &mut Components) -> &mut Self {
        &mut all.exports
    }
}

impl Part for extensions::State {
    fn of(all: &Components) -> &Self {
        &all.extensions
    }

    fn of_mut(all: &mut Components) -> &mut Self {
        &mut all.extensions
    }
}

impl Part for github::State {
    fn of(all: &Components) -> &Self {
        &all.github
    }

    fn of_mut(all: &mut Components) -> &mut Self {
        &mut all.github
    }
}

impl Part for members::State {
    fn of(all: &Components) -> &Self {
        &all.members
    }

    fn of_mut(all: &mut Components) -> &mut Self {
        &mut all.members
    }
}

impl Part for flags::State {
    fn of(all: &Components) -> &Self {
        &all.flags
    }

    fn of_mut(all: &mut Components) -> &mut Self {
        &mut all.flags
    }
}

impl Part for notifications::State {
    fn of(all: &Components) -> &Self {
        &all.notifications
    }

    fn of_mut(all: &mut Components) -> &mut Self {
        &mut all.notifications
    }
}

impl Part for programs::State {
    fn of(all: &Components) -> &Self {
        &all.programs
    }

    fn of_mut(all: &mut Components) -> &mut Self {
        &mut all.programs
    }
}

impl Part for projects::State {
    fn of(all: &Components) -> &Self {
        &all.projects
    }

    fn of_mut(all: &mut Components) -> &mut Self {
        &mut all.projects
    }
}

impl Part for sign_ins::State {
    fn of(all: &Components) -> &Self {
        &all.sign_ins
    }

    fn of_mut(all: &mut Components) -> &mut Self {
        &mut all.sign_ins
    }
}

impl Part for skills::State {
    fn of(all: &Components) -> &Self {
        &all.skills
    }

    fn of_mut(all: &mut Components) -> &mut Self {
        &mut all.skills
    }
}

impl Part for streams::State {
    fn of(all: &Components) -> &Self {
        &all.streams
    }

    fn of_mut(all: &mut Components) -> &mut Self {
        &mut all.streams
    }
}

impl Part for threads::State {
    fn of(all: &Components) -> &Self {
        &all.threads
    }

    fn of_mut(all: &mut Components) -> &mut Self {
        &mut all.threads
    }
}

impl Part for updates::State {
    fn of(all: &Components) -> &Self {
        &all.updates
    }

    fn of_mut(all: &mut Components) -> &mut Self {
        &mut all.updates
    }
}

impl Part for usage::Book {
    fn of(all: &Components) -> &Self {
        &all.usage
    }

    fn of_mut(all: &mut Components) -> &mut Self {
        &mut all.usage
    }
}

impl Part for todos::State {
    fn of(all: &Components) -> &Self {
        &all.todos
    }

    fn of_mut(all: &mut Components) -> &mut Self {
        &mut all.todos
    }
}

impl Part for views::State {
    fn of(all: &Components) -> &Self {
        &all.views
    }

    fn of_mut(all: &mut Components) -> &mut Self {
        &mut all.views
    }
}

type Later = Box<dyn FnOnce(&mut Components)>;

#[derive(Clone, Copy, Debug)]
pub struct Replaced {
    pub old: DeviceId,
    pub new: DeviceId,
}

pub struct Step<'a> {
    subscriptions: &'a Subscriptions,
    parts: &'a Components,
    tx: Tx<'a>,
    now_ms: u64,
    settings: StagedSettings<'a>,
    secrets: StagedSecrets<'a>,
    access: &'a Access,
    links: &'a Links,
    replaced: Option<Replaced>,
    later: Vec<Later>,
    ended: Vec<DeviceId>,
    news: Vec<News>,
    lines: Vec<String>,
    is_told_anyway: bool,
    is_followed_anyway: bool,
}

impl<'a> Step<'a> {
    pub fn index(&self) -> &'a Index {
        self.subscriptions
    }

    pub fn is_listed(&self, thread: ThreadId) -> bool {
        self.subscriptions.is_listed(thread)
    }

    pub fn own(&self) -> DeviceId {
        self.access.own()
    }

    pub fn now_ms(&self) -> u64 {
        self.now_ms
    }

    pub fn settings(&self) -> &shared::State {
        self.settings.state()
    }

    pub fn is_gone(&self, id: impl Into<Id>) -> bool {
        self.settings.is_gone(id)
    }

    pub fn has_unread_extensions(&self) -> bool {
        self.settings.has_unread_extensions()
    }

    pub fn unread_projects(&self) -> BTreeSet<ProjectId> {
        self.settings.unread_projects()
    }

    pub fn unread_profiles(&self) -> BTreeSet<ProfileId> {
        self.settings.unread_profiles()
    }

    pub fn unread(&self) -> BTreeSet<ToolOwner> {
        self.settings.unread_connectors_and_extensions()
    }

    pub fn unread_keys(&self) -> BTreeSet<KeyId> {
        self.settings.unread_keys()
    }

    pub fn unread_skills(&self) -> BTreeSet<String> {
        self.settings.unread_skills()
    }

    pub fn unread_extension_ids(&self) -> BTreeSet<String> {
        self.settings.unread_extension_ids()
    }

    pub fn unread_accounts(&self) -> BTreeSet<meh_proto::extension::ExtensionId> {
        self.settings.unread_accounts()
    }

    pub fn edit<T>(&mut self, edit: impl FnOnce(&mut shared::State) -> Result<T>) -> Result<T> {
        self.settings.edit(edit)
    }

    pub fn has_secret(&self, name: &str) -> bool {
        self.secrets.called(name).is_some()
    }

    pub fn secrets(&mut self) -> &mut StagedSecrets<'a> {
        &mut self.secrets
    }

    pub fn set(&mut self, setting: &(impl Setting + ?Sized)) -> Result<()> {
        let before = self.settings().clone();
        let what = setting.describe(&before);
        let now_ms = self.now_ms;
        self.edit(|state| Ok(setting.apply(state, now_ms)?))?;
        if *self.settings() != before {
            self.log(what);
        }
        Ok(())
    }

    pub fn replace(&mut self, asked: &ReplaceDevice) -> Result<()> {
        self.set(asked)?;
        let ReplaceDevice { device: new, old } = *asked;
        self.replaced = Some(Replaced { old, new });
        Ok(())
    }

    pub fn replaced(&self) -> Option<Replaced> {
        self.replaced
    }

    pub fn access(&self) -> &'a Access {
        self.access
    }

    pub fn is_linked(&self, worker: DeviceId) -> bool {
        self.links.contains_key(&worker)
    }

    pub fn end_links(&mut self, workers: Vec<DeviceId>) {
        self.ended.extend(workers);
    }

    pub fn beyond_doubt(&self, caller: &Caller) -> Result<()> {
        self.access.beyond_doubt(self.settings(), caller.device())
    }

    pub fn parts(&self) -> &'a Components {
        self.parts
    }

    pub fn mine<P: Part>(&self) -> &'a P {
        P::of(self.parts)
    }

    pub fn change<P: Part>(&mut self, change: impl FnOnce(&mut P) + 'static) {
        let later = |all: &mut Components| change(P::of_mut(all));
        self.later.push(Box::new(later));
    }

    pub fn tx(&self) -> &Tx<'a> {
        &self.tx
    }

    pub fn show(&mut self, news: News) {
        self.news.push(news);
    }

    pub fn is_followed_anyway(&mut self) {
        self.is_followed_anyway = true;
    }

    pub fn log(&mut self, what: String) {
        self.lines.push(what);
    }

    pub fn log_anyway(&mut self, what: String) {
        self.is_told_anyway = true;
        self.log(what);
    }

    fn settle(&mut self) -> Result<bool> {
        self.settings.settle(self.now_ms);
        let differs = self.settings.differs() || self.secrets.differs();
        if differs {
            fit::fit(self)?;
            self.secrets.keep_only(self.settings.names_secrets());
        }
        Ok(differs)
    }

    fn keep(mut self, by: Option<DeviceId>, before: u64) -> Result<Kept> {
        let differs = self.settle()?;
        let is_change = differs || self.tx.total_changes() > before || self.is_told_anyway;
        let settings = self.settings.write(&self.tx, self.now_ms)?;
        let secrets = self.secrets.write(&self.tx)?;
        if let Some(by) = by.filter(|_| is_change) {
            for what in &self.lines {
                let line = log::Line {
                    at_ms: self.now_ms,
                    device: by,
                    what,
                    goes_on: false,
                };
                log::add(&self.tx, line)?;
            }
        }
        self.tx.commit().map_err(StoreError::from)?;
        Ok(Kept {
            is_followed: differs || self.is_followed_anyway,
            settings,
            secrets,
            later: self.later,
            ended: self.ended,
            news: self.news,
        })
    }
}

struct Kept {
    is_followed: bool,
    settings: Option<settings::Changed>,
    secrets: secrets::Changed,
    later: Vec<Later>,
    ended: Vec<DeviceId>,
    news: Vec<News>,
}

pub struct View<'a> {
    store: &'a Store,
    subscriptions: &'a mut Subscriptions,
    parts: &'a mut Components,
    links: &'a mut Links,
    work: &'a mut Work<Gateway>,
    github: &'a GitHub,
    access: &'a mut Access,
    devices: &'a mut Devices,
    secrets: &'a Secrets,
    has_unread_extensions: bool,
}

impl View<'_> {
    pub fn index(&self) -> &Index {
        self.subscriptions
    }

    pub fn has_unread_extensions(&self) -> bool {
        self.has_unread_extensions
    }

    pub fn is_listed(&self, thread: ThreadId) -> bool {
        self.subscriptions.is_listed(thread)
    }

    pub fn parts(&self) -> &Components {
        self.parts
    }

    pub fn mine<P: Part>(&self) -> &P {
        P::of(self.parts)
    }

    pub fn mine_mut<P: Part>(&mut self) -> &mut P {
        P::of_mut(self.parts)
    }

    pub fn devices(&self) -> &Devices {
        self.devices
    }

    pub fn devices_mut(&mut self) -> &mut Devices {
        self.devices
    }

    pub fn github(&self) -> &GitHub {
        self.github
    }

    pub fn secrets(&self) -> &Secrets {
        self.secrets
    }

    pub fn own(&self) -> DeviceId {
        self.access.own()
    }

    pub fn is_the_gateway(&self) -> bool {
        self.still_works().is_ok()
    }

    pub fn still_works(&self) -> Result<()> {
        self.access.is_the_gateway()
    }

    pub fn admits_to<E: Endpoint>(&self, who: Authenticated) -> Result<Caller> {
        self.access.admits_to::<E>(&self.subscriptions.state, who)
    }

    pub fn beyond_doubt(&self, device: DeviceId) -> Result<()> {
        self.access.beyond_doubt(&self.subscriptions.state, device)
    }

    pub fn expects(&self, ticket: &Hidden) -> bool {
        self.access.expects(ticket)
    }

    pub fn challenge(&self) -> Bytes {
        self.access.challenge()
    }

    pub fn is_who_it_says(&mut self, says: &SignIn) -> Result<()> {
        self.access.is_who_it_says(&self.subscriptions.state, says)
    }

    pub fn read<T>(&self, what: impl FnOnce(&Connection) -> Stored<T>) -> Result<T> {
        Ok(self.store.read(what)?)
    }

    pub fn gives_a_token(&mut self, device: DeviceId) -> (Hidden, Duration) {
        self.access.gives_a_token(device)
    }

    pub fn ends_for_who_is_out(&mut self) {
        self.access.ends_for_who_is_out(&self.subscriptions.state);
    }

    pub fn work<T>(&mut self, change: impl FnOnce(&mut Work<Gateway>) -> T) -> T {
        let answer = change(self.work);
        for (key, doing) in self.work.news() {
            if self.subscriptions.work.get(&key) != doing.as_ref() {
                self.subscriptions.publish(News::Work { key, doing });
            }
        }
        answer
    }

    pub fn may(&self, caller: &Caller, scope: Scope) -> bool {
        let may = self
            .access
            .may(&self.subscriptions.state, caller.device(), &[scope]);
        may.is_ok()
    }

    pub fn admits_all(&self, caller: &Caller, scopes: &[Scope]) -> Result<()> {
        let settings = &self.subscriptions.state;
        self.access.admits_all(settings, caller.device(), scopes)
    }

    pub fn follow(&mut self) -> (Index, Receiver<ClientUpdate>) {
        self.subscriptions.subscribe_with_snapshot()
    }

    pub fn hear(&self) -> Receiver<ClientUpdate> {
        self.subscriptions.subscribe()
    }

    pub fn hears_who_may(&self) -> watch::Receiver<()> {
        self.subscriptions.subscribe_access_changes()
    }

    pub fn for_apps(&mut self) -> Index {
        self.subscriptions.client_index()
    }

    pub fn not_on_the_list(&self, named: impl IntoIterator<Item = ThreadId>) -> Threads {
        let its = named
            .into_iter()
            .filter(|id| !self.subscriptions.is_listed(*id));
        with_those_above(&self.subscriptions.threads, its)
    }

    pub fn asks_for(&mut self, app: DeviceId, thread: ThreadId) -> Threads {
        self.subscriptions.watch_thread(app, thread)
    }

    pub fn asks_no_more(&mut self, app: DeviceId) {
        self.subscriptions.unwatch_app(app);
    }

    pub fn show(&mut self, news: News) {
        self.subscriptions.publish(news);
    }

    pub fn show_all(&mut self, news: Vec<News>) {
        self.subscriptions.publish_all(news);
    }

    pub fn show_whats_due(&mut self, now_ms: u64) {
        self.subscriptions.publish_due(now_ms);
    }

    pub fn links_as(&self, worker: DeviceId) -> mcp::Links {
        let link = self.links.get(&worker);
        link.map(|link| link.as_one_that).unwrap_or_default()
    }

    pub fn tell(&self, client: DeviceId, news: News) {
        self.subscriptions.send_to_client(client, news);
    }

    pub fn is_linked(&self, worker: DeviceId) -> bool {
        self.links.contains_key(&worker)
    }

    pub fn has_said_hello(&self, worker: DeviceId) -> bool {
        let link = self.links.get(&worker);
        link.is_some_and(|link| link.has_said_hello)
    }

    pub fn linked(&self) -> Vec<DeviceId> {
        self.links.keys().copied().collect()
    }

    pub fn send(&mut self, worker: DeviceId, what: impl Into<GatewayRequest>) {
        self.links.tell(worker, what.into());
    }

    pub fn room(&self) -> Room {
        self.access.room()
    }

    pub fn may_ask(&self, worker: DeviceId) -> Option<OwnedSemaphorePermit> {
        let asks = self.links.get(&worker)?.asks.clone();
        asks.try_acquire_owned().ok()
    }

    pub fn link_to(&self, worker: DeviceId) -> Option<u64> {
        self.links.get(&worker).map(|link| link.id)
    }

    pub fn lend(&mut self, worker: DeviceId, lent: gateway_rpc::Lend) {
        let link = self.links.get(&worker);
        if link.is_none_or(|link| link.lent.as_ref() == Some(&lent)) {
            return;
        }
        let is_told = self.links.tell(worker, lent.clone().into());
        if let Some(link) = self.links.get_mut(worker).filter(|_| is_told) {
            link.lent = Some(lent);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum While {
    ItsTheGateway,
    ItMoves,
}

impl Core {
    pub(super) fn moves(&mut self, moving: Moving) {
        self.access.moves(moving);
        self.index.notify_access_changed();
    }

    pub(super) fn save<T>(
        &mut self,
        during: While,
        keep: Keep,
        work: impl FnOnce(&mut Step) -> Result<T>,
    ) -> Result<T> {
        self.save_by(None, during, keep, work)
    }

    pub fn act<T>(
        &mut self,
        by: &Caller,
        keep: Keep,
        work: impl FnOnce(&mut Step) -> Result<T>,
    ) -> Result<T> {
        let device = by.device();
        let settings = self.settings.state();
        not_suspended(settings, device)?;
        self.access.may(settings, device, &[Scope::Member])?;
        let answer = self.save_by(Some(device), While::ItsTheGateway, keep, work)?;
        if is_in(self.settings.state(), device) {
            self.parts.notifications.is_used(device, now_ms());
        }
        Ok(answer)
    }

    pub fn apply_approved<A: GuardedAction>(
        &mut self,
        approval: Approval<A>,
        prepared: A::Prepared,
    ) -> Result<Applied> {
        if let Some(why) = permissions::no_longer_applies(&self.view(), &approval)? {
            return Ok(why);
        }
        let (by, is_by_hand) = (approval.by(), approval.request().is_none());
        let applies = |step: &mut Step| permissions::apply(step, approval, prepared);
        let outcome = self.save_by(Some(by), While::ItsTheGateway, Keep::ForSure, applies)?;
        if is_by_hand && is_in(self.settings.state(), by) {
            self.parts.notifications.is_used(by, now_ms());
        }
        Ok(Applied::Done(outcome))
    }

    pub fn note(&mut self, by: DeviceId, did: &[String]) -> Result<()> {
        let now_ms = now_ms();
        for did in did {
            self.store.audit(now_ms, by, did, false)?;
        }
        Ok(())
    }

    pub(super) fn save_by<T>(
        &mut self,
        by: Option<DeviceId>,
        during: While,
        keep: Keep,
        work: impl FnOnce(&mut Step) -> Result<T>,
    ) -> Result<T> {
        if during == While::ItsTheGateway {
            self.access.is_the_gateway()?;
        }
        let Self {
            store,
            index,
            parts,
            settings,
            secrets,
            access,
            links,
            ..
        } = self;
        let now_ms = now_ms();
        let (answer, kept) = block_in_place(|| {
            let tx = store.begin(keep)?;
            let before = tx.total_changes();
            let mut step = Step {
                subscriptions: index,
                parts,
                tx,
                now_ms,
                settings: StagedSettings::new(settings),
                secrets: StagedSecrets::new(secrets, now_ms),
                access,
                links,
                replaced: None,
                later: vec![],
                ended: vec![],
                news: vec![],
                lines: vec![],
                is_told_anyway: false,
                is_followed_anyway: false,
            };
            let answer = work(&mut step)?;
            Result::Ok((answer, step.keep(by, before)?))
        })?;
        self.take(kept);
        Ok(answer)
    }

    fn take(&mut self, kept: Kept) {
        let Kept {
            is_followed,
            settings,
            secrets,
            later,
            ended,
            news,
        } = kept;
        let are_new_settings = settings.is_some();
        later.into_iter().for_each(|change| change(&mut self.parts));
        if secrets.took_any_away() {
            self.store.empty_log();
        }
        self.secrets.take(secrets);
        if let Some(changed) = settings {
            self.index.index_mut().state = changed.state.clone().with_facts();
            self.settings.take(changed);
        }
        let out = follow::who_is_out(&mut self.view());
        for device in out.into_iter().chain(ended) {
            self.end_link(device);
        }
        let is_a_device = news.iter().any(|news| matches!(news, News::Worker { .. }));
        let are_threads = news
            .iter()
            .any(|news| matches!(news, News::Thread { .. } | News::ThreadGone { .. }));
        let are_models = news.iter().any(|news| matches!(news, News::Models { .. }));
        let has_skills = news
            .iter()
            .any(|news| matches!(news, News::SkillSources { .. }));
        self.index.publish_all(news);
        if are_new_settings {
            self.show_settings();
            follow::settings(&mut self.view());
        }
        if is_followed {
            follow::follow(&mut self.view());
        } else if has_skills || is_a_device {
            updates::changed(&mut self.view());
        }
        if is_a_device || are_new_settings {
            follow::who_they_were(&mut self.view());
        }
        let follows_them = is_a_device || are_new_settings;
        if follows_them && agents::models_follow(&mut self.view()) || are_models {
            starts_what_waits(&mut self.view());
        }
        if are_threads || is_a_device || are_new_settings {
            threads::tells_of_others(&mut self.view());
        }
        todos::follow(&mut self.view(), now_ms());
    }

    fn show_settings(&mut self) {
        let state = Box::new(self.index.state.clone());
        self.index.publish(News::State {
            questions: members::questions(&state),
            may_answer: may_answer(&state),
            views: Some(state.views(&self.index.drawings)),
            state,
        });
    }

    pub fn view(&mut self) -> View<'_> {
        View {
            store: &self.store,
            subscriptions: &mut self.index,
            parts: &mut self.parts,
            links: &mut self.links,
            work: &mut self.work,
            github: &self.github,
            access: &mut self.access,
            devices: &mut self.devices,
            secrets: &self.secrets,
            has_unread_extensions: self.settings.has_unread_extensions(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Gateway, GatewayError,
        base::secrets::{Given, SecretId},
        bench::{self, Adds, Bench, Worker},
        shared::access::Moving,
        workflows::{removal, reports},
    };
    use meh_daemon_common::blocking_mutex::tests::runs_while_locked;
    use meh_link::{
        api::{
            Scope,
            agents::ModelsSaid,
            members::RemoveDevice,
            profiles::RemoveProfile,
            settings::{Change, Grouped},
        },
        rpc::RpcError,
        shared::{Connector, McpServer, ProjectScope},
    };
    use meh_proto::{
        id::{ConnectorId, DeviceId, ProfileId},
        profile::{Account, Harness, Model},
    };
    use std::collections::BTreeMap;

    struct Office {
        bench: Bench,
        workers: [DeviceId; 2],
        profiles: [ProfileId; 2],
    }

    fn cant_be_kept(step: &Step) {
        let owed = "CREATE TABLE owed (to_whom INTEGER REFERENCES owed (id)
                        DEFERRABLE INITIALLY DEFERRED, id INTEGER PRIMARY KEY);
                    INSERT INTO owed VALUES (7, 1);";
        let runs = step.tx().execute_batch(owed);
        runs.expect("only keeping it is refused");
    }

    fn only(model: &str) -> ModelsSaid {
        ModelsSaid {
            agent: "1.0.0".into(),
            models: vec![Model {
                id: model.into(),
                name: model.into(),
                description: String::new(),
                efforts: vec![],
                default_effort: None,
                is_default: true,
                is_older: false,
            }],
        }
    }

    impl Office {
        fn new() -> Self {
            let bench = Bench::new();
            let workers = [2, 3].map(|at| Worker::joins(&bench.gateway, at).id);
            let profiles = ["dana@acme.dev", "kim@acme.dev"].map(|email| {
                let id = ProfileId::made_at(1);
                let account = Account::Subscription {
                    email: Some(email.into()),
                    plan: None,
                    organization: None,
                };
                let harness = Harness::Codex;
                let profile = Adds::Profile {
                    id,
                    harness,
                    account,
                };
                bench.gateway.set(profile).unwrap();
                id
            });
            let office = Self {
                bench,
                workers,
                profiles,
            };
            for worker in office.workers {
                office.says(worker, "old", &office.profiles).unwrap();
            }
            office
        }

        fn gateway(&self) -> &Gateway {
            &self.bench.gateway
        }

        fn says(&self, worker: DeviceId, model: &str, profiles: &[ProfileId]) -> Result<()> {
            let said = profiles.iter().map(|id| (*id, only(model)));
            reports::models(&mut self.gateway().core(), worker, said.collect())
        }
    }

    #[test]
    fn a_refused_write_leaves_nothing_in_memory_on_disk_or_in_the_news() {
        let office = Office::new();
        let ([worker, other], [profile, gone]) = (office.workers, office.profiles);
        let both = || {
            office
                .gateway()
                .core()
                .save(While::ItsTheGateway, Keep::ForSure, |step| {
                    agents::models_said(step, worker, [(profile, only("new"))].into())?;
                    step.tx()
                        .execute("INSERT INTO audit VALUES (9, 9, 'x', 'said')", [])
                        .map_err(crate::StoreError::from)?;
                    Ok(())
                })
        };
        assert_eq!(office.bench.refused_at_each_write(both), 4);
        let models = office.gateway().index().models;
        assert!(!models[&gone].said_by.contains(&worker));

        let removes = || {
            let mut core = office.gateway().core();
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                removal::forget(step, &[other], &[gone])
            })
        };
        assert_eq!(office.bench.refused_at_each_write(removes), 2);
        let models = office.gateway().index().models;
        assert_eq!(models.keys().collect::<Vec<_>>(), [&profile]);
        assert_eq!(models[&profile].said_by, [worker].into());
    }

    #[test]
    fn nothing_people_ask_for_is_saved_while_the_gateway_moves() {
        let office = Office::new();
        let [worker, _] = office.workers;
        let before = office.bench.everything();
        let moves = |moving| office.gateway().core().moves(moving);
        let asked_for = || {
            let mut core = office.gateway().core();
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                agents::models_said(step, worker, BTreeMap::new())
            })
        };
        for moving in [
            Moving::Taking,
            Moving::From(worker),
            Moving::To("desk".into()),
        ] {
            moves(moving);
            assert!(office.bench.leaves_nothing(&before, asked_for));
            assert!(matches!(asked_for(), Err(GatewayError::Moving(_))));
        }
        office.says(worker, "new", &office.profiles).unwrap();
        assert_ne!(office.bench.everything(), before, "what's reported is kept");
        moves(Moving::No);
        asked_for().unwrap();
    }

    #[test]
    fn removing_a_device_and_a_profile_is_all_or_nothing() {
        let office = Office::new();
        let [first, second] = office.workers;
        let profile = office.profiles[0];
        let removes = || {
            let mut core = office.gateway().core();
            core.save(While::ItMoves, Keep::ForSure, |step| {
                step.set(&RemoveDevice { device: first })?;
                step.set(&RemoveDevice { device: second })?;
                step.set(&RemoveProfile { profile })
            })
        };
        let lists = office.workers.len() * office.profiles.len();
        let each = ["its settings", "that it's gone"].len();
        let writes = lists + 3 * each;
        assert_eq!(office.bench.refused_at_each_write(removes), writes);
        assert!(office.gateway().index().models.is_empty());
    }

    fn docs(secret: &str) -> Connector {
        Connector {
            name: "docs".into(),
            server: McpServer::Command {
                command: "docs".into(),
                args: vec![],
                secrets: vec![secret.into()],
            },
            used_in: ProjectScope::default(),
        }
    }

    fn of_docs(connector: ConnectorId, name: &str) -> SecretId {
        let name = name.into();
        SecretId::Connector { connector, name }
    }

    #[test]
    fn settings_and_secrets_are_saved_together_or_not_at_all() {
        let office = Office::new();
        let bench = &office.bench;
        let [old, new] = [7, 8].map(ConnectorId::made_at);
        let (theirs, ours) = (of_docs(old, "OLD"), of_docs(new, "NEW"));
        let adds = |step: &mut Step, id, called: &str, value: &str| {
            step.edit(|state| {
                state.connectors.insert(id, docs(called));
                Ok(())
            })?;
            let given = Some(Given::ByYou);
            step.secrets()
                .set(&of_docs(id, called), value.into(), given)?;
            step.log(format!("added {called}"));
            Ok(())
        };
        let own = office.gateway().id();
        let by = office.gateway().lets_in(own, &[Scope::Admin]).unwrap();
        let act = |work: &dyn Fn(&mut Step) -> Result<()>| {
            let mut core = office.gateway().core();
            core.act(&by, Keep::ForSure, work)
        };
        act(&|step| adds(step, old, "OLD", "old value")).unwrap();
        assert_eq!(bench.holds(&theirs).as_deref(), Some("old value"));

        let swaps = |step: &mut Step| {
            step.edit(|state| {
                state.connectors.remove(&old);
                Ok(())
            })?;
            adds(step, new, "NEW", "new value")
        };
        let before = bench.everything();
        let never_kept = || {
            act(&|step| {
                swaps(step)?;
                cant_be_kept(step);
                Ok(())
            })
        };
        assert!(office.bench.leaves_nothing(&before, never_kept));
        let changed_its_mind = || {
            act(&|step| {
                swaps(step)?;
                Err(RpcError::from("no").into())
            })
        };
        assert!(office.bench.leaves_nothing(&before, changed_its_mind));

        let writes = [
            "the new one",
            "the old one goes",
            "and is gone",
            "its key goes",
            "the new key",
            "a line in the log",
        ];
        assert_eq!(
            office.bench.refused_at_each_write(|| act(&swaps)),
            writes.len()
        );
        let left = office.gateway().index().state.connectors;
        assert_eq!(left.keys().collect::<Vec<_>>(), [&new]);
        assert_eq!(bench.holds(&theirs), None);
        assert_eq!(bench.holds(&ours).as_deref(), Some("new value"));
        assert_eq!(bench.after_a_restart(), bench.shown());
        assert_eq!(bench.audited(), ["added OLD", "added NEW"]);
        assert_eq!(
            bench.opened_again().core().settings,
            office.gateway().core().settings
        );
        let same = |step: &mut Step| {
            step.edit(|state| {
                state.connectors.insert(new, docs("NEW"));
                Ok(())
            })?;
            step.log("added NEW".into());
            Ok(())
        };
        act(&same).unwrap();
        assert_eq!(
            bench.audited().len(),
            2,
            "nothing changed, so nothing's told"
        );
    }

    #[test]
    fn this_device_keeps_its_row_when_it_cant_be_read() {
        let office = Office::new();
        let db = rusqlite::Connection::open(office.bench.database()).unwrap();
        let own = office.gateway().id();
        let odd = r#"{"name":"atlas","kind":"from the future","group":"Office"}"#;
        let sql = "UPDATE settings SET json = ?1 WHERE id = ?2";
        assert_eq!(db.execute(sql, [odd, &own.to_string()]).unwrap(), 1);
        let row = || -> String {
            let sql = "SELECT json FROM settings WHERE id = ?1";
            db.query_row(sql, [own.to_string()], |row| row.get(0))
                .unwrap()
        };
        let again = office.bench.opened_again();
        assert!(again.index().state.devices.contains_key(&own));
        assert_eq!(row(), odd);

        let group = |group: &str| Change::Group {
            of: Grouped::Device(own),
            group: Some(group.to_owned()),
        };
        let refused = again.set(group("Home")).unwrap_err();
        assert!(refused.to_string().contains("a newer meh"), "{refused}");
        assert_eq!(again.index().state.devices[&own].group, None);
        again
            .set(bench::project(
                meh_proto::id::ProjectId::made_at(9),
                "other",
            ))
            .unwrap();
        assert_eq!(row(), odd);
    }

    #[test]
    fn a_renewed_sign_in_is_kept_however_long() {
        let office = Office::new();
        office.bench.is_in_github("dana", 1, u64::MAX);
        let whose = crate::shared::github::whose();
        let id = SecretId::SignIn { whose };
        let long = "x".repeat(17 * 1024);
        let mut core = office.gateway().core();
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.secrets().renew(&id.to_string(), long.clone());
            Ok(())
        })
        .unwrap();
        assert_eq!(core.secrets.get(&id).unwrap().reveal(), long);
    }

    #[test]
    fn a_save_sees_what_it_did_and_ends_with_all_of_it() {
        let office = Office::new();
        let bench = &office.bench;
        let id = ConnectorId::made_at(7);
        let mut core = office.gateway().core();
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            for tag in ["fast", "quiet"] {
                let [worker, _] = office.workers;
                step.edit(|state| {
                    let its = state.devices.get_mut(&worker);
                    its.expect("it's there").tags.insert(tag.into());
                    Ok(())
                })?;
                let its = &step.settings().devices[&worker];
                assert!(its.tags.contains(tag));
            }
            step.edit(|state| {
                state.connectors.insert(id, docs("KEY"));
                Ok(())
            })?;
            for value in ["first", "second"] {
                let given = Some(Given::ByYou);
                step.secrets()
                    .set(&of_docs(id, "KEY"), value.into(), given)?;
                let now = step.secrets().get(&of_docs(id, "KEY"));
                assert_eq!(now.unwrap().reveal(), value);
            }
            let refused: Result<()> = step.edit(|state| {
                state.connectors.clear();
                Err(RpcError::from("no").into())
            });
            refused.unwrap_err();
            step.secrets()
                .set(&of_docs(id, "UNNAMED"), "nobody's".into(), None)?;
            Ok(())
        })
        .unwrap();
        drop(core);
        let state = office.gateway().index().state;
        assert_eq!(state.devices[&office.workers[0]].tags.len(), 2);
        assert_eq!(bench.holds(&of_docs(id, "KEY")).as_deref(), Some("second"));
        assert_eq!(bench.holds(&of_docs(id, "UNNAMED")), None);
        assert_eq!(bench.after_a_restart(), bench.shown());
    }

    #[test]
    fn what_is_refused_after_its_writes_or_as_its_kept_leaves_nothing_either() {
        let office = Office::new();
        let before = office.bench.everything();
        let [worker, _] = office.workers;
        let then = |ends: fn(&mut Step) -> Result<()>| {
            office
                .gateway()
                .core()
                .save(While::ItsTheGateway, Keep::Soon, |step| {
                    agents::models_said(step, worker, BTreeMap::new())?;
                    ends(step)
                })
        };
        let changed_its_mind = || then(|_| Err(RpcError::from("no").into()));
        assert!(office.bench.leaves_nothing(&before, changed_its_mind));
        let never_kept = || {
            then(|step| {
                cant_be_kept(step);
                Ok(())
            })
        };
        let refused = |error: &GatewayError| error.to_string().contains("FOREIGN KEY");
        let mut why = None;
        assert!(office.bench.leaves_nothing(&before, || {
            never_kept().inspect_err(|error| why = Some(refused(error)))
        }));
        assert_eq!(why, Some(true));
        then(|_| Ok(())).unwrap();
        assert_ne!(office.bench.everything(), before);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_slow_database_holds_up_nothing_else() {
        let bench = Bench::new();
        let adds = |at| {
            let gateway = bench.gateway.clone();
            async move {
                let project = bench::project(meh_proto::id::ProjectId::made_at(at), "api");
                gateway.set(project).unwrap();
            }
        };
        runs_while_locked(&bench.database(), vec![adds(1), adds(2)]).await;
        assert_eq!(bench.gateway.index().state.projects.len(), 2);
    }
}
