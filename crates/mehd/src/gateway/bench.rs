use super::{Elsewhere, Gateway, icons::Web, store::Store};
use meh_link::{
    api::{Listed, Report, WorkerInfo},
    keys::DeviceKey,
    pairing::{DeviceKind, Introduction},
    shared::{Change, Op, Shared, Signed, State},
};
use meh_proto::{
    event::{Event, EventKind, ModelChoice},
    hlc::Clock,
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    thread::Summary,
};
use rusqlite::Connection;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub(super) struct Bench {
    pub(super) gateway: Gateway,
    clock: Clock,
}

impl Bench {
    pub(super) fn new() -> Self {
        Self::with_icons(Web::nowhere())
    }

    pub(super) fn with_icons(icons: Web) -> Self {
        let folder = format!("meh-unsaved-{:x}", rand::random::<u64>());
        let folder = std::env::temp_dir().join(folder);
        std::fs::create_dir_all(&folder).unwrap();
        let own = DeviceId::made_at(1);
        let gateway = opened(&folder, own, DeviceKey::generate(), icons);
        let clock = Clock::new(own);
        Self { gateway, clock }
    }

    pub(super) fn opened_again(&self) -> Gateway {
        let (own, key) = (self.gateway.id(), self.gateway.key().clone());
        opened(self.gateway.folder(), own, key, Web::nowhere())
    }

    pub(super) fn sign(&mut self, op: Op, at_ms: u64) -> Signed {
        let stamp = self.clock.tick(at_ms);
        Signed::new(&Change { stamp, op }, self.gateway.key())
    }

    pub(super) fn database(&self) -> PathBuf {
        self.gateway.folder().join("gateway.db")
    }

    pub(super) fn refuse(&self, writes: &str) -> Connection {
        let database = Connection::open(self.database()).unwrap();
        let trigger = format!(
            "CREATE TRIGGER refuse BEFORE {writes} BEGIN SELECT RAISE(ABORT, 'disk full'); END"
        );
        database.execute_batch(&trigger).unwrap();
        database
    }

    pub(super) fn after_a_restart(&self) -> (State, BTreeMap<ThreadId, Listed>) {
        let store = Store::open(&self.database()).unwrap();
        let shared = Shared::load(self.gateway.id(), store.changes().unwrap()).unwrap();
        let shared = shared.of_install(store.install().unwrap());
        (shared.state().clone(), store.threads().unwrap())
    }

    pub(super) fn shown(&self) -> (State, BTreeMap<ThreadId, Listed>) {
        let index = self.gateway.index();
        (index.state, index.threads)
    }

    pub(super) fn audited(&self) -> Vec<String> {
        let all = self.gateway.audited(10).unwrap().into_iter().rev();
        all.map(|it| it.what).collect()
    }
}

fn opened(folder: &Path, own: DeviceId, key: DeviceKey, icons: Web) -> Gateway {
    let elsewhere = Elsewhere {
        icons,
        ..Elsewhere::usual()
    };
    Gateway::open_with(folder, own, key, "atlas", elsewhere).unwrap()
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.gateway.folder());
    }
}

pub(super) fn allow(database: &Connection) {
    database.execute_batch("DROP TRIGGER refuse").unwrap();
}

pub(super) fn project(id: ProjectId, name: &str) -> Op {
    let name = name.to_owned();
    Op::Project { id, name }
}

pub(super) fn with_a_thread(bench: &Bench) -> (DeviceId, u64, ThreadId) {
    let gateway = &bench.gateway;
    let (worker, thread) = (DeviceId::made_at(2), ThreadId::made_at(1));
    let device = Introduction {
        id: worker,
        key: DeviceKey::generate().public(),
        name: "gpu-01".into(),
        kind: DeviceKind::Computer,
    };
    gateway.set(Op::Device { device }).unwrap();
    let created = EventKind::Created {
        title: "Fix it".into(),
        profile: ProfileId::made_at(1),
        choice: ModelChoice {
            model: "m".into(),
            effort: None,
        },
        parent: None,
    };
    let summary = Summary::start(&Event {
        seq: 1,
        at_ms: 0,
        kind: created,
    });
    let (link, _) = gateway.link(worker);
    let has_a_thread = Report::Hello {
        info: WorkerInfo::default(),
        threads: [(thread, (ProjectId::made_at(1), summary.unwrap()))].into(),
        projects: BTreeMap::new(),
        profiles: BTreeMap::new(),
    };
    gateway.report(worker, link, vec![has_a_thread]).unwrap();
    (worker, link, thread)
}
