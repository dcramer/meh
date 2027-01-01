use super::*;
use crate::workflows::{
    for_agents::{self, AgentGateway},
    threads::{archive_thread, detach_thread, reparent::move_below},
};
use meh_link::api::{
    Finished, WorkerRequest,
    threads::{AdoptThread, ArchiveThread, DetachThread, PreviousParent},
    worker_rpc,
};
use meh_proto::{
    event::{Archived, Sender},
    id::SpaceId,
};
use std::cell::Cell;

fn id_of(at: u64) -> ThreadId {
    format!("{at:026}").parse().unwrap()
}

fn coordinator() -> ThreadId {
    id_of(11)
}

fn adopted() -> ThreadId {
    id_of(12)
}

fn below() -> ThreadId {
    id_of(13)
}

struct Adopting {
    home: Home,
    seq: Cell<u64>,
}

impl Adopting {
    fn new() -> Self {
        let its = Self {
            home: Home::new(),
            seq: Cell::new(1),
        };
        its.near_has(coordinator(), |_| {});
        its.far_has(adopted(), |_| {});
        its
    }

    fn has(&self, on: &Worker, thread: ThreadId, change: impl FnOnce(&mut Summary)) {
        self.has_in(self.home.start.target, on, thread, change);
    }

    fn has_in(
        &self,
        target: impl Into<ThreadTarget>,
        on: &Worker,
        thread: ThreadId,
        change: impl FnOnce(&mut Summary),
    ) {
        self.seq.set(self.seq.get() + 1);
        let mut summary = self.home.its();
        summary.seq = self.seq.get();
        change(&mut summary);
        let summary = Box::new(summary);
        let report = Report::Thread {
            thread,
            target: target.into(),
            summary,
        };
        on.reports(&self.home.gateway, report);
    }

    fn near_has(&self, thread: ThreadId, change: impl FnOnce(&mut Summary)) {
        self.has(&self.home.near, thread, change);
    }

    fn far_has(&self, thread: ThreadId, change: impl FnOnce(&mut Summary)) {
        self.has(&self.home.far, thread, change);
    }

    fn parent_of(&self, thread: ThreadId) -> Option<ThreadId> {
        self.home.gateway.index().threads[&thread].summary.parent
    }

    async fn asks(
        &self,
        by: DeviceId,
        thread: ThreadId,
        parent: Option<ThreadId>,
    ) -> std::result::Result<(), String> {
        let what = WorkerRequest::from(worker_rpc::Thread {
            thread,
            command: set_parent(parent),
            parcel: None,
        });
        let answered = soon(for_agents::answers(
            &AgentGateway::new(self.home.gateway.clone(), by),
            what,
        ))
        .await;
        answered.map(drop).map_err(|why| why.to_string())
    }

    async fn adopts(&self, thread: ThreadId) -> std::result::Result<(), String> {
        let near = self.home.near.id;
        self.asks(near, thread, Some(coordinator())).await
    }

    fn moves(
        &self,
        thread: ThreadId,
        parent: ThreadId,
        was: Option<PreviousParent>,
    ) -> std::result::Result<(), String> {
        let asked = AdoptThread {
            thread,
            parent,
            was,
        };
        let gateway = self.home.gateway.clone();
        at_once(move_below(gateway, self.home.someone(), asked)).map_err(|why| why.to_string())
    }

    fn detaches(&self, thread: ThreadId, was: ThreadId) -> Result<()> {
        let was = Some(was);
        let asked = DetachThread { thread, was };
        at_once(detach_thread(
            self.home.gateway.clone(),
            self.home.someone(),
            asked,
        ))
    }
}

fn set_parent(parent: Option<ThreadId>) -> ThreadCommand {
    let parent = parent.map(|thread| Sender {
        thread,
        title: "Parent".into(),
    });
    ThreadCommand::SetParent { parent }
}

