use super::*;
use crate::gateway::{
    bench::{Bench, Worker, allow, summary},
    together::devices::COMES_BACK_WITHIN,
};
use meh_link::{
    api::{
        AgentVersion, AgentsThere, Index, Line, ProjectsThere, ThreadsThere, UpdateThere,
        devices::DeviceIs, members::RemoveDevice,
    },
    build::Running,
    concern::Concern,
    release::Version,
};
use meh_proto::{
    id::ThreadId,
    profile::{Account, Harness},
    thread::{Does, State},
};
use meh_testing::Pretend as _;

fn codex(of: &str) -> Profile {
    Profile {
        name: format!("Codex ({of})"),
        harness: Harness::Codex,
        account: Account::Subscription {
            email: Some(format!("dana@{of}")),
            plan: None,
            organization: None,
        },
        group: None,
    }
}

fn hello(info: WorkerInfo, threads: &[ThreadId]) -> Report {
    let its = || (ProjectId::made_at(1), summary(ProfileId::made_at(1)));
    Report::Hello {
        info,
        threads: threads.iter().map(|id| (*id, its())).collect(),
        projects: BTreeMap::new(),
        profiles: Default::default(),
        there: Default::default(),
        parts: 0,
    }
}

struct Held {
    bench: Bench,
    worker: Worker,
    thread: ThreadId,
    project: ProjectId,
}

impl Held {
    fn new() -> Self {
        let bench = Bench::new();
        let worker = Worker::joins(&bench.gateway, 2);
        let (thread, project) = (ThreadId::made_at(1), ProjectId::made_at(1));
        let profile = ProfileId::made_at(1);
        let says_more = bench.edits(|state| {
            state.profiles.insert(profile, codex("acme.dev"));
            let project = state.projects.entry(project).or_default();
            project.name = "api".into();
            let device = state.devices.get_mut(&worker.id).unwrap();
            device.concerns.insert(Concern::Outdated, 1);
        });
        says_more.unwrap();
        let version = AgentVersion {
            version: "0.200.0".into(),
            ..AgentVersion::default()
        };
        let info = WorkerInfo {
            agents: AgentsThere {
                installed: vec!["codex".into()],
                installing: Some(vec![]),
                versions: [("codex".to_owned(), version)].into(),
                profiles: [profile].into(),
                ..AgentsThere::default()
            },
            update: UpdateThere {
                release: "0.0.1".into(),
                ..UpdateThere::default()
            },
            ..WorkerInfo::default()
        };
        worker.reports(&bench.gateway, hello(info, &[thread]));
        Self {
            bench,
            worker,
            thread,
            project,
        }
    }

    fn says(&self, report: &Report) -> Result<()> {
        let gateway = &self.bench.gateway;
        let reports = vec![report.clone()];
        gateway
            .report(self.worker.id, self.worker.link, reports)
            .map(drop)
    }

    fn runs(&self) {
        let mut summary = summary(ProfileId::made_at(1));
        summary.pretend("running", true);
        self.says(&Report::Thread {
            thread: self.thread,
            project: self.project,
            summary: Box::new(summary),
        })
        .unwrap();
    }

    fn told_as_it_leaves(&self) -> usize {
        let gateway = &self.bench.gateway;
        let (_, mut news) = gateway.news();
        gateway.unlink(self.worker.id, self.worker.link);
        std::iter::from_fn(|| news.try_recv().ok())
            .filter(|(_, it)| matches!(it, News::Thread { .. }))
            .count()
    }

    fn later(&self) -> WorkerInfo {
        let index = self.bench.gateway.index();
        let before = index.workers[&self.worker.id].clone();
        WorkerInfo {
            agents: AgentsThere {
                profiles: BTreeSet::new(),
                own_sign_ins: Some(BTreeMap::new()),
                ..before.agents
            },
            projects: ProjectsThere {
                remotes: [(self.project, "git@github.com:acme/api.git".to_owned())].into(),
                ..before.projects
            },
            threads: ThreadsThere {
                line: Some(Line {
                    most: 1,
                    threads: vec![self.thread],
                }),
                ..before.threads
            },
            update: UpdateThere {
                release: Version::own().to_string(),
                build: Some(Running::default()),
                ..before.update
            },
            ..WorkerInfo::default()
        }
    }
}

#[test]
fn what_follows_from_a_report_is_saved_with_it_or_not_at_all() {
    let held = Held::new();
    let info = held.later();
    let report = Report::Info { info };
    let writes = held.bench.refused_at_each_write(|| held.says(&report));
    assert!(writes >= 4, "{writes}");

    let index = held.bench.gateway.index();
    let device = &index.state.devices[&held.worker.id];
    assert!(!device.is_outdated());
    let project = &index.state.projects[&held.project];
    assert_eq!(
        project.remote.as_deref(),
        Some("git@github.com:acme/api.git")
    );
    let status = index.threads[&held.thread].status;
    assert_eq!((status.is, status.does), (State::Later, Does::InLine));

    let once = held.bench.everything();
    held.says(&report).unwrap();
    assert_eq!(held.bench.everything(), once);
}

