use super::*;
use crate::{
    gateway::{
        bench::{Adds, Bench, Laptop, allow_writes, at_once, code, pairs, with_a_thread},
        components::{members::knock, notifications::say_what_rings},
        shared::{devices::raise, flags::Raised},
    },
    now_ms,
};
use meh_link::api::{
    AgentVersion, News, Report, Scope,
    flags::{Evidence, Flag, Icon},
    members::Knock,
    notifications::{ListNotifications, Notification, NotificationPage, SayWhatRings, Updated},
};
use meh_link::{
    concern::Concern,
    keys::DeviceKey,
    pairing::{DeviceKind, Introduction},
};
use meh_proto::{
    event::{Event, EventKind, TurnEnd, Usage},
    id::{DeviceId, ProjectId, QuestionId, ThreadId},
    profile::Harness,
};

const MINUTE_MS: u64 = 60 * 1000;

struct Home {
    bench: Bench,
    laptop: Laptop,
    worker: (DeviceId, u64),
    thread: ThreadId,
}

impl Home {
    fn new() -> Self {
        let bench = Bench::new();
        let laptop = Laptop::joins(&bench.gateway);
        let (worker, link, thread) = with_a_thread(&bench);
        let mut core = bench.gateway.core();
        core.view().devices_mut().opens(laptop.id);
        drop(core);
        Self {
            bench,
            laptop,
            worker: (worker, link),
            thread,
        }
    }

    fn hears(&self, kinds: impl IntoIterator<Item = EventKind>) -> Result<()> {
        let gateway = &self.bench.gateway;
        let listed = gateway.index().threads.remove(&self.thread).unwrap();
        let mut summary = listed.summary;
        for kind in kinds {
            summary.note_what_shows();
            let event = Event {
                seq: summary.seq + 1,
                at_ms: now_ms(),
                kind,
            };
            summary.apply(&event).unwrap();
        }
        let changed = Report::Thread {
            thread: self.thread,
            project: ProjectId::made_at(1),
            summary: Box::new(summary),
        };
        let (worker, link) = self.worker;
        gateway.report(worker, link, vec![changed]).map(drop)
    }

    fn fails(&self) -> Result<()> {
        let end = TurnEnd::Failed { error: "no".into() };
        let usage = Usage::default();
        self.hears([EventKind::TurnStarted, EventKind::turn_finished(end, usage)])
    }

    fn finishes(&self) {
        let usage = Usage::default();
        let end = EventKind::turn_finished(TurnEnd::Finished, usage);
        self.hears([EventKind::TurnStarted, end]).unwrap();
    }

    fn opens_another(&self, kind: DeviceKind) -> DeviceId {
        let device = Introduction {
            id: DeviceId::made_at(10),
            key: DeviceKey::generate().public(),
            name: "another".into(),
            kind,
        };
        let id = device.id;
        let gateway = &self.bench.gateway;
        gateway.set(Adds::Device { device }).unwrap();
        gateway.core().view().devices_mut().opens(id);
        id
    }

    fn says_what_rings(&self, app: DeviceId, needs_you: bool, finished: bool) {
        let gateway = self.bench.gateway.clone();
        let caller = gateway.lets_in(app, &[Scope::Read]).unwrap();
        let rings = SayWhatRings {
            needs_you,
            finished,
        };
        at_once(say_what_rings(gateway, caller, rings)).unwrap();
    }

    fn asks(&self) {
        self.hears([EventKind::Asked {
            id: QuestionId::made_at(1),
            question: "Which?".into(),
            choices: vec![],
            pick: None,
            blocks: false,
            offer: None,
        }])
        .unwrap();
    }

    fn caller(&self) -> Caller {
        let gateway = &self.bench.gateway;
        gateway.lets_in(self.laptop.id, &[Scope::Admin]).unwrap()
    }

    fn page(&self) -> NotificationPage {
        let asked = ListNotifications::default();
        let gateway = self.bench.gateway.clone();
        let page = at_once(list_notifications(gateway, self.caller(), asked));
        page.unwrap()
    }

    fn all(&self) -> Vec<Notification> {
        self.page().items
    }

    fn its_id(&self) -> String {
        let unread = self.bench.gateway.index().notifications.unread;
        unread[&self.thread].id.clone()
    }

    fn goes_away(&self) {
        let (worker, link) = self.worker;
        self.bench.gateway.unlink(worker, link);
    }
}