#[tokio::test]
async fn an_adopted_thread_is_below_at_once_and_its_device_hears_it_once_its_back() {
    let mut its = Adopting::new();
    its.home.works();
    its.far_has(below(), |its| its.parent = Some(adopted()));
    let gateway = its.home.gateway.clone();
    gateway.unlink(its.home.far.id, its.home.far.link);
    its.adopts(adopted()).await.unwrap();
    its.adopts(adopted()).await.unwrap();
    assert_eq!(its.parent_of(adopted()), Some(coordinator()));
    assert_eq!(its.parent_of(below()), Some(adopted()));

    its.home.far.comes_back(&gateway);
    let parent = its.home.its();
    let mut its_child = its.home.its();
    its_child.parent = Some(adopted());
    its.home
        .has(&its.home.far, &[(adopted(), parent), (below(), its_child)]);
    assert_eq!(
        its.parent_of(adopted()),
        Some(coordinator()),
        "its device hasn't heard it yet"
    );
    let told = is_told(set_parent(Some(coordinator())));
    let order = its.home.far.is_asked(told).await;
    its.home.far.answers(&gateway, order, &());
}

#[tokio::test]
async fn a_person_moves_a_thread_from_one_parent_to_another() {
    let mut its = Adopting::new();
    its.home.works();
    let other = id_of(14);
    its.far_has(other, |_| {});
    let top_level = Some(PreviousParent::TopLevel);
    its.moves(adopted(), coordinator(), top_level).unwrap();
    assert_eq!(its.parent_of(adopted()), Some(coordinator()));
    let title = its.home.its().title;
    let is_told = is_told(ThreadCommand::SetParent {
        parent: Some(Sender {
            thread: coordinator(),
            title,
        }),
    });
    its.home.far.is_asked(is_told).await;

    let refused = its.moves(adopted(), other, top_level).unwrap_err();
    assert_eq!(refused, "it was moved since");
    its.moves(adopted(), coordinator(), top_level).unwrap();
    let below = Some(PreviousParent::Thread(coordinator()));
    its.moves(adopted(), other, below).unwrap();
    assert_eq!(its.parent_of(adopted()), Some(other));
    its.moves(adopted(), coordinator(), None).unwrap();
    assert_eq!(its.parent_of(adopted()), Some(coordinator()));
    let refused = its.moves(coordinator(), adopted(), None).unwrap_err();
    assert_eq!(refused, "a thread can't adopt itself or one above it");
}

#[tokio::test]
async fn threads_never_adopt_each_other_even_before_a_device_has_heard_of_it() {
    let its = Adopting::new();
    its.adopts(adopted()).await.unwrap();
    let far = its.home.far.id;
    let above = "a thread can't adopt itself or one above it";
    let refused = its.asks(far, coordinator(), Some(adopted())).await;
    assert_eq!(refused.unwrap_err(), above);
    assert_eq!(its.adopts(coordinator()).await.unwrap_err(), above);
    assert_eq!(its.parent_of(coordinator()), None);
}

#[tokio::test]
async fn only_an_open_thread_that_nobody_coordinates_can_be_adopted() {
    let its = Adopting::new();
    let other = id_of(14);
    its.far_has(other, |_| {});
    its.far_has(adopted(), |its| its.parent = Some(other));
    let refused = its.adopts(adopted()).await.unwrap_err();
    assert_eq!(refused, "another thread coordinates that one already");
    let gone = Some(id_of(99));
    its.far_has(adopted(), |its| its.parent = gone);
    its.adopts(adopted()).await.unwrap();

    its.far_has(other, |its| its.archived = Some(Archived::ByHand));
    let refused = its.adopts(other).await.unwrap_err();
    assert!(refused.starts_with("that thread is archived"), "{refused}");
    its.far_has(other, |_| {});
    let refused = its.asks(its.home.far.id, other, Some(coordinator())).await;
    assert_eq!(
        refused.unwrap_err(),
        "a device can only speak for its own threads"
    );
    let refused = its.asks(its.home.near.id, other, None).await;
    assert_eq!(
        refused.unwrap_err(),
        "an agent can't do that to another thread"
    );
}

