#[cfg(test)]
pub(super) mod acme;
#[cfg(test)]
pub(super) mod artifact_worker;
#[cfg(test)]
mod in_github;
#[cfg(test)]
pub(super) mod remote_repository;

pub use super::store::migrate_secrets_file::tests::{
    House as OldGatewayHouse, secrets as old_gateway_secrets,
};
pub use super::workflows::PermissionOffice;

#[cfg(test)]
use super::{
    Components, GatewayError,
    base::secrets::{SecretId, Secrets},
    components::{
        agents, connectors,
        extensions::{self, Apps},
        github, members, notifications, programs, projects, skills, threads, todos,
    },
    shared::{flags, github::Places, settings::Settings, sign_ins, sign_ins::App},
    store::Store,
    workflows::devices::finish_pairing,
};
use super::{
    Elsewhere, Gateway, Keep,
    base::{
        subscriptions::ClientUpdate,
        work::{Every, Job, Next},
    },
    save::While,
};
#[cfg(test)]
use crate::now_ms;
#[cfg(test)]
use axum::{Router, extract::Request, response::Response};
#[cfg(test)]
use meh_daemon_common::agent_releases::{ReleaseSources, npm_registry::NpmRegistry};
use meh_daemon_common::internet::Internet;
#[cfg(test)]
use meh_link::{
    api::{
        DerivedStates, HeldMessage, Listed, Moved, Notifications, There, Threads,
        agents::Models,
        extensions::KeepExtension,
        mcp::Links,
        members::{FinishPairing, StartPairing},
        permissions::PermissionRequest,
        settings::{Change, Grouped},
        tools::ConnectorTools,
    },
    pairing::{Bytes, Code, Joining},
    tls::internet,
};
use meh_link::{
    api::{GatewayEnvelope, GatewayRequest, Index, Report, WorkerInfo},
    keys::DeviceKey,
    pairing::{DeviceKind, Introduction},
    rpc::RpcError,
    shared::{
        Connector, McpServer, Profile, State,
        setting::{CantSet, Setting},
    },
};
#[cfg(test)]
use meh_proto::{extension::Package, id::PermissionId};
use meh_proto::{
    id::{ConnectorId, DeviceId, ProfileId, ProjectId, ThreadId},
    profile::{Account, Harness},
    thread::Summary,
};
#[cfg(test)]
use rusqlite::{Connection, types::Value};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    path::Path,
    pin::pin,
    task::{Context, Poll, Waker},
};
#[cfg(test)]
use std::{collections::BTreeSet, path::PathBuf, sync::LazyLock};
use tokio::sync::{broadcast::Receiver, mpsc};

pub struct Bench {
    _folder: meh_testing::TestDir,
    pub gateway: Gateway,
    #[cfg(test)]
    github: Places,
    #[cfg(test)]
    apps: Apps,
    #[cfg(test)]
    openai: String,
    #[cfg(test)]
    internet: Internet,
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "variants used by meh-gateway unit tests")
)]
pub(super) enum Adds {
    Device {
        device: Introduction,
    },
    Project {
        id: ProjectId,
        name: String,
    },
    Remote {
        id: ProjectId,
        remote: Option<String>,
    },
    Profile {
        id: ProfileId,
        harness: Harness,
        account: Account,
    },
    Connector {
        id: ConnectorId,
        name: String,
        server: McpServer,
    },
}

impl Setting for Adds {
    fn apply(&self, state: &mut State, _: u64) -> Result<(), CantSet> {
        match self {
            Self::Device { device } => state.add_device(device.clone()),
            Self::Project { id, name } => {
                state.projects.entry(*id).or_default().name.clone_from(name);
            }
            Self::Remote { id, remote } => {
                let project = state.projects.get_mut(id);
                let project = project.ok_or(CantSet::Gone("project"))?;
                project.remote.clone_from(remote);
            }
            Self::Profile {
                id,
                harness,
                account,
            } => {
                let profile = Profile {
                    name: harness.short_name().into(),
                    harness: *harness,
                    account: account.clone(),
                    group: None,
                };
                state.profiles.insert(*id, profile);
            }
            Self::Connector { id, name, server } => {
                let before = state.connectors.get(id);
                let used_in = before.map(|it| it.used_in.clone()).unwrap_or_default();
                let connector = Connector {
                    name: name.clone(),
                    server: server.clone(),
                    used_in,
                };
                state.connectors.insert(*id, connector);
            }
        }
        Ok(())
    }

