use super::*;
use meh_link::{
    api::WorkerInfo,
    keys::DeviceKey,
    pairing::DeviceKind,
    shared::{Device, Project},
};
use meh_proto::id::ThreadId;

struct Office {
    index: Index,
    worker: DeviceId,
}

fn as_is(name: &str) -> String {
    name.to_owned()
}

impl Office {
    fn new() -> Self {
        let worker = DeviceId::made_at(1);
        let key = DeviceKey::generate().public();
        let device = Device::new("gpu-01".into(), DeviceKind::Computer, key);
        let mut index = Index::default();
        index.state.devices.insert(worker, device);
        Self { index, worker }
    }

    fn has(&mut self, remote: &str, group: Option<&str>) -> ProjectId {
        let id = ProjectId::made_at(1);
        let project = Project {
            remote: Some(remote.to_owned()),
            group: group.map(str::to_owned),
            ..Project::default()
        };
        self.index.state.projects.insert(id, project);
        id
    }

    fn is_in(&mut self, group: Option<&str>) {
        let devices = &mut self.index.state.devices;
        devices.get_mut(&self.worker).unwrap().group = group.map(str::to_owned);
    }

    fn works_on(&self, repository: &str) -> bool {
        works_on(&self.index, self.worker, repository)
    }

    fn knows(&self, id: &str, from: &str) -> bool {
        let pr = pr(from);
        let state = &self.index.state;
        knows_its_pr(state, self.worker, &id.parse().unwrap(), &pr, as_is)
    }
}

fn pr(from: &str) -> PrDetail {
    let pr = serde_json::json!({
        "number": 482, "url": "https://github.com/acme/api/pull/482", "title": "Fix it",
        "branch": "meh/fix-it", "state": "open", "checks": [], "reviews": [], "comments": [],
        "mergeable": "yes", "changes_requested": false, "from": from,
    });
    serde_json::from_value(pr).unwrap()
}

#[test]
fn a_device_has_only_the_repositories_of_projects_its_for() {
    let mut office = Office::new();
    office.has("git@github.com:Acme/api.git", None);
    office.has("https://github.com/acme/home", Some("Home"));
    office.has("https://git.example/acme/elsewhere", Some("Home"));
    let all: BTreeSet<_> = repositories_for(&office.index.state, office.worker)
        .into_iter()
        .collect();
    let both = ["Acme/api", "acme/home"].map(str::to_owned);
    assert_eq!(all, both.into(), "it's in no group");
    assert!(office.works_on("acme/API") && office.works_on("acme/home"));
    for other in ["acme/elsewhere", "acme/web", ""] {
        assert!(!office.works_on(other), "{other}");
    }
    office.is_in(Some("Work"));
    office.has("https://github.com/acme/work", Some("Work"));
    assert_eq!(
        repositories_for(&office.index.state, office.worker),
        ["acme/work"]
    );
    office.is_in(Some("Home"));
    assert_eq!(
        repositories_for(&office.index.state, office.worker),
        ["acme/home"]
    );
    assert!(office.works_on("acme/home") && !office.works_on("acme/api"));
    let nobody = DeviceId::made_at(2);
    assert!(repositories_for(&office.index.state, nobody).is_empty());
    assert!(!works_on(&office.index, nobody, "acme/api"));
}

#[test]
fn a_device_sees_a_pull_request_into_or_from_its_repositories() {
    let mut office = Office::new();
    office.is_in(Some("Work"));
    office.has("https://github.com/acme/api", Some("Work"));
    office.has("https://github.com/acme/home", Some("Home"));
    assert!(office.knows("acme/api#482", "someone/api"));
    assert!(office.knows("other/api#482", "Acme/API"), "from its fork");
    assert!(!office.knows("acme/web#482", "acme/web"));
    assert!(!office.knows("acme/home#482", "acme/home"));
    assert!(!office.knows("acme/web#482", ""), "its fork is gone");
}

#[test]
fn a_repository_thats_renamed_goes_by_both_names() {
    let its = ["acme/before".to_owned()];
    let now = |name: &str| name.replace("before", "api");
    for name in ["acme/before", "ACME/api"] {
        assert!(is_among(&its, &[name], now), "{name}");
    }
    assert!(!is_among(&its, &["acme/api"], as_is), "nobody knows yet");
    assert!(!is_among(&its, &["acme/web"], now));
}

#[test]
fn a_repository_of_another_group_is_only_for_others() {
    let mut office = Office::new();
    office.is_in(Some("Work"));
    office.has("https://github.com/acme/api", Some("Work"));
    office.has("https://github.com/acme/before", Some("Home"));
    let is_it = |remote: &str, now: fn(&str) -> String| {
        is_only_for_others(&office.index.state, office.worker, remote, now)
    };
    assert!(is_it("git@github.com:Acme/Before.git", as_is));
    assert!(is_it("git@github.com:acme/after", |name| name
        .replace("before", "after")));
    for not in ["https://github.com/acme/api", "https://github.com/acme/web"] {
        assert!(!is_it(not, as_is), "{not}");
    }
}

#[test]
fn a_device_pushes_only_the_branches_of_its_threads() {
    let mut office = Office::new();
    let other = DeviceId::made_at(2);
    for (worker, branches) in [
        (office.worker, &["meh/fix-it", "main"][..]),
        (other, &["meh/theirs"]),
    ] {
        let mut info = WorkerInfo::default();
        let its = branches.iter().map(|name| (*name).to_owned());
        info.threads.branches = its.map(|name| (ThreadId::made_at(1), name)).collect();
        office.index.workers.insert(worker, info);
    }
    let may = |worker, names: &[&str]| {
        let names: Vec<_> = names.iter().map(|name| (*name).to_owned()).collect();
        may_push(&office.index, worker, &names)
    };
    let its = "refs/heads/meh/fix-it";
    assert!(may(office.worker, &[its]));
    for wrong in [
        "refs/heads/main",
        "refs/heads/meh/theirs",
        "refs/heads/meh/new",
        "refs/tags/meh/fix-it",
        "meh/fix-it",
    ] {
        assert!(!may(office.worker, &[wrong]), "{wrong}");
        assert!(!may(office.worker, &[its, wrong]), "with {wrong}");
    }
    assert!(!may(other, &[its]));
    assert!(!may(DeviceId::made_at(3), &[its]));
}
