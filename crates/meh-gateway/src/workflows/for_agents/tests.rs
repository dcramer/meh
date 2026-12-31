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
        artifact::{ArtifactKind, ArtifactSummary, INDEX_HTML, LegacyArtifactScope},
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

    let [t_proj, t_other, t_chat, t_space, t_space_sub] = [1, 2, 3, 4, 5].map(ThreadId::made_at);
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
    let mut sub_summary = summary(profile);
    sub_summary.parent = Some(t_space);
    index
        .threads
        .insert(t_space_sub, Listed::new(dev_b, proj_a, sub_summary));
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
    index.state.spaces = meh_link::api::spaces::refs(&index.spaces);

    let put_artifact = |index: &mut Index, seed: u64, owner: ThreadId| {
        let id = ArtifactId::made_at(seed);
        index.artifacts.insert(
            id,
            ArtifactSummary {
                id,
                kind: ArtifactKind::Widget,
                owner,
                owner_device: None,
                ownership_generation: 0,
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
    let art_proj_thread = put_artifact(&mut index, 10, t_proj);
    let art_other_thread = put_artifact(&mut index, 11, t_other);
    let art_chat_thread = put_artifact(&mut index, 12, t_chat);
    let art_space = put_artifact(&mut index, 13, t_space);

    let may = |dev, what: WorkerRequest| authorization::may_ask(&index, dev, &what).is_ok();
    let create = |thread, legacy_scope| -> WorkerRequest {
        worker_rpc::CreateArtifact {
            request: Box::new(CreateArtifactRequest {
                thread,
                kind: ArtifactKind::Widget,
                legacy_scope,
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
    let move_art = |thread, artifact, target| -> WorkerRequest {
        worker_rpc::ManageArtifact {
            request: WorkerManageArtifactRequest {
                thread,
                artifact,
                action: ManageArtifactAction::Move {
                    thread: target,
                    expected_generation: 0,
                },
            },
        }
        .into()
    };
    let legacy_promote = |thread, artifact, target| -> WorkerRequest {
        worker_rpc::ManageArtifact {
            request: WorkerManageArtifactRequest {
                thread,
                artifact,
                action: ManageArtifactAction::LegacyPromote { target },
            },
        }
        .into()
    };

    assert!(may(dev_a, create(t_proj, None)));
    assert!(!may(
        dev_a,
        create(t_proj, Some(LegacyArtifactScope::Project(proj_a)))
    ));
    assert!(!may(
        dev_a,
        create(t_proj, Some(LegacyArtifactScope::Global))
    ));
    assert!(!may(dev_b, create(t_proj, None)));

    assert!(may(dev_a, create(t_space, None)));
    assert!(may(dev_b, create(t_space_sub, None)));
    assert!(!may(dev_b, create(t_space, None)));

    assert!(may(dev_a, read(t_proj, art_proj_thread)));
    assert!(!may(dev_a, read(t_proj, art_other_thread)));
    assert!(!may(dev_a, read(t_proj, art_space)));
    assert!(may(dev_a, read(t_space, art_space)));
    assert!(may(dev_b, read(t_space_sub, art_space)));
    assert!(!may(dev_a, read(t_chat, art_space)));
    assert!(may(dev_a, read(t_chat, art_chat_thread)));

    assert!(
        !may(dev_a, move_art(t_proj, art_proj_thread, t_space)),
        "Move is human-only in v1"
    );
    assert!(!may(
        dev_a,
        legacy_promote(
            t_proj,
            art_proj_thread,
            LegacyArtifactScope::Project(proj_a)
        )
    ));
    assert!(!may(
        dev_a,
        legacy_promote(t_space, art_space, LegacyArtifactScope::Global)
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
fn thread_owned_artifact_sandbox_automation_and_legacy_scope_rules() {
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
        artifact::{ArtifactKind, ArtifactSummary, INDEX_HTML, LegacyArtifactScope, StateMutation},
        id::{ArtifactId, AutomationId, AutomationRunId},
    };
    use std::collections::BTreeMap;

    let mut index = Index::default();
    let profile = ProfileId::made_at(1);
    let project = ProjectId::made_at(2);
    let worker = DeviceId::made_at(10);

    let root_thread = ThreadId::made_at(30);
    let sandboxed_child = ThreadId::made_at(33);
    let auto_run_1 = ThreadId::made_at(34);
    let auto_run_2 = ThreadId::made_at(35);
    let other_auto_run = ThreadId::made_at(36);

    index.workers.insert(worker, WorkerInfo::default());
    index.state.devices.insert(
        worker,
        Device::new(
            "Worker".into(),
            DeviceKind::Computer,
            DeviceKey::generate().public(),
        ),
    );
    index.state.projects.insert(project, Default::default());

    index
        .threads
        .insert(root_thread, Listed::new(worker, project, summary(profile)));

    let mut sb = summary(profile);
    sb.parent = Some(root_thread);
    sb.is_sandboxed = true;
    index
        .threads
        .insert(sandboxed_child, Listed::new(worker, project, sb));

    let auto_id = AutomationId::made_at(50);
    let mut run_1 = Listed::new(worker, project, summary(profile));
    run_1.automation = Some(ListedAutomation {
        id: auto_id,
        run: AutomationRunId::made_at(51),
        owner: project.into(),
        promoted: false,
    });
    index.threads.insert(auto_run_1, run_1);

    let mut run_2 = Listed::new(worker, project, summary(profile));
    run_2.automation = Some(ListedAutomation {
        id: auto_id,
        run: AutomationRunId::made_at(52),
        owner: project.into(),
        promoted: false,
    });
    index.threads.insert(auto_run_2, run_2);

    let mut other_run = Listed::new(worker, project, summary(profile));
    other_run.automation = Some(ListedAutomation {
        id: AutomationId::made_at(60),
        run: AutomationRunId::made_at(61),
        owner: project.into(),
        promoted: false,
    });
    index.threads.insert(other_auto_run, other_run);

    let clean_art = ArtifactId::made_at(41);
    let tainted_art = ArtifactId::made_at(42);
    let auto_art = ArtifactId::made_at(43);
    let make_summary = |id, owner, is_sandboxed| ArtifactSummary {
        id,
        kind: ArtifactKind::Widget,
        owner,
        owner_device: None,
        ownership_generation: 0,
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
    index
        .artifacts
        .insert(clean_art, make_summary(clean_art, root_thread, false));
    index
        .artifacts
        .insert(tainted_art, make_summary(tainted_art, root_thread, true));
    index
        .artifacts
        .insert(auto_art, make_summary(auto_art, auto_run_1, false));

    let read_art = |thread, artifact| -> WorkerRequest {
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
    let mutate_art = |thread, artifact| -> WorkerRequest {
        worker_rpc::MutateArtifactState {
            request: Box::new(WorkerMutateArtifactStateRequest {
                thread,
                artifact,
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
    let create_legacy_global = |thread| -> WorkerRequest {
        worker_rpc::CreateArtifact {
            request: Box::new(CreateArtifactRequest {
                thread,
                legacy_scope: Some(LegacyArtifactScope::Global),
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
    let legacy_promote = |thread, artifact| -> WorkerRequest {
        worker_rpc::ManageArtifact {
            request: WorkerManageArtifactRequest {
                thread,
                artifact,
                action: ManageArtifactAction::LegacyPromote {
                    target: LegacyArtifactScope::Global,
                },
            },
        }
        .into()
    };

    assert!(
        authorization::may_ask(&index, worker, &read_art(sandboxed_child, tainted_art)).is_ok()
    );
    assert!(
        authorization::may_ask(&index, worker, &mutate_art(sandboxed_child, tainted_art)).is_ok()
    );
    assert!(authorization::may_ask(&index, worker, &read_art(sandboxed_child, clean_art)).is_err());
    assert!(
        authorization::may_ask(&index, worker, &mutate_art(sandboxed_child, clean_art)).is_err()
    );

    assert!(authorization::may_ask(&index, worker, &read_art(auto_run_2, auto_art)).is_ok());
    assert!(authorization::may_ask(&index, worker, &mutate_art(auto_run_2, auto_art)).is_ok());
    assert!(authorization::may_ask(&index, worker, &read_art(other_auto_run, auto_art)).is_err());

    assert!(authorization::may_ask(&index, worker, &create_legacy_global(root_thread)).is_err());
    assert!(
        authorization::may_list_artifacts(
            &index,
            worker,
            &WorkerListArtifactsRequest {
                thread: root_thread,
                legacy_scope: Some(LegacyArtifactScope::Global),
                query: None,
                include_archived: false,
                limit: None,
            },
        )
        .unwrap()
        .is_empty()
    );
    assert!(
        authorization::may_ask(&index, worker, &legacy_promote(root_thread, clean_art)).is_err()
    );

    let deleting_space = SpaceId::made_at(70);
    let deleting_space_thread = ThreadId::made_at(71);
    let adopted_sub = ThreadId::made_at(72);
    let adopted_art = ArtifactId::made_at(73);
    index.spaces.insert(
        deleting_space,
        meh_link::api::SpaceSummary {
            thread_id: deleting_space_thread,
            owner_device_id: worker,
            name: "Closing".into(),
            group: None,
            icon: None,
            linked_projects: Default::default(),
            inputs_rev: 1,
            has_begun: true,
            unavailable: false,
            deleting: true,
            memory_hash: None,
            files_rev: 0,
        },
    );
    index.state.spaces = meh_link::api::spaces::refs(&index.spaces);
    index.threads.insert(
        deleting_space_thread,
        Listed::new(worker, deleting_space, summary(profile)),
    );
    let mut adopted_summary = summary(profile);
    adopted_summary.parent = Some(deleting_space_thread);
    index
        .threads
        .insert(adopted_sub, Listed::new(worker, project, adopted_summary));
    index
        .artifacts
        .insert(adopted_art, make_summary(adopted_art, adopted_sub, false));
    assert!(
        authorization::may_ask(&index, worker, &read_art(adopted_sub, adopted_art)).is_err(),
        "adopted subthread artifact under a deleting Space must be rejected"
    );
}