    fn describe(&self, _: &State) -> String {
        match self {
            Self::Device { device } => format!("added {}", device.name),
            Self::Project { name, .. } | Self::Connector { name, .. } => format!("added {name}"),
            Self::Remote { id, .. } => format!("set where {id} is cloned from"),
            Self::Profile { id, .. } => format!("added {id}"),
        }
    }
}

impl Gateway {
    pub(super) fn set(&self, what: impl Setting) -> super::Result<()> {
        self.with(|core| core.save(While::ItMoves, Keep::ForSure, |step| step.set(&what)))
    }

    #[cfg(test)]
    pub(super) fn keeps(&self, extension: &str, package: Package) {
        let extension = extension.to_owned();
        let keeps = KeepExtension {
            extension,
            package,
            source: None,
        };
        let kept = self.with(|core| {
            core.save(While::ItMoves, Keep::ForSure, |step| {
                extensions::put_files(step, &keeps.package)?;
                step.set(&keeps)
            })
        });
        kept.unwrap();
    }

    pub(super) fn news(&self) -> (Index, Receiver<ClientUpdate>) {
        self.with(|core| core.view().follow())
    }

    #[cfg(test)]
    pub(super) fn tools_of(&self, connector: ConnectorId) -> Result<ConnectorTools, GatewayError> {
        self.with(|core| connectors::tools_of(&core.view(), connector))
    }
}

impl Default for Bench {
    fn default() -> Self {
        Self::new()
    }
}

impl Bench {
    pub fn new() -> Self {
        Self::on(Internet::nowhere())
    }

    pub(super) fn on(internet: Internet) -> Self {
        Self::in_a(Elsewhere::usual(internet))
    }

    #[cfg(test)]
    pub(super) fn with_github(at: &str) -> Self {
        Self::with_github_and(at, Internet::nowhere(), App::read("meh-app its-secret"))
    }

    #[cfg(test)]
    pub(super) fn with_github_and(at: &str, internet: Internet, github: Option<App>) -> Self {
        Self::in_a(Elsewhere {
            github: Places {
                site: at.to_owned(),
                api: at.to_owned(),
            },
            apps: Apps {
                github,
                ..Apps::default()
            },
            ..Elsewhere::usual(internet)
        })
    }

    #[cfg(test)]
    pub(super) fn with_npm(at: &str) -> Self {
        let usual = Elsewhere::usual(Internet::nowhere());
        let npm = NpmRegistry {
            url: at.to_owned(),
            ..NpmRegistry::default()
        };
        let agents = ReleaseSources {
            npm,
            ..usual.agents
        };
        Self::in_a(Elsewhere { agents, ..usual })
    }

    #[cfg(test)]
    pub(super) fn with_openai(at: &str) -> Self {
        Self::in_a(Elsewhere {
            openai: at.to_owned(),
            ..Elsewhere::usual(Internet::nowhere())
        })
    }

    fn in_a(world: Elsewhere) -> Self {
        let folder = meh_testing::TestDir::new();
        let own = DeviceId::made_at(1);
        #[cfg(test)]
        let (github, openai) = (world.github.clone(), world.openai.clone());
        #[cfg(test)]
        let apps = world.apps.clone();
        #[cfg(test)]
        let internet = world.internet.clone();
        let gateway = opened(&folder, own, DeviceKey::generate(), world);
        Self {
            _folder: folder,
            gateway,
            #[cfg(test)]
            github,
            #[cfg(test)]
            apps,
            #[cfg(test)]
            openai,
            #[cfg(test)]
            internet,
        }
    }

    #[cfg(test)]
    pub(super) fn opened_again(&self) -> Gateway {
        self.opened_in(self.gateway.folder())
    }

    #[cfg(test)]
    pub(super) fn opened_again_online(&self) -> Gateway {
        let (own, key) = (self.gateway.id(), self.gateway.key().clone());
        let world = Elsewhere {
            github: self.github.clone(),
            apps: self.apps.clone(),
            openai: self.openai.clone(),
            ..Elsewhere::usual(self.internet.clone())
        };
        opened(self.gateway.folder(), own, key, world)
    }

