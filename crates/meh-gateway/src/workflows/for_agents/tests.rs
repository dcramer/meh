mod every_request;

use super::*;
use crate::test_harness::summary;
use meh_link::{
    api::{Finished, agents::ModelsOf, gateway_rpc, threads::SearchThreads},
    keys::DeviceKey,
    pairing::{DeviceKind, Introduction},
    shared::{ChatRoom, Device, Project},
};
use meh_proto::id::{ChatId, ProjectId, SpaceId};

#[test]
fn an_agents_default_is_a_model_that_its_own_device_has() {
    let mut index = Index::default();
    let (project, profile) = (ProjectId::made_at(1), ProfileId::made_at(1));
    let [laptop, gpu, older] = [1, 2, 3].map(DeviceId::made_at);
    let defaults = |index: &Index, asker| {
        let models = usable_models(index, asker, project.into(), profile);
        let defaults = models.into_iter().filter(|its| its.is_default);
        defaults.map(|its| its.id).collect::<Vec<_>>()
    };
    assert_eq!(defaults(&index, gpu), ["default"], "nobody said any");
    let model = |id: &str, only_on| Offered {
        model: Model {
            id: id.into(),
            is_default: id == "big-2",
            ..whatever_the_agent_picks()
        },
        only_on,
    };
    let newest = model("big-2", Some([laptop].into()));
    let models = ModelsOf {
        said_by: [laptop, gpu].into(),
        all: vec![newest, model("big-1", None)],
    };
    index.models.insert(profile, models);
    assert_eq!(defaults(&index, laptop), ["big-2"]);
    assert_eq!(defaults(&index, gpu), ["big-1"]);
    assert_eq!(defaults(&index, older), ["big-2"], "it may have it");
}

#[test]
fn a_device_gets_only_the_threads_it_asks_for() {
    let mut index = Index::default();
    let project = ProjectId::made_at(1);
    let all = [1, 2].map(ThreadId::made_at);
    for thread in all {
        let its = Listed::new(
            DeviceId::made_at(1),
            project,
            summary(ProfileId::made_at(1)),
        );
        index.threads.insert(thread, its);
    }
    let known = |project: ProjectId, only: Option<&[ThreadId]>| {
        let only = only.map(|only| only.iter().copied().collect());
        let asked = worker_rpc::Threads {
            target: project.into(),
            only,
            in_its_group: false,
            with_families: false,
        };
        let known = known_threads(&index, DeviceId::made_at(1), &asked);
        known.into_keys().collect::<Vec<_>>()
    };
    assert_eq!(known(project, None).len(), 2);
    assert_eq!(known(project, Some(&all[1..])), all[1..]);
    assert_eq!(known(ProjectId::made_at(2), Some(&all)), []);
}

#[test]
fn a_thread_of_another_project_is_only_known_in_exactly_the_same_group() {
    let mut index = Index::default();
    let [api, web, work] = [1, 2, 3].map(ProjectId::made_at);
    let [first, second, third] = [1, 2, 3].map(ThreadId::made_at);
    let all = [
        (first, api, None),
        (second, web, None),
        (third, work, Some("Work")),
    ];
    for (thread, project, group) in all {
        let shared = Project {
            group: group.map(str::to_owned),
            ..Project::default()
        };
        index.state.projects.insert(project, shared);
        let its = summary(ProfileId::made_at(1));
        let its = Listed::new(DeviceId::made_at(1), project, its);
        index.threads.insert(thread, its);
    }
    let known = |project: ProjectId, in_its_group| {
        let asked = worker_rpc::Threads {
            target: project.into(),
            only: None,
            in_its_group,
            with_families: false,
        };
        let known = known_threads(&index, DeviceId::made_at(1), &asked).into_keys();
        known.collect::<Vec<_>>()
    };
    assert_eq!(known(api, true), [first, second]);
    assert_eq!(known(api, false), [first]);
    assert_eq!(known(work, true), [third]);
    assert_eq!(known(ProjectId::made_at(9), true), []);
}

#[test]
fn a_thread_in_a_space_is_out_of_reach_for_every_device_until_spaces_say_who_has_them() {
    let mut index = Index::default();
    let device = DeviceId::made_at(1);
    index.state.add_device(Introduction {
        id: device,
        key: DeviceKey::generate().public(),
        name: "tower".into(),
        kind: DeviceKind::Computer,
    });
    let own = ProjectId::made_at(1);
    index.state.projects.insert(own, Project::default());
    let (project, space) = (own.into(), SpaceId::made_at(1).into());
    let [listed, hidden] = [1, 2].map(ThreadId::made_at);
    for (thread, target) in [(listed, project), (hidden, space)] {
        let its = Listed::new(device, target, summary(ProfileId::made_at(1)));
        index.threads.insert(thread, its);
    }
    let asks = |target: ThreadTarget| {
        let asked = worker_rpc::Threads {
            target,
            only: None,
            in_its_group: true,
            with_families: false,
        };
        let known = known_threads(&index, device, &asked).into_keys();
        let is_allowed = may_ask(&index, device, &WorkerRequest::Threads(asked.clone())).is_ok();
        (is_allowed, known.collect::<Vec<_>>())
    };
    assert_eq!(asks(project), (true, vec![listed]));
    assert!(!asks(space).0);
    assert!(may_get(&index, device, listed).is_ok());
    assert!(may_get(&index, device, hidden).is_err());
}

