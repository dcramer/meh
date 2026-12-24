use super::super::{adding, is_set_up_again, signing_in};
use super::*;
use crate::gateway::{
    Gateway, Keep,
    bench::{Adds, Bench, Laptop},
    save::While,
    shared::access::Caller,
};
use meh_link::{
    api::{
        AgentFailure, AgentVersion, AgentsThere, Hidden, Order, Report, Scope,
        agents::InstallAgent,
        members::{RemoveDevice, ReplaceDevice},
        order::What,
        profiles::{AddProfile, GetAccounts, ProfileSource, RemoveProfile, SignInToAgent},
        settings::Change,
    },
    keys::DeviceKey,
    pairing::{DeviceKind, Introduction},
};
use meh_proto::profile::Account;
use tokio::{sync::mpsc, task::JoinHandle};

const CODEX: Harness = Harness::Codex;

fn join(gateway: &Gateway, at: u64) -> DeviceId {
    let id = DeviceId::made_at(at);
    let device = Introduction {
        id,
        key: DeviceKey::generate().public(),
        name: format!("gpu-{at}"),
        kind: DeviceKind::Computer,
    };
    gateway.set(Adds::Device { device }).unwrap();
    id
}

fn add(gateway: &Gateway, at: u64) -> ProfileId {
    let (id, harness) = (ProfileId::made_at(at), CODEX);
    let account = Account::Subscription {
        email: Some(format!("{at}@acme.dev")),
        plan: None,
        organization: None,
    };
    let profile = Adds::Profile {
        id,
        harness,
        account,
    };
    gateway.set(profile).unwrap();
    id
}

fn remove(gateway: &Gateway, id: ProfileId) {
    gateway.set(RemoveProfile { profile: id }).unwrap();
}

fn noted(gateway: &Gateway) -> Vec<DeviceId> {
    let mut core = gateway.core();
    have_some_leftover(core.view().mine())
}

fn sets_it_up(gateway: &Gateway, on: DeviceId) {
    let mut core = gateway.core();
    let saved = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        is_set_up_again(step, on, CODEX)
    });
    saved.unwrap();
}

fn without_it() -> WorkerInfo {
    let mut info = has(&[]);
    info.agents.installed.clear();
    info.agents.versions.clear();
    info
}

fn has(profiles: &[ProfileId]) -> WorkerInfo {
    let version = AgentVersion {
        version: "0.200.0".into(),
        ..AgentVersion::default()
    };
    WorkerInfo {
        agents: AgentsThere {
            installed: vec![CODEX.name().into()],
            installing: Some(vec![]),
            versions: [(CODEX.name().to_owned(), version)].into(),
            profiles: profiles.iter().copied().collect(),
            ..AgentsThere::default()
        },
        ..WorkerInfo::default()
    }
}

type Changed<'a> = &'a dyn Fn(&mut WorkerInfo);

struct Linked {
    worker: DeviceId,
    link: u64,
    orders: mpsc::Receiver<Order>,
}

impl Linked {
    fn new(gateway: &Gateway, worker: DeviceId) -> Self {
        let (link, orders) = gateway.link(worker);
        Self {
            worker,
            link,
            orders,
        }
    }

    fn that_has(gateway: &Gateway, worker: DeviceId, profiles: &[ProfileId]) -> Self {
        let linked = Self::new(gateway, worker);
        linked.says(gateway, has(profiles));
        linked
    }

    fn says(&self, gateway: &Gateway, info: WorkerInfo) {
        self.reports(gateway, Report::Info { info });
    }

    fn reports(&self, gateway: &Gateway, report: Report) {
        let is_heard = gateway.report(self.worker, self.link, vec![report]);
        assert!(is_heard.unwrap());
    }

    fn told(&mut self) -> usize {
        let mut told = 0;
        while let Ok(order) = self.orders.try_recv() {
            if let What::Worker(order::Worker { command }) = order.what
                && let WorkerCommand::UseAgent(its) = command
            {
                assert_eq!((its.harness, its.on), (CODEX, false));
                told += 1;
            }
        }
        told
    }

    fn leaves(self, gateway: &Gateway) {
        gateway.unlink(self.worker, self.link);
    }
}

