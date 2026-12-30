use super::{habitats::says, *};
use crate::workflows::for_agents::{self, AgentGateway};
use meh_link::{
    api::{Finished, WorkerRequest, worker_rpc},
    habitat::{HabitatKind, SandboxAvailability},
    rpc::read,
};
use meh_proto::event::Sender;
use std::cell::Cell;

const NOT_BESIDE: &str =
    "a thread can only start others in its project, or outside a sandbox in one of the same group";
const NOT_ITS_OWN: &str = "a device can only speak for its own threads";
const NOT_BELOW: &str = "an agent can only do that to threads below its own";

struct Both {
    home: Home,
    api: ProjectId,
    web: ProjectId,
    parent: ThreadId,
    seq: Cell<u64>,
}

impl Both {
    fn new() -> Self {
        let mut home = Home::new();
        let (api, web) = (home.project(), ProjectId::made_at(2));
        let parent = home.start.id;
        home.start.id = ThreadId::made_at(2);
        home.start.parent = Some(parent);
        home.start.target = web.into();
        home.start.on = Where::Computer { id: home.near.id };
        let its = Self {
            home,
            api,
            web,
            parent,
            seq: Cell::new(1),
        };
        its.web_is(|_| {});
        its.parent_is(|_| {});
        its
    }

    fn web_is(&self, change: impl FnOnce(&mut Project)) {
        let mut web = Project {
            name: "web".into(),
            remote: Some("https://example.com/web.git".into()),
            ..Project::default()
        };
        change(&mut web);
        let edited = self.home.bench.edits(|state| {
            state.projects.insert(self.web, web);
        });
        edited.unwrap();
    }

    fn lists(&self, on: &Worker, thread: ThreadId, project: ProjectId, mut summary: Summary) {
        self.seq.set(self.seq.get() + 1);
        summary.seq = self.seq.get();
        let summary = Box::new(summary);
        let report = Report::Thread {
            thread,
            target: project.into(),
            summary,
        };
        on.reports(&self.home.gateway, report);
    }

    fn parent_is(&self, change: impl FnOnce(&mut Summary)) {
        let mut its = self.home.its();
        change(&mut its);
        self.lists(&self.home.near, self.parent, self.api, its);
    }

    fn has_a_child(&self) -> ThreadId {
        let mut its = self.home.its();
        its.parent = Some(self.parent);
        let child = self.home.start.id;
        self.lists(&self.home.far, child, self.web, its);
        child
    }

    fn asks(
        &self,
        by: DeviceId,
        what: impl Into<WorkerRequest>,
    ) -> JoinHandle<std::result::Result<Value, RpcError>> {
        let (gateway, what) = (self.home.gateway.clone(), what.into());
        tokio::spawn(
            async move { for_agents::answers(&AgentGateway::new(gateway, by), what).await },
        )
    }

    fn start(&self) -> worker_rpc::Start {
        worker_rpc::Start {
            start: Box::new(self.home.start.clone()),
            from: None,
            parcel: None,
        }
    }

    fn starts(&self) -> JoinHandle<std::result::Result<Value, RpcError>> {
        self.asks(self.home.near.id, self.start())
    }

    async fn is_refused(&self, by: DeviceId) -> String {
        let refused = soon(self.asks(by, self.start())).await.unwrap();
        refused.unwrap_err().to_string()
    }
}

fn starts_from_its_own_branch(what: &GatewayRequest) -> bool {
    matches!(what, GatewayRequest::Start(start) if start.in_another_project && start.from.is_none())
}

#[tokio::test]
async fn it_starts_without_commits_and_only_beside_its_own() {
    let mut its = Both::new();
    let _started = its.starts();
    its.home.near.is_asked(starts_from_its_own_branch).await;

    let (near, far) = (its.home.near.id, its.home.far.id);
    its.home.start.id = ThreadId::made_at(3);
    its.parent_is(|its| its.is_sandboxed = true);
    assert_eq!(its.is_refused(near).await, NOT_BESIDE);
    its.parent_is(|_| {});
    its.web_is(|web| web.group = Some("Work".into()));
    assert_eq!(its.is_refused(near).await, NOT_BESIDE);
    its.web_is(|_| {});
    let chat = ChatId::made_at(3);
    let edited = its.home.bench.edits(|state| {
        state
            .chats
            .insert(chat, meh_link::shared::ChatRoom::default());
    });
    edited.unwrap();
    its.home.start.target = chat.into();
    assert_eq!(its.is_refused(near).await, NOT_BESIDE);
    its.home.start.target = its.web.into();
    assert_eq!(its.is_refused(far).await, NOT_ITS_OWN);
}