#[test]
fn a_chat_is_only_reached_by_a_device_that_has_it() {
    let gpu = DeviceId::made_at(1);
    let (own, work) = (ChatId::made_at(1), ChatId::made_at(2));
    let profile = ProfileId::made_at(1);
    let mut index = Index::default();
    let mut device = Device::new(
        "gpu".into(),
        DeviceKind::Computer,
        DeviceKey::generate().public(),
    );
    device.group = Some("Work".into());
    index.state.devices.insert(gpu, device);
    let of_work = ChatRoom {
        group: Some("Work".into()),
        ..ChatRoom::default()
    };
    index.state.chats = [(own, ChatRoom::default()), (work, of_work)].into();
    let [parent, child] = [1, 2].map(ThreadId::made_at);
    let mut below = summary(profile);
    below.parent = Some(parent);
    for (thread, summary) in [(parent, summary(profile)), (child, below)] {
        let its = Listed::new(gpu, work, summary);
        index.threads.insert(thread, its);
    }
    let [own_space, work_space] = [5, 6].map(SpaceId::made_at);
    index.state.spaces.insert(
        own_space,
        meh_link::shared::SpaceRef {
            name: "Personal".into(),
            group: None,
        },
    );
    index.state.spaces.insert(
        work_space,
        meh_link::shared::SpaceRef {
            name: "Work".into(),
            group: Some("Work".into()),
        },
    );
    let may = |what: WorkerRequest| authorization::may_ask(&index, gpu, &what).is_ok();

    let searches = |chat: Option<ChatId>| {
        let search = SearchThreads {
            words: "race".into(),
            chat,
            project: None,
            space: None,
            kind: None,
            file: None,
            knows_spaces: true,
            knows_chats: true,
        };
        may(worker_rpc::Search {
            search,
            in_group_of: None,
        }
        .into())
    };
    assert!(searches(Some(work)));
    assert!(!searches(Some(own)));
    assert!(!searches(None), "it never searches everywhere");

    let searches_space = |space: Option<SpaceId>, in_group_of: Option<ThreadTarget>| {
        let search = SearchThreads {
            words: "race".into(),
            space,
            knows_spaces: true,
            knows_chats: true,
            ..SearchThreads::default()
        };
        may(worker_rpc::Search {
            search,
            in_group_of,
        }
        .into())
    };
    assert!(searches_space(Some(work_space), None));
    assert!(!searches_space(Some(own_space), None));
    assert!(searches_space(None, Some(work_space.into())));
    assert!(!searches_space(None, Some(own_space.into())));
    assert!(!searches_space(Some(own_space), Some(work_space.into())));

    let finishes = |from_chat: ChatId| {
        let finished = Finished {
            thread: child,
            parent,
            title: "a".into(),
            summary: "b".into(),
            end: Default::default(),
            waits_for_you: false,
            line: None,
            question: None,
            from_project: None,
            from_space: None,
            from_chat: Some(from_chat),
            shown: None,
        };
        may(gateway_rpc::Finished { finished }.into())
    };
    assert!(finishes(work));
    assert!(!finishes(own));
}

