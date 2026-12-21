use super::{
    super::requests::{leave, remove_device, suspend_device},
    home::{Home, OURS, has, on, with_all_there_is},
};
use crate::gateway::{
    Gateway, GatewayError, Result,
    bench::{Adds, Bench, Worker, at_once},
    components::agents::have_some_leftover,
    shared::access::Caller,
};
use meh_link::{
    api::{
        News, Order, Report, Scope, WorkerInfo,
        members::{Leave, RemoveDevice, SuspendDevice},
    },
    keys::DeviceKey,
    pairing::{DeviceKind, Introduction},
};
use meh_proto::id::DeviceId;
use std::collections::{BTreeMap, BTreeSet};
use tokio::sync::mpsc::UnboundedReceiver;

type Asks = fn(&Home) -> Result<()>;

fn is_removed(home: &Home) -> Result<()> {
    let asked = RemoveDevice {
        device: home.old.id,
    };
    at_once(remove_device(
        home.gateway().clone(),
        home.by(home.laptop),
        asked,
    ))
}

fn leaves(home: &Home) -> Result<()> {
    at_once(leave(
        home.gateway().clone(),
        home.by(home.old.id),
        Leave {},
    ))
}

const WAYS: [Asks; 2] = [is_removed, leaves];

#[tokio::test]
async fn a_stop_at_any_write_leaves_all_of_a_device_or_nothing() {
    for removes in WAYS {
        let home = with_all_there_is();
        let old = home.old.id;
        let refused = home.bench.refused_at_each_write(|| removes(&home));
        assert!(refused >= 10, "{refused}");
        let mut named_in = home.tables_that_name(old);
        named_in.remove("audit");
        assert_eq!(named_in, ["gone", "kept"].map(str::to_owned).into());
        let core = home.gateway().core();
        assert!(
            have_some_leftover(&core.parts.agents).is_empty()
                && core.parts.projects.made_on().is_empty()
        );
        let brought_by = core.parts.projects.brought_by().values();
        assert_eq!(brought_by.collect::<Vec<_>>(), [&None], "it says no remote");
        assert!(!core.parts.notifications.has_heard_of(old));
    }
}

#[tokio::test]
async fn what_it_had_goes_with_it() {
    for removes in WAYS {
        let home = Home::new();
        assert_eq!(home.on(home.old.id).len(), OURS.len());
        let unread = || home.gateway().index().notifications.unread.len();
        assert_eq!(unread(), 1);
        let (_, mut news) = home.gateway().news();
        removes(&home).unwrap();
        assert!(home.listed().is_empty());
        assert_eq!(unread(), 0);
        assert!(!home.gateway().index().workers.contains_key(&home.old.id));
        let gone = std::iter::from_fn(|| news.try_recv().ok()).filter_map(|(_, it)| match it {
            News::ThreadGone { thread } => Some(thread),
            _ => None,
        });
        assert_eq!(gone.collect::<BTreeSet<_>>().len(), OURS.len());
        assert_eq!(home.bench.after_a_restart(), home.bench.shown());
        assert_eq!(
            home.bench.opened_again().index().notifications.unread.len(),
            0
        );
    }
}

#[tokio::test]
async fn removed_twice_its_gone_once() {
    let home = with_all_there_is();
    is_removed(&home).unwrap();
    let before = home.bench.everything();
    is_removed(&home).unwrap();
    assert_eq!(home.bench.everything(), before);
    assert_eq!(
        home.bench.audited().len(),
        2,
        "one is for the thread it had"
    );

    let home = with_all_there_is();
    let itself = home.by(home.old.id);
    leaves(&home).unwrap();
    let before = home.bench.everything();
    let again = at_once(leave(home.gateway().clone(), itself, Leave {}));
    assert!(matches!(again, Err(GatewayError::NotPaired)), "{again:?}");
    assert_eq!(home.bench.everything(), before);
}

struct Open {
    worker: Worker,
    token: String,
    session: tokio::sync::watch::Receiver<()>,
}

impl Open {
    fn on(bench: &Bench) -> Self {
        let gateway = &bench.gateway;
        let worker = Worker::joins(gateway, 2);
        worker.reports(gateway, has("tower", &OURS));
        let token = "its token".to_owned();
        gateway.core().access.gives(worker.id, token.clone());
        let (_, session) = gateway.who_has(&token).unwrap();
        Self {
            worker,
            token,
            session,
        }
    }