fn rings(home: &Home, does: impl FnOnce()) -> usize {
    let (_, mut news) = home.bench.gateway.news();
    does();
    let told = std::iter::from_fn(|| news.try_recv().ok());
    told.filter(|heard| matches!(heard.1, News::Alert { .. }))
        .count()
}

#[test]
fn a_question_rings_once_also_after_a_restart() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    assert_eq!(rings(&home, || home.asks()), 1);
    assert_eq!(rings(&home, || gateway.tick(now_ms() + MINUTE_MS)), 0);
    let again = home.bench.opened_again();
    again.core().view().devices_mut().opens(home.laptop.id);
    let (_, mut news) = again.news();
    again.tick(now_ms() + MINUTE_MS);
    let mut told = std::iter::from_fn(|| news.try_recv().ok());
    assert!(!told.any(|heard| matches!(heard.1, News::Alert { .. })));
}

#[test]
fn what_couldnt_be_saved_as_rung_rings_later_and_only_once() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    gateway.core().view().devices_mut().closes(home.laptop.id);
    assert_eq!(rings(&home, || home.asks()), 0, "nobody can hear it");
    gateway.core().view().devices_mut().opens(home.laptop.id);
    gateway.tick(0);
    let database = home.bench.refuse("INSERT ON notifications");
    assert_eq!(rings(&home, || gateway.tick(now_ms())), 0);
    database.execute_batch("DROP TRIGGER refuse").unwrap();
    assert_eq!(rings(&home, || gateway.tick(now_ms())), 1);
    assert_eq!(rings(&home, || gateway.tick(now_ms())), 0);
}

#[test]
fn what_came_before_a_phone_was_paired_doesnt_ring_there() {
    let fails = |home: &Home| home.fails().unwrap();
    for happens in [Home::finishes, Home::asks, fails] {
        let home = Home::new();
        let gateway = &home.bench.gateway;
        gateway.core().view().devices_mut().closes(home.laptop.id);
        assert_eq!(rings(&home, || happens(&home)), 0, "nobody can hear it");
        let before = gateway.index().notifications.unread;
        assert!(before.contains_key(&home.thread));

        let phone = Introduction {
            id: DeviceId::made_at(10),
            key: DeviceKey::generate().public(),
            name: "phone".into(),
            kind: DeviceKind::Phone,
        };
        gateway.offer(code());
        pairs(gateway, &phone).unwrap();
        gateway.core().view().devices_mut().opens(phone.id);
        let later = || gateway.tick(now_ms() + MINUTE_MS);
        assert_eq!(rings(&home, later), 0);
        assert_eq!(gateway.index().notifications.unread, before);
        assert_eq!(rings(&home, || home.fails().unwrap()), 1, "it's new");
    }
}

#[test]
fn reading_and_clearing_are_one_save_each() {
    for clears in [false, true] {
        let home = Home::new();
        home.fails().unwrap();
        home.goes_away();
        let ids = vec![home.its_id()];
        let gateway = &home.bench.gateway;
        let refused = home.bench.refused_at_each_write(|| {
            let (gateway, caller, ids) = (gateway.clone(), home.caller(), ids.clone());
            match clears {
                true => at_once(clear_notifications(
                    gateway,
                    caller,
                    ClearNotifications { ids },
                )),
                false => at_once(read_notifications(
                    gateway,
                    caller,
                    ReadNotifications { ids, upto_ms: None },
                )),
            }
        });
        assert!(refused >= 2, "{refused}");
        let index = gateway.index();
        assert!(index.notifications.unread.is_empty());
        assert_eq!(index.threads[&home.thread].summary.unread, None);
        assert_eq!(home.all().len(), usize::from(!clears));
        let again = home.bench.opened_again().index();
        assert_eq!(again.notifications, index.notifications);
    }
}

#[test]
fn a_thread_isnt_listed_without_its_notification() {
    let home = Home::new();
    let before = home.bench.everything();
    for number in 1.. {
        let database = home.bench.refuse_write(number);
        let is_listed = home.fails().is_ok();
        allow_writes(&database);
        if is_listed {
            assert_eq!(number, 4, "the thread, twice, and its notification");
            assert!(!home.its_id().is_empty());
            return;
        }
        assert_eq!(home.bench.everything(), before);
    }
}