    #[cfg(test)]
    pub(super) fn all_on_disk(&self) -> Vec<u8> {
        let copy = meh_testing::TestDir::new();
        self.copies_to(&copy);
        std::fs::read(copy.join("gateway.db")).unwrap()
    }

    #[cfg(test)]
    fn what_a_restart_finds(&self) -> Kept {
        let copy = meh_testing::TestDir::new();
        self.copies_to(&copy);
        Kept::by(&self.opened_in(&copy))
    }

    #[cfg(test)]
    pub(super) fn moved_from(&self, gateway: &Gateway) -> (Gateway, meh_testing::TestDir) {
        let (id, key) = (DeviceId::made_at(now_ms()), DeviceKey::generate());
        let new = Moved {
            gateway: id,
            key: key.public(),
            name: "elsewhere".to_owned(),
            addresses: vec![],
            certificate: Bytes(vec![0; 32]),
        };
        let folder = meh_testing::TestDir::new();
        let (_, database) = gateway.copy_database_for(&new).unwrap();
        std::fs::copy(database.path(), folder.join("gateway.db")).unwrap();
        let world = Elsewhere {
            github: self.github.clone(),
            apps: self.apps.clone(),
            openai: self.openai.clone(),
            ..Elsewhere::usual(Internet::nowhere())
        };
        (opened(&folder, id, key, world), folder)
    }

    #[cfg(test)]
    fn copies_to(&self, copy: &Path) {
        let database = Connection::open(self.database()).unwrap();
        let to = copy.join("gateway.db");
        database
            .execute("VACUUM INTO ?1", [to.to_str().unwrap()])
            .unwrap();
    }

    #[cfg(test)]
    fn opened_in(&self, folder: &Path) -> Gateway {
        let (own, key) = (self.gateway.id(), self.gateway.key().clone());
        let world = Elsewhere {
            github: self.github.clone(),
            apps: self.apps.clone(),
            openai: self.openai.clone(),
            ..Elsewhere::usual(Internet::nowhere())
        };
        opened(folder, own, key, world)
    }

    #[cfg(test)]
    pub(super) fn database(&self) -> PathBuf {
        self.gateway.folder().join("gateway.db")
    }

    #[cfg(test)]
    pub(super) fn refuse(&self, writes: &str) -> Connection {
        let database = Connection::open(self.database()).unwrap();
        let trigger = format!(
            "CREATE TRIGGER refuse BEFORE {writes} BEGIN SELECT RAISE(ABORT, 'disk full'); END"
        );
        database.execute_batch(&trigger).unwrap();
        database
    }

    #[cfg(test)]
    pub(super) fn refuse_write(&self, number: usize) -> Connection {
        let database = Connection::open(self.database()).unwrap();
        let mut refusing = format!(
            "CREATE TABLE writes_left (n INTEGER); INSERT INTO writes_left VALUES ({number});"
        );
        for table in tables(&database) {
            for write in ["INSERT", "UPDATE", "DELETE"] {
                refusing += &format!(
                    "CREATE TRIGGER refuse_{write}_{table} BEFORE {write} ON {table} BEGIN
                         UPDATE writes_left SET n = n - 1;
                         SELECT RAISE(ABORT, 'disk full') FROM writes_left WHERE n = 0;
                     END;"
                );
            }
        }
        database.execute_batch(&refusing).unwrap();
        database
    }

    #[cfg(test)]
    pub(super) fn everything(&self) -> Everything {
        let core = self.gateway.core();
        let Components {
            account: _,
            agents,
            automations: _,
            connectors,
            events,
            exports: _,
            extensions,
            github,
            artifacts: _,
            members,
            flags,
            notifications,
            programs: _,
            projects,
            sign_ins,
            skills,
            spaces: _,
            space_clients: _,
            streams: _,
            threads,
            updates,
            usage: _,
            todos,
            views: _,
            webhooks: _,
        } = &core.parts;
        let states = DerivedStates::said_by_the_gateway(&core.index, now_ms());
        assert_eq!(core.index.states.as_ref(), Some(&states), "none is stale");
        let database = Connection::open(self.database()).unwrap();
        let rows = |table: String| {
            let mut all = database.prepare(&format!("SELECT * FROM {table}")).unwrap();
            let columns = all.column_count();
            let row = |row: &rusqlite::Row| -> rusqlite::Result<Vec<Value>> {
                (0..columns).map(|at| row.get(at)).collect()
            };
            let all = all.query_map([], row).unwrap().map(Result::unwrap);
            (table, all.collect())
        };
        Everything {
            index: core.index.clone(),
            settings: core.settings.clone(),
            secrets: core.secrets.clone(),
            agents: agents.clone(),
            connectors: connectors.clone(),
            events: events.book().clone(),
            extensions: extensions.clone(),
            github: github.clone(),
            members: members.holds(),
            flags: flags.clone(),
            notifications: notifications.whoever_has_it_open(),
            projects: projects.clone(),
            sign_ins: sign_ins.clone(),
            skills: skills.clone(),
            threads: (threads.starts.clone(), threads.listing.clone()),
            handed: updates.handed(),
            todos: todos.clone(),
            saved: tables(&database).into_iter().map(rows).collect(),
        }
    }