#[tokio::test]
async fn an_adopted_family_goes_no_deeper_than_one_that_was_started() {
    let its = Adopting::new();
    its.far_has(below(), |its| its.parent = Some(adopted()));
    let deepest = id_of(14);
    its.far_has(deepest, |its| its.parent = Some(below()));
    let refused = its.adopts(adopted()).await.unwrap_err();
    assert!(refused.contains("too deep"), "{refused}");
    its.far_has(deepest, |_| {});
    its.adopts(adopted()).await.unwrap();
}

#[tokio::test]
async fn a_coordinator_only_adopts_what_it_could_have_started() {
    let its = Adopting::new();
    let web = ProjectId::made_at(2);
    let web_is = |change: fn(&mut Project)| {
        let mut project = Project::default();
        change(&mut project);
        let edited = its.home.bench.edits(|state| {
            state.projects.insert(web, project);
        });
        edited.unwrap();
    };
    web_is(|web| web.group = Some("Work".into()));
    let in_web = id_of(14);
    its.has_in(web, &its.home.far, in_web, |_| {});
    let refused = its.adopts(in_web).await.unwrap_err();
    assert!(refused.ends_with("in one of the same group"), "{refused}");
    let chat = ChatId::made_at(3);
    let work_chat = ChatId::made_at(4);
    let space = SpaceId::made_at(5);
    let space_on_far = SpaceId::made_at(6);
    let in_space = id_of(20);
    let space_thread = id_of(16);
    let edited = its.home.bench.edits(|state| {
        state
            .chats
            .insert(chat, meh_link::shared::ChatRoom::default());
        state.chats.insert(
            work_chat,
            meh_link::shared::ChatRoom {
                group: Some("Work".into()),
                ..meh_link::shared::ChatRoom::default()
            },
        );
    });
    edited.unwrap();
    its.home
        .gateway
        .with(|core| {
            core.save(crate::While::ItsTheGateway, crate::Keep::ForSure, |step| {
                let put = |step: &mut crate::Step,
                           id: SpaceId,
                           thread_id: ThreadId,
                           owner_device_id: DeviceId,
                           name: &str| {
                    crate::components::spaces::put(
                        step,
                        id,
                        &meh_link::api::SpaceSummary {
                            thread_id,
                            group: None,
                            owner_device_id,
                            name: name.into(),
                            icon: None,
                            linked_projects: Default::default(),
                            inputs_rev: 1,
                            has_begun: true,
                            unavailable: false,
                            deleting: false,
                            memory_hash: None,
                            files_rev: 0,
                        },
                    )
                };
                put(step, space, space_thread, its.home.near.id, "Launch")?;
                put(step, space_on_far, in_space, its.home.far.id, "Other")
            })
        })
        .unwrap();
    let in_work_chat = id_of(19);
    its.has_in(work_chat, &its.home.far, in_work_chat, |_| {});
    let refused = its.adopts(in_work_chat).await.unwrap_err();
    assert!(refused.ends_with("in one of the same group"), "{refused}");

    its.has_in(space_on_far, &its.home.far, in_space, |_| {});
    let refused = its.adopts(in_space).await.unwrap_err();
    assert_eq!(refused, "a space can't be adopted");

    let chat_thread = id_of(15);
    its.has_in(chat, &its.home.far, chat_thread, |_| {});
    its.adopts(chat_thread).await.unwrap();
    assert_eq!(its.parent_of(chat_thread), Some(coordinator()));

    let chat_for_space = id_of(17);
    its.has_in(space, &its.home.near, space_thread, |_| {});
    its.has_in(chat, &its.home.far, chat_for_space, |_| {});
    its.asks(its.home.near.id, chat_for_space, Some(space_thread))
        .await
        .unwrap();
    assert_eq!(its.parent_of(chat_for_space), Some(space_thread));

    web_is(|_| {});
    its.has_in(web, &its.home.far, in_web, |_| {});
    its.near_has(coordinator(), |its| its.is_sandboxed = true);
    for thread in [in_web, adopted()] {
        let refused = its.adopts(thread).await.unwrap_err();
        assert!(refused.contains("a thread in a sandbox"), "{refused}");
    }
    let sandbox_chat = id_of(18);
    its.has_in(chat, &its.home.far, sandbox_chat, |_| {});
    let refused = its.adopts(sandbox_chat).await.unwrap_err();
    assert!(refused.contains("a thread in a sandbox"), "{refused}");
    its.near_has(below(), |its| its.is_sandboxed = true);
    its.adopts(below()).await.unwrap();
    its.near_has(coordinator(), |_| {});
    its.adopts(in_web).await.unwrap();
}

