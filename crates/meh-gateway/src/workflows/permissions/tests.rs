#[cfg(test)]
mod carrying_out;
#[cfg(test)]
mod connector_add;
#[cfg(test)]
mod delivering;
#[cfg(test)]
mod extension_install;
#[cfg(test)]
mod settings_in_spaces;
#[cfg(test)]
mod skills_add;
#[cfg(test)]
mod skills_finder;
#[cfg(test)]
mod skills_of_connectors;
#[cfg(test)]
mod state_machine;
#[cfg(test)]
mod words_set;

use super::{approve_permission, changes::Change, get_permission};
#[cfg(test)]
use super::{changes::CHANGES, decline_permission};
use crate::{
    Gateway, Result, Step, View,
    shared::{
        access::Caller,
        permissions::{
            AnyAction, Approval, AskedBy, GuardedAction, Leads, Look, Moot, Outcome, Prompt,
        },
    },
    test_harness::{Bench, Worker, at_once, hello, joins, summary},
};
#[cfg(test)]
use crate::{
    Keep, While,
    shared::permissions::by_call,
    workflows::for_agents::{AgentGateway, answers},
};
#[cfg(test)]
use meh_link::{
    api::{
        GatewayRequest, Report, ThreadRequest, gateway_rpc,
        notifications::Happened,
        permissions::{DeclinePermission, OutcomeReceipt, PermissionAnswer},
        thread_rpc, worker_rpc,
    },
    shared::State,
};
use meh_link::{
    api::{
        Listed, Scope, WorkerInfo,
        permissions::{
            ApprovePermission, ChangedPermission, FORMAT, GetPermission, PermissionQuestion,
            PermissionRequest, PermissionState, Question,
        },
    },
    pairing::DeviceKind,
    rpc::RpcError,
    shared::{Connector, McpServer, ProjectScope},
};
#[cfg(test)]
use meh_proto::event::PermissionEnd;
use meh_proto::{
    id::{ConnectorId, DeviceId, PermissionId, ProfileId, ProjectId, ThreadId},
    thread::Summary,
};
use meh_testing::soon;
use serde::{Deserialize, Serialize};
#[cfg(test)]
use serde_json::Value;
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::atomic::{AtomicUsize, Ordering},
};
use tokio::sync::Semaphore;

const TOO_LATE: &str = "that device was removed";
const BROKEN: &str = "the disk is full";
const WITHOUT_TOOLS: &str = "Without tools";

static MAY_PREPARE: Semaphore = Semaphore::const_new(0);
static PREPARED: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct RenameDevice {
    device: DeviceId,
    name: String,
    #[serde(default)]
    is_loud: bool,
}

impl RenameDevice {
    fn renews_agent(&self) -> bool {
        self.name != WITHOUT_TOOLS
    }
}

impl GuardedAction for RenameDevice {
    const NAME: &'static str = "rename_device";
    const SCOPES: &'static [Scope] = &[Scope::Admin];
    type Prepared = ();

    fn subject(&self) -> String {
        self.device.to_string()
    }

    fn prompt(&self, view: &View) -> Result<std::result::Result<Prompt, Moot>> {
        let Some(device) = view.index().state.devices.get(&self.device) else {
            return Ok(Err(Moot::Gone(TOO_LATE.to_owned())));
        };
        if device.name == self.name {
            return Ok(Err(Moot::Done(Outcome {
                says: format!("it's called {} already", self.name),
                renews_agent: self.renews_agent(),
                awaits: None,
            })));
        }
        Ok(Ok(Prompt {
            title: format!("Rename {} to {}", device.name, self.name),
            doing: format!("Renaming {} to {}", device.name, self.name),
            done: format!("You renamed {} to {}", device.name, self.name),
            declined: format!("You didn't rename {}", device.name),
            question: Question {
                title: format!("Rename {}?", device.name),
                button: "Rename".to_owned(),
                ..Question::default()
            },
            basis: json!(device.tags).to_string(),
            ..Prompt::default()
        }))
    }

    async fn prepare(_: &Look, approval: &Approval<Self>) -> Result<()> {
        PREPARED.fetch_add(1, Ordering::SeqCst);
        match &*approval.action().name {
            "slow" => MAY_PREPARE.acquire().await.unwrap().forget(),
            "fragile" => {
                MAY_PREPARE.acquire().await.unwrap().forget();
                return Err(RpcError::from(BROKEN).into());
            }
            "broken" => return Err(RpcError::from(BROKEN).into()),
            _ => {}
        }
        Ok(())
    }

