use super::{
    super::{
        adding::add_project,
        answering::{confirm_repository, refuse_repository},
        saying::MOST_REFUSED,
    },
    *,
};
use crate::gateway::{
    bench::at_once,
    shared::api::Software,
    together::devices::{app_closed, app_opened},
};
use meh_link::{
    api::{
        ProjectsThere,
        devices::FollowNews,
        projects::{
            AddProject, AddProjectFrom, ConfirmRepository, RefuseRepository, RepositoryToConfirm,
        },
    },
    pairing::Introduction,
    shared::repository_name,
};

const SSH: &str = "git@github.com:Acme/API.git";
const WEB: &str = "https://github.com/acme/web";

struct Asked {
    office: Office,
    project: ProjectId,
}

fn names(says: &[(ProjectId, &str)]) -> Report {
    let remotes = says.iter().map(|(id, remote)| (*id, (*remote).to_owned()));
    let projects = ProjectsThere {
        remotes: remotes.collect(),
        ..ProjectsThere::default()
    };
    let info = WorkerInfo {
        projects,
        ..WorkerInfo::default()
    };
    Report::Info { info }
}

impl Office {
    fn opens_an_app(&self, confirms_repositories: bool) {
        let asked = FollowNews {
            confirms_repositories,
        };
        let mut core = self.gateway().core();
        let is_open = app_opened(&mut core, self.laptop.id, Software::default(), &asked);
        assert!(is_open);
        app_closed(&mut core, self.laptop.id);
    }

    async fn adds_a_folder(&mut self, project: ProjectId, remote: &str) {
        let path = format!("/srv/{}", repository_name(remote));
        let from = AddProjectFrom::Folder {
            device: self.worker.id,
            path: path.clone(),
        };
        let adding = add_project(
            self.gateway().clone(),
            self.caller(),
            AddProject { project, from },
        );
        let adding = tokio::spawn(adding);
        let looks = |what: &What| matches!(what, What::LookAtFolder(_));
        let order = self.worker.is_asked(looks).await;
        let seen = SeenFolder {
            path,
            repository: repository("api", Some(remote)),
            used_for: None,
        };
        self.worker.answers(self.gateway(), order, &seen);
        let is_told = |what: &What| matches!(what, What::Worker(_));
        let order = self.worker.is_asked(is_told).await;
        self.worker.answers(self.gateway(), order, &());
        adding.await.unwrap().unwrap();
    }

    fn says(&self, project: ProjectId, remote: &str) {
        let report = names(&[(project, remote)]);
        self.worker.reports(self.gateway(), report);
    }

    fn remote(&self, project: ProjectId) -> Option<String> {
        self.projects()[&project].remote.clone()
    }

    fn to_confirm(&self) -> Vec<RepositoryToConfirm> {
        self.gateway().index().repositories_to_confirm
    }

    fn yes(&self, project: ProjectId, remote: &str) -> Result<()> {
        let remote = remote.to_owned();
        let asked = ConfirmRepository { project, remote };
        let gateway = self.gateway().clone();
        at_once(confirm_repository(gateway, self.caller(), asked))
    }

    fn no(&self, project: ProjectId, remote: &str) -> Result<()> {
        let asked = RefuseRepository {
            project,
            device: self.worker.id,
            remote: remote.to_owned(),
        };
        let gateway = self.gateway().clone();
        at_once(refuse_repository(gateway, self.caller(), asked))
    }
}

impl Asked {
    fn new() -> Self {
        Self::with_an_app(true)
    }

    fn with_an_app(confirms_repositories: bool) -> Self {
        let office = Office::new();
        office.is_in("Work");
        office.opens_an_app(confirms_repositories);
        let project = ProjectId::made_at(1);
        office.has(project, at(None, Some("Work")));
        office.worker.reports(office.gateway(), hello([]));
        Self { office, project }
    }

    fn is(&self, remote: &str, had_by: Option<ProjectId>) -> RepositoryToConfirm {
        RepositoryToConfirm {
            project: self.project,
            device: self.office.worker.id,
            remote: remote.into(),
            had_by,
        }
    }
}