#[test]
fn living_artifact_authorization_enforces_thread_space_project_and_promotion_boundaries() {
    use meh_link::api::{
        SpaceSummary,
        living_artifacts::{
            CreateLivingArtifactRequest, ManageArtifactAction, WorkerManageLivingArtifactRequest,
            WorkerReadLivingArtifactRequest,
        },
    };
    use meh_proto::{
        id::LivingArtifactId,
        living_artifact::{
            INDEX_HTML, LivingArtifactKind, LivingArtifactScope, LivingArtifactSummary,
        },
    };
    use std::collections::{BTreeMap, BTreeSet};

    let mut index = Index::default();
    let (dev_a, dev_b) = (DeviceId::made_at(1), DeviceId::made_at(2));
    for (id, name) in [(dev_a, "laptop"), (dev_b, "server")] {
        index.state.add_device(Introduction {
            id,
            key: DeviceKey::generate().public(),
            name: name.into(),
            kind: DeviceKind::Computer,
        });
    }
    let (proj_a, proj_b) = (ProjectId::made_at(1), ProjectId::made_at(2));
    let chat = ChatId::made_at(1);
    let space = SpaceId::made_at(1);
    let profile = ProfileId::made_at(1);
    index.state.projects.insert(proj_a, Project::default());
    index.state.projects.insert(proj_b, Project::default());
    index.state.chats.insert(chat, ChatRoom::default());

    let [t_proj, t_other, t_chat, t_space] = [1, 2, 3, 4].map(ThreadId::made_at);
    index
        .threads
        .insert(t_proj, Listed::new(dev_a, proj_a, summary(profile)));
    index
        .threads
        .insert(t_other, Listed::new(dev_a, proj_b, summary(profile)));
    index
        .threads
        .insert(t_chat, Listed::new(dev_a, chat, summary(profile)));
    index
        .threads
        .insert(t_space, Listed::new(dev_a, space, summary(profile)));
    index.spaces.insert(
        space,
        SpaceSummary {
            thread_id: t_space,
            owner_device_id: dev_a,
            name: "Launch".into(),
            group: None,
            icon: None,
            linked_projects: BTreeSet::from([proj_a]),
            inputs_rev: 1,
            has_begun: true,
            unavailable: false,
            deleting: false,
        },
    );

    let put_artifact = |index: &mut Index, seed: u64, scope: LivingArtifactScope| {
        let id = LivingArtifactId::made_at(seed);
        index.living_artifacts.insert(
            id,
            LivingArtifactSummary {
                id,
                kind: LivingArtifactKind::Widget,
                scope,
                name: "W".into(),
                icon: None,
                latest_version: 1,
                state_schema_version: 1,
                state_rev: 0,
                has_errors: false,
                created_at_ms: 1,
                updated_at_ms: 1,
                archived_at_ms: None,
            },
        );
        id
    };
    let art_proj_thread = put_artifact(&mut index, 10, LivingArtifactScope::Thread(t_proj));
    let art_other_thread = put_artifact(&mut index, 11, LivingArtifactScope::Thread(t_other));
    let art_chat_thread = put_artifact(&mut index, 12, LivingArtifactScope::Thread(t_chat));
    let art_space = put_artifact(&mut index, 13, LivingArtifactScope::Space(space));
    let art_proj_b = put_artifact(&mut index, 14, LivingArtifactScope::Project(proj_b));

    let may = |dev, what: WorkerRequest| authorization::may_ask(&index, dev, &what).is_ok();
    let create = |thread, scope| -> WorkerRequest {
        worker_rpc::CreateLivingArtifact {
            request: Box::new(CreateLivingArtifactRequest {
                thread,
                kind: LivingArtifactKind::Widget,
                scope,
                name: "X".into(),
                icon: None,
                files: BTreeMap::from([(
                    INDEX_HTML.to_owned(),
                    meh_link::pairing::Bytes(b"<h1>x</h1>".to_vec()),
                )]),
                initial_state: None,
                idempotency_key: None,
            }),
        }
        .into()
    };
    let read = |thread, artifact| -> WorkerRequest {
        worker_rpc::ReadLivingArtifact {
            request: WorkerReadLivingArtifactRequest {
                thread,
                artifact,
                version: None,
                include_files: vec![],
                include_state: false,
                include_diagnostics: false,
            },
        }
        .into()
    };
    let promote = |thread, artifact, target| -> WorkerRequest {
        worker_rpc::ManageLivingArtifact {
            request: WorkerManageLivingArtifactRequest {
                thread,
                artifact,
                action: ManageArtifactAction::Promote { target },
            },
        }
        .into()
    };

    assert!(may(
        dev_a,
        create(t_proj, LivingArtifactScope::Thread(t_proj))
    ));
    assert!(may(
        dev_a,
        create(t_proj, LivingArtifactScope::Project(proj_a))
    ));
    assert!(!may(
        dev_a,
        create(t_proj, LivingArtifactScope::Project(proj_b))
    ));
    assert!(!may(
        dev_b,
        create(t_proj, LivingArtifactScope::Thread(t_proj))
    ));

    assert!(may(
        dev_a,
        create(t_space, LivingArtifactScope::Space(space))
    ));
    assert!(may(
        dev_a,
        create(t_space, LivingArtifactScope::Project(proj_a))
    ));
    assert!(!may(
        dev_a,
        create(t_space, LivingArtifactScope::Project(proj_b))
    ));
    assert!(!may(
        dev_b,
        create(t_space, LivingArtifactScope::Space(space))
    ));

    assert!(may(dev_a, read(t_proj, art_proj_thread)));
    assert!(!may(dev_a, read(t_proj, art_other_thread)));
    assert!(!may(dev_a, read(t_proj, art_proj_b)));
    assert!(may(dev_a, read(t_space, art_space)));

    assert!(may(
        dev_a,
        promote(
            t_proj,
            art_proj_thread,
            LivingArtifactScope::Project(proj_a)
        )
    ));
    assert!(!may(
        dev_a,
        promote(
            t_proj,
            art_proj_thread,
            LivingArtifactScope::Project(proj_b)
        )
    ));
    assert!(may(
        dev_a,
        promote(t_space, art_space, LivingArtifactScope::Project(proj_a))
    ));
    assert!(!may(
        dev_a,
        promote(t_space, art_space, LivingArtifactScope::Project(proj_b))
    ));
    assert!(!may(
        dev_a,
        promote(
            t_chat,
            art_chat_thread,
            LivingArtifactScope::Project(proj_a)
        )
    ));
}