#[tokio::test]
async fn a_device_that_was_off_removes_it_once_its_back() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let (on, off) = (join(gateway, 2), join(gateway, 3));
    let profile = add(gateway, 1);
    let mut on = Linked::that_has(gateway, on, &[profile]);
    Linked::that_has(gateway, off, &[profile]).leaves(gateway);
    remove(gateway, profile);
    assert_eq!(on.told(), 1);
    let removed = || {
        bench
            .audited()
            .contains(&"removed Codex on gpu-2".to_owned())
    };
    assert!(!removed(), "it hasn't yet");
    on.says(gateway, without_it());
    assert!(removed());
    assert_eq!(noted(gateway), [off]);

    let gateway = &bench.opened_again();
    let mut back = Linked::new(gateway, off);
    assert!(back.told() == 0, "it hasn't said what it has");
    back.says(gateway, WorkerInfo::default());
    assert!(back.told() == 0, "it doesn't know yet");
    back.says(gateway, has(&[]));
    back.says(gateway, has(&[]));
    assert_eq!(back.told(), 1, "once for each time it's back");
    back.leaves(gateway);

    let mut again = Linked::that_has(gateway, off, &[]);
    assert_eq!(again.told(), 1, "it went away before it did it");
    again.says(gateway, without_it());
    assert!(noted(gateway).is_empty());
    again.leaves(gateway);
    let gateway = &bench.opened_again();
    assert!(Linked::that_has(gateway, off, &[]).told() == 0);
}

#[tokio::test]
async fn one_thats_asked_for_again_is_let_go_of_nowhere() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let off = join(gateway, 2);
    let profile = add(gateway, 1);
    Linked::that_has(gateway, off, &[profile]).leaves(gateway);
    remove(gateway, profile);
    assert_eq!(noted(gateway), [off]);
    let extension = CODEX.slug().to_owned();
    gateway.set(Change::WantAgent { extension }).unwrap();
    assert!(noted(gateway).is_empty(), "also of one that's off");
    let gateway = &bench.opened_again();
    let mut back = Linked::that_has(gateway, off, &[]);
    assert!(back.told() == 0);
    back.says(gateway, has(&[]));
    assert!(back.told() == 0);
}

#[tokio::test]
async fn an_agent_stays_when_its_unclear_why_it_has_no_profile() {
    let given = |info: &mut WorkerInfo| {
        let versions = info.agents.versions.values_mut();
        versions.for_each(|its| its.is_given = true);
    };
    let coming = |info: &mut WorkerInfo| {
        info.agents.installing = Some(std::mem::take(&mut info.agents.installed));
    };
    let failed = |info: &mut WorkerInfo| {
        coming(info);
        let failed = (CODEX.name().to_owned(), AgentFailure::default());
        info.agents.failed_agents = Some([failed].into());
    };
    let cases: [(&str, Changed); 7] = [
        ("it never had the profile", &|info| {
            info.agents.profiles.clear()
        }),
        ("it isn't meh's own copy", &given),
        ("nobody knows whose copy it is", &|info| {
            info.agents.versions.clear()
        }),
        ("it's being installed", &coming),
        ("it couldn't be installed", &failed),
        ("it didn't say what's installed", &|info| {
            info.agents.installing = None
        }),
        ("it has none", &|info| info.agents.installed.clear()),
    ];
    for (why, change) in cases {
        for is_off in [false, true] {
            let bench = Bench::new();
            let gateway = &bench.gateway;
            let (id, profile) = (join(gateway, 2), add(gateway, 1));
            let mut info = has(&[profile]);
            change(&mut info);
            if why.contains("didn't say") {
                info.agents.installed.clear();
            }
            let mut its = Linked::new(gateway, id);
            its.says(gateway, info);
            if is_off {
                its.leaves(gateway);
                remove(gateway, profile);
                its = Linked::new(gateway, id);
            } else {
                remove(gateway, profile);
            }
            its.says(gateway, has(&[]));
            assert!(its.told() == 0, "{why}, {is_off}");
        }
    }
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let (id, profile) = (join(gateway, 2), add(gateway, 1));
    remove(gateway, profile);
    let mut its = Linked::that_has(gateway, id, &[]);
    assert!(its.told() == 0, "it never said anything before");
}

#[tokio::test]
async fn what_isnt_mehs_own_when_a_device_is_back_stays() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let (id, profile) = (join(gateway, 2), add(gateway, 1));
    Linked::that_has(gateway, id, &[profile]).leaves(gateway);
    remove(gateway, profile);
    let mut info = has(&[]);
    info.agents
        .versions
        .values_mut()
        .for_each(|its| its.is_given = true);
    let mut its = Linked::new(gateway, id);
    its.says(gateway, info);
    its.says(gateway, has(&[]));
    assert!(its.told() == 0);
}