fn who_rang(home: &Home, does: impl FnOnce()) -> Vec<(DeviceId, News)> {
    let (_, mut news) = home.bench.gateway.news();
    does();
    let told = std::iter::from_fn(|| news.try_recv().ok());
    let told = told.filter_map(|(who, news)| Some((who?, news)));
    told.collect()
}

#[test]
fn an_app_that_shows_nothing_is_never_told_to_ring() {
    let home = Home::new();
    let phone = home.opens_another(DeviceKind::Phone);
    home.says_what_rings(phone, false, false);
    let rang = who_rang(&home, || home.asks()).into_iter();
    let rang: Vec<_> = rang.map(|(who, _)| who).collect();
    assert_eq!(rang, [home.laptop.id], "a phone goes first otherwise");
}

#[test]
fn a_phone_that_may_not_sign_in_never_rings_for_it() {
    let home = Home::new();
    let phone = home.opens_another(DeviceKind::Phone);
    let who = |what| notifications::who_rings(&home.bench.gateway.core().view(), now_ms(), what);
    assert_eq!(who(Ringing::ToSignIn), Some(phone));
    let off = home.bench.edits(|state| {
        let phone = state.devices.get_mut(&phone).unwrap();
        phone.turn(Scope::Manage, false);
    });
    off.unwrap();
    assert_eq!(who(Ringing::ToSignIn), Some(home.laptop.id));
    assert_eq!(who(Ringing::NeedsYou), Some(phone), "it still answers");
}

#[test]
fn whats_finished_stays_unread_without_a_sound_if_no_open_app_plays_it() {
    for (is_open, rings_later) in [(true, 0), (false, 1)] {
        let home = Home::new();
        let gateway = &home.bench.gateway;
        home.says_what_rings(home.laptop.id, true, false);
        if !is_open {
            gateway.core().view().devices_mut().closes(home.laptop.id);
        }
        home.finishes();
        let later = now_ms() + 10 * MINUTE_MS;
        assert_eq!(rings(&home, || gateway.tick(later)), 0);
        assert_eq!(gateway.index().notifications.unread.len(), 1);
        home.says_what_rings(home.laptop.id, true, true);
        if !is_open {
            gateway.core().view().devices_mut().opens(home.laptop.id);
        }
        assert_eq!(rings(&home, || gateway.tick(later)), rings_later);
        assert_eq!(rings(&home, || home.asks()), 1, "that always rings");
    }
}

#[test]
fn a_question_about_a_device_rings_once_in_an_app_that_can_answer_it() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    home.opens_another(DeviceKind::Phone);
    let (device, _) = home.worker;
    let about = Concern::CopiedKey;
    gateway
        .with(|core| {
            core.save(While::ItsTheGateway, Keep::Soon, |step| {
                raise(step, device, about)
            })
        })
        .unwrap();
    let rang = |after_ms| who_rang(&home, || gateway.tick(now_ms() + after_ms));
    assert_eq!(rang(0), [], "it may be answered at once");
    let alert = News::DeviceAlert { device, about };
    assert_eq!(rang(MINUTE_MS), [(home.laptop.id, alert)]);
    assert_eq!(rang(2 * MINUTE_MS), []);
    let again = home.bench.opened_again();
    again.core().view().devices_mut().opens(home.laptop.id);
    let (_, mut news) = again.news();
    again.tick(now_ms() + 3 * MINUTE_MS);
    let mut told = std::iter::from_fn(|| news.try_recv().ok());
    assert!(!told.any(|heard| matches!(heard.1, News::DeviceAlert { .. })));
}

#[test]
fn a_device_at_the_door_rings_once_while_it_waits() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    home.opens_another(DeviceKind::Phone);
    let device = DeviceId::made_at(12);
    let knocks = || {
        let name = "MacBook".into();
        let asked = Knock { device, name };
        at_once(knock(gateway.clone(), asked)).unwrap();
    };
    let rang = || {
        who_rang(&home, || {
            knocks();
            gateway.tick(now_ms());
        })
    };
    let alert = News::DoorAlert { device };
    assert_eq!(rang(), [(home.laptop.id, alert)]);
    assert_eq!(rang(), []);
}

