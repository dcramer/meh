use crate::{
    gateway_client::GatewayClient,
    local_device::LocalDevice,
    runner::{CallContext, HostCall as _},
    simulation::FakeAgentRuntime,
    store::Store,
    tools::Tools,
    worker::{NewThread, Worker as ThreadWorker},
};
use meh_daemon_common::home::Home;
use meh_gateway::test_harness::PermissionOffice as Office;
use meh_link::{
    api::{GatewayRequest, Report, ThreadRequest, WorkerRequest, permissions::PermissionState},
    rpc::RpcError,
};
use meh_proto::{
    content::Block,
    event::{EventKind, ModelChoice, NotePermission, PermissionEnd},
    id::{PermissionId, ProfileId},
    thread::Needs,
};
use meh_testing::soon;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::{
    sync::Notify,
    task::{JoinHandle, JoinSet},
};

const NEW_NAME: &str = "atlas";
const OUTCOME: &str = "called atlas now";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LinkBreaks {
    Never,
    BeforeTheYes,
    BeforeTheAgentIsAnswered,
    BeforeTheReceipt,
}

pub struct Both {
    pub office: Office,
    pub runtime: FakeAgentRuntime,
    pub device: LocalDevice,
    pub breaks_now: Arc<Notify>,
    _running: JoinSet<()>,
    _folder: meh_testing::TestDir,
}

impl Both {
    pub async fn new() -> Self {
        let office = Office::that_works();
        let folder = meh_testing::TestDir::new();
        let repo = folder.repository("repo");
        let runtime = FakeAgentRuntime::led();
        let agents = Arc::new(runtime.clone());
        let store = Store::open(&folder.join("threads.db")).unwrap();
        let worker = ThreadWorker::start(store, agents.clone(), agents.clone()).unwrap();
        let (home, user) = (Home(folder.join("home")), folder.join("user"));
        std::fs::create_dir_all(&user).unwrap();
        let device =
            LocalDevice::new(office.worker.id, home, user, worker, agents.clone(), agents).unwrap();
        device.set_gateway_client(GatewayClient::Local(office.gateway.clone()));
        let thread = NewThread {
            sandbox: None,
            id: office.thread,
            title: Some("Name it".into()),
            target: office.project.into(),
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            repo,
            is_chat: false,
            opens: None,
            root: folder.join("trees"),
            from: "HEAD".into(),
            parent: None,
            sender: None,
            artifact: None,
            message: None,
            content: vec![Block::text("Call it atlas")],
            device: None,
            setup: Default::default(),
            notes: Default::default(),
            not_fetched: None,
            automation: None,
        };
        device.worker().create(thread).await.unwrap();
        let mut running = JoinSet::new();
        running.spawn(device.clone().follow_permission_outcomes());
        Self {
            office,
            runtime,
            device,
            breaks_now: Arc::default(),
            _running: running,
            _folder: folder,
        }
    }

    pub async fn links(&self, breaks: LinkBreaks) -> JoinHandle<()> {
        let (gateway, id) = (self.office.gateway.clone(), self.office.worker.id);
        let (link, mut orders) = gateway.link(id);
        let (session, mut reports) = self.device.open(None).await;
        let breaks_now = self.breaks_now.clone();
        tokio::spawn(async move {
            let (mut receipt, mut its_ask) = (None, None);
            loop {
                tokio::select! {
                    () = breaks_now.notified() => break,
                    order = orders.recv() => {
                        let Some(order) = order else { break };
                        let is_answer = matches!(&order.what, GatewayRequest::Answered(its)
                            if Some(its.ask) == its_ask);
                        if is_answer && breaks == LinkBreaks::BeforeTheAgentIsAnswered {
                            break;
                        }
                        if is_outcome(&order.what) {
                            receipt = Some(order.id);
                        }
                        session.handle_request(order).await;
                    }
                    report = reports.recv() => {
                        let Some(report) = report else { break };
                        if let Report::Ask { ask, what: WorkerRequest::Permission(_) } = &report {
                            its_ask = Some(*ask);
                        }
                        let is_receipt = matches!(&report, Report::Answer { order, .. }
                            if Some(*order) == receipt);
                        if is_receipt && breaks == LinkBreaks::BeforeTheReceipt {
                            break;
                        }
                        gateway.report(id, link, vec![report]).unwrap();
                    }
                }
            }
            gateway.unlink(id, link);
        })
    }

    fn asks(&self) -> JoinHandle<std::result::Result<String, RpcError>> {
        let (device, thread) = (self.device.clone(), self.office.thread);
        tokio::spawn(async move {
            let with = json!({"device": "gpu-2", "name": NEW_NAME});
            let asked = device.ask_permission(thread, "call-1", "rename_device".into(), with);
            asked.await
        })
    }

    async fn asked(&self) -> PermissionId {
        let is_asked = || {
            self.office
                .gateway
                .index()
                .permissions
                .keys()
                .next()
                .copied()
        };
        meh_testing::until(async || is_asked(), Option::is_some)
            .await
            .unwrap()
    }

    fn times_told(&self) -> usize {
        let told = self.runtime.delivered_to(self.office.thread);
        told.iter().filter(|text| text.contains(OUTCOME)).count()
    }

    fn notes(&self) -> Vec<Option<PermissionEnd>> {
        let log = self.device.worker().after(self.office.thread, 0, 1000);
        let kinds = log.unwrap().into_iter().map(|event| event.kind);
        let notes = kinds.filter_map(|kind| match kind {
            EventKind::Note {
                permission: Some(NotePermission { end, .. }),
                ..
            } => Some(end),
            _ => None,
        });
        notes.collect()
    }
}