    #[cfg(test)]
    pub(super) fn leaves_nothing(
        &self,
        before: &Everything,
        does: impl FnOnce() -> super::Result<()>,
    ) -> bool {
        let (_, mut news) = self.gateway.core().index.subscribe_with_snapshot();
        if does().is_ok() {
            return false;
        }
        assert_eq!(self.everything(), *before);
        assert!(news.try_recv().is_err(), "nobody hears of it");
        true
    }

    #[cfg(test)]
    pub(super) fn refused_at_each_write(&self, does: impl Fn() -> super::Result<()>) -> usize {
        let (before, was_kept) = (self.everything(), Kept::by(&self.gateway));
        let refused = (1..).take_while(|number| {
            let database = self.refuse_write(*number);
            let is_refused = self.leaves_nothing(&before, &does);
            allow_writes(&database);
            if is_refused && *number == 1 {
                assert_eq!(self.what_a_restart_finds(), was_kept);
            }
            is_refused
        });
        let refused = refused.count();
        assert_ne!(self.everything(), before);
        assert_eq!(self.what_a_restart_finds(), Kept::by(&self.gateway));
        refused
    }

    #[cfg(test)]
    pub(super) fn settings_and_secrets(&self) -> [(State, Secrets); 2] {
        let store = Store::open(&self.database()).unwrap();
        let kept = store.settings().unwrap().state().clone();
        let core = self.gateway.core();
        let known = core.settings.state().clone();
        [
            (kept, store.secrets().unwrap()),
            (known, core.secrets.clone()),
        ]
    }

    #[cfg(test)]
    pub(super) fn after_a_restart(&self) -> (State, BTreeMap<ThreadId, Listed>) {
        let store = Store::open(&self.database()).unwrap();
        let settings = store.settings().unwrap();
        (
            settings.state().clone().with_facts(),
            store.threads().unwrap(),
        )
    }

    #[cfg(test)]
    pub(super) fn still_to_delete(&self, on: DeviceId) -> Vec<ThreadId> {
        let database = Connection::open(self.database()).unwrap();
        let mut its = database
            .prepare("SELECT thread FROM deletions WHERE worker = ?1 ORDER BY thread")
            .unwrap();
        let its = its.query_map([on.to_string()], |row| row.get::<_, String>(0));
        its.unwrap()
            .map(|id| id.unwrap().parse().unwrap())
            .collect()
    }

    #[cfg(test)]
    pub(super) fn newest_is(&self, of: Harness, version: Option<&str>) {
        self.gateway
            .with(|core| programs::newest_is(&mut core.view(), of, version));
    }

    pub fn edits(&self, change: impl FnOnce(&mut State)) -> super::Result<()> {
        let mut core = self.gateway.core();
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.edit(|state| {
                change(state);
                Ok(())
            })
        })
    }

    #[cfg(test)]
    pub(super) fn is_given(&self, id: &SecretId, value: &str) -> super::Result<()> {
        let mut core = self.gateway.core();
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let secrets = step.secrets();
            Ok(secrets.set(id, value.to_owned(), None)?)
        })
    }

    #[cfg(test)]
    pub(super) fn holds(&self, id: &SecretId) -> Option<String> {
        let core = self.gateway.core();
        let kept = Store::open(&self.database()).unwrap().secrets().unwrap();
        assert_eq!(kept.get(id), core.secrets.get(id));
        Some(core.secrets.get(id)?.reveal().to_owned())
    }

    #[cfg(test)]
    pub(super) fn shown(&self) -> (State, BTreeMap<ThreadId, Listed>) {
        let index = self.gateway.index();
        (index.state, index.threads)
    }

    #[cfg(test)]
    pub(super) fn audited(&self) -> Vec<String> {
        let all = self.gateway.audited(10).unwrap().into_iter().rev();
        all.map(|it| it.what).collect()
    }
}