#[test]
fn what_a_device_in_a_group_says_is_a_question_until_you_say_yes() {
    let Asked { office, project } = &Asked::new();
    office.says(*project, API);
    assert_eq!(office.remote(*project), None);
    let [asked] = &office.to_confirm()[..] else {
        panic!("{:?}", office.to_confirm());
    };
    assert_eq!((asked.project, &*asked.remote), (*project, API));
    let again = office.bench.opened_again().index().repositories_to_confirm;
    assert_eq!(again, std::slice::from_ref(asked));

    for other in [SSH, WEB] {
        let error = office.yes(*project, other).unwrap_err().to_string();
        assert!(error.contains("no device says"), "{error}");
    }
    let refused = office
        .bench
        .refused_at_each_write(|| office.yes(*project, API));
    assert!(refused >= 3, "{refused}: its remote, the question, the log");
    assert_eq!(office.remote(*project).as_deref(), Some(API));
    assert_eq!(office.to_confirm(), []);
    let before = office.bench.everything();
    office.yes(*project, API).unwrap();
    office.no(*project, API).unwrap();
    assert_eq!(office.bench.everything(), before);
    office.says(*project, WEB);
    assert_eq!(office.remote(*project).as_deref(), Some(API));
    assert_eq!(office.to_confirm(), []);
}

#[test]
fn a_no_counts_for_that_repository_however_its_written() {
    let its = Asked::new();
    let Asked { office, project } = &its;
    office.says(*project, API);
    let refused = office
        .bench
        .refused_at_each_write(|| office.no(*project, API));
    assert!(refused >= 2, "{refused}");
    let before = office.bench.everything();
    office.no(*project, API).unwrap();
    assert_eq!(office.bench.everything(), before);
    for same in [API, SSH, "https://token@github.com/acme/api.git/"] {
        office.says(*project, same);
        assert_eq!(office.to_confirm(), [], "{same}");
    }
    office.says(*project, WEB);
    assert_eq!(office.to_confirm(), [its.is(WEB, None)]);
    office.no(*project, API).unwrap();
    office
        .no(*project, "https://github.com/acme/more")
        .unwrap_err();

    office.is_in_no_group();
    office.says(*project, API);
    assert_eq!(office.remote(*project), None, "a no stays a no");
    office.yes(*project, API).unwrap();
    assert_eq!(office.remote(*project).as_deref(), Some(API));
}

#[test]
fn a_device_that_keeps_naming_others_is_no_longer_asked_about() {
    let Asked { office, project } = &Asked::new();
    let named = |at: usize| format!("https://github.com/acme/{at}");
    for at in 0..MOST_REFUSED {
        office.says(*project, &named(at));
        assert_eq!(office.to_confirm().len(), 1);
        office.no(*project, &named(at)).unwrap();
    }
    office.says(*project, &named(MOST_REFUSED));
    assert_eq!(office.to_confirm(), []);
}

#[test]
fn a_repository_another_project_has_is_refused_by_its_name() {
    let its = Asked::new();
    let Asked { office, project } = &its;
    let theirs = ProjectId::made_at(2);
    let site = Project {
        name: "site".into(),
        ..at(Some(API), Some("Home"))
    };
    office.has(theirs, site);
    office.says(*project, SSH);
    assert_eq!(office.to_confirm(), [its.is(SSH, Some(theirs))]);
    let error = office.yes(*project, SSH).unwrap_err().to_string();
    assert_eq!(error, "site has that repository already");
}

#[test]
fn before_an_app_asks_only_a_repository_on_github_can_be_anothers() {
    const LAB: &str = "https://gitlab.com/acme/api";
    for (remote, is_believed) in [(API, false), (LAB, true)] {
        let Asked { office, project } = &Asked::with_an_app(false);
        office.has(ProjectId::made_at(2), at(Some(remote), Some("Home")));
        office.says(*project, remote);
        assert_eq!(office.remote(*project).is_some(), is_believed, "{remote}");
    }
}

