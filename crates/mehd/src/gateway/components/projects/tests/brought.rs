use super::*;
use crate::gateway::{Keep, While};
use meh_link::api::ProjectsThere;

fn there(says: &[(ProjectId, &str)]) -> ProjectsThere {
    let remotes = says.iter().map(|(id, remote)| (*id, (*remote).to_owned()));
    ProjectsThere {
        remotes: remotes.collect(),
        ..ProjectsThere::default()
    }
}

impl Office {
    fn says(&self, project: ProjectId, remote: &str) {
        let info = WorkerInfo {
            projects: there(&[(project, remote)]),
            ..WorkerInfo::default()
        };
        self.worker.reports(self.gateway(), Report::Info { info });
    }

    fn remote(&self, project: ProjectId) -> Option<String> {
        self.projects()[&project].remote.clone()
    }
}

#[test]
fn a_device_says_once_which_repository_its_project_has() {
    let office = Office::new();
    office.is_in("Work");
    let id = ProjectId::made_at(1);
    office.has(id, at(None, Some("Work")));
    let knows = hello([(id, repository("api", Some(API)))]);
    office.worker.reports(office.gateway(), knows);
    assert_eq!(office.remote(id), None, "it knows one, and says none");
    office.says(id, API);
    assert_eq!(office.remote(id).as_deref(), Some(API));
    office.says(id, "https://github.com/acme/web");
    assert_eq!(office.remote(id).as_deref(), Some(API));
    let theirs = ProjectId::made_at(2);
    office.has(theirs, at(None, Some("Home")));
    office.says(theirs, API);
    assert_eq!(office.remote(theirs), None);
}

#[test]
fn only_the_device_a_project_was_made_on_says_its_repository() {
    let office = Office::new();
    let id = ProjectId::made_at(1);
    office.has(id, at(None, None));
    let other = Worker::joins(office.gateway(), 3);
    let made = |on| {
        let mut core = office.gateway().core();
        let made = |step: &mut Step| store::was_made_on(step, id, on);
        core.save(While::ItMoves, Keep::Soon, made).unwrap();
    };
    made(other.id);
    office.says(id, API);
    assert_eq!(office.remote(id), None);
    made(office.worker.id);
    office.says(id, API);
    assert_eq!(office.remote(id).as_deref(), Some(API));
}

#[test]
fn another_groups_repository_isnt_believed_under_any_name() {
    let office = Office::new();
    office.is_in("Work");
    let (id, before, after) = (
        ProjectId::made_at(1),
        ProjectId::made_at(2),
        ProjectId::made_at(3),
    );
    office.has(id, at(None, Some("Work")));
    let theirs = [
        (before, "https://github.com/acme/before"),
        (after, "ssh+git://git@github.com/acme/new"),
        (ProjectId::made_at(4), API),
    ];
    for (theirs, remote) in theirs {
        office.has(theirs, at(Some(remote), Some("Home")));
    }
    let github = office.gateway().core().view().github().clone();
    github.is_now_called("acme/before", "acme/after");
    github.is_now_called("acme/old", "acme/new");
    for said in [
        API,
        "git@github.com:Acme/API.git",
        "ssh://git@github.com/acme/api/",
        "https://github.com/acme/BEFORE",
        "https://github.com/acme/after",
        "https://github.com/acme/OLD",
        "git@github.com:acme/new",
    ] {
        office.says(id, said);
        assert_eq!(office.remote(id), None, "{said}");
    }
    office.says(id, "https://github.com/acme/web");
    assert!(office.remote(id).is_some(), "nobody has that one");
}

#[test]
fn an_address_that_only_ends_like_one_on_github_is_no_repository_there() {
    let office = Office::new();
    office.is_in("Work");
    let id = ProjectId::made_at(1);
    office.has(id, at(None, Some("Work")));
    office.has(ProjectId::made_at(2), at(Some(API), Some("Home")));
    let elsewhere = "http://elsewhere.example/x@github.com/acme/api";
    office.says(id, elsewhere);
    let its = office.remote(id).unwrap();
    assert_eq!(its, elsewhere);
    assert_eq!(meh_proto::remote::github_repository(&its), None);
}

#[test]
fn a_device_brings_only_its_share_with_names_that_can_be_read() {
    let office = Office::new();
    let many = |from: u64| {
        let some = (0..400).map(move |at| ProjectId::made_at(from + at));
        hello(some.map(|id| (id, repository(" ap\u{200b}i ", None))))
    };
    office.worker.reports(office.gateway(), hello([]));
    office.worker.reports(office.gateway(), many(1));
    office.worker.reports(office.gateway(), many(1000));
    let projects = office.projects();
    assert_eq!(projects.len(), 500);
    assert!(projects.values().all(|its| its.name == "api"));
}

#[test]
fn removing_two_devices_at_once_forgets_what_was_made_on_both() {
    let office = Office::new();
    let other = Worker::joins(office.gateway(), 3);
    let both = [office.worker.id, other.id];
    for (at_ms, on) in [(1, both[0]), (2, both[1])] {
        let id = ProjectId::made_at(at_ms);
        office.has(id, at(None, None));
        let mut core = office.gateway().core();
        let made = |step: &mut Step| store::was_made_on(step, id, on);
        core.save(While::ItMoves, Keep::Soon, made).unwrap();
    }
    let left = |gateway: &Gateway| gateway.core().parts.projects.made_on().len();
    assert_eq!(left(&office.bench.opened_again()), 2);
    let gone = |state: &mut Settings| state.devices.retain(|id, _| !both.contains(id));
    office.bench.edits(gone).unwrap();
    assert_eq!(left(office.gateway()), 0);
    assert_eq!(left(&office.bench.opened_again()), 0);
}

#[test]
fn a_project_brought_later_never_says_its_remote_not_even_after_a_restart() {
    let office = Office::new();
    let id = ProjectId::made_at(2);
    let (gateway, worker) = (office.gateway(), &office.worker);
    worker.reports(gateway, hello([]));
    let mut brings = hello([(id, repository("api", Some(API)))]);
    if let Report::Hello { info, .. } = &mut brings {
        info.projects = there(&[(id, API)]);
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