    fn stays_out(mut self, gateway: &Gateway) {
        assert!(!gateway.is_linked(self.worker.id));
        assert!(self.session.has_changed().is_err(), "its streams end");
        let signed_out = gateway.who_has(&self.token);
        assert!(matches!(signed_out, Err(GatewayError::SignedOut)));
        self.worker.comes_back(gateway);
        assert!(
            !gateway.is_linked(self.worker.id),
            "not even if it was let in before"
        );
    }
}

#[tokio::test]
async fn a_device_is_out_at_once_whichever_way_it_went() {
    type Goes = fn(&Bench, Caller, DeviceId);
    let ways: [Goes; 5] = [
        |bench, by, device| {
            let asked = RemoveDevice { device };
            at_once(remove_device(bench.gateway.clone(), by, asked)).unwrap();
        },
        |bench, by, device| {
            let asked = SuspendDevice { device };
            at_once(suspend_device(bench.gateway.clone(), by, asked)).unwrap();
        },
        |bench, _, device| {
            bench.gateway.set(RemoveDevice { device }).unwrap();
        },
        |bench, _, device| {
            bench.edits(|state| state.remove_device(device)).unwrap();
        },
        |bench, _, device| {
            let suspends = bench.edits(|state| {
                let its = state.devices.get_mut(&device).unwrap();
                its.suspended = Some(its.suspended_at(1));
            });
            suspends.unwrap();
        },
    ];
    for goes in ways {
        let bench = Bench::new();
        let open = Open::on(&bench);
        let own = bench.gateway.id();
        let by = bench.gateway.lets_in(own, &[Scope::Admin]).unwrap();
        goes(&bench, by, open.worker.id);
        open.stays_out(&bench.gateway);
    }
}

#[tokio::test]
async fn a_suspended_device_keeps_its_threads() {
    let bench = Bench::new();
    let open = Open::on(&bench);
    let id = open.worker.id;
    let by = || bench.gateway.lets_in(bench.gateway.id(), &[Scope::Admin]);
    let asked = SuspendDevice { device: id };
    at_once(suspend_device(bench.gateway.clone(), by().unwrap(), asked)).unwrap();
    open.stays_out(&bench.gateway);
    assert_eq!(on(&bench.gateway, id).len(), OURS.len());
    assert!(!bench.gateway.index().workers[&id].online);
    let again = bench.opened_again();
    assert!(again.index().workers[&id].gone_ms.is_some());
}

fn pair_on_one_machine(bench: &Bench, at: u64) -> (DeviceId, UnboundedReceiver<Order>) {
    let device = Introduction {
        id: DeviceId::made_at(at),
        key: DeviceKey::generate().public(),
        name: format!("device {at}"),
        kind: DeviceKind::Computer,
    };
    let id = device.id;
    bench.gateway.set(Adds::Device { device }).unwrap();
    (id, link_on_one_machine(bench, id))
}

fn link_on_one_machine(bench: &Bench, worker: DeviceId) -> UnboundedReceiver<Order> {
    let (link, orders) = bench.gateway.link(worker);
    let info = WorkerInfo {
        machine: Some("one-machine".into()),
        ..WorkerInfo::default()
    };
    let hello = Report::Hello {
        info,
        threads: BTreeMap::new(),
        projects: BTreeMap::new(),
        profiles: BTreeMap::new(),
        there: Default::default(),
        parts: 0,
    };
    bench.gateway.report(worker, link, vec![hello]).unwrap();
    orders
}

#[test]
fn the_other_worker_on_a_removed_devices_machine_is_offline_until_it_links_again() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let (first, _first_orders) = pair_on_one_machine(&bench, 2);
    let (second, mut orders) = pair_on_one_machine(&bench, 3);
    let is_online = || {
        let shown = gateway.index().workers[&second].online;
        assert_eq!(shown, gateway.is_linked(second));
        shown
    };
    assert!(is_online());

    let (_, mut news) = gateway.news();
    gateway.set(RemoveDevice { device: first }).unwrap();
    while orders.try_recv().is_ok() {}
    assert!(orders.is_closed(), "it has to link again");
    assert!(!is_online());
    assert!(gateway.index().workers[&second].gone_ms.is_some());
    let mut all = std::iter::from_fn(|| news.try_recv().ok());
    let went =
        |(_, it)| matches!(it, News::Worker { worker, info } if worker == second && !info.online);
    assert!(all.any(went), "apps hear of it");

    let _orders = link_on_one_machine(&bench, second);
    assert!(is_online());
}
