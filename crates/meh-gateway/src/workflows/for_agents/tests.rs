mod every_request;

use super::*;
use crate::test_harness::summary;
use meh_link::{
    api::agents::ModelsOf,
    keys::DeviceKey,
    pairing::{DeviceKind, Introduction},
    shared::Project,
};
use meh_proto::id::SpaceId;

#[test]
fn an_agents_default_is_a_model_that_its_own_device_has() {
    let mut index = Index::default();
    let (project, profile) = (ProjectId::made_at(1), ProfileId::made_at(1));
    let [laptop, gpu, older] = [1, 2, 3].map(DeviceId::made_at);
    let defaults = |index: &Index, asker| {
        let models = usable_models(index, asker, project, profile);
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
