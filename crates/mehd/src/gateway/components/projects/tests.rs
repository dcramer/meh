mod adding;
mod brought;
mod keys;
mod offers;
mod saying;

use super::*;
use crate::gateway::bench::{Bench, Laptop, Worker};
use meh_link::{
    api::{Report, Scope, SeenFolder, WorkerInfo},
    shared::Project,
};

const API: &str = "https://github.com/acme/api";

struct Office {
    bench: Bench,
    laptop: Laptop,
    worker: Worker,
}

impl Office {
    fn new() -> Self {
        let bench = Bench::new();
        let laptop = Laptop::joins(&bench.gateway);
        let worker = Worker::joins(&bench.gateway, 2);
        Self {
            bench,
            laptop,
            worker,
        }
    }

    fn gateway(&self) -> &Gateway {
        &self.bench.gateway
    }

    fn caller(&self) -> Caller {
        let scopes = [Scope::Admin];
        self.gateway().lets_in(self.laptop.id, &scopes).unwrap()
    }

    fn projects(&self) -> BTreeMap<ProjectId, Project> {
        self.gateway().index().state.projects
    }

    fn has(&self, id: ProjectId, project: Project) {
        let add = |state: &mut Settings| drop(state.projects.insert(id, project));
        self.bench.edits(add).unwrap();
    }

    fn is_in(&self, group: &str) {
        self.is_in_group(self.worker.id, group);
    }

    fn is_in_group(&self, device: DeviceId, group: &str) {
        self.moves(device, Some(group.into()));
    }

    fn is_in_no_group(&self) {
        self.moves(self.worker.id, None);
    }

    fn moves(&self, device: DeviceId, group: Option<String>) {
        let edit = |state: &mut Settings| {
            state.devices.get_mut(&device).unwrap().group = group;
        };
        self.bench.edits(edit).unwrap();
    }
}

fn at(remote: Option<&str>, group: Option<&str>) -> Project {
    Project {
        name: "api".into(),
        remote: remote.map(str::to_owned),
        group: group.map(str::to_owned),
        ..Project::default()
    }
}

fn repository(name: &str, remote: Option<&str>) -> KnownProject {
    KnownProject {
        name: name.into(),
        remote: remote.map(str::to_owned),
        is_for_chats: false,
    }
}

fn hello(projects: impl IntoIterator<Item = (ProjectId, KnownProject)>) -> Report {
    Report::Hello {
        info: WorkerInfo::default(),
        threads: BTreeMap::new(),
        projects: projects.into_iter().collect(),
        profiles: BTreeMap::new(),
    }
}

#[test]
fn a_new_project_joins_the_group_of_the_owners_others() {
    let mut settings = Settings::default();
    let mut has = |name: &str, group: Option<&str>| {
        let its = at(Some(&format!("git@github.com:acme/{name}.git")), group);
        settings.projects.insert(ProjectId::made_at(1), its);
        ["acme", "dana"].map(|owner| {
            let remote = format!("git@github.com:{owner}/new.git");
            group_beside(&settings, &remote)
        })
    };
    let work = Some("Work".to_owned());
    assert_eq!(has("api", Some("Work")), [work.clone(), None]);
    assert_eq!(has("web", Some("Work")), [work, None]);
    assert_eq!(has("site", None), [None, None], "they don't agree");
}

#[test]
fn a_project_is_there_by_its_id_then_its_folder_then_its_remote() {
    let mut settings = Settings::default();
    let ids = [1, 2, 3].map(ProjectId::made_at);
    for (id, remote) in ids.into_iter().zip([None, None, Some(API)]) {
        settings.projects.insert(id, at(remote, None));
    }
    let new = ProjectId::made_at(4);
    let ssh = repository("api", Some("git@github.com:acme/api.git"));
    let there = |id, used_for| is_there(&settings, id, used_for, &ssh);
    assert_eq!(there(ids[0], Some(ids[1])), Some(ids[0]));
    assert_eq!(there(new, Some(ids[1])), Some(ids[1]));
    assert_eq!(there(new, None), Some(ids[2]), "however it's written");
    assert_eq!(there(new, Some(ProjectId::made_at(5))), Some(ids[2]));
    let web = repository("web", Some("https://github.com/acme/web"));
    assert_eq!(is_there(&settings, new, None, &web), None);
    let moved = is_there(&settings, new, Some(ids[2]), &web);
    assert_eq!(moved, None, "its folder is another repository now");
    let without = repository("api", None);
    let there = is_there(&settings, new, Some(ids[2]), &without);
    assert_eq!(there, Some(ids[2]));
}