#[tokio::test]
async fn it_gets_the_sandbox_that_its_project_uses() {
    let mut its = Both::new();
    its.web_is(|web| {
        web.habitat = Some(HabitatKind::Sandbox);
        web.remote = Some("https://github.com/acme/web.git".into());
    });
    let keyed = its.home.bench.edits(|state| {
        let mut profiles = state.profiles.values_mut();
        profiles.next().unwrap().account = Account::key("sk-1234");
    });
    keyed.unwrap();
    says(&its.home, &its.home.near, SandboxAvailability::Ready);
    let _started = its.starts();
    let is_in_one = |what: &GatewayRequest| {
        let GatewayRequest::StartInSandbox(gateway_rpc::StartInSandbox { start }) = what else {
            return false;
        };
        start.in_another_project && start.start.habitat == Some(HabitatKind::Sandbox)
    };
    its.home.near.is_asked(is_in_one).await;
}

#[tokio::test]
async fn it_goes_only_to_a_device_that_can_start_it_so() {
    let mut its = Both::new();
    its.home.is_older = true;
    its.home.says_hello(&its.home.near, true);
    its.parent_is(|_| {});
    its.home.start.on = Where::Anywhere;
    let _started = its.starts();
    its.home.far.is_asked(starts_from_its_own_branch).await;

    its.home.start.id = ThreadId::made_at(3);
    let near = its.home.near.id;
    its.home.start.on = Where::Computer { id: near };
    let refused = its.is_refused(near).await;
    let why = "has to update before a thread of another project can start one there";
    assert!(refused.ends_with(why), "{refused}");
}

#[tokio::test]
async fn neither_reaches_the_other_once_a_project_is_in_another_group() {
    let mut its = Both::new();
    let child = its.has_a_child();
    let (near, far) = (its.home.near.id, its.home.far.id);
    let stops = || worker_rpc::Thread {
        thread: child,
        command: ThreadCommand::Stop,
        parcel: None,
    };
    let archives = || worker_rpc::Thread {
        thread: child,
        command: ThreadCommand::ArchiveAsThread {
            from: Sender {
                thread: its.parent,
                title: "Parent".into(),
            },
        },
        parcel: None,
    };
    let news = |thread, from_project| {
        let finished = Finished {
            from_chat: None,
            thread,
            parent: its.parent,
            title: "Child".into(),
            summary: "Done".into(),
            end: Default::default(),
            waits_for_you: false,
            line: Some(5),
            question: None,
            from_project,
            from_space: None,
            shown: None,
        };
        WorkerRequest::from(gateway_rpc::Finished { finished })
    };
    let (listed, deleted) = (news(child, None), news(ThreadId::made_at(9), Some(its.web)));
    let is_news = |what: &GatewayRequest| matches!(what, GatewayRequest::Finished(_));
    let telling = its.asks(far, listed.clone());
    let order = its.home.near.is_asked(is_news).await;
    its.home.near.answers(&its.home.gateway, order, &());
    soon(telling).await.unwrap().unwrap();
    let _stopping = its.asks(near, stops());
    its.home.far.is_asked(is_told(ThreadCommand::Stop)).await;

    its.web_is(|web| web.group = Some("Work".into()));
    for what in [
        WorkerRequest::from(stops()),
        WorkerRequest::from(archives()),
    ] {
        let refused = soon(its.asks(near, what)).await.unwrap().unwrap_err();
        assert_eq!(refused.to_string(), NOT_BELOW);
    }
    for news in [listed, deleted] {
        let refused = soon(its.asks(far, news)).await.unwrap().unwrap_err();
        assert_eq!(refused.kind, RpcErrorKind::NoThread);
    }
    assert!(its.home.near.wasnt_asked(is_news));
}

#[tokio::test]
async fn a_device_hears_of_families_across_projects_if_it_asks() {
    let its = Both::new();
    let child = its.has_a_child();
    let known = async |project: ProjectId, with_families| {
        let asked = worker_rpc::Threads {
            target: project.into(),
            only: None,
            in_its_group: false,
            with_families,
        };
        let known = soon(its.asks(its.home.near.id, asked)).await.unwrap();
        let known = read::<worker_rpc::Threads>(known.unwrap()).unwrap();
        known.into_keys().collect::<Vec<_>>()
    };
    let mut both = vec![its.parent, child];
    both.sort_unstable();
    assert_eq!(known(its.api, true).await, both);
    assert_eq!(known(its.web, true).await, both);
    assert_eq!(known(its.api, false).await, [its.parent]);
}
