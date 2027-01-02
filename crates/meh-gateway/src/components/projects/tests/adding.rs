use super::{
    super::{adding::add_project, starting::start_project},
    *,
};
use crate::test_harness::at_once;
use meh_link::api::projects::{AddProject, AddProjectFrom, AddedProject, StartProject};
use tokio::task::JoinHandle;

type Adding = JoinHandle<Result<AddedProject>>;

const DIR: &str = "/srv/api";

fn looks(what: &GatewayRequest) -> bool {
    matches!(what, GatewayRequest::LookAtFolder(_))
}

fn seen(remote: Option<&str>) -> SeenFolder {
    SeenFolder {
        path: DIR.into(),
        repository: repository("api", remote),
        used_for: None,
        icon: None,
    }
}

fn is(project: ProjectId, was_there: bool) -> AddedProject {
    AddedProject { project, was_there }
}

fn is_told(what: &GatewayRequest) -> bool {
    matches!(what, GatewayRequest::Worker(_))
}

fn makes(what: &GatewayRequest) -> bool {
    matches!(what, GatewayRequest::MakeProject(_))
}

impl Office {
    fn adds(&self, project: ProjectId, path: &str) -> Adding {
        let from = AddProjectFrom::Folder {
            device: self.worker.id,
            path: path.to_owned(),
        };
        let asked = AddProject { project, from };
        tokio::spawn(add_project(self.gateway().clone(), self.caller(), asked))
    }

    fn adds_from(&self, project: ProjectId, remote: &str) -> Result<AddedProject> {
        let remote = remote.to_owned();
        let from = AddProjectFrom::Remote { remote };
        let asked = AddProject { project, from };
        at_once(add_project(self.gateway().clone(), self.caller(), asked))
    }

    fn starts(&self, project: ProjectId) -> Adding {
        let asked = StartProject {
            project,
            device: self.worker.id,
            name: " api ".into(),
            path: None,
            commit: None,
        };
        tokio::spawn(start_project(self.gateway().clone(), self.caller(), asked))
    }

    async fn sees(&mut self, remote: Option<&str>) {
        let order = self.worker.is_asked(looks).await;
        self.worker
            .answers(&self.bench.gateway, order, &seen(remote));
    }

    async fn uses_it(&mut self) {
        let order = self.worker.is_asked(is_told).await;
        self.worker.answers(&self.bench.gateway, order, &());
    }
}

#[test]
fn an_address_is_added_once_whatever_id_or_form_it_comes_in() {
    let office = Office::new();
    let [one, other] = [1, 2].map(ProjectId::made_at);
    let refused = office
        .bench
        .refused_at_each_write(|| office.adds_from(one, API).map(drop));
    assert!(refused >= 2, "{refused}");
    let before = office.bench.everything();
    assert_eq!(office.adds_from(one, API).unwrap(), is(one, false));
    let ssh = "git@github.com:acme/api.git";
    assert_eq!(office.adds_from(other, ssh).unwrap(), is(one, true));
    assert_eq!(office.bench.everything(), before);
}

#[tokio::test]
async fn a_device_that_doesnt_answer_holds_up_no_other_folder() {
    let mut office = Office::new();
    let [one, other] = [1, 2].map(ProjectId::made_at);
    let stuck = office.adds(one, "/guarded");
    let first = office.worker.is_asked(looks).await;
    let next = office.adds(other, DIR);
    office.sees(Some(API)).await;
    office.uses_it().await;
    assert_eq!(next.await.unwrap().unwrap(), is(other, false));

    tokio::time::pause();
    let error = stuck.await.unwrap().unwrap_err();
    assert_eq!(error.to_string(), "gpu-2 took too long to respond");
    office.worker.answers(office.gateway(), first, &seen(None));
    assert_eq!(office.projects().len(), 1);
}

#[tokio::test]
async fn one_folder_added_by_two_at_once_is_one_project() {
    let mut office = Office::new();
    let [one, other] = [1, 2].map(ProjectId::made_at);
    let both = [office.adds(one, DIR), office.adds(other, DIR)];
    for _ in &both {
        office.sees(None).await;
    }
    for _ in 0..3 {
        office.uses_it().await;
    }
    let mut added = Vec::new();
    for adding in both {
        added.push(adding.await.unwrap().unwrap().project);
    }
    assert_eq!(added[0], added[1]);
    assert_eq!(office.projects().len(), 1);
    let was_asked_to_look = office.worker.wasnt_asked(is_told);
    assert!(was_asked_to_look, "nothing is left to tell it");
}