    fn apply(step: &mut Step, approval: Approval<Self>, (): ()) -> Result<Outcome> {
        let renews_agent = approval.action().renews_agent();
        let Self { device, name, .. } = approval.into_action();
        let says = format!("it's called {name} now");
        step.edit(|state| {
            state.devices.get_mut(&device).unwrap().name = name;
            Ok(())
        })?;
        Ok(Outcome {
            says,
            renews_agent,
            awaits: None,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Named {
    device: String,
    name: String,
}

pub fn changes() -> Vec<Change> {
    let finds = |look: Look, _: AskedBy, with: Named| async move {
        let device = look.settings(|state| {
            let mut all = state.devices.iter();
            let its = all.find(|(_, its)| its.name == with.device);
            its.map(|(id, _)| *id)
        });
        let device = device.ok_or_else(|| RpcError::from("no device has that name"))?;
        let name = with.name;
        if name == "?" {
            return Ok(Leads::Answers("Say which name.".to_owned()));
        }
        let is_loud = false;
        let action = RenameDevice {
            device,
            name,
            is_loud,
        };
        Ok(Leads::Asks(AnyAction::new(&action)))
    };
    let renames = Change::new::<RenameDevice, _, _>(
        ("rename_device", "Renames a device"),
        &[("device", "What it's called"), ("name", "The new name")],
        finds,
    );
    vec![renames]
}

pub struct Office {
    bench: Bench,
    pub gateway: Gateway,
    pub worker: Worker,
    laptop: DeviceId,
    #[cfg(test)]
    phone: DeviceId,
    pub project: ProjectId,
    pub thread: ThreadId,
}

fn its() -> Summary {
    summary(ProfileId::made_at(1))
}

impl Office {
    fn new() -> Self {
        Self::with_bench(Bench::new())
    }

    fn with_bench(bench: Bench) -> Self {
        let gateway = bench.gateway.clone();
        let office = Self {
            worker: Worker::joins(&gateway, 2),
            laptop: joins(&gateway, 9, "laptop", DeviceKind::App),
            #[cfg(test)]
            phone: joins(&gateway, 8, "phone", DeviceKind::Phone),
            project: ProjectId::made_at(1),
            thread: ThreadId::made_at(1),
            gateway,
            bench,
        };
        office.says_hello(&[(office.thread, its())]);
        office
    }

    pub fn that_works() -> Self {
        let office = Self::new();
        office.works();
        office
    }

    fn works(&self) {
        tokio::spawn(self.gateway.clone().works());
    }

    fn says_hello(&self, threads: &[(ThreadId, Summary)]) {
        let mut info = WorkerInfo {
            online: true,
            ..WorkerInfo::default()
        };
        info.threads.sets_parents = true;
        let threads = threads.iter().cloned();
        let threads = threads.map(|(id, its)| (id, (self.project, its)));
        let threads: BTreeMap<_, _> = threads.collect();
        self.worker.reports(&self.gateway, hello(info, threads));
    }

    #[cfg(test)]
    fn is_off(&self) {
        self.gateway.unlink(self.worker.id, self.worker.link);
    }

    #[cfg(test)]
    fn comes_back(&mut self) {
        self.worker.comes_back(&self.gateway);
        self.says_hello(&[(self.thread, its())]);
    }

    #[cfg(test)]
    fn restarts(&mut self) {
        self.gateway = self.bench.opened_again();
        self.comes_back();
    }

    #[cfg(test)]
    fn lists(&self, thread: ThreadId, summary: Summary) {
        let report = Report::Thread {
            thread,
            target: self.project.into(),
            summary: Box::new(summary),
        };
        self.worker.reports(&self.gateway, report);
    }

    #[cfg(test)]
    async fn asks_with(
        &self,
        thread: ThreadId,
        call: &str,
        with: Value,
    ) -> std::result::Result<PermissionAnswer, String> {
        self.asks_for("rename_device", thread, call, with).await
    }

    #[cfg(test)]
    async fn asks_for(
        &self,
        change: &str,
        thread: ThreadId,
        call: &str,
        with: Value,
    ) -> std::result::Result<PermissionAnswer, String> {
        let agent = AgentGateway::new(self.gateway.clone(), self.worker.id);
        let asked = worker_rpc::Permission {
            thread,
            call: call.to_owned(),
            change: change.to_owned(),
            with,
        };
        let answer = soon(answers(&agent, asked.into())).await;
        let answer = answer.map_err(|why| why.to_string())?;
        Ok(serde_json::from_value(answer).unwrap())
    }

    #[cfg(test)]
    async fn asks(&self, call: &str, name: &str) -> std::result::Result<PermissionAnswer, String> {
        let with = json!({"device": "gpu-2", "name": name});
        self.asks_with(self.thread, call, with).await
    }

    #[cfg(test)]
    fn changes_row(&self, id: PermissionId, change: impl FnOnce(&mut Value)) {
        let id = id.to_string();
        let saved = self.gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                let its = "SELECT request FROM permissions WHERE id = ?1";
                let row = step
                    .tx()
                    .query_row(its, [&id], |row| row.get::<_, String>(0));
                let mut row: Value = serde_json::from_str(&row.unwrap()).unwrap();
                change(&mut row);
                let its = "UPDATE permissions SET request = ?2 WHERE id = ?1";
                let changed = step.tx().execute(its, [&id, &row.to_string()]);
                assert_eq!(changed.unwrap(), 1);
                Ok(())
            })
        });
        saved.unwrap();
    }

    #[cfg(test)]
    async fn asked(&self, call: &str, name: &str) -> PermissionId {
        self.asks(call, name).await.unwrap().permission.unwrap()
    }