fn is_outcome(what: &GatewayRequest) -> bool {
    matches!(what, GatewayRequest::Thread(its) if matches!(its.command, ThreadRequest::PermissionOver(_) | ThreadRequest::EventHappened(_) | ThreadRequest::EventsArrived(_)))
}

#[tokio::test]
async fn a_yes_reaches_the_agent_once_however_the_link_breaks() {
    for breaks in [
        LinkBreaks::Never,
        LinkBreaks::BeforeTheYes,
        LinkBreaks::BeforeTheAgentIsAnswered,
        LinkBreaks::BeforeTheReceipt,
    ] {
        let both = Both::new().await;
        let office = &both.office;
        let thread = office.thread;
        let mut link = both.links(breaks).await;
        let asking = both.asks();
        let permission = both.asked().await;
        if breaks == LinkBreaks::BeforeTheAgentIsAnswered {
            soon(link).await.unwrap();
            office.says_yes(permission);
            office.until(permission, PermissionState::Done).await;
            link = both.links(LinkBreaks::Never).await;
            let said = soon(asking).await.unwrap().unwrap();
            assert!(said.contains("is over already"), "{said}");
            both.runtime.finish(thread, "Name it");
        } else {
            let said = soon(asking).await.unwrap().unwrap();
            assert!(said.contains("They've been asked"), "{said}");
            both.runtime.finish(thread, "Name it");
            let needs = async || office.listed().status.needs;
            meh_testing::until(needs, |needs| *needs == Some(Needs::Answer)).await;
            assert_eq!(both.times_told(), 0);
            if breaks == LinkBreaks::BeforeTheYes {
                both.breaks_now.notify_one();
                soon(link).await.unwrap();
                office.says_yes(permission);
                office.until(permission, PermissionState::Done).await;
                assert_eq!(both.times_told(), 0, "its device is away");
                link = both.links(LinkBreaks::Never).await;
            } else {
                office.says_yes(permission);
            }
            if breaks == LinkBreaks::BeforeTheReceipt {
                soon(link).await.unwrap();
                assert!(office.shown(permission).is_some(), "it doesn't know");
                link = both.links(LinkBreaks::Never).await;
            }
        }
        office.until(permission, None).await;
        meh_testing::until(async || both.times_told(), |told| *told > 0).await;
        meh_testing::comes_to_rest().await;
        assert_eq!(both.times_told(), 1, "{breaks:?}");
        let was_open = breaks != LinkBreaks::BeforeTheAgentIsAnswered;
        let expected = [None, Some(PermissionEnd::Done)];
        let expected = &expected[usize::from(!was_open)..];
        assert_eq!(both.notes(), expected, "{breaks:?}");
        assert_eq!(office.name(), NEW_NAME);
        assert_eq!(office.listed().status.needs, None);
        assert!(!link.is_finished());
        link.abort();
    }
}

#[tokio::test]
async fn the_tools_for_settings_ask_once_for_each_call() {
    let both = Both::new().await;
    let _link = both.links(LinkBreaks::Never).await;
    let (tools, thread) = (Tools::new(), both.office.thread);
    tools.connect(both.device.clone());
    let calls = async |call: Option<&str>, replayed: bool, name: &str, arguments: Value| {
        let context = CallContext {
            call_id: call.map(str::to_owned),
            run_id: None,
            after_seq: 0,
            replayed,
        };
        let answer = soon(tools.call(thread, context, name.to_owned(), arguments)).await;
        let text = answer["content"][0]["text"].as_str().unwrap().to_owned();
        (answer["isError"] == true, text)
    };
    let about = json!({"about": "extensions"});
    let (failed, read) = calls(None, false, "settings_read", about).await;
    assert!(!failed && read.contains("extension_install"), "{read}");
    let (failed, all) = calls(None, false, "settings_read", json!({"about": "keys"})).await;
    assert!(!failed && all.contains("extension_install"), "{all}");
    let rename = json!({
        "change": "rename_device", "with": {"device": "gpu-2", "name": NEW_NAME},
    });
    let first = calls(Some("call-1"), false, "settings_change", rename.clone()).await;
    assert!(
        !first.0 && first.1.contains("They've been asked"),
        "{first:?}"
    );
    let again = calls(Some("call-1"), true, "settings_change", rename.clone()).await;
    assert_eq!(again, first);
    let (failed, why) = calls(None, true, "settings_change", rename.clone()).await;
    assert!(failed && why.contains("may have happened"), "{why}");
    assert_eq!(both.office.gateway.index().permissions.len(), 1);
    let (failed, _) = calls(None, false, "settings_change", rename).await;
    assert!(!failed, "an agent without call IDs can ask too");

    let (failed, words_read) = calls(None, false, "settings_read", json!({"about": "words"})).await;
    assert!(!failed && words_read.contains("words_set"), "{words_read}");
    let words_change = json!({
        "change": "words_set",
        "with": {"add": [{"word": "Cramer", "heard_as": ["Kramer"]}]},
    });
    let (failed, said) = calls(Some("call-words"), false, "settings_change", words_change).await;
    assert!(!failed && said.contains("added 1 word"), "{said}");
    assert_eq!(both.office.gateway.index().permissions.len(), 1);
    assert!(
        both.office
            .gateway
            .index()
            .state
            .words
            .contains_key("Cramer")
    );
}