#[tokio::test]
async fn a_folder_without_a_remote_is_in_the_group_of_its_device() {
    let mut office = Office::new();
    office.is_in("Work");
    let id = ProjectId::made_at(1);
    let adding = office.adds(id, DIR);
    office.sees(None).await;
    office.uses_it().await;
    adding.await.unwrap().unwrap();
    assert_eq!(office.projects()[&id].group.as_deref(), Some("Work"));
}

#[tokio::test]
async fn a_folder_with_a_remote_is_in_its_owners_group_and_not_its_devices() {
    let mut office = Office::new();
    office.is_in("Work");
    let site = "https://github.com/acme/site";
    office.has(ProjectId::made_at(1), at(Some(site), Some("Home")));
    let id = ProjectId::made_at(2);
    let adding = office.adds(id, DIR);
    office.sees(Some(API)).await;
    office.uses_it().await;
    adding.await.unwrap().unwrap();
    let its = &office.projects()[&id];
    assert_eq!(its.group.as_deref(), Some("Home"));
    assert_eq!(its.remote.as_deref(), Some(API));
}

#[tokio::test]
async fn a_folder_thats_removed_while_its_added_stays_away() {
    let mut office = Office::new();
    let id = ProjectId::made_at(1);
    let adding = office.adds(id, DIR);
    let order = office.worker.is_asked(looks).await;
    office.has(id, at(None, None));
    let gone = |state: &mut Settings| drop(state.projects.remove(&id));
    office.bench.edits(gone).unwrap();
    let answers = seen(None);
    office.worker.answers(office.gateway(), order, &answers);
    let error = adding.await.unwrap().unwrap_err();
    assert!(error.to_string().contains("was removed"), "{error}");
    assert!(office.projects().is_empty());
}

#[tokio::test]
async fn a_folder_of_a_device_thats_removed_meanwhile_isnt_added() {
    let mut office = Office::new();
    let adding = office.adds(ProjectId::made_at(1), DIR);
    office.sees(None).await;
    let order = office.worker.is_asked(is_told).await;
    let device = office.worker.id;
    office.worker.answers(office.gateway(), order, &());
    let gone = |state: &mut Settings| drop(state.devices.remove(&device));
    office.bench.edits(gone).unwrap();
    let error = adding.await.unwrap().unwrap_err().to_string();
    assert!(error.contains("that device was removed"), "{error}");
    assert!(office.projects().is_empty());
}

#[tokio::test]
async fn a_started_project_is_made_once_and_remembers_where() {
    let mut office = Office::new();
    office.is_in("Work");
    let id = ProjectId::made_at(1);
    let starting = office.starts(id);
    let order = office.worker.is_asked(makes).await;
    assert!(office.projects().is_empty(), "not before it's made");
    office.worker.answers(office.gateway(), order, DIR);
    assert_eq!(starting.await.unwrap().unwrap(), is(id, false));
    let its = &office.projects()[&id];
    assert_eq!((&*its.name, its.group.as_deref()), ("api", Some("Work")));
    let on = |gateway: &Gateway| gateway.core().parts.projects.made_on().clone();
    assert_eq!(on(office.gateway()), [(id, Some(office.worker.id))].into());
    assert_eq!(on(&office.bench.opened_again()), on(office.gateway()));

    let before = office.bench.everything();
    assert_eq!(office.starts(id).await.unwrap().unwrap(), is(id, false));
    assert_eq!(office.bench.everything(), before);
    assert!(office.worker.wasnt_asked(makes));

    let gone = |state: &mut Settings| drop(state.projects.remove(&id));
    office.bench.edits(gone).unwrap();
    assert!(on(office.gateway()).is_empty());
    assert!(on(&office.bench.opened_again()).is_empty());
}

#[tokio::test]
async fn a_device_removed_while_it_makes_a_project_adds_none() {
    let mut office = Office::new();
    let starting = office.starts(ProjectId::made_at(1));
    let order = office.worker.is_asked(makes).await;
    office.worker.answers(office.gateway(), order, DIR);
    let device = office.worker.id;
    let gone = |state: &mut Settings| drop(state.devices.remove(&device));
    office.bench.edits(gone).unwrap();
    let error = starting.await.unwrap().unwrap_err();
    assert!(error.to_string().contains("was removed"), "{error}");
    assert!(office.projects().is_empty());
}