#[cfg(test)]
#[derive(Debug, PartialEq)]
pub(super) struct Everything {
    pub(super) index: Index,
    settings: Settings,
    secrets: Secrets,
    agents: agents::State,
    connectors: connectors::State,
    events: crate::components::events::Book,
    extensions: extensions::State,
    github: github::State,
    members: (bool, BTreeMap<DeviceId, String>),
    flags: flags::State,
    notifications: notifications::State,
    projects: projects::State,
    sign_ins: sign_ins::State,
    skills: skills::State,
    threads: (threads::Starts, threads::Listing),
    handed: String,
    todos: todos::State,
    saved: BTreeMap<String, Vec<Vec<Value>>>,
}

#[cfg(test)]
#[derive(Debug, PartialEq)]
struct Kept {
    state: State,
    threads: Threads,
    models: Models,
    notifications: Notifications,
    workers: BTreeSet<DeviceId>,
    settings: Settings,
    secrets: Secrets,
    leftover: Vec<DeviceId>,
    made_on: BTreeMap<ProjectId, Option<DeviceId>>,
    brought_by: BTreeMap<ProjectId, Option<DeviceId>>,
    receipts: BTreeMap<DeviceId, String>,
    starts: threads::Starts,
    held_messages: BTreeMap<ThreadId, Vec<HeldMessage>>,
    permissions: BTreeMap<PermissionId, PermissionRequest>,
    listing: threads::Listing,
}

#[cfg(test)]
impl Kept {
    fn by(gateway: &Gateway) -> Self {
        let core = gateway.core();
        let index = &core.index;
        let mut threads = index.threads.clone();
        for listed in threads.values_mut() {
            *listed = listed.clone().with(There::default(), false);
        }
        Self {
            state: index.state.clone(),
            threads,
            models: index.models.clone(),
            notifications: index.notifications.clone(),
            workers: index.workers.keys().copied().collect(),
            settings: core.settings.clone(),
            secrets: core.secrets.clone(),
            leftover: agents::have_some_leftover(&core.parts.agents),
            made_on: core.parts.projects.made_on().clone(),
            brought_by: core.parts.projects.brought_by().clone(),
            receipts: core.parts.members.holds().1,
            starts: core.parts.threads.starts.clone(),
            held_messages: index.held_messages.clone(),
            permissions: index.permissions.clone(),
            listing: threads::Listing {
                copies: Default::default(),
                ..core.parts.threads.listing.clone()
            },
        }
    }
}

#[cfg(test)]
fn tables(database: &Connection) -> Vec<String> {
    let all = "SELECT name FROM sqlite_schema
               WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name != 'writes_left'";
    let mut all = database.prepare(all).unwrap();
    let all = all.query_map([], |row| row.get(0)).unwrap();
    all.map(Result::unwrap).collect()
}

pub(super) fn opened(folder: &Path, own: DeviceId, key: DeviceKey, world: Elsewhere) -> Gateway {
    Gateway::open_with(folder, own, key, "atlas", world).unwrap()
}

pub struct Laptop {
    pub id: DeviceId,
}

impl Laptop {
    pub fn joins(gateway: &Gateway) -> Self {
        let id = joins(gateway, 9, "laptop", DeviceKind::App);
        Self { id }
    }
}

pub(super) fn joins(gateway: &Gateway, at: u64, name: &str, kind: DeviceKind) -> DeviceId {
    let id = DeviceId::made_at(at);
    let device = Introduction {
        id,
        key: DeviceKey::generate().public(),
        name: name.into(),
        kind,
    };
    gateway.set(Adds::Device { device }).unwrap();
    id
}

pub(super) fn hello(
    info: WorkerInfo,
    threads: impl Into<BTreeMap<ThreadId, (ProjectId, Summary)>>,
) -> Report {
    let threads = threads.into().into_iter();
    Report::Hello {
        info,
        threads: threads
            .map(|(id, (project, its))| (id, (project.into(), its)))
            .collect(),
        projects: BTreeMap::new(),
        profiles: Default::default(),
        there: BTreeMap::new(),
        parts: 0,
    }
}