    fn who(&self, device: DeviceId) -> Caller {
        let kind = self.gateway.index().state.devices[&device].kind;
        let scopes: &[Scope] = match kind {
            DeviceKind::App => &[Scope::Read, Scope::Operate, Scope::Manage, Scope::Admin],
            _ => &[Scope::Read, Scope::Operate, Scope::Manage],
        };
        self.gateway.lets_in(device, scopes).unwrap()
    }

    fn question(&self, permission: PermissionId) -> Result<PermissionQuestion> {
        let asked = GetPermission { permission };
        at_once(get_permission(
            self.gateway.clone(),
            self.who(self.laptop),
            asked,
        ))
    }

    fn yes_to(
        &self,
        permission: PermissionId,
        looked: &PermissionQuestion,
    ) -> Result<Option<ChangedPermission>> {
        self.yes_by(self.laptop, permission, &looked.hash, FORMAT)
    }

    fn yes_by(
        &self,
        device: DeviceId,
        permission: PermissionId,
        hash: &str,
        format: u32,
    ) -> Result<Option<ChangedPermission>> {
        let asked = ApprovePermission {
            permission,
            hash: hash.to_owned(),
            format,
            leaves_out: BTreeSet::new(),
            automation: None,
        };
        let who = self.who(device);
        let answer = at_once(approve_permission(self.gateway.clone(), who, asked))?;
        Ok(answer.changed)
    }

    pub fn has_connector(&self, name: &str, port: u16) {
        let connector = Connector {
            name: name.to_owned(),
            server: McpServer::Http {
                url: format!("http://0.0.0.0:{port}/mcp"),
                secrets: BTreeMap::new(),
                sign_in: false,
            },
            used_in: ProjectScope::default(),
        };
        let id = ConnectorId::made_at(1);
        let added = self.bench.edits(|state| {
            state.projects.entry(self.project).or_default();
            state.connectors.insert(id, connector);
        });
        added.unwrap();
    }

    pub fn polls_events(&self) {
        crate::workflows::events::poll_now(&self.gateway);
    }

    pub fn has_undelivered_events(&self) -> bool {
        self.gateway.with(|core| {
            let view = core.view();
            let mut all = crate::components::events::of(&view).listeners.values();
            all.any(|its| !its.outcome.is_empty())
        })
    }

    pub fn says_yes(&self, permission: PermissionId) {
        let looked = self.question(permission).unwrap();
        assert_eq!(self.yes_to(permission, &looked).unwrap(), None);
    }

    #[cfg(test)]
    fn says_no(&self, permission: PermissionId) -> Result<()> {
        let asked = DeclinePermission { permission };
        let who = self.who(self.phone);
        at_once(decline_permission(self.gateway.clone(), who, asked))
    }

    pub fn shown(&self, permission: PermissionId) -> Option<PermissionRequest> {
        self.gateway.index().permissions.get(&permission).cloned()
    }

    fn state(&self, permission: PermissionId) -> Option<PermissionState> {
        self.shown(permission).map(|its| its.state)
    }

    pub async fn until(&self, permission: PermissionId, state: impl Into<Option<PermissionState>>) {
        let state = state.into();
        let (_, mut news) = self.gateway.news();
        soon(async {
            while self.state(permission) != state {
                news.recv().await.unwrap();
            }
        })
        .await;
    }

    pub fn name(&self) -> String {
        self.gateway.index().state.devices[&self.worker.id]
            .name
            .clone()
    }

    #[cfg(test)]
    fn edits(&self, change: impl FnOnce(&mut State)) {
        let saved = self.gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                step.edit(|state| {
                    change(state);
                    Ok(())
                })
            })
        });
        saved.unwrap();
    }

    #[cfg(test)]
    fn gives_git_a_sign_in(&self) {
        let folder = self.gateway.folder();
        let (config, log) = (folder.join("gitconfig"), folder.join("helper.log"));
        let helper = format!(
            "helper = \"!f() {{ echo used >> '{}'; echo username=dana; echo password=1; }}; f\"",
            log.display()
        );
        std::fs::write(&config, format!("[credential]\n{helper}\n")).unwrap();
        let helper = meh_daemon_common::git_credentials::CredentialHelper::with_config(
            &config,
            std::time::Duration::from_secs(10),
        );
        self.gateway
            .with(|core| core.view().github().use_credential_helper(helper));
    }

    #[cfg(test)]
    fn renames(&self, name: &str) {
        let id = self.worker.id;
        self.edits(|state| state.devices.get_mut(&id).unwrap().name = name.to_owned());
    }

    #[cfg(test)]
    fn tags(&self, tag: &str) {
        let id = self.worker.id;
        self.edits(|state| {
            let tags = &mut state.devices.get_mut(&id).unwrap().tags;
            tags.insert(tag.to_owned());
        });
    }

    pub fn listed(&self) -> Listed {
        self.gateway.index().threads[&self.thread].clone()
    }

    #[cfg(test)]
    fn bell(&self) -> Option<String> {
        let index = self.gateway.index();
        let row = index.notifications.unread.get(&self.thread)?;
        match &row.what {
            Happened::NeedsYou { text, .. } => Some(text.clone()),
            _ => None,
        }
    }
}