#[tokio::test]
async fn an_agent_goes_only_once_no_profile_is_left_for_it() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let (a, b) = (join(gateway, 2), join(gateway, 3));
    let (first, second) = (add(gateway, 1), add(gateway, 2));
    Linked::that_has(gateway, a, &[first]).leaves(gateway);
    let mut b = Linked::that_has(gateway, b, &[second]);
    remove(gateway, first);
    let mut its = Linked::that_has(gateway, a, &[]);
    assert!(its.told() == 0, "the other one is left");
    its.leaves(gateway);

    remove(gateway, second);
    assert_eq!(b.told(), 1);
    let again = add(gateway, 3);
    let mut its = Linked::that_has(gateway, a, &[]);
    assert!(its.told() == 0, "there's one again");
    remove(gateway, again);
    assert_eq!(its.told(), 1);
}

#[tokio::test]
async fn an_agent_someone_sets_up_again_stays() {
    type Asks = fn(Gateway, Caller, DeviceId) -> JoinHandle<()>;
    let installs: Asks = |gateway, caller, device| {
        let harness = CODEX;
        let asked = InstallAgent {
            device,
            harness,
            again: false,
        };
        tokio::spawn(async move { drop(adding::install(gateway, caller, asked).await) })
    };
    let signs_in: Asks = |gateway, caller, device| {
        let asked = SignInToAgent {
            profile: ProfileId::made_at(9),
            device,
            harness: CODEX,
            group: None,
            habitat: None,
        };
        tokio::spawn(async move {
            drop(signing_in::start(gateway, caller, asked, |_, _, _| None).await)
        })
    };
    let adds_a_key: Asks = |gateway, caller, device| {
        let from = ProfileSource::Key {
            device,
            harness: CODEX,
            key: Hidden("sk-1234".into()),
        };
        let (id, group) = (ProfileId::made_at(9), None);
        let asked = AddProfile { id, group, from };
        tokio::spawn(async move { drop(adding::add(gateway, caller, asked).await) })
    };
    let looks: Asks = |gateway, caller, device| {
        let asked = GetAccounts { device };
        tokio::spawn(async move { drop(adding::get_accounts(gateway, caller, asked).await) })
    };
    for (asks, stays) in [
        (installs, true),
        (signs_in, true),
        (adds_a_key, true),
        (looks, false),
    ] {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let works = tokio::spawn(gateway.clone().works());
        let laptop = Laptop::joins(gateway);
        let caller = gateway.lets_in(laptop.id, &[Scope::Admin]).unwrap();
        let (id, profile) = (join(gateway, 2), add(gateway, 1));
        Linked::that_has(gateway, id, &[profile]).leaves(gateway);
        remove(gateway, profile);
        let mut its = Linked::new(gateway, id);
        let is_passed_on = async || {
            let core = gateway.core();
            core.links.get(&id).unwrap().pending.len()
        };
        let before = is_passed_on().await;
        let asked = asks(gateway.clone(), caller, id);
        meh_testing::until(is_passed_on, |pending| *pending > before).await;
        asked.abort();
        its.says(gateway, has(&[]));
        let mut is_off = false;
        while let Ok(order) = its.orders.try_recv() {
            if let What::Worker(order::Worker { command }) = order.what
                && let WorkerCommand::UseAgent(its) = command
            {
                is_off |= !its.on;
            }
        }
        assert_eq!(is_off, !stays);
        works.abort();
    }
}

#[tokio::test]
async fn who_takes_a_devices_place_removes_its_agents_unless_someone_uses_them() {
    let says = |own: OwnSignIn, machine: &str| WorkerInfo {
        machine: Some(machine.into()),
        agents: AgentsThere {
            own_sign_ins: Some([(CODEX.name().to_owned(), own)].into()),
            ..has(&[]).agents
        },
        ..has(&[])
    };
    let cases = [
        (OwnSignIn::Nobody, false, true),
        (OwnSignIn::WithoutAProfile, false, false),
        (OwnSignIn::Unknown, false, false),
        (OwnSignIn::Nobody, true, false),
    ];
    for (own, is_set_up, is_removed) in cases {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let (old, new) = (join(gateway, 2), join(gateway, 3));
        let profile = add(gateway, 1);
        let mut info = has(&[profile]);
        info.machine = Some("tower".into());
        let its = Linked::new(gateway, old);
        its.says(gateway, info);
        its.leaves(gateway);
        remove(gateway, profile);
        assert!(noted(gateway).contains(&old));
        Linked::new(gateway, new).says(gateway, says(own, "tower"));
        if is_set_up {
            sets_it_up(gateway, new);
        }
        let replaces = ReplaceDevice { device: new, old };
        let replaced = gateway
            .core()
            .save(While::ItsTheGateway, Keep::ForSure, |step| {
                step.replace(&replaces)
            });
        replaced.unwrap();
        let mut its = Linked::new(gateway, new);
        its.says(gateway, says(own, "tower"));
        assert_eq!(its.told(), usize::from(is_removed), "{own:?}");
    }
}

