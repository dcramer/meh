use super::*;
use meh_link::api::{
    GatewayRequest, Report, gateway_rpc::GatewayEnvelope, worker_commands::WorkerCommand,
};
use tokio::sync::oneshot;

const TASK: &str = "Train it";
const TOLD: &str = "Use the small model";

#[derive(Clone, Copy, Debug)]
pub enum Restarts {
    Device,
    Gateway,
    Sender,
}

pub struct Office {
    pub remote: Remote,
    pub own: LocalDevice,
    own_link: JoinHandle<()>,
    pub parent: ThreadId,
    its_link: JoinHandle<()>,
}

fn is_about_a_thread(order: &GatewayEnvelope) -> bool {
    matches!(
        order.what,
        GatewayRequest::Thread(_) | GatewayRequest::Start(_)
    )
}

fn creates_an_artifact(order: &GatewayEnvelope) -> bool {
    matches!(
        &order.what,
        GatewayRequest::Worker(its) if matches!(its.command, WorkerCommand::CreateArtifact(_))
    )
}

async fn stays_linked(
    gateway: Gateway,
    local_device: LocalDevice,
    worker: DeviceId,
    loses_answers: bool,
    is_back: oneshot::Sender<()>,
) {
    let mut is_back = Some(is_back);
    let (link, mut orders) = gateway.link(worker);
    let (session, mut reports) = local_device.open(None).await;
    let mut lost = vec![];
    loop {
        tokio::select! {
            Some(order) = orders.recv() => {
                if loses_answers && (is_about_a_thread(&order) || creates_an_artifact(&order)) {
                    lost.push(order.id);
                }
                session.handle_request(order).await;
            }
            Some(report) = reports.recv() => {
                let is_lost = matches!(&report, Report::Answer { order, .. } if lost.contains(order));
                let is_hello = matches!(&report, Report::Hello { .. });
                if !is_lost {
                    gateway.report(worker, link, vec![report]).unwrap();
                }
                if let Some(is_back) = is_back.take_if(|_| is_hello) {
                    let _ = is_back.send(());
                }
            }
            else => return,
        }
    }
}

async fn ends(link: &mut JoinHandle<()>) {
    link.abort();
    meh_testing::until(async || link.is_finished(), |is_over| *is_over).await;
}

impl Office {
    pub async fn new() -> Self {
        let remote = remote().await;
        let _ = remote.ready().await;
        let gateway = remote.net.gateway.clone();
        let own = remote.net.local_device(gateway.id(), "own");
        let own_link = tokio::spawn(link::stay_here(link::Here::joins(
            gateway.clone(),
            own.clone(),
        )));
        let path = remote.net.dir.join("repo");
        remote.has_a_checkout(own.own(), &path).await;
        let start = StartThread {
            on: Where::Computer { id: own.own() },
            ..remote.new_thread("Parent")
        };
        let parent = remote.app.ask(start).await.unwrap().thread;
        settled(own.worker()).await;

        remote.link.abort();
        remote.is_offline().await;
        let nothing = tokio::spawn(async {});
        let mut office = Self {
            remote,
            own,
            own_link,
            parent,
            its_link: nothing,
        };
        office.links(gateway, true).await;
        office
    }

    pub async fn links(&mut self, gateway: Gateway, loses_answers: bool) {
        ends(&mut self.its_link).await;
        let (local_device, worker) = (self.remote.local_device.clone(), self.remote.worker);
        let (says_it, is_back) = oneshot::channel();
        let linked = stays_linked(gateway, local_device, worker, loses_answers, says_it);
        self.its_link = tokio::spawn(linked);
        soon(is_back).await.unwrap();
    }

    pub fn uses(&self, tool: &'static str, with: Value) -> JoinHandle<Result<String, String>> {
        let (own, parent) = (self.own.clone(), self.parent);
        tokio::spawn(async move { mehs(&own, parent, tool, with).await })
    }

    pub async fn restarts(&mut self, what: Restarts) -> LocalDevice {
        let there = self.remote.local_device.clone();
        let gateway = self.remote.net.gateway.clone();
        let (own, key) = (gateway.id(), gateway.key().clone());
        let gateway = match what {
            Restarts::Device => {
                ends(&mut self.its_link).await;
                there.worker().stop().await;
                return self.remote.comes_back();
            }
            Restarts::Sender => gateway,
            Restarts::Gateway => {
                ends(&mut self.its_link).await;
                let folder = self.remote.net.dir.join("atlas");
                Gateway::open_with(&folder, own, key, "atlas", nowhere()).unwrap()
            }
        };
        ends(&mut self.own_link).await;
        self.own_link = tokio::spawn(link::stay_here(link::Here::joins(
            gateway.clone(),
            self.own.clone(),
        )));
        self.links(gateway, false).await;
        there
    }
}

