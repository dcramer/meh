use super::*;
use crate::{
    gateway::{
        Gateway,
        base::board::Heard,
        bench::{Adds, Bench, Laptop, Worker, at_once, summary},
        shared::access::Caller,
    },
    now_ms,
};
use meh_link::{
    api::{
        Report, Scope, WorkerInfo,
        connectors::{Act, ConnectorState, WayIn},
        sign_ins::PutOffSignIn,
    },
    keys::DeviceKey,
    pairing::{DeviceKind, Introduction},
};
use meh_proto::{
    event::{Event, EventKind},
    id::{ConnectorId, DeviceId, ProfileId, ProjectId, ThreadId},
    profile::{Account, Harness},
};
use tokio::sync::broadcast::Receiver;

const MINUTE_MS: u64 = 60 * 1000;

struct Home {
    bench: Bench,
    atlas: Worker,
    laptop: Laptop,
    claude: ProfileId,
}

impl Home {
    fn new() -> Self {
        let bench = Bench::new();
        let (atlas, laptop) = (
            Worker::joins(&bench.gateway, 2),
            Laptop::joins(&bench.gateway),
        );
        let claude = ProfileId::made_at(1);
        let account = Account::Subscription {
            email: None,
            plan: None,
        };
        let harness = Harness::ClaudeCode;
        let id = claude;
        bench
            .gateway
            .set(Adds::Profile {
                id,
                harness,
                account,
            })
            .unwrap();
        let home = Self {
            bench,
            atlas,
            laptop,
            claude,
        };
        home.opens_its_app(&home.bench.gateway);
        home.is_signed_in(true);
        home
    }

    fn opens_its_app(&self, gateway: &Gateway) {
        gateway.core().view().devices().opens(self.laptop.id);
    }

    fn info(&self, works: bool) -> WorkerInfo {
        let mut info = WorkerInfo::default();
        let its = &mut info.agents;
        its.own_sign_ins = Some([].into());
        match works {
            true => its.profiles.insert(self.claude),
            false => its.refused.insert(self.claude),
        };
        info
    }

    fn is_signed_in(&self, works: bool) {
        let info = self.info(works);
        self.atlas
            .reports(&self.bench.gateway, Report::Info { info });
    }

    fn a_thread_waits(&self, number: u64, at_ms: u64) {
        let mut waits = summary(self.claude);
        let text = "Sign in".into();
        let kinds = [
            EventKind::TurnStarted,
            EventKind::SignInNeeded { text, told: false },
        ];
        for kind in kinds {
            let seq = waits.seq + 1;
            waits.apply(&Event { seq, at_ms, kind }).unwrap();
        }
        let report = Report::Thread {
            thread: ThreadId::made_at(number),
            project: ProjectId::made_at(1),
            summary: Box::new(waits),
        };
        self.atlas.reports(&self.bench.gateway, report);
    }

    fn on_atlas(&self) -> SignInTo {
        SignInTo::Profile {
            profile: self.claude,
            on: Some(self.atlas.id),
        }
    }

    fn puts_off(&self, to: SignInTo) {
        let caller = self.caller(self.laptop.id, Scope::Operate);
        let asked = PutOffSignIn { to };
        let gateway = self.bench.gateway.clone();
        at_once(requests::put_off_sign_in(gateway, caller, asked)).unwrap();
    }

    fn caller(&self, device: DeviceId, scope: Scope) -> Caller {
        self.bench.gateway.lets_in(device, &[scope]).unwrap()
    }
}

fn wanted(gateway: &Gateway) -> Vec<(SignInTo, bool)> {
    let all = gateway.index().wanted_sign_ins.into_iter();
    all.map(|its| (its.to, its.is_put_off)).collect()
}

fn rings(news: &mut Receiver<Heard>) -> Vec<SignInTo> {
    let told = std::iter::from_fn(|| news.try_recv().ok());
    told.filter_map(|(_, news)| match news {
        News::SignInAlert { to } => Some(to),
        News::Alert { thread, .. } => panic!("{thread} rang too"),
        _ => None,
    })
    .collect()
}