#[tokio::test]
async fn one_that_lost_its_profile_before_that_was_removed_hears_it_too() {
    let cases = [
        (Some(OwnSignIn::Nobody), true),
        (Some(OwnSignIn::Refused), true),
        (Some(OwnSignIn::WithAProfile), true),
        (Some(OwnSignIn::WithoutAProfile), false),
        (Some(OwnSignIn::Unknown), false),
        (None, false),
    ];
    for (own, goes) in cases {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let (id, profile) = (join(gateway, 2), add(gateway, 1));
        let mut its = Linked::that_has(gateway, id, &[profile]);
        let mut info = has(&[]);
        info.agents.own_sign_ins = own.map(|own| [(CODEX.name().to_owned(), own)].into());
        its.says(gateway, info);
        assert!(its.told() == 0, "the profile is still there");
        remove(gateway, profile);
        assert_eq!(its.told(), usize::from(goes), "{own:?}");
    }
}

#[tokio::test]
async fn one_where_someone_signs_in_again_outside_meh_keeps_it() {
    let own = |own, profiles: &[ProfileId]| WorkerInfo {
        agents: AgentsThere {
            own_sign_ins: Some([(CODEX.name().to_owned(), own)].into()),
            ..has(profiles).agents
        },
        ..has(profiles)
    };
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let (id, profile) = (join(gateway, 2), add(gateway, 1));
    let mut its = Linked::new(gateway, id);
    its.says(gateway, own(OwnSignIn::WithAProfile, &[profile]));
    its.says(gateway, own(OwnSignIn::Nobody, &[]));
    assert_eq!(noted(gateway).len(), 1);
    its.says(gateway, own(OwnSignIn::WithAProfile, &[profile]));
    assert!(noted(gateway).is_empty(), "it has it again");

    its.says(gateway, own(OwnSignIn::Nobody, &[]));
    its.says(gateway, own(OwnSignIn::WithoutAProfile, &[]));
    remove(gateway, profile);
    assert!(its.told() == 0, "it's someone else's now");
}

#[tokio::test]
async fn one_where_someone_may_have_signed_in_unseen_keeps_it() {
    let own = |own: Option<OwnSignIn>, profiles: &[ProfileId]| WorkerInfo {
        agents: AgentsThere {
            own_sign_ins: own.map(|own| [(CODEX.name().to_owned(), own)].into()),
            ..has(profiles).agents
        },
        ..has(profiles)
    };
    for signed_out in [OwnSignIn::Nobody, OwnSignIn::Refused] {
        for removed_early in [false, true] {
            let bench = Bench::new();
            let gateway = &bench.gateway;
            let (id, profile) = (join(gateway, 2), add(gateway, 1));
            let its = Linked::new(gateway, id);
            its.says(gateway, own(Some(OwnSignIn::WithAProfile), &[profile]));
            its.says(gateway, own(Some(signed_out), &[]));
            its.leaves(gateway);

            let gateway = &bench.opened_again();
            let mut back = Linked::new(gateway, id);
            if removed_early {
                remove(gateway, profile);
            }
            let starts = WorkerInfo {
                is_getting_ready: true,
                ..WorkerInfo::default()
            };
            back.says(gateway, starts);
            back.says(gateway, own(None, &[]));
            back.says(gateway, own(Some(OwnSignIn::WithoutAProfile), &[]));
            if !removed_early {
                remove(gateway, profile);
            }
            assert!(back.told() == 0, "{signed_out:?}, {removed_early}");
        }
    }
}

#[tokio::test]
async fn one_where_someone_signs_in_outside_meh_beside_a_key_keeps_it() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let (id, key) = (join(gateway, 2), add(gateway, 1));
    let mut its = Linked::new(gateway, id);
    for own in [OwnSignIn::Nobody, OwnSignIn::WithoutAProfile] {
        let own_sign_ins = Some([(CODEX.name().to_owned(), own)].into());
        its.says(
            gateway,
            WorkerInfo {
                agents: AgentsThere {
                    own_sign_ins,
                    ..has(&[key]).agents
                },
                ..has(&[key])
            },
        );
    }
    remove(gateway, key);
    assert!(its.told() == 0);
}