pub fn messages(local_device: &LocalDevice, thread: ThreadId) -> usize {
    let all = local_device
        .worker()
        .after(thread, 0, 1000)
        .unwrap_or_default();
    let is_message = |event: &&Event| matches!(event.kind, EventKind::UserMessage { .. });
    all.iter().filter(is_message).count()
}

pub async fn has_heard(local_device: &LocalDevice, thread: ThreadId, times: usize) {
    let heard = async || messages(local_device, thread);
    meh_testing::until(heard, |heard| *heard == times).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subthread_starts_once_whoever_restarts_before_its_answer() {
    for restarts in [Restarts::Device, Restarts::Gateway, Restarts::Sender] {
        let mut office = Office::new().await;
        let there = office.remote.local_device.clone();
        let starting = office.uses("thread_start", json!({"prompt": TASK, "on": "gpu-01"}));
        let all = async || {
            there
                .worker()
                .all()
                .unwrap()
                .into_keys()
                .collect::<Vec<_>>()
        };
        meh_testing::until(all, |all| all.len() == 1).await;
        let child = all().await[0];
        has_heard(&there, child, 1).await;
        assert!(!starting.is_finished(), "{restarts:?}");
        let there = office.restarts(restarts).await;
        let answer: serde_json::Value =
            serde_json::from_str(&soon(starting).await.unwrap().unwrap()).unwrap();
        assert_eq!(answer["auto_wake"], true, "{restarts:?}: {answer}");
        assert_eq!(there.worker().all().unwrap().len(), 1, "{restarts:?}");
        assert_eq!(messages(&there, child), 1, "{restarts:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agents_message_is_heard_once_whoever_restarts_before_its_answer() {
    for restarts in [Restarts::Device, Restarts::Gateway, Restarts::Sender] {
        let mut office = Office::new().await;
        let there = office.remote.local_device.clone();
        let gateway = office.remote.net.gateway.clone();
        office.links(gateway.clone(), false).await;
        let start = office.uses("thread_start", json!({"prompt": TASK, "on": "gpu-01"}));
        soon(start).await.unwrap().unwrap();
        let child = *there.worker().all().unwrap().keys().next().unwrap();
        office.links(gateway, true).await;

        let tell = json!({"thread": child, "message": TOLD});
        let sending = office.uses("thread_send", tell);
        has_heard(&there, child, 2).await;
        assert!(!sending.is_finished(), "{restarts:?}");
        let there = office.restarts(restarts).await;
        let answer: serde_json::Value =
            serde_json::from_str(&soon(sending).await.unwrap().unwrap()).unwrap();
        assert_eq!(answer["sent"], true, "{restarts:?}: {answer}");
        assert_eq!(messages(&there, child), 2, "{restarts:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_artifact_is_made_once_and_listed_if_the_gateway_stops_before_it_knows() {
    for restarts in [Restarts::Gateway, Restarts::Sender] {
        let mut office = Office::new().await;
        let there = office.remote.local_device.clone();
        let gateway = office.remote.net.gateway.clone();
        office.links(gateway.clone(), false).await;
        let start = office.remote.new_thread("Build a board");
        let thread = office.remote.app.ask(start).await.unwrap().thread;
        settled(there.worker()).await;
        office.links(gateway, true).await;

        let uses = |tool: &'static str, arguments: Value| {
            let there = there.clone();
            tokio::spawn(async move {
                let tools = Tools::new();
                tools.connect(there);
                let answer = mehd::runner::HostCall::ask_server(
                    &tools,
                    thread,
                    mehd::runner::CallContext::default(),
                    meh_link::servers::ARTIFACTS.to_owned(),
                    "tools/call".to_owned(),
                    json!({"name": tool, "arguments": arguments}),
                );
                let answer = answer.await.unwrap();
                assert_eq!(answer["isError"], false, "{answer}");
                let text = answer["content"][0]["text"].as_str().unwrap();
                serde_json::from_str::<Value>(text).unwrap()
            })
        };
        let on_disk = async || {
            let folder = there.home().thread_artifacts().join(thread.to_string());
            let made = std::fs::read_dir(folder).into_iter().flatten().flatten();
            let names = made.map(|its| its.file_name().into_string().unwrap());
            names.collect::<Vec<_>>()
        };
        let board = json!({"name": "Board", "html": "<h1>Board</h1>"});
        let creating = uses("artifact_create", board);
        meh_testing::until(on_disk, |all| all.len() == 1).await;
        assert!(!creating.is_finished(), "{restarts:?}");
        office.restarts(restarts).await;
        let made = soon(creating).await.unwrap();
        assert_eq!(on_disk().await, [made["id"].as_str().unwrap()]);
        let listed = soon(uses("artifact_list", json!({}))).await.unwrap();
        assert!(
            listed.to_string().contains(made["id"].as_str().unwrap()),
            "{restarts:?}: {listed}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replayed_tool_call_starts_and_sends_once_after_the_sender_restarts_before_saving() {
    let mut office = Office::new().await;
    let there = office.remote.local_device.clone();
    let gateway = office.remote.net.gateway.clone();
    let start_id = ThreadId::made_at(crate::place::now_ms()).to_string();
    let start_ctx = mehd::runner::CallContext {
        call_id: Some(start_id.clone()),
        ..Default::default()
    };
    let tools = Tools::new();
    tools.connect(office.own.clone());
    let first_start = tokio::spawn({
        let tools = tools.clone();
        let parent = office.parent;
        let ctx = start_ctx.clone();
        async move {
            mehd::runner::HostCall::call(
                &tools,
                parent,
                ctx,
                "thread_start".to_owned(),
                json!({"prompt": TASK, "on": "gpu-01"}),
            )
            .await
        }
    });
    let all = async || {
        there
            .worker()
            .all()
            .unwrap()
            .into_keys()
            .collect::<Vec<_>>()
    };
    meh_testing::until(all, |all| all.len() == 1).await;
    let child = all().await[0];
    has_heard(&there, child, 1).await;
    first_start.abort();
    assert_eq!(
        office
            .own
            .worker()
            .tool_call_answer(office.parent, &start_id)
            .unwrap(),
        None
    );

    office.links(gateway.clone(), false).await;
    let replay_start = mehd::runner::HostCall::call(
        &tools,
        office.parent,
        mehd::runner::CallContext {
            replayed: true,
            ..start_ctx
        },
        "thread_start".to_owned(),
        json!({"prompt": TASK, "on": "gpu-01"}),
    )
    .await;
    assert_eq!(replay_start["isError"], false, "{replay_start}");
    let replay_start_body: serde_json::Value = serde_json::from_str(
        replay_start["content"][0]["text"]
            .as_str()
            .unwrap_or_default(),
    )
    .unwrap();
    assert_eq!(replay_start_body["auto_wake"], true, "{replay_start}");
    assert_eq!(there.worker().all().unwrap().len(), 1);
    assert_eq!(messages(&there, child), 1);
    assert_eq!(
        office
            .own
            .worker()
            .tool_call_answer(office.parent, &start_id)
            .unwrap(),
        Some(replay_start)
    );

    office.links(gateway.clone(), true).await;
    let send_id = MessageId::made_at(crate::place::now_ms()).to_string();
    let send_ctx = mehd::runner::CallContext {
        call_id: Some(send_id.clone()),
        ..Default::default()
    };
    let first_send = tokio::spawn({
        let tools = tools.clone();
        let parent = office.parent;
        let ctx = send_ctx.clone();
        async move {
            mehd::runner::HostCall::call(
                &tools,
                parent,
                ctx,
                "thread_send".to_owned(),
                json!({"thread": child, "message": TOLD}),
            )
            .await
        }
    });
    has_heard(&there, child, 2).await;
    first_send.abort();
    assert_eq!(
        office
            .own
            .worker()
            .tool_call_answer(office.parent, &send_id)
            .unwrap(),
        None
    );

    office.links(gateway, false).await;
    let replay_send = mehd::runner::HostCall::call(
        &tools,
        office.parent,
        mehd::runner::CallContext {
            replayed: true,
            ..send_ctx
        },
        "thread_send".to_owned(),
        json!({"thread": child, "message": TOLD}),
    )
    .await;
    assert_eq!(replay_send["isError"], false, "{replay_send}");
    let replay_send_body: serde_json::Value = serde_json::from_str(
        replay_send["content"][0]["text"]
            .as_str()
            .unwrap_or_default(),
    )
    .unwrap();
    assert_eq!(replay_send_body["sent"], true, "{replay_send}");
    assert_eq!(messages(&there, child), 2);
    assert_eq!(
        office
            .own
            .worker()
            .tool_call_answer(office.parent, &send_id)
            .unwrap(),
        Some(replay_send)
    );
}