#[test]
fn an_account_rings_once_however_many_threads_wait_for_it() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    assert_eq!(wanted(gateway), []);
    let (_, mut news) = gateway.news();
    home.is_signed_in(false);
    home.a_thread_waits(1, now_ms());
    home.a_thread_waits(2, now_ms());
    assert_eq!(wanted(gateway), [(home.on_atlas(), false)]);
    assert!(gateway.index().notifications.unread.is_empty());
    gateway.tick(now_ms());
    assert_eq!(rings(&mut news), [], "it may come right back");
    gateway.tick(now_ms() + MINUTE_MS);
    assert_eq!(rings(&mut news), [home.on_atlas()]);
    gateway.tick(now_ms() + 2 * MINUTE_MS);
    assert_eq!(rings(&mut news), []);

    let since = gateway.index().wanted_sign_ins[0].since_ms;
    let again = home.bench.opened_again();
    home.opens_its_app(&again);
    assert_eq!(wanted(&again), [], "nobody knows until atlas is back");
    let (link, _) = again.link(home.atlas.id);
    let (_, mut news) = again.news();
    let info = home.info(false);
    again
        .report(home.atlas.id, link, vec![Report::Info { info }])
        .unwrap();
    again.tick(now_ms() + 3 * MINUTE_MS);
    assert_eq!(rings(&mut news), [], "it rang before the restart");
    assert_eq!(again.index().wanted_sign_ins[0].since_ms, since);
}

#[test]
fn what_was_put_off_is_quiet_until_another_thread_needs_it() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    home.is_signed_in(false);
    home.a_thread_waits(1, now_ms());
    home.puts_off(home.on_atlas());
    assert_eq!(wanted(gateway), [(home.on_atlas(), true)]);
    assert_eq!(wanted(&home.bench.opened_again()), []);
    let (_, mut news) = gateway.news();
    gateway.tick(now_ms() + MINUTE_MS);
    assert_eq!(rings(&mut news), []);
    home.a_thread_waits(2, now_ms() + MINUTE_MS);
    assert_eq!(wanted(gateway), [(home.on_atlas(), false)]);
    gateway.tick(now_ms() + MINUTE_MS);
    assert_eq!(rings(&mut news), [home.on_atlas()]);
}

#[test]
fn signing_in_ends_it_and_the_next_time_is_new() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    home.is_signed_in(false);
    home.puts_off(home.on_atlas());
    home.is_signed_in(true);
    assert_eq!(wanted(gateway), []);
    home.is_signed_in(false);
    assert_eq!(wanted(gateway), [(home.on_atlas(), false)]);
}

#[test]
fn a_device_that_is_off_is_left_out_and_not_forgotten() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    home.is_signed_in(false);
    home.puts_off(home.on_atlas());
    gateway.unlink(home.atlas.id, home.atlas.link);
    assert_eq!(wanted(gateway), []);
    let (link, _) = gateway.link(home.atlas.id);
    let info = home.info(false);
    gateway
        .report(home.atlas.id, link, vec![Report::Info { info }])
        .unwrap();
    assert_eq!(wanted(gateway), [(home.on_atlas(), true)]);
}

#[test]
fn a_connector_is_listed_once_it_stopped_and_not_before_its_first_sign_in() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    let connector = ConnectorId::made_at(1);
    let is = |way_in: WayIn, can: &[Act]| {
        let state = ConnectorState {
            way_in,
            can: can.to_vec(),
            ..ConnectorState::default()
        };
        let state = Some(Box::new(state));
        let mut core = gateway.core();
        core.view().show(News::Connector { connector, state });
        follow(&mut core.view(), now_ms());
        drop(core);
        !wanted(gateway).is_empty()
    };
    let expired = WayIn::Expired { who: None };
    let may = [Act::SignIn];
    assert!(!is(WayIn::NotSignedIn, &may));
    assert!(!is(WayIn::SignedOut, &may), "that was you");
    assert!(!is(WayIn::TurnedAway, &may), "it never let you in");
    assert!(!is(expired.clone(), &[]), "there's nothing you can do");
    assert!(is(expired, &may));
}

#[test]
fn a_phone_signs_in_to_what_is_there_and_adds_nothing() {
    let home = Home::new();
    let phone = DeviceId::made_at(8);
    let device = Introduction {
        id: phone,
        key: DeviceKey::generate().public(),
        name: "phone".into(),
        kind: DeviceKind::Phone,
    };
    home.bench.gateway.set(Adds::Device { device }).unwrap();
    use meh_link::api::{Endpoint, connectors as api};
    let may = |scope| home.bench.gateway.lets_in(phone, &[scope]).is_ok();
    assert!(may(<api::StartSignIn as Endpoint>::SCOPE));
    assert!(may(<api::FinishSignIn as Endpoint>::SCOPE));
    assert!(may(<PutOffSignIn as Endpoint>::SCOPE));
    assert!(!may(<api::AddConnector as Endpoint>::SCOPE));
    assert!(!may(<api::RemoveConnector as Endpoint>::SCOPE));
    assert!(!may(<api::SignOut as Endpoint>::SCOPE));
}