#[test]
fn a_device_that_starts_again_is_known_as_before_until_its_ready() {
    let held = Held::new();
    let its = || {
        let index = held.bench.gateway.index();
        let info = index.workers[&held.worker.id].clone();
        (info.agents.profiles, info.projects.has)
    };
    let mut has_it = held.later();
    has_it.projects.has.insert(held.project);
    has_it.agents.profiles.insert(ProfileId::made_at(1));
    held.says(&Report::Info { info: has_it }).unwrap();
    let before = its();
    assert_eq!((before.0.len(), before.1.len()), (1, 1));
    let starts = WorkerInfo {
        is_getting_ready: true,
        ..WorkerInfo::default()
    };
    held.says(&hello(starts, &[held.thread])).unwrap();
    assert_eq!(its(), before);
    let info = WorkerInfo::default();
    held.says(&Report::Info { info }).unwrap();
    assert_eq!(its(), Default::default(), "now it knows it has none");
}

#[test]
fn what_a_device_brings_is_saved_with_the_device_or_not_at_all() {
    let bench = Bench::new();
    let worker = Worker::joins(&bench.gateway, 2);
    let project = |name: &str| KnownProject {
        name: name.into(),
        remote: None,
        is_for_chats: false,
        is_folder: false,
    };
    let (first, second) = (ProjectId::made_at(1), ProjectId::made_at(2));
    let report = Report::Hello {
        info: WorkerInfo::default(),
        threads: BTreeMap::new(),
        projects: [(first, project("api")), (second, project("site"))].into(),
        profiles: [(ProfileId::made_at(3), codex("acme.dev"))].into(),
        there: Default::default(),
        parts: 0,
    };
    let says = || {
        let reports = vec![report.clone()];
        let said = bench.gateway.report(worker.id, worker.link, reports);
        said.map(drop)
    };
    assert_eq!(bench.refused_at_each_write(says), 6);
    let state = bench.gateway.index().state;
    assert!(
        [first, second]
            .iter()
            .all(|id| state.projects.contains_key(id))
    );
    assert_eq!(state.profiles.len(), 1);

    let once = bench.everything();
    says().unwrap();
    assert_eq!(bench.everything(), once);
}

#[test]
fn a_thread_that_cant_be_saved_doesnt_stop_the_others() {
    let bench = Bench::new();
    let worker = Worker::joins(&bench.gateway, 2);
    let all = [1, 2, 3].map(ThreadId::made_at);
    let report = hello(WorkerInfo::default(), &all);
    let says = || {
        let reports = vec![report.clone()];
        bench.gateway.report(worker.id, worker.link, reports)
    };
    let database = bench.refuse(&format!("INSERT ON threads WHEN NEW.id = '{}'", all[0]));
    assert!(says().is_err(), "so it says it all again");
    let listed = |index: Index| index.threads.into_keys().collect::<Vec<_>>();
    assert_eq!(listed(bench.gateway.index()), all[1..]);
    allow(&database);
    says().unwrap();
    assert_eq!(listed(bench.gateway.index()), all);
    assert_eq!(listed(bench.opened_again().index()), all);
}

#[test]
fn a_device_that_leaves_is_shown_as_gone_even_with_a_full_disk() {
    let held = Held::new();
    let (gateway, worker) = (&held.bench.gateway, &held.worker);
    held.runs();
    let database = held.bench.refuse("INSERT ON workers");
    let (_, mut news) = gateway.news();
    gateway.unlink(worker.id, worker.link);
    allow(&database);
    let its = |index: Index| index.workers[&worker.id].clone();
    assert!(!its(gateway.index()).online && its(gateway.index()).gone_ms.is_some());
    let mut heard = std::iter::from_fn(|| news.try_recv().ok());
    assert!(heard.any(|(_, it)| matches!(it, News::Worker { info, .. } if !info.online)));
    assert!(
        heard.any(|(_, it)| matches!(it, News::Thread { listed, .. } if listed.status.is_away))
    );
    assert!(gateway.index().threads[&held.thread].status.is_away);
    assert!(!its(held.bench.opened_again().index()).online);
}

#[test]
fn only_threads_that_were_going_on_are_told_again_when_their_device_leaves() {
    let held = Held::new();
    assert_eq!(held.told_as_it_leaves(), 0, "it's at rest");
    let held = Held::new();
    held.runs();
    assert_eq!(held.told_as_it_leaves(), 1);
}

#[test]
fn a_device_that_went_leaves_the_index_of_those_who_only_hear_the_news() {
    let held = Held::new();
    let (gateway, worker) = (&held.bench.gateway, &held.worker);
    let load = meh_link::load::Load::default();
    worker.reports(gateway, Report::Load { load });
    let (mut index, mut news) = gateway.news();
    assert!(index.loads.contains_key(&worker.id));
    gateway.set(RemoveDevice { device: worker.id }).unwrap();
    while let Ok((_, heard)) = news.try_recv() {
        index.apply(heard);
    }
    assert_eq!(index, gateway.index());
    assert!(!index.workers.contains_key(&worker.id) && index.loads.is_empty());
}

#[test]
fn a_device_that_never_came_back_is_offline_even_if_the_gateway_went_first() {
    let held = Held::new();
    let (gateway, worker) = (&held.bench.gateway, &held.worker);
    let mut info = gateway.index().workers[&worker.id].clone();
    info.update.is_restarting = true;
    worker.reports(gateway, Report::Info { info });
    let again = held.bench.opened_again();
    let is = |again: &Gateway| again.index().device(worker.id).is;
    assert_eq!(is(&again), DeviceIs::Restarting);
    let gives_up_ms = COMES_BACK_WITHIN.as_millis() as u64 + 60_000;
    again.tick(now_ms() + gives_up_ms);
    assert_eq!(is(&again), DeviceIs::Offline);
}