#[tokio::test]
async fn a_thread_made_top_level_stays_so_until_its_adopted_again() {
    let its = Adopting::new();
    its.adopts(adopted()).await.unwrap();
    let other = id_of(14);
    let refused = its.detaches(adopted(), other).unwrap_err();
    assert_eq!(refused.to_string(), "it was adopted since");
    its.detaches(adopted(), coordinator()).unwrap();
    its.detaches(adopted(), coordinator()).unwrap();
    assert_eq!(its.parent_of(adopted()), None);
    its.adopts(adopted()).await.unwrap();
    assert_eq!(its.parent_of(adopted()), Some(coordinator()));
}

#[tokio::test]
async fn a_device_that_cant_move_a_thread_yet_is_updated_first() {
    let mut its = Adopting::new();
    its.home.is_older = true;
    its.home.says_hello(&its.home.far, false);
    its.far_has(adopted(), |_| {});
    let refused = its.adopts(adopted()).await.unwrap_err();
    assert!(refused.starts_with("update meh on "), "{refused}");
    assert_eq!(its.parent_of(adopted()), None);
}

#[tokio::test]
async fn a_thread_made_top_level_isnt_archived_with_the_one_that_was_above_it() {
    let mut its = Adopting::new();
    its.home.works();
    its.far_has(below(), |its| its.parent = Some(adopted()));
    let gateway = its.home.gateway.clone();
    gateway.unlink(its.home.far.id, its.home.far.link);
    its.detaches(below(), adopted()).unwrap();
    let archive = ArchiveThread { thread: adopted() };
    let archives = archive_thread(gateway.clone(), its.home.someone(), archive);
    soon(archives).await.unwrap();

    its.home.far.comes_back(&gateway);
    let parent = its.home.its();
    let mut its_child = its.home.its();
    its_child.parent = Some(adopted());
    its.home
        .has(&its.home.far, &[(adopted(), parent), (below(), its_child)]);
    let is_archived = is_told(ThreadCommand::Archive);
    let is_top_level = is_told(set_parent(None));
    let is_either = |what: &GatewayRequest| is_top_level(what) || is_archived(what);
    let mut order = its.home.far.next_order().await;
    while !is_either(&order.what) {
        order = its.home.far.next_order().await;
    }
    assert!(is_top_level(&order.what), "{:?}", order.what);
    assert!(its.home.far.wasnt_asked(&is_archived));
    its.home.far.answers(&gateway, order.id, &());
    its.home.far.is_asked(is_archived).await;
}

#[tokio::test]
async fn only_the_one_that_coordinates_a_thread_now_hears_from_it() {
    let mut its = Adopting::new();
    let gateway = its.home.gateway.clone();
    let far = its.home.far.id;
    let far_agents = AgentGateway::new(gateway.clone(), far);
    let news = || {
        let finished = Finished {
            from_chat: None,
            thread: adopted(),
            parent: coordinator(),
            title: "Child".into(),
            summary: "Done".into(),
            end: Default::default(),
            waits_for_you: false,
            line: Some(5),
            question: None,
            from_project: None,
            from_space: None,
            shown: None,
        };
        for_agents::answers(&far_agents, gateway_rpc::Finished { finished }.into())
    };
    let is_news = |what: &GatewayRequest| matches!(what, GatewayRequest::Finished(_));
    its.adopts(adopted()).await.unwrap();
    let hears = async {
        let order = its.home.near.is_asked(is_news).await;
        its.home.near.answers(&gateway, order, &());
    };
    let (told, ()) = tokio::join!(soon(news()), hears);
    told.unwrap();

    its.detaches(adopted(), coordinator()).unwrap();
    let refused = soon(news()).await.unwrap_err();
    assert_eq!(refused.kind, RpcErrorKind::NoThread);
    assert!(its.home.near.wasnt_asked(is_news));
}
