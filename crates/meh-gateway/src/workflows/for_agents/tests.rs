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
            thread_id: None,
            linked_projects: Default::default(),
        },
    );
    index.state.spaces.insert(
        work_space,
        meh_link::shared::SpaceRef {
            name: "Work".into(),
            group: Some("Work".into()),
            thread_id: None,
            linked_projects: Default::default(),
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
fn artifact_authorization_enforces_thread_space_project_and_promotion_boundaries() {
    use meh_link::api::{
        SpaceSummary,
        artifacts::{
            CreateArtifactRequest, ManageArtifactAction, WorkerManageArtifactRequest,
            WorkerReadArtifactRequest,
        },
    };
    use meh_proto::{
        artifact::{ArtifactKind, ArtifactScope, ArtifactSummary, INDEX_HTML},
        id::ArtifactId,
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
            memory_hash: None,
            files_rev: 0,
        },
    );

    let put_artifact = |index: &mut Index, seed: u64, scope: ArtifactScope| {
        let id = ArtifactId::made_at(seed);
        index.artifacts.insert(
            id,
            ArtifactSummary {
                id,
                kind: ArtifactKind::Widget,
                scope,
                name: "W".into(),
                icon: None,
                latest_version: 1,
                state_schema_version: 1,
                state_rev: 0,
                has_errors: false,
                is_sandboxed: false,
                created_at_ms: 1,
                updated_at_ms: 1,
                archived_at_ms: None,
            },
        );
        id
    };
    let art_proj_thread = put_artifact(&mut index, 10, ArtifactScope::Thread(t_proj));
    let art_other_thread = put_artifact(&mut index, 11, ArtifactScope::Thread(t_other));
    let art_chat_thread = put_artifact(&mut index, 12, ArtifactScope::Thread(t_chat));
    let art_space = put_artifact(&mut index, 13, ArtifactScope::Space(space));
    let art_proj_b = put_artifact(&mut index, 14, ArtifactScope::Project(proj_b));

    let may = |dev, what: WorkerRequest| authorization::may_ask(&index, dev, &what).is_ok();
    let create = |thread, scope| -> WorkerRequest {
        worker_rpc::CreateArtifact {
            request: Box::new(CreateArtifactRequest {
                thread,
                kind: ArtifactKind::Widget,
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
        worker_rpc::ReadArtifact {
            request: WorkerReadArtifactRequest {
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
        worker_rpc::ManageArtifact {
            request: WorkerManageArtifactRequest {
                thread,
                artifact,
                action: ManageArtifactAction::Promote { target },
            },
        }
        .into()
    };

    assert!(may(dev_a, create(t_proj, ArtifactScope::Thread(t_proj))));
    assert!(may(dev_a, create(t_proj, ArtifactScope::Project(proj_a))));
    assert!(!may(dev_a, create(t_proj, ArtifactScope::Project(proj_b))));
    assert!(!may(dev_b, create(t_proj, ArtifactScope::Thread(t_proj))));

    assert!(may(dev_a, create(t_space, ArtifactScope::Space(space))));
    assert!(may(dev_a, create(t_space, ArtifactScope::Project(proj_a))));
    assert!(!may(dev_a, create(t_space, ArtifactScope::Project(proj_b))));
    assert!(!may(dev_b, create(t_space, ArtifactScope::Space(space))));

    assert!(may(dev_a, read(t_proj, art_proj_thread)));
    assert!(!may(dev_a, read(t_proj, art_other_thread)));
    assert!(!may(dev_a, read(t_proj, art_proj_b)));
    assert!(may(dev_a, read(t_space, art_space)));

    assert!(may(
        dev_a,
        promote(t_proj, art_proj_thread, ArtifactScope::Project(proj_a))
    ));
    assert!(!may(
        dev_a,
        promote(t_proj, art_proj_thread, ArtifactScope::Project(proj_b))
    ));
    assert!(may(
        dev_a,
        promote(t_space, art_space, ArtifactScope::Project(proj_a))
    ));
    assert!(!may(
        dev_a,
        promote(t_space, art_space, ArtifactScope::Project(proj_b))
    ));
    assert!(!may(
        dev_a,
        promote(t_chat, art_chat_thread, ArtifactScope::Project(proj_a))
    ));
}

#[test]
fn space_access_allows_space_root_and_descendants_across_devices_and_rejects_unrelated_threads() {
    let [owner, remote, third, other_group_device] = [1, 2, 3, 4].map(DeviceId::made_at);
    let [space_a, space_b, deleting_space] = [10, 11, 12].map(SpaceId::made_at);
    let [
        space_a_root,
        space_b_root,
        deleting_root,
        child_on_owner,
        child_on_remote,
        grandchild_on_third,
        unrelated_project,
        unrelated_project_child,
        unrelated_chat,
        unrelated_chat_child,
        space_b_child,
        detached_child,
    ] = [100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111].map(ThreadId::made_at);
    let project = ProjectId::made_at(1);
    let chat = ChatId::made_at(1);
    let profile = ProfileId::made_at(1);

    let mut index = Index::default();
    for (id, name, group) in [
        (owner, "owner", None),
        (remote, "remote", None),
        (third, "third", None),
        (other_group_device, "work-box", Some("Work")),
    ] {
        let mut device = Device::new(
            name.into(),
            DeviceKind::Computer,
            DeviceKey::generate().public(),
        );
        device.group = group.map(str::to_owned);
        index.state.devices.insert(id, device);
    }
    index.state.projects.insert(project, Project::default());
    index.state.chats.insert(chat, ChatRoom::default());

    let insert_space = |index: &mut Index, id, thread_id, name: &str, deleting| {
        index.spaces.insert(
            id,
            meh_link::api::SpaceSummary {
                thread_id,
                owner_device_id: owner,
                name: name.into(),
                group: None,
                icon: None,
                linked_projects: Default::default(),
                inputs_rev: 1,
                has_begun: true,
                unavailable: false,
                deleting,
                memory_hash: None,
                files_rev: 0,
            },
        );
    };
    insert_space(&mut index, space_a, space_a_root, "Alpha", false);
    insert_space(&mut index, space_b, space_b_root, "Beta", false);
    insert_space(&mut index, deleting_space, deleting_root, "Closing", true);
    index.state.spaces = meh_link::api::spaces::refs(&index.spaces);

    let add_thread =
        |index: &mut Index, id, worker, target: ThreadTarget, parent: Option<ThreadId>| {
            let mut s = summary(profile);
            s.parent = parent;
            index.threads.insert(id, Listed::new(worker, target, s));
        };

    add_thread(&mut index, space_a_root, owner, space_a.into(), None);
    add_thread(&mut index, space_b_root, owner, space_b.into(), None);
    add_thread(
        &mut index,
        deleting_root,
        owner,
        deleting_space.into(),
        None,
    );
    add_thread(
        &mut index,
        child_on_owner,
        owner,
        project.into(),
        Some(space_a_root),
    );
    add_thread(
        &mut index,
        child_on_remote,
        remote,
        project.into(),
        Some(space_a_root),
    );
    add_thread(
        &mut index,
        grandchild_on_third,
        third,
        chat.into(),
        Some(child_on_remote),
    );
    add_thread(&mut index, unrelated_project, owner, project.into(), None);
    add_thread(
        &mut index,
        unrelated_project_child,
        remote,
        project.into(),
        Some(unrelated_project),
    );
    add_thread(&mut index, unrelated_chat, owner, chat.into(), None);
    add_thread(
        &mut index,
        unrelated_chat_child,
        remote,
        chat.into(),
        Some(unrelated_chat),
    );
    add_thread(
        &mut index,
        space_b_child,
        remote,
        project.into(),
        Some(space_b_root),
    );
    add_thread(&mut index, detached_child, remote, project.into(), None);

    let mut sandboxed = summary(profile);
    sandboxed.parent = Some(space_a_root);
    sandboxed.is_sandboxed = true;
    let sandboxed_child = ThreadId::made_at(112);
    index
        .threads
        .insert(sandboxed_child, Listed::new(remote, project, sandboxed));

    let hidden_auto = ThreadId::made_at(113);
    let mut listed_hidden_auto = Listed::new(remote, project, summary(profile));
    listed_hidden_auto.automation = Some(meh_link::api::automations::ListedAutomation {
        id: meh_proto::id::AutomationId::made_at(1),
        run: meh_proto::id::AutomationRunId::made_at(2),
        owner: ThreadTarget::Space(space_a),
        promoted: false,
    });
    index.threads.insert(hidden_auto, listed_hidden_auto);

    let promoted_auto = ThreadId::made_at(114);
    let mut promoted_summary = summary(profile);
    promoted_summary.parent = Some(space_a_root);
    let mut listed_promoted_auto = Listed::new(remote, project, promoted_summary);
    listed_promoted_auto.automation = Some(meh_link::api::automations::ListedAutomation {
        id: meh_proto::id::AutomationId::made_at(1),
        run: meh_proto::id::AutomationRunId::made_at(3),
        owner: ThreadTarget::Space(space_a),
        promoted: true,
    });
    index.threads.insert(promoted_auto, listed_promoted_auto);

    let promoted_sandboxed_auto = ThreadId::made_at(115);
    let mut promoted_sandboxed_summary = summary(profile);
    promoted_sandboxed_summary.parent = Some(space_a_root);
    promoted_sandboxed_summary.is_sandboxed = true;
    let mut listed_promoted_sandboxed = Listed::new(remote, project, promoted_sandboxed_summary);
    listed_promoted_sandboxed.automation = Some(meh_link::api::automations::ListedAutomation {
        id: meh_proto::id::AutomationId::made_at(1),
        run: meh_proto::id::AutomationRunId::made_at(4),
        owner: ThreadTarget::Space(space_a),
        promoted: true,
    });
    index
        .threads
        .insert(promoted_sandboxed_auto, listed_promoted_sandboxed);

    let requests = |space: SpaceId, thread: ThreadId| -> [WorkerRequest; 3] {
        [
            worker_rpc::ReadSpaceContext {
                space,
                thread,
                memory_offset: None,
                memory_limit: None,
            }
            .into(),
            worker_rpc::ReadSpaceFile {
                space,
                thread,
                path: "notes.md".into(),
                offset: None,
                limit: None,
            }
            .into(),
            worker_rpc::UpdateSpace {
                space,
                thread,
                name: Some("Renamed".into()),
                brief: None,
                link_projects: Default::default(),
                unlink_projects: Default::default(),
                icon: None,
            }
            .into(),
        ]
    };

    for (device, thread) in [
        (owner, space_a_root),
        (owner, child_on_owner),
        (remote, child_on_remote),
        (third, grandchild_on_third),
        (remote, promoted_auto),
    ] {
        for req in requests(space_a, thread) {
            assert!(
                authorization::may_ask(&index, device, &req).is_ok(),
                "expected allow for device={device} thread={thread} req={req:?}"
            );
        }
    }

    for (device, thread, expected_err) in [
        (remote, sandboxed_child, "sandboxed"),
        (remote, hidden_auto, "unattended"),
        (remote, promoted_sandboxed_auto, "sandboxed"),
    ] {
        let [read_ctx, read_file, update] = requests(space_a, thread);
        for req in [read_ctx, read_file] {
            assert!(
                authorization::may_ask(&index, device, &req).is_ok(),
                "expected read allow for device={device} thread={thread} req={req:?}"
            );
        }
        let err = authorization::may_ask(&index, device, &update)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains(expected_err),
            "expected {expected_err:?} in {err:?} for thread={thread}"
        );
    }

    for (device, space, thread, why) in [
        (remote, space_a, space_a_root, "remote spoofing space root"),
        (
            owner,
            space_a,
            child_on_remote,
            "owner spoofing remote child",
        ),
        (
            owner,
            space_a,
            unrelated_project,
            "unrelated project thread",
        ),
        (
            remote,
            space_a,
            unrelated_project_child,
            "subthread of unrelated project",
        ),
        (owner, space_a, unrelated_chat, "unrelated chat thread"),
        (
            remote,
            space_a,
            unrelated_chat_child,
            "subthread of unrelated chat",
        ),
        (
            remote,
            space_a,
            space_b_child,
            "subthread of a different space",
        ),
        (remote, space_a, detached_child, "detached former subthread"),
        (owner, deleting_space, deleting_root, "deleting space"),
        (
            other_group_device,
            space_a,
            child_on_remote,
            "device in another group",
        ),
    ] {
        for req in requests(space, thread) {
            assert!(
                authorization::may_ask(&index, device, &req).is_err(),
                "expected reject ({why}) for req={req:?}"
            );
        }
    }

    let missing_space = SpaceId::made_at(999);
    let oracle_errors: Vec<String> = [missing_space, space_a, deleting_space]
        .into_iter()
        .map(|s| {
            authorization::may_ask(
                &index,
                other_group_device,
                &worker_rpc::ReadSpaceContext {
                    space: s,
                    thread: child_on_remote,
                    memory_offset: None,
                    memory_limit: None,
                }
                .into(),
            )
            .unwrap_err()
            .to_string()
        })
        .collect();
    assert_eq!(oracle_errors[0], oracle_errors[1]);
    assert_eq!(oracle_errors[1], oracle_errors[2]);
}

#[test]
fn global_artifact_authorization_rules() {
    use meh_link::api::{
        artifacts::{
            CreateArtifactRequest, ManageArtifactAction, WorkerListArtifactsRequest,
            WorkerManageArtifactRequest, WorkerMutateArtifactStateRequest,
            WorkerReadArtifactRequest,
        },
        automations::ListedAutomation,
        devices::WorkerInfo,
        worker_rpc,
    };
    use meh_proto::{
        artifact::{ArtifactKind, ArtifactScope, ArtifactSummary, INDEX_HTML, StateMutation},
        id::{ArtifactId, AutomationId, AutomationRunId},
    };
    use std::collections::BTreeMap;

    let mut index = Index::default();
    let profile = ProfileId::made_at(1);
    let project = ProjectId::made_at(2);
    let worker_global = DeviceId::made_at(10);
    let worker_grouped = DeviceId::made_at(11);
    let worker_old = DeviceId::made_at(12);

    let thread_ok = ThreadId::made_at(30);
    let thread_grouped = ThreadId::made_at(31);
    let thread_old = ThreadId::made_at(32);
    let thread_sandboxed = ThreadId::made_at(33);
    let thread_auto = ThreadId::made_at(34);

    let mut ok_info = WorkerInfo::default();
    ok_info.threads.knows_global_artifacts = true;
    index.workers.insert(worker_global, ok_info.clone());
    index.workers.insert(worker_grouped, ok_info);
    index.workers.insert(worker_old, WorkerInfo::default());
    index.state.devices.insert(
        worker_global,
        Device::new(
            "Global".into(),
            DeviceKind::Computer,
            DeviceKey::generate().public(),
        ),
    );
    index.state.devices.insert(
        worker_grouped,
        Device {
            group: Some("Work".into()),
            ..Device::new(
                "Grouped".into(),
                DeviceKind::Computer,
                DeviceKey::generate().public(),
            )
        },
    );
    index.state.projects.insert(project, Default::default());

    index.threads.insert(
        thread_ok,
        Listed::new(worker_global, project, summary(profile)),
    );
    index.threads.insert(
        thread_grouped,
        Listed::new(worker_grouped, project, summary(profile)),
    );
    index.threads.insert(
        thread_old,
        Listed::new(worker_old, project, summary(profile)),
    );

    let mut sb = summary(profile);
    sb.is_sandboxed = true;
    index
        .threads
        .insert(thread_sandboxed, Listed::new(worker_global, project, sb));

    let mut listed_auto = Listed::new(worker_global, project, summary(profile));
    listed_auto.automation = Some(ListedAutomation {
        id: AutomationId::made_at(50),
        run: AutomationRunId::made_at(51),
        owner: project.into(),
        promoted: false,
    });
    index.threads.insert(thread_auto, listed_auto);

    let global_id = ArtifactId::made_at(40);
    let thread_art_id = ArtifactId::made_at(41);
    let tainted_art_id = ArtifactId::made_at(42);
    let make_summary = |id, scope, is_sandboxed| ArtifactSummary {
        id,
        kind: ArtifactKind::Widget,
        scope,
        name: "Art".into(),
        icon: None,
        latest_version: 1,
        state_schema_version: 1,
        state_rev: 0,
        has_errors: false,
        is_sandboxed,
        created_at_ms: 1,
        updated_at_ms: 1,
        archived_at_ms: None,
    };
    index.artifacts.insert(
        global_id,
        make_summary(global_id, ArtifactScope::Global, false),
    );
    index.artifacts.insert(
        thread_art_id,
        make_summary(thread_art_id, ArtifactScope::Thread(thread_ok), false),
    );
    index.artifacts.insert(
        tainted_art_id,
        make_summary(tainted_art_id, ArtifactScope::Thread(thread_ok), true),
    );

    let read_global = |thread| -> WorkerRequest {
        worker_rpc::ReadArtifact {
            request: WorkerReadArtifactRequest {
                thread,
                artifact: global_id,
                version: None,
                include_files: vec![],
                include_state: false,
                include_diagnostics: false,
            },
        }
        .into()
    };
    let list_global = |thread| -> WorkerRequest {
        worker_rpc::ListArtifacts {
            request: WorkerListArtifactsRequest {
                thread,
                scope: Some(ArtifactScope::Global),
                query: None,
                include_archived: false,
                limit: None,
            },
        }
        .into()
    };
    let create_global = |thread| -> WorkerRequest {
        worker_rpc::CreateArtifact {
            request: Box::new(CreateArtifactRequest {
                thread,
                scope: ArtifactScope::Global,
                kind: ArtifactKind::Widget,
                name: "G".into(),
                icon: None,
                files: BTreeMap::from([(
                    INDEX_HTML.into(),
                    meh_link::pairing::Bytes(b"x".to_vec()),
                )]),
                initial_state: None,
                idempotency_key: None,
            }),
        }
        .into()
    };
    let mutate_global = |thread| -> WorkerRequest {
        worker_rpc::MutateArtifactState {
            request: Box::new(WorkerMutateArtifactStateRequest {
                thread,
                artifact: global_id,
                mutation: StateMutation {
                    operation_id: "op".into(),
                    base_state_rev: 0,
                    base_content_version: Some(1),
                    state_schema_version: 1,
                    ops: vec![],
                },
            }),
        }
        .into()
    };
    let promote_to_global = |thread, artifact| -> WorkerRequest {
        worker_rpc::ManageArtifact {
            request: WorkerManageArtifactRequest {
                thread,
                artifact,
                action: ManageArtifactAction::Promote {
                    target: ArtifactScope::Global,
                },
            },
        }
        .into()
    };

    assert!(authorization::may_ask(&index, worker_global, &read_global(thread_ok)).is_ok());
    assert!(authorization::may_ask(&index, worker_global, &list_global(thread_ok)).is_ok());
    assert!(authorization::may_ask(&index, worker_global, &create_global(thread_ok)).is_ok());
    assert!(
        authorization::may_ask(
            &index,
            worker_global,
            &promote_to_global(thread_ok, thread_art_id)
        )
        .is_ok()
    );
    assert!(
        authorization::may_ask(
            &index,
            worker_global,
            &promote_to_global(thread_ok, tainted_art_id)
        )
        .is_err()
    );

    assert!(authorization::may_ask(&index, worker_grouped, &read_global(thread_grouped)).is_err());
    assert!(authorization::may_ask(&index, worker_old, &read_global(thread_old)).is_err());
    assert!(authorization::may_ask(&index, worker_global, &read_global(thread_sandboxed)).is_err());

    assert!(authorization::may_ask(&index, worker_global, &read_global(thread_auto)).is_ok());
    assert!(authorization::may_ask(&index, worker_global, &list_global(thread_auto)).is_ok());
    assert!(authorization::may_ask(&index, worker_global, &mutate_global(thread_auto)).is_ok());
    assert!(authorization::may_ask(&index, worker_global, &create_global(thread_auto)).is_err());
    assert!(
        authorization::may_ask(
            &index,
            worker_global,
            &promote_to_global(thread_auto, global_id)
        )
        .is_err()
    );

    let grouped_project = ProjectId::made_at(60);
    let thread_grouped_project = ThreadId::made_at(61);
    index.state.projects.insert(
        grouped_project,
        Project {
            group: Some("Work".into()),
            ..Project::default()
        },
    );
    index.threads.insert(
        thread_grouped_project,
        Listed::new(worker_global, grouped_project, summary(profile)),
    );
    assert!(
        authorization::may_ask(&index, worker_global, &read_global(thread_grouped_project))
            .is_err()
    );
    assert!(
        authorization::may_ask(
            &index,
            worker_global,
            &create_global(thread_grouped_project)
        )
        .is_err()
    );
}