#[test]
fn once_an_app_could_ask_a_device_is_never_simply_believed_again() {
    let Asked { office, project } = &Asked::new();
    office.says(*project, API);
    office.opens_an_app(false);
    office.says(*project, API);
    assert_eq!(office.remote(*project), None);
    let app = office.laptop.id;
    let gone = |state: &mut Settings| drop(state.devices.remove(&app));
    office.bench.edits(gone).unwrap();
    office.says(*project, API);
    assert_eq!(office.remote(*project), None);
    assert_eq!(office.to_confirm().len(), 1);
    let again = office.bench.opened_again();
    assert!(again.core().parts.projects.an_app_asks);
}

#[test]
fn a_question_stays_while_its_folder_is_away() {
    let its = Asked::new();
    let Asked { office, project } = &its;
    office.says(*project, API);
    office.worker.reports(office.gateway(), names(&[]));
    office.worker.reports(office.gateway(), hello([]));
    assert_eq!(office.to_confirm(), [its.is(API, None)]);
    office.yes(*project, API).unwrap();
}

#[test]
fn an_address_that_only_ends_like_one_on_github_is_shown_as_it_is() {
    let its = Asked::new();
    let Asked { office, project } = &its;
    let theirs = ProjectId::made_at(2);
    office.has(theirs, at(Some(WEB), Some("Home")));
    let evil = "http://evil.example/x@github.com/acme/web";
    office.says(*project, evil);
    assert_eq!(office.to_confirm(), [its.is(evil, None)]);
}

#[test]
fn a_renamed_repository_is_still_the_other_projects() {
    let its = Asked::new();
    let Asked { office, project } = &its;
    let theirs = ProjectId::made_at(2);
    office.has(
        theirs,
        at(Some("https://github.com/acme/new"), Some("Home")),
    );
    let github = office.gateway().core().view().github().clone();
    github.is_now_called("acme/old", "acme/new");
    let old = "https://github.com/acme/OLD";
    office.says(*project, old);
    assert_eq!(office.to_confirm(), [its.is(old, Some(theirs))]);
    office.yes(*project, old).unwrap_err();
}

#[test]
fn removing_two_devices_at_once_forgets_what_both_said() {
    let Asked { office, project } = &Asked::new();
    let other = Worker::joins(office.gateway(), 3);
    office.is_in_group(other.id, "Work");
    office.says(*project, API);
    other.reports(office.gateway(), names(&[(*project, WEB)]));
    assert_eq!(office.to_confirm().len(), 2);
    let both = [office.worker.id, other.id];
    let gone = |state: &mut Settings| state.devices.retain(|id, _| !both.contains(id));
    office.bench.edits(gone).unwrap();
    let left = |gateway: &Gateway| gateway.core().parts.projects.said_by();
    assert_eq!(left(office.gateway()), []);
    assert_eq!(left(&office.bench.opened_again()), []);
}

#[test]
fn what_cant_be_read_or_isnt_its_to_say_isnt_asked() {
    let Asked { office, project } = &Asked::new();
    let long = format!("https://github.com/acme/{}", "x".repeat(600));
    let hidden = format!("https://github.com/acme/\u{202e}{API}");
    for odd in ["", " ", "a\nb/c", &long, &hidden] {
        office.says(*project, odd);
        assert_eq!(office.to_confirm(), [], "{odd:?}");
        office.yes(*project, odd).unwrap_err();
    }
    let theirs = ProjectId::made_at(2);
    office.has(theirs, at(None, Some("Home")));
    office.says(theirs, API);
    assert_eq!(office.to_confirm(), [], "it isn't for that project");
    office.yes(theirs, API).unwrap_err();
    office
        .bench
        .edits(|state| {
            let its = state.projects.get_mut(&theirs).unwrap();
            its.group = Some("Work".into());
        })
        .unwrap();
    assert_eq!(office.to_confirm().len(), 1, "it is now");
}

#[test]
fn without_an_app_that_asks_a_device_in_a_group_is_believed_as_before() {
    let Asked { office, project } = &Asked::with_an_app(false);
    office.says(*project, API);
    assert_eq!(office.remote(*project).as_deref(), Some(API));
    assert_eq!(office.to_confirm(), []);
}