#[test]
fn what_a_device_says_it_updated_is_a_read_notification() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    let (worker, link) = home.worker;
    let agent = Harness::Codex;
    let has = |version: &str| {
        let mut info = gateway.index().workers[&worker].clone();
        let its = AgentVersion {
            version: version.into(),
            ..AgentVersion::default()
        };
        info.agents.versions.insert(agent.name().to_owned(), its);
        let reports = vec![Report::Info { info }];
        gateway.report(worker, link, reports).unwrap();
        gateway.tick(now_ms());
        home.page().updates
    };
    assert_eq!(has("0.150.0"), []);
    let updates = has("0.151.0");
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].what, Updated::Agent { agent });
    assert_eq!(updates[0].on, [worker].into());
    let index = gateway.index();
    assert!(index.notifications.unread.is_empty());
    assert_eq!(index.notifications.updated_ms, updates[0].at_ms);
    assert_eq!(has("0.151.0").len(), 1, "it's logged once");
}

#[test]
fn an_offline_phone_with_a_push_pass_is_picked_unless_the_relay_is_off() {
    use crate::gateway::components::notifications::register_push;
    use meh_link::{
        api::{
            notifications::{PushRegistration, RegisterPush},
            settings::Change,
        },
        push::PushKeyPair,
    };

    let home = Home::new();
    let gateway = &home.bench.gateway;
    let phone = home.opens_another(DeviceKind::Phone);
    let caller = gateway.lets_in(phone, &[Scope::Read]).unwrap();
    let keys = PushKeyPair::generate();
    let registration = PushRegistration {
        token: "a".repeat(64),
        pass: "pass.mac".into(),
        key: keys.public(),
        sandbox: false,
    };
    at_once(register_push(
        gateway.clone(),
        caller,
        RegisterPush {
            push: Some(registration),
        },
    ))
    .unwrap();

    gateway.core().view().devices_mut().closes(home.laptop.id);
    gateway.core().view().devices_mut().closes(phone);

    assert_eq!(
        notifications::who_rings(&gateway.core().view(), now_ms(), Ringing::NeedsYou),
        Some(phone)
    );
    home.asks();
    let due = notifications::due(&gateway.core().view(), now_ms());
    assert_eq!(due.alerts.len(), 0);
    assert_eq!(due.pushes.len(), 1);
    assert_eq!(due.pushes[0].0, phone);
    assert!(
        due.settled.is_empty(),
        "not settled until the relay takes it"
    );

    gateway.set(Change::PushRelay { on: false }).unwrap();
    assert_eq!(
        notifications::who_rings(&gateway.core().view(), now_ms(), Ringing::NeedsYou),
        None
    );

    gateway.set(Change::PushRelay { on: true }).unwrap();
    assert_eq!(
        notifications::who_rings(&gateway.core().view(), now_ms(), Ringing::NeedsYou),
        Some(phone)
    );

    let again = home.bench.opened_again();
    assert_eq!(
        notifications::who_rings(&again.core().view(), now_ms(), Ringing::NeedsYou),
        Some(phone),
        "push registration survives restarts"
    );
}