#[cfg(test)]
pub(super) fn code() -> Code {
    "K7Q4M2".parse().unwrap()
}

#[cfg(test)]
pub(super) fn half_paired(
    gateway: &Gateway,
    device: &Introduction,
    machine: Option<&str>,
) -> Result<FinishPairing, GatewayError> {
    let (joining, message) = Joining::start(&code());
    let asked = StartPairing {
        message,
        own_code: false,
    };
    let started = at_once(members::start_pairing(gateway.clone(), asked))?;
    let seen = gateway.certificate().fingerprint();
    let (_, confirmation) = joining.prove(&started.message, seen, device)?;
    Ok(FinishPairing {
        pairing: started.pairing,
        introduction: device.clone(),
        confirmation,
        machine: machine.map(str::to_owned),
    })
}

#[cfg(test)]
pub(super) fn pairs(gateway: &Gateway, device: &Introduction) -> Result<(), GatewayError> {
    let asked = half_paired(gateway, device, None)?;
    at_once(finish_pairing(gateway.clone(), asked)).map(drop)
}

pub struct Worker {
    pub id: DeviceId,
    pub link: u64,
    pub orders: mpsc::Receiver<GatewayEnvelope>,
}

impl Worker {
    pub fn joins(gateway: &Gateway, at: u64) -> Self {
        let id = joins(gateway, at, &format!("gpu-{at}"), DeviceKind::Computer);
        let (link, orders) = gateway.link(id);
        Self { id, link, orders }
    }

    #[cfg(test)]
    pub(super) fn comes_back(&mut self, gateway: &Gateway) {
        self.comes_back_as(gateway, Links::OURS);
    }

    #[cfg(test)]
    pub(super) fn comes_back_as(&mut self, gateway: &Gateway, as_one_that: Links) {
        (self.link, self.orders) = gateway.links_as(self.id, as_one_that);
    }

    #[cfg(test)]
    pub(super) fn is_in(&self, gateway: &Gateway, group: &str) {
        let (of, group) = (Grouped::Device(self.id), Some(group.to_owned()));
        gateway.set(Change::Group { of, group }).unwrap();
    }

    pub(super) fn reports(&self, gateway: &Gateway, report: Report) {
        gateway.report(self.id, self.link, vec![report]).unwrap();
    }

    #[track_caller]
    pub fn is_asked(
        &mut self,
        asks: impl Fn(&GatewayRequest) -> bool,
    ) -> impl Future<Output = u64> {
        meh_testing::soon(async move {
            loop {
                let order = self.orders.recv().await.unwrap();
                if asks(&order.what) {
                    return order.id;
                }
            }
        })
    }

    #[track_caller]
    #[cfg(test)]
    pub(super) fn next_order(&mut self) -> impl Future<Output = GatewayEnvelope> {
        meh_testing::soon(async { self.orders.recv().await.unwrap() })
    }

    #[cfg(test)]
    pub(super) fn wasnt_asked(&mut self, asks: impl Fn(&GatewayRequest) -> bool) -> bool {
        let mut orders = std::iter::from_fn(|| self.orders.try_recv().ok());
        orders.all(|order| !asks(&order.what))
    }

    pub fn answers(&self, gateway: &Gateway, order: u64, its: &(impl Serialize + ?Sized)) {
        let result = Ok(serde_json::to_value(its).unwrap());
        self.reports(gateway, Report::Answer { order, result });
    }

    pub fn refuses(&self, gateway: &Gateway, order: u64, why: RpcError) {
        let result = Err(why);
        self.reports(gateway, Report::Answer { order, result });
    }
}

#[cfg(test)]
pub(super) async fn on_the_internet<F, Answers>(answers: F) -> Internet
where
    F: Fn(String, Request) -> Answers + Clone + Send + Sync + 'static,
    Answers: Future<Output = Response> + Send,
{
    let router = Router::new().fallback(async move |request: Request| {
        let host = request.uri().host().map(str::to_owned);
        let named = request.headers().get("host");
        let named = named.map(|it| it.to_str().unwrap().to_owned());
        let to = host.or(named).unwrap() + request.uri().path();
        answers(to, request).await
    });
    internet_of(router).await
}