#[test]
fn a_device_without_a_group_is_believed_even_if_an_app_could_ask() {
    let office = Office::new();
    office.opens_an_app(true);
    let project = ProjectId::made_at(1);
    office.has(project, at(None, Some("Work")));
    office.says(project, API);
    assert_eq!(office.remote(project).as_deref(), Some(API));
}

#[test]
fn what_a_device_brings_is_asked_about_and_works_once_you_say_yes() {
    let office = Office::new();
    office.is_in("Work");
    office.opens_an_app(true);
    let project = ProjectId::made_at(1);
    let brings = hello([(project, repository(" ap\u{200b}i ", Some(API)))]);
    office.worker.reports(office.gateway(), brings);
    let its = &office.projects()[&project];
    assert_eq!((&*its.name, &its.remote), ("api", &None));
    assert_eq!(office.to_confirm().len(), 1);
    office.yes(project, API).unwrap();
    assert_eq!(office.remote(project).as_deref(), Some(API));
}

#[test]
fn a_device_cant_bring_more_than_its_share() {
    let office = Office::new();
    office.is_in("Work");
    let many = |from: u64| {
        let some = (0..400).map(move |at| ProjectId::made_at(from + at));
        hello(some.map(|id| (id, repository("api", None))))
    };
    office.worker.reports(office.gateway(), many(1));
    office.worker.reports(office.gateway(), many(1000));
    assert_eq!(office.projects().len(), 500);
}

#[test]
fn a_question_goes_with_its_device_or_project_and_moves_with_a_replacement() {
    let Asked { office, project } = &Asked::new();
    office.says(*project, API);
    office.no(*project, API).unwrap();
    office.says(*project, WEB);
    let said_by = || office.gateway().core().parts.projects.said_by();
    let (old, new) = (office.worker.id, DeviceId::made_at(3));
    let one = Introduction {
        id: new,
        key: meh_link::keys::DeviceKey::generate().public(),
        name: "gpu-3".into(),
        kind: DeviceKind::Computer,
    };
    let joins = crate::gateway::changes::Op::Device { device: one };
    office.gateway().set(joins).unwrap();
    let mut core = office.gateway().core();
    core.save(
        crate::gateway::While::ItMoves,
        crate::gateway::Keep::Soon,
        |step| replace_device(step, old, new),
    )
    .unwrap();
    drop(core);
    assert_eq!(said_by(), [(*project, new)]);
    let kept = office.bench.opened_again();
    assert_eq!(kept.core().parts.projects.said_by(), said_by());

    let gone = |state: &mut Settings| drop(state.devices.remove(&new));
    office.bench.edits(gone).unwrap();
    assert_eq!(said_by(), []);
    office.says(*project, WEB);
    assert_eq!(said_by(), [(*project, old)]);
    let gone = |state: &mut Settings| drop(state.projects.remove(project));
    office.bench.edits(gone).unwrap();
    assert_eq!(said_by(), []);
    assert_eq!(office.to_confirm(), []);
    assert_eq!(
        office.bench.opened_again().core().parts.projects.said_by(),
        []
    );
}

#[tokio::test]
async fn a_folder_you_add_on_a_device_in_a_group_is_asked_about_too() {
    for confirms_repositories in [true, false] {
        let Asked { mut office, .. } = Asked::with_an_app(confirms_repositories);
        for (at_ms, name, group) in [(2, "site", "Work"), (3, "secret", "Home")] {
            let owner = if group == "Home" { "dana" } else { "acme" };
            let remote = format!("https://github.com/{owner}/{name}");
            office.has(ProjectId::made_at(at_ms), at(Some(&remote), Some(group)));
        }
        let theirs = "https://github.com/dana/more";
        for (at_ms, remote, group) in [(4, API, "Work"), (5, theirs, "Home")] {
            let id = ProjectId::made_at(at_ms);
            office.adds_a_folder(id, remote).await;
            let its = &office.projects()[&id];
            let (wanted, group) = match confirms_repositories {
                true => (None, "Work"),
                false => (Some(remote), group),
            };
            assert_eq!(its.remote.as_deref(), wanted);
            assert_eq!(its.group.as_deref(), Some(group));
        }
        let asked = office.to_confirm().len();
        assert_eq!(asked, if confirms_repositories { 2 } else { 0 });
    }
}