#[test]
fn subthreads_ring_only_when_directly_blocked_and_held_writes_stay_quiet() {
    use meh_proto::{
        event::ModelChoice,
        id::ProfileId,
        thread::{Summary, WaitsForYou},
    };

    let home = Home::new();
    let gateway = &home.bench.gateway;
    let (worker, link) = home.worker;
    let child = ThreadId::made_at(20);
    let mut summary = Summary::start(&Event {
        seq: 1,
        at_ms: now_ms(),
        kind: EventKind::Created {
            title: "Child".into(),
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "m".into(),
                effort: None,
            },
            parent: Some(home.thread),
            is_sandboxed: false,
        },
    })
    .unwrap();
    let report = |summary: &Summary| {
        gateway
            .report(
                worker,
                link,
                vec![Report::Thread {
                    thread: child,
                    project: ProjectId::made_at(1),
                    summary: Box::new(summary.clone()),
                }],
            )
            .unwrap();
    };
    let apply = |summary: &mut Summary, kind: EventKind| {
        summary.note_what_shows();
        let event = Event {
            seq: summary.seq + 1,
            at_ms: now_ms(),
            kind,
        };
        summary.apply(&event).unwrap();
    };
    report(&summary);

    apply(&mut summary, EventKind::TurnStarted);
    apply(
        &mut summary,
        EventKind::turn_finished(TurnEnd::Finished, Usage::default()),
    );
    apply(
        &mut summary,
        EventKind::Unread {
            unread: true,
            because: None,
        },
    );
    assert_eq!(
        rings(&home, || {
            report(&summary);
            gateway.tick(now_ms() + 10 * MINUTE_MS);
        }),
        0,
        "subthread finishing stays silent"
    );
    assert!(gateway.index().notifications.unread.contains_key(&child));

    apply(&mut summary, EventKind::TurnStarted);
    apply(
        &mut summary,
        EventKind::turn_finished(
            TurnEnd::Failed {
                error: "boom".into(),
            },
            Usage::default(),
        ),
    );
    apply(
        &mut summary,
        EventKind::Unread {
            unread: true,
            because: None,
        },
    );
    assert_eq!(
        rings(&home, || report(&summary)),
        0,
        "subthread failure reports to its parent instead of ringing"
    );

    apply(&mut summary, EventKind::TurnStarted);
    apply(
        &mut summary,
        EventKind::Asked {
            id: QuestionId::made_at(2),
            question: "Which way?".into(),
            choices: vec![],
            pick: None,
            blocks: true,
            offer: None,
        },
    );
    assert_eq!(
        rings(&home, || report(&summary)),
        1,
        "a subthread directly blocked on you rings"
    );

    let mut parent = gateway
        .index()
        .threads
        .remove(&home.thread)
        .unwrap()
        .summary;
    parent.waits_for_you = Some(WaitsForYou::YouStoppedIt);
    apply(
        &mut parent,
        EventKind::Unread {
            unread: true,
            because: Some("\"Child\" wrote to it. You stopped it, so now it waits for you.".into()),
        },
    );
    assert_eq!(
        rings(&home, || {
            gateway
                .report(
                    worker,
                    link,
                    vec![Report::Thread {
                        thread: home.thread,
                        project: ProjectId::made_at(1),
                        summary: Box::new(parent.clone()),
                    }],
                )
                .unwrap();
        }),
        0,
        "a subthread writing to a held parent stays silent"
    );
    assert!(
        gateway
            .index()
            .notifications
            .unread
            .contains_key(&home.thread)
    );
}

#[test]
fn a_device_in_doubt_sees_that_something_was_changed_but_never_the_evidence() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    let (worker, _) = home.worker;
    let evidence = Evidence {
        name: "a.md".into(),
        word: "Changed".into(),
        at_ms: None,
        text: vec!["+ secret".into()],
    };
    let raised = Raised {
        about: "a skill".into(),
        goes_on: true,
        is_read: false,
        flag: Flag {
            title: "The skill ship was changed".into(),
            of: None,
            did: None,
            icon: Icon::Files,
            on: worker,
            thread: None,
            evidence: vec![evidence],
            has_more: false,
        },
    };
    flags::raise_now(gateway, |_| Some(raised));
    gateway.tick(now_ms());
    let doubts = |device, about| {
        let saved = gateway.with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                raise(step, device, about)
            })
        });
        assert!(saved.unwrap());
    };
    let page = || {
        let asked = ListNotifications {
            flags: true,
            ..ListNotifications::default()
        };
        let page = list_notifications(gateway.clone(), home.caller(), asked);
        at_once(page).unwrap()
    };
    let reads = |id: &str| {
        let ids = vec![id.to_owned()];
        let read = read_notifications(
            gateway.clone(),
            home.caller(),
            ReadNotifications { ids, upto_ms: None },
        );
        at_once(read).unwrap();
        gateway.index().notifications.flags.len()
    };
    let id = gateway.index().notifications.flags[0].id.clone();
    let clear = ClearNotifications { ids: vec![id] };
    at_once(clear_notifications(gateway.clone(), home.caller(), clear)).unwrap();
    assert_eq!(
        gateway.index().notifications.flags.len(),
        1,
        "it's still unread"
    );
    doubts(worker, Concern::CopiedKey);
    let trusted = page();
    assert_eq!(trusted.flags[0].flag.evidence.len(), 1);
    assert!(trusted.copied_keys.contains_key(&worker));
    let shown = serde_json::to_string(&gateway.index()).unwrap();
    assert!(shown.contains("The skill ship") && !shown.contains("secret"));

    doubts(home.laptop.id, Concern::CopiedKey);
    let in_doubt = page();
    let without = trusted.flags[0].clone().without_evidence();
    assert_eq!(in_doubt.flags, [without]);
    assert!(in_doubt.copied_keys.is_empty());
    assert_eq!(reads(&trusted.flags[0].id), 1, "nor can it hide it");
}