#[tokio::test]
async fn one_that_loses_two_profiles_one_by_one_is_told() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let id = join(gateway, 2);
    let (first, second) = (add(gateway, 1), add(gateway, 2));
    let mut its = Linked::that_has(gateway, id, &[first, second]);
    remove(gateway, first);
    its.says(gateway, has(&[second]));
    let without = [(CODEX.name().to_owned(), OwnSignIn::WithoutAProfile)];
    its.says(
        gateway,
        WorkerInfo {
            agents: AgentsThere {
                own_sign_ins: Some(without.into()),
                ..has(&[]).agents
            },
            ..has(&[])
        },
    );
    remove(gateway, second);
    assert_eq!(its.told(), 1);
}

#[tokio::test]
async fn one_whose_own_profile_went_first_is_told_though_its_still_signed_in() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let (id, own, other) = (join(gateway, 2), add(gateway, 1), add(gateway, 2));
    let mut its = Linked::that_has(gateway, id, &[own]);
    remove(gateway, own);
    let without = [(CODEX.name().to_owned(), OwnSignIn::WithoutAProfile)];
    let own_sign_ins = Some(without.into());
    its.says(
        gateway,
        WorkerInfo {
            agents: AgentsThere {
                own_sign_ins,
                ..has(&[]).agents
            },
            ..has(&[])
        },
    );
    assert!(its.told() == 0);
    remove(gateway, other);
    assert_eq!(its.told(), 1);
}

#[tokio::test]
async fn one_whose_sign_in_was_already_refused_hears_it_too() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let (id, profile) = (join(gateway, 2), add(gateway, 1));
    let mut its = Linked::new(gateway, id);
    let refused = [(CODEX.name().to_owned(), OwnSignIn::Refused)];
    let own_sign_ins = Some(refused.into());
    its.says(
        gateway,
        WorkerInfo {
            agents: AgentsThere {
                own_sign_ins,
                ..has(&[]).agents
            },
            ..has(&[])
        },
    );
    remove(gateway, profile);
    assert_eq!(its.told(), 1);
}

#[tokio::test]
async fn one_set_up_again_before_it_answered_is_told_the_next_time() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let (id, first) = (join(gateway, 2), add(gateway, 1));
    let mut its = Linked::that_has(gateway, id, &[first]);
    remove(gateway, first);
    assert_eq!(its.told(), 1);
    sets_it_up(gateway, id);
    let second = add(gateway, 2);
    its.says(gateway, has(&[second]));
    remove(gateway, second);
    assert_eq!(its.told(), 1);
}

#[tokio::test]
async fn an_agent_thats_still_coming_when_a_device_is_back_goes_once_its_there() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let (id, profile) = (join(gateway, 2), add(gateway, 1));
    Linked::that_has(gateway, id, &[profile]).leaves(gateway);
    remove(gateway, profile);
    let mut its = Linked::new(gateway, id);
    let mut coming = has(&[]);
    coming.agents.installing = Some(std::mem::take(&mut coming.agents.installed));
    its.says(gateway, coming);
    assert!(its.told() == 0);
    its.says(gateway, has(&[]));
    assert_eq!(its.told(), 1);
}

#[tokio::test]
async fn a_removed_device_leaves_no_note_behind() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let (id, profile) = (join(gateway, 2), add(gateway, 1));
    Linked::that_has(gateway, id, &[profile]).leaves(gateway);
    remove(gateway, profile);
    assert_eq!(noted(gateway).len(), 1);
    gateway.set(RemoveDevice { device: id }).unwrap();
    assert!(noted(gateway).is_empty());
    assert!(noted(&bench.opened_again()).is_empty());
}

#[tokio::test]
async fn a_profile_goes_together_with_the_note_of_who_had_its_agent() {
    let bench = Bench::new();
    let gateway = &bench.gateway;
    let (id, profile) = (join(gateway, 2), add(gateway, 1));
    Linked::that_has(gateway, id, &[profile]).leaves(gateway);
    let removes = || gateway.set(RemoveProfile { profile });
    assert!(bench.refused_at_each_write(removes) > 1);
    assert_eq!(noted(&bench.opened_again()), [id]);
}
