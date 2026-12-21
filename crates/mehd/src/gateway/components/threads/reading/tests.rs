use super::*;
use crate::gateway::bench::{Bench, Laptop, Worker, summary};
use meh_link::api::{Report, Scope, WorkerInfo};
use meh_proto::{
    event::Archived,
    id::{ProfileId, ProjectId},
};

#[tokio::test]
async fn an_old_thread_isnt_on_the_list_but_can_be_found_and_asked_for() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let worker = Worker::joins(gateway, 2);
    let app = Laptop::joins(gateway).id;
    let (old, below, new) = (
        ThreadId::made_at(1),
        ThreadId::made_at(2),
        ThreadId::made_at(3),
    );
    let (project, profile) = (ProjectId::made_at(1), ProfileId::made_at(1));
    let called = |title: &str| {
        let mut its = summary(profile);
        its.title = title.into();
        its
    };
    let is_old = |title, parent| {
        let mut its = called(title);
        (its.archived, its.archived_at_ms) = (Some(Archived::ByHand), Some(1));
        its.parent = parent;
        (project, its)
    };
    let all = [
        (old, is_old("Fix the login", None)),
        (below, is_old("Review the fix", Some(old))),
        (new, (project, called("Ship it"))),
    ];
    worker.reports(
        gateway,
        Report::Hello {
            info: WorkerInfo::default(),
            threads: all.into(),
            projects: Default::default(),
            profiles: Default::default(),
            there: Default::default(),
            parts: 0,
        },
    );
    let caller = || gateway.lets_in(app, &[Scope::Read]).unwrap();
    let list = gateway.with(|core| core.view().for_apps());
    assert_eq!(list.threads.keys().collect::<Vec<_>>(), [&new]);
    assert_eq!(gateway.index().threads.len(), 3);

    let titles = SearchTitles {
        words: "review".into(),
        project: None,
        limit: None,
    };
    let found = search_titles(gateway.clone(), caller(), titles);
    let found = found.await.unwrap().threads;
    assert_eq!(found.keys().collect::<Vec<_>>(), [&old, &below]);

    let asks = async |thread| {
        let asked = get_thread(gateway.clone(), caller(), GetThread { thread });
        asked.await
    };
    let family = asks(below).await.unwrap().threads;
    assert_eq!(family.keys().collect::<Vec<_>>(), [&old, &below]);
    let unknown = asks(ThreadId::made_at(4)).await;
    assert!(matches!(unknown, Err(GatewayError::NoThread)));
}
