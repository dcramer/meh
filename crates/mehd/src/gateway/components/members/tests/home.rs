use super::super::{State, requests::replace_device};
use crate::gateway::{
    Gateway, Keep, Result, While,
    agents::leftover,
    bench::{Bench, Laptop, Worker, summary},
    shared::access::Caller,
};
use meh_link::{
    api::{ForThread, Listed, Report, Scope, ThreadCommand, WorkerInfo, members::ReplaceDevice},
    concern::Concern,
};
use meh_proto::{
    event::{Event, EventKind},
    id::{DeviceId, ProfileId, ProjectId, QuestionId, ThreadId},
    profile::Harness,
    thread::Summary,
};
use rusqlite::Connection;
use std::{
    collections::{BTreeMap, BTreeSet},
    pin::pin,
    sync::LazyLock,
    task::{Context, Poll, Waker},
};

pub static API: LazyLock<ProjectId> = LazyLock::new(|| ProjectId::made_at(1));
pub static OURS: LazyLock<Vec<ThreadId>> =
    LazyLock::new(|| [1, 2, 3].map(ThreadId::made_at).to_vec());
pub static ITS_OWN: LazyLock<ThreadId> = LazyLock::new(|| ThreadId::made_at(9));

pub struct Home {
    pub bench: Bench,
    pub laptop: DeviceId,
    pub old: Worker,
    pub new: Worker,
}

pub fn asks(at_ms: u64) -> Summary {
    let mut summary = summary(ProfileId::made_at(1));
    let kind = EventKind::Asked {
        id: QuestionId::made_at(1),
        question: "Which?".into(),
        choices: vec![],
        pick: None,
        blocks: false,
        offer: None,
    };
    for (seq, kind) in [(2, EventKind::TurnStarted), (3, kind)] {
        let event = Event { seq, at_ms, kind };
        summary.apply(&event).unwrap();
    }
    summary
}

pub fn has(machine: &str, threads: &[ThreadId]) -> Report {
    let is_asked = |id: &ThreadId| match *id == OURS[0] {
        true => asks(1_000),
        false => summary(ProfileId::made_at(1)),
    };
    Report::Hello {
        info: WorkerInfo {
            machine: Some(machine.into()),
            ..WorkerInfo::default()
        },
        threads: threads
            .iter()
            .map(|id| (*id, (*API, is_asked(id))))
            .collect(),
        projects: BTreeMap::new(),
        profiles: BTreeMap::new(),
    }
}

impl Home {
    pub fn new() -> Self {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let laptop = Laptop::joins(gateway).id;
        let old = Worker::joins(gateway, 2);
        old.reports(gateway, has("tower", &[]));
        for id in OURS.iter().copied() {
            let summary = match id == OURS[0] {
                true => asks(crate::now_ms()),
                false => summary(ProfileId::made_at(1)),
            };
            let summary = Box::new(summary);
            let project = *API;
            old.reports(
                gateway,
                Report::Thread {
                    thread: id,
                    project,
                    summary,
                },
            );
        }
        gateway.unlink(old.id, old.link);
        let named = bench.edits(|state| {
            let its = state.devices.get_mut(&old.id).unwrap();
            its.name = "tower".into();
            its.group = Some("Office".into());
            its.tags = ["gpu".to_owned()].into();
            its.no_threads = true;
            its.most_turns = Some(2);
        });
        named.unwrap();
        let new = Worker::joins(gateway, 3);
        let is_new = bench.edits(|state| {
            let its = state.devices.get_mut(&new.id).unwrap();
            its.name = "tower 2".into();
            its.concerns.insert(Concern::Joined, 1);
        });
        is_new.unwrap();
        Self {
            bench,
            laptop,
            old,
            new,
        }
    }

    pub fn whose_new_one_has(threads: &[ThreadId]) -> Self {
        let home = Self::new();
        home.new.reports(&home.bench.gateway, has("tower", threads));
        home
    }

    pub fn gateway(&self) -> &Gateway {
        &self.bench.gateway
    }

    pub fn by(&self, device: DeviceId) -> Caller {
        self.gateway().lets_in(device, &[Scope::Member]).unwrap()
    }

