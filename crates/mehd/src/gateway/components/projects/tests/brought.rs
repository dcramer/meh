use super::*;
use meh_link::api::ProjectsThere;

#[test]
fn a_project_brought_later_never_says_its_remote_not_even_after_a_restart() {
    let office = Office::new();
    let id = ProjectId::made_at(2);
    let (gateway, worker) = (office.gateway(), &office.worker);
    worker.reports(gateway, hello([]));
    let mut brings = hello([(id, repository("api", Some(API)))]);
    if let Report::Hello { info, .. } = &mut brings {
        info.projects = ProjectsThere {
            remotes: [(id, API.to_owned())].into(),
            ..ProjectsThere::default()
        };
    }
    worker.reports(gateway, brings.clone());
    assert_eq!(office.projects()[&id].remote, None);

    let again = office.bench.opened_again();
    let (link, _orders) = again.link(worker.id);
    again.report(worker.id, link, vec![brings]).unwrap();
    let its = &again.index().state.projects[&id];
    assert_eq!((its.name.as_str(), &its.remote), ("api", &None));
}

#[test]
fn the_gateways_own_device_can_bring_its_history_at_any_time() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let own = gateway.id();
    let (link, _orders) = gateway.link(own);
    gateway.report(own, link, vec![hello([])]).unwrap();
    let (api, chats) = (ProjectId::made_at(1), ProjectId::made_at(2));
    let for_chats = KnownProject {
        is_for_chats: true,
        ..repository("Chats", Some("https://github.com/acme/web"))
    };
    let brings = hello([(api, repository("api", Some(API))), (chats, for_chats)]);
    gateway.report(own, link, vec![brings]).unwrap();
    let projects = gateway.index().state.projects;
    assert_eq!(projects[&api].remote.as_deref(), Some(API));
    assert_eq!(projects[&chats].remote, None);
}