#[cfg(test)]
pub(super) async fn internet_of(router: Router) -> Internet {
    let at = Internet::serves_over_tls(router).await;
    Internet::pretend(at, internet().tls_danger_accept_invalid_certs(true))
}

pub(super) fn at_once<T>(asked: impl Future<Output = T>) -> T {
    let mut asked = pin!(asked);
    let mut nothing_wakes = Context::from_waker(Waker::noop());
    match asked.as_mut().poll(&mut nothing_wakes) {
        Poll::Ready(answer) => answer,
        Poll::Pending => panic!("it's one save, so it never waits"),
    }
}

#[cfg(test)]
pub(super) fn connector() -> ConnectorId {
    static ONE: LazyLock<ConnectorId> = LazyLock::new(|| ConnectorId::made_at(1));
    *ONE
}

#[cfg(test)]
pub(super) fn allow(database: &Connection) {
    database.execute_batch("DROP TRIGGER refuse").unwrap();
}

#[cfg(test)]
pub(super) fn allow_writes(database: &Connection) {
    let undoing = "SELECT group_concat('DROP TRIGGER ' || name || ';', ' ') FROM sqlite_schema
                   WHERE type = 'trigger' AND name LIKE 'refuse_%'";
    let undoing: String = database.query_row(undoing, [], |row| row.get(0)).unwrap();
    let undoing = undoing + "DROP TABLE writes_left";
    database.execute_batch(&undoing).unwrap();
}

#[cfg(test)]
pub(super) fn project(id: ProjectId, name: &str) -> Adds {
    let name = name.to_owned();
    Adds::Project { id, name }
}

#[cfg(test)]
pub(super) fn with_a_thread(bench: &Bench) -> (DeviceId, u64, ThreadId) {
    let gateway = &bench.gateway;
    let Worker { id, link, .. } = Worker::joins(gateway, 2);
    let thread = ThreadId::made_at(1);
    let summary = summary(ProfileId::made_at(1));
    let its = [(thread, (ProjectId::made_at(1), summary))];
    let has_a_thread = hello(WorkerInfo::default(), its);
    gateway.report(id, link, vec![has_a_thread]).unwrap();
    (id, link, thread)
}

pub(super) fn summary(profile: ProfileId) -> Summary {
    meh_testing::thread_summary("Fix it", profile, 0)
}

pub fn expect_transfer(gateway: &Gateway, app: DeviceId, from: DeviceId) -> meh_link::api::Hidden {
    gateway.core().access.expect(app, from)
}

pub fn expects_ticket(gateway: &Gateway, ticket: &meh_link::api::Hidden) -> bool {
    gateway.core().access.expects(ticket)
}

pub fn is_moving(gateway: &Gateway) -> bool {
    !matches!(
        gateway.core().access.moving(),
        super::shared::access::Moving::No
    )
}

pub fn is_waiting_for_start(gateway: &Gateway) -> bool {
    gateway.core().waits_for_start.is_some()
}

pub fn stops_answering(gateway: &Gateway) -> tokio::sync::watch::Receiver<bool> {
    gateway.0.stops_answering.subscribe()
}

pub async fn hold_work(gateway: &Gateway) -> tokio::sync::oneshot::Sender<()> {
    tokio::spawn(gateway.clone().works());
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    let started_tx = std::sync::Arc::new(std::sync::Mutex::new(Some(started_tx)));
    let release_rx = std::sync::Arc::new(tokio::sync::Mutex::new(Some(release_rx)));
    let key = meh_link::api::background_jobs::JobKey::new(
        meh_link::api::background_jobs::JobKind::SignIns,
        "held",
    );
    let job = Job {
        key: key.clone(),
        every: Every::ONLY_WHEN_ASKED,
        last_ms: None,
        limit: std::time::Duration::from_secs(60),
        is_shown: false,
    };
    gateway.with(|core| {
        core.view().work(|work| {
            work.want(job, move |_gateway, _which| {
                let started_tx = started_tx.clone();
                let release_rx = release_rx.clone();
                async move {
                    if let Some(tx) = started_tx.lock().unwrap().take() {
                        let _ = tx.send(());
                    }
                    if let Some(rx) = release_rx.lock().await.take() {
                        let _ = rx.await;
                    }
                    Ok(Next::Never)
                }
            });
            work.at(&key, crate::now_ms(), crate::now_ms());
        });
    });
    started_rx.await.unwrap();
    release_tx
}