    pub fn replaces_as(&self, by: DeviceId, new: DeviceId, old: DeviceId) -> Result<()> {
        let asked = ReplaceDevice { device: new, old };
        let asks = replace_device(self.gateway().clone(), self.by(by), asked);
        at_once(asks)
    }

    pub fn replaces(&self) -> Result<()> {
        self.replaces_as(self.laptop, self.new.id, self.old.id)
    }

    pub fn new_comes_back_with(&mut self, threads: &[ThreadId]) {
        let gateway = self.bench.gateway.clone();
        self.new.comes_back(&gateway);
        self.new.reports(&gateway, has("tower", threads));
    }

    pub async fn is_deleted(&self, thread: ThreadId) {
        let command: ForThread = ThreadCommand::Delete.into();
        let asked = self.gateway().command(self.laptop, thread, command);
        asked.await.unwrap();
    }

    pub fn on(&self, worker: DeviceId) -> BTreeSet<ThreadId> {
        on(self.gateway(), worker)
    }

    pub fn listed(&self) -> BTreeMap<ThreadId, Listed> {
        self.gateway().index().threads.clone()
    }

    pub fn tables_that_name(&self, device: DeviceId) -> BTreeSet<String> {
        let database = Connection::open(self.bench.database()).unwrap();
        let tables = "SELECT name FROM sqlite_schema WHERE type = 'table'
                      AND name NOT LIKE 'sqlite_%'";
        let mut tables = database.prepare(tables).unwrap();
        let tables = tables.query_map([], |row| row.get(0)).unwrap();
        let id = device.to_string();
        let names_it = |table: &String| {
            let mut rows = database.prepare(&format!("SELECT * FROM {table}")).unwrap();
            let columns = rows.column_count();
            let mut rows = rows.query([]).unwrap();
            while let Some(row) = rows.next().unwrap() {
                for at in 0..columns {
                    let value: rusqlite::types::Value = row.get(at).unwrap();
                    if format!("{value:?}").contains(&id) {
                        return true;
                    }
                }
            }
            false
        };
        tables
            .map(std::result::Result::unwrap)
            .filter(names_it)
            .collect()
    }
}

pub fn on(gateway: &Gateway, worker: DeviceId) -> BTreeSet<ThreadId> {
    let threads = &gateway.index().threads;
    let its = threads.iter().filter(|(_, it)| it.worker == worker);
    its.map(|(id, _)| *id).collect()
}

pub fn at_once<T>(asked: impl Future<Output = T>) -> T {
    let mut asked = pin!(asked);
    let mut nothing_wakes = Context::from_waker(Waker::noop());
    match asked.as_mut().poll(&mut nothing_wakes) {
        Poll::Ready(answer) => answer,
        Poll::Pending => panic!("it's one save, so it never waits"),
    }
}

pub fn with_all_there_is() -> Home {
    let home = Home::new();
    at_once(home.is_deleted(OURS[2]));
    home.new.reports(home.gateway(), has("tower", &OURS[..1]));
    let mut core = home.gateway().core();
    let there = [(Harness::Codex, Default::default())];
    core.leftover.insert(home.old.id, there.into());
    core.store
        .keep(
            leftover::KIND,
            &home.old.id,
            core.leftover.get(&home.old.id),
        )
        .unwrap();
    for (kind, project) in [("made_on", 5), ("brought_by", 6)] {
        let project = ProjectId::made_at(project);
        core.store.keep(kind, &project, Some(&home.old.id)).unwrap();
        match kind {
            "made_on" => core.made_on.insert(project, home.old.id),
            _ => core.brought_by.insert(project, home.old.id),
        };
    }
    let handed = serde_json::json!({});
    core.store
        .keep("handed", &home.old.id, Some(&handed))
        .unwrap();
    let device = home.old.id;
    let checked = core.view().mine::<State>().receipts.check(device, Some(""));
    core.save(While::ItMoves, Keep::Soon, |step| {
        checked.keep(step, device)
    })
    .unwrap();
    drop(core);
    home
}
