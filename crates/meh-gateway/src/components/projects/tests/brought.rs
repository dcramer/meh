use super::{super::adding::add_project, *};
use crate::{Keep, While};
use meh_link::api::ProjectsThere;
use meh_proto::id::{ProfileId, ThreadId};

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
        "https://github.com:443/acme/api",
        "https://github.com./acme/api.GIT",
        "ssh://git@github.com:22/acme/old",
        "git@github.com:/acme/old.git",
    ] {
        office.says(id, said);
        assert_eq!(office.remote(id), None, "{said}");
    }
    let elsewhere = "https://git.acme.dev:8443/acme/api.git";
    let on_each_device = ["/srv/api", "http://127.0.0.1:3000/acme/api"];
    for (at_ms, remote) in (5..).zip([elsewhere].into_iter().chain(on_each_device)) {
        office.has(ProjectId::made_at(at_ms), at(Some(remote), Some("Home")));
    }
    for said in [
        elsewhere,
        "git@git.acme.dev:Acme/API",
        "ssh://git@git.acme.dev:22/acme/api",
        "https://git.acme.dev/acme/api",
        "https://git.acme.dev.:443/acme/api.GIT",
    ] {
        office.says(id, said);
        assert_eq!(office.remote(id), None, "{said}");
    }
    let nobodys = [
        "https://github.com/acme/web",
        "https://git.acme.dev/acme/web",
    ];
    for (at_ms, said) in (8..).zip(on_each_device.into_iter().chain(nobodys)) {
        let id = ProjectId::made_at(at_ms);
        office.has(id, at(None, Some("Work")));
        office.says(id, said);
        assert_eq!(office.remote(id).as_deref(), Some(said));
    }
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
fn a_project_brought_later_never_says_its_remote_not_even_once_its_device_is_gone() {
    let office = Office::new();
    let id = ProjectId::made_at(2);
    let worker = &office.worker;
    worker.reports(office.gateway(), hello([]));
    worker.reports(office.gateway(), hello([(id, repository("api", None))]));
    let gone = |state: &mut Settings| state.remove_device(worker.id);
    office.bench.edits(gone).unwrap();

    let again = office.bench.opened_again();
    for gateway in [office.gateway(), &again] {
        let core = gateway.core();
        assert_eq!(core.parts.projects.brought_by(), &[(id, None)].into());
    }
    let other = Worker::joins(&again, 3);
    let mut says = hello([(id, repository("api", Some(API)))]);
    if let Report::Hello { info, .. } = &mut says {
        info.projects = there(&[(id, API)]);
    }
    other.reports(&again, says);
    assert_eq!(again.index().state.projects[&id].remote, None);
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
    let state = gateway.index().state;
    assert_eq!(state.projects[&api].remote.as_deref(), Some(API));
    assert!(!state.projects.contains_key(&chats));
    assert!(state.chats.contains_key(&ChatId::from_project(chats)));
}

#[test]
fn a_projects_id_is_never_that_of_a_chat() {
    let office = Office::new();
    let gateway = office.gateway();
    let chat = ChatId::made_at(9);
    let edited = office.bench.edits(|state| {
        state.chats.insert(chat, ChatRoom::default());
    });
    edited.unwrap();
    let id = chat.as_project();
    let brings = hello([(id, repository("api", Some(API)))]);
    office.worker.reports(gateway, brings);
    assert!(!office.projects().contains_key(&id));

    let caller = office.caller();
    let from = AddProjectFrom::Remote { remote: API.into() };
    let asked = AddProject { project: id, from };
    let refused = at_once(add_project(gateway.clone(), caller, asked)).unwrap_err();
    assert!(
        refused.to_string().contains("a chat has that project's ID"),
        "{refused}"
    );
    assert!(gateway.index().state.chats.contains_key(&chat));
}

#[test]
fn a_chat_brought_by_a_device_is_in_its_group_and_never_replaces_a_project() {
    let office = Office::new();
    office.is_in("Work");
    let (chat, real) = (ChatId::made_at(4), ProjectId::made_at(5));
    office.has(real, at(None, None));
    let thread = |at| (ThreadId::made_at(at), summary(ProfileId::made_at(1)));
    let [(one, its), (two, other)] = [1, 2].map(thread);
    let mut says = hello([]);
    if let Report::Hello { threads, .. } = &mut says {
        threads.insert(one, (chat.into(), its));
        threads.insert(two, (ChatId::from_project(real).into(), other));
    }
    office.worker.reports(office.gateway(), says);
    let state = office.gateway().index().state;
    assert_eq!(state.chats[&chat].group.as_deref(), Some("Work"));
    assert!(!state.chats.contains_key(&ChatId::from_project(real)));
    assert_eq!(state.projects[&real], at(None, None));
}

fn cant_be_read(office: &Office, change: &str) -> Gateway {
    let database = rusqlite::Connection::open(office.bench.database()).unwrap();
    assert_eq!(database.execute(change, []).unwrap(), 1);
    office.bench.opened_again()
}

#[test]
fn a_device_whose_row_cant_be_read_isnt_new() {
    let office = Office::new();
    office.worker.reports(office.gateway(), hello([]));
    let its = office.worker.id;
    let change = format!("UPDATE workers SET info = '{{' WHERE id = '{its}'");
    let again = cant_be_read(&office, &change);
    let (link, _orders) = again.link(its);
    let id = ProjectId::made_at(2);
    let mut brings = hello([(id, repository("api", Some(API)))]);
    if let Report::Hello { info, .. } = &mut brings {
        info.projects = there(&[(id, API)]);
    }
    again.report(its, link, vec![brings]).unwrap();
    assert_eq!(again.index().state.projects[&id].remote, None);
}

#[test]
fn nobody_says_the_repository_of_a_project_when_it_cant_be_read_where_it_was_made() {
    let office = Office::new();
    let id = ProjectId::made_at(1);
    office.has(id, at(None, None));
    let made = |step: &mut Step| store::was_made_on(step, id, office.worker.id);
    let mut core = office.gateway().core();
    core.save(While::ItMoves, Keep::Soon, made).unwrap();
    drop(core);
    let change = "UPDATE kept SET held = '{' WHERE kind = 'made_on'";
    let again = cant_be_read(&office, change);
    let other = Worker::joins(&again, 3);
    let info = WorkerInfo {
        projects: there(&[(id, API)]),
        ..WorkerInfo::default()
    };
    other.reports(&again, Report::Info { info });
    assert_eq!(again.index().state.projects[&id].remote, None);
}
