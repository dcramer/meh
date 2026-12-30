use super::*;
use crate::{
    components::{
        members::request_join,
        notifications::say_what_rings,
        spaces::tests::{keep_space, owned_by},
    },
    now_ms,
    shared::{devices::raise, flags::Raised, space_clients},
    test_harness::{
        Bench, Laptop, allow_writes, at_once, code, joins, pairs, summary, with_a_thread,
    },
};
use meh_link::api::{
    AgentVersion, News, Report, Scope, SpaceSummary,
    flags::{Evidence, Flag, Icon},
    members::Knock,
    notifications::{
        ListNotifications, Notification, NotificationPage, PushRegistration, RegisterPush,
        SayWhatRings, Updated,
    },
    settings::Change,
};
use meh_link::{
    keys::DeviceKey,
    pairing::{DeviceKind, Introduction},
    push::PushKeyPair,
    trust_alert::TrustAlert,
};
use meh_proto::{
    event::{Event, EventKind, TurnEnd, Usage},
    id::{DeviceId, ProfileId, ProjectId, QuestionId, SpaceId, ThreadId},
    profile::Harness,
    thread::Summary,
};

const MINUTE_MS: u64 = 60 * 1000;

struct Home {
    bench: Bench,
    laptop: Laptop,
    worker: (DeviceId, u64),
    thread: ThreadId,
}

fn apply(summary: &mut Summary, kind: EventKind) {
    summary.note_what_shows();
    let event = Event {
        seq: summary.seq + 1,
        at_ms: now_ms(),
        kind,
    };
    summary.apply(&event).unwrap();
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

    fn says(&self, thread: ThreadId, summary: Summary) -> Result<()> {
        let says = Report::Thread {
            thread,
            target: ProjectId::made_at(1).into(),
            summary: Box::new(summary),
        };
        let (worker, link) = self.worker;
        self.bench
            .gateway
            .report(worker, link, vec![says])
            .map(drop)
    }

    fn hears(&self, kinds: impl IntoIterator<Item = EventKind>) -> Result<()> {
        let gateway = &self.bench.gateway;
        let listed = gateway.index().threads.remove(&self.thread).unwrap();
        let mut summary = listed.summary;
        for kind in kinds {
            apply(&mut summary, kind);
        }
        self.says(self.thread, summary)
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
        let gateway = &self.bench.gateway;
        let id = joins(gateway, 10, "another", kind);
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

fn count_alerts(home: &Home, does: impl FnOnce()) -> usize {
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
    assert_eq!(count_alerts(&home, || home.asks()), 1);
    assert_eq!(
        count_alerts(&home, || gateway.tick(now_ms() + MINUTE_MS)),
        0
    );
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
    assert_eq!(count_alerts(&home, || home.asks()), 0, "nobody can hear it");
    gateway.core().view().devices_mut().opens(home.laptop.id);
    gateway.tick(0);
    let database = home.bench.refuse("INSERT ON notifications");
    assert_eq!(count_alerts(&home, || gateway.tick(now_ms())), 0);
    database.execute_batch("DROP TRIGGER refuse").unwrap();
    assert_eq!(count_alerts(&home, || gateway.tick(now_ms())), 1);
    assert_eq!(count_alerts(&home, || gateway.tick(now_ms())), 0);
}

#[test]
fn what_came_before_a_phone_was_paired_doesnt_ring_there() {
    let fails = |home: &Home| home.fails().unwrap();
    for happens in [Home::finishes, Home::asks, fails] {
        let home = Home::new();
        let gateway = &home.bench.gateway;
        gateway.core().view().devices_mut().closes(home.laptop.id);
        assert_eq!(
            count_alerts(&home, || happens(&home)),
            0,
            "nobody can hear it"
        );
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
        assert_eq!(count_alerts(&home, later), 0);
        assert_eq!(gateway.index().notifications.unread, before);
        assert_eq!(count_alerts(&home, || home.fails().unwrap()), 1, "it's new");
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

fn collect_alerts(home: &Home, does: impl FnOnce()) -> Vec<(DeviceId, News)> {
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
    let alerts_received = collect_alerts(&home, || home.asks()).into_iter();
    let alerts_received: Vec<_> = alerts_received.map(|(who, _)| who).collect();
    assert_eq!(
        alerts_received,
        [home.laptop.id],
        "a phone goes first otherwise"
    );
}

#[test]
fn a_phone_that_may_not_sign_in_never_rings_for_it() {
    let home = Home::new();
    let phone = home.opens_another(DeviceKind::Phone);
    let who =
        |what| notifications::pick_alert_target(&home.bench.gateway.core().view(), now_ms(), what);
    assert_eq!(who(AlertKind::ToSignIn), Some(phone));
    let off = home.bench.edits(|state| {
        let phone = state.devices.get_mut(&phone).unwrap();
        phone.turn(Scope::Manage, false);
    });
    off.unwrap();
    assert_eq!(who(AlertKind::ToSignIn), Some(home.laptop.id));
    assert_eq!(who(AlertKind::NeedsYou), Some(phone), "it still answers");
}

#[test]
fn whats_finished_stays_unread_without_a_sound_if_no_open_app_plays_it() {
    for (is_open, alerts_later) in [(true, 0), (false, 1)] {
        let home = Home::new();
        let gateway = &home.bench.gateway;
        home.says_what_rings(home.laptop.id, true, false);
        if !is_open {
            gateway.core().view().devices_mut().closes(home.laptop.id);
        }
        home.finishes();
        let later = now_ms() + 10 * MINUTE_MS;
        assert_eq!(count_alerts(&home, || gateway.tick(later)), 0);
        assert_eq!(gateway.index().notifications.unread.len(), 1);
        home.says_what_rings(home.laptop.id, true, true);
        if !is_open {
            gateway.core().view().devices_mut().opens(home.laptop.id);
        }
        assert_eq!(count_alerts(&home, || gateway.tick(later)), alerts_later);
        assert_eq!(count_alerts(&home, || home.asks()), 1, "that always rings");
    }
}

#[test]
fn a_question_about_a_device_rings_once_in_an_app_that_can_answer_it() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    home.opens_another(DeviceKind::Phone);
    let (device, _) = home.worker;
    let about = TrustAlert::CopiedKey;
    gateway
        .with(|core| {
            core.save(While::ItsTheGateway, Keep::Soon, |step| {
                raise(step, device, about)
            })
        })
        .unwrap();
    let alerts_received = |after_ms| collect_alerts(&home, || gateway.tick(now_ms() + after_ms));
    assert_eq!(alerts_received(0), [], "it may be answered at once");
    let alert = News::DeviceAlert { device, about };
    assert_eq!(alerts_received(MINUTE_MS), [(home.laptop.id, alert)]);
    assert_eq!(alerts_received(2 * MINUTE_MS), []);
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
    let request_join = || {
        let name = "MacBook".into();
        let asked = Knock { device, name };
        at_once(request_join(gateway.clone(), asked)).unwrap();
    };
    let alerts_received = || {
        collect_alerts(&home, || {
            request_join();
            gateway.tick(now_ms());
        })
    };
    let alert = News::DoorAlert { device };
    assert_eq!(alerts_received(), [(home.laptop.id, alert)]);
    assert_eq!(alerts_received(), []);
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

fn registers_push(gateway: &Gateway, phone: DeviceId, knows_spaces: bool) {
    let caller = gateway.lets_in(phone, &[Scope::Read]).unwrap();
    let push = PushRegistration {
        token: "a".repeat(64),
        pass: "pass.mac".into(),
        key: PushKeyPair::generate().public(),
        sandbox: false,
        knows_spaces,
    };
    let asked = RegisterPush { push: Some(push) };
    at_once(notifications::register_push(gateway.clone(), caller, asked)).unwrap();
}

#[test]
fn an_offline_phone_with_a_push_pass_is_picked_unless_the_relay_is_off() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    let phone = home.opens_another(DeviceKind::Phone);
    registers_push(gateway, phone, false);

    gateway.core().view().devices_mut().closes(home.laptop.id);
    gateway.core().view().devices_mut().closes(phone);

    assert_eq!(
        notifications::pick_alert_target(&gateway.core().view(), now_ms(), AlertKind::NeedsYou),
        Some(phone)
    );
    home.asks();
    let due = notifications::due_alerts(&gateway.core().view(), now_ms());
    assert_eq!(due.alerts.len(), 0);
    assert_eq!(due.pushes.len(), 1);
    assert_eq!(due.pushes[0].0, phone);
    assert!(
        due.settled.is_empty(),
        "not settled until the relay takes it"
    );

    gateway.set(Change::PushRelay { on: false }).unwrap();
    assert_eq!(
        notifications::pick_alert_target(&gateway.core().view(), now_ms(), AlertKind::NeedsYou),
        None
    );

    gateway.set(Change::PushRelay { on: true }).unwrap();
    assert_eq!(
        notifications::pick_alert_target(&gateway.core().view(), now_ms(), AlertKind::NeedsYou),
        Some(phone)
    );

    let again = home.bench.opened_again();
    assert_eq!(
        notifications::pick_alert_target(&again.core().view(), now_ms(), AlertKind::NeedsYou),
        Some(phone),
        "push registration survives restarts"
    );
}

#[test]
fn subthreads_ring_only_when_directly_blocked_and_held_writes_stay_quiet() {
    use meh_proto::{id::ProfileId, thread::WaitsForYou};

    let home = Home::new();
    let gateway = &home.bench.gateway;
    let child = ThreadId::made_at(20);
    let mut summary = meh_testing::thread_summary("Child", ProfileId::made_at(1), now_ms());
    summary.parent = Some(home.thread);
    let report = |summary: &Summary| home.says(child, summary.clone()).unwrap();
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
        count_alerts(&home, || {
            report(&summary);
            gateway.tick(now_ms() + 10 * MINUTE_MS);
        }),
        0,
        "subthread finishing stays silent"
    );
    assert!(
        !gateway.index().notifications.unread.contains_key(&child),
        "subthread finishing never becomes unread"
    );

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
        count_alerts(&home, || report(&summary)),
        0,
        "subthread failure reports to its parent instead of ringing"
    );
    assert!(
        !gateway.index().notifications.unread.contains_key(&child),
        "subthread failure never becomes unread"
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
        count_alerts(&home, || report(&summary)),
        1,
        "a subthread directly blocked on you rings"
    );
    assert!(gateway.index().notifications.unread.contains_key(&child));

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
        count_alerts(&home, || home.says(home.thread, parent.clone()).unwrap()),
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
            knows_spaces: true,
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
    doubts(worker, TrustAlert::CopiedKey);
    let trusted = page();
    assert_eq!(trusted.flags[0].flag.evidence.len(), 1);
    assert!(trusted.copied_keys.contains_key(&worker));
    let shown = serde_json::to_string(&gateway.index()).unwrap();
    assert!(shown.contains("The skill ship") && !shown.contains("secret"));

    doubts(home.laptop.id, TrustAlert::CopiedKey);
    let in_doubt = page();
    let without = trusted.flags[0].clone().without_evidence();
    assert_eq!(in_doubt.flags, [without]);
    assert!(in_doubt.copied_keys.is_empty());
    assert_eq!(reads(&trusted.flags[0].id), 1, "nor can it hide it");
}

#[test]
fn a_space_rings_in_an_app_that_shows_it() {
    let home = Home::new();
    let gateway = &home.bench.gateway;
    let phone = home.opens_another(DeviceKind::Phone);
    let (space, (worker, link)) = (SpaceId::made_at(1), home.worker);
    let its = SpaceSummary {
        thread_id: ThreadId::made_at(9),
        ..owned_by(worker)
    };
    let thread = its.thread_id;
    keep_space(gateway, space, &its);
    let opens = |app, knows: bool| {
        gateway.with(|core| space_clients::stream_opened(&mut core.view(), app, knows));
    };
    let closes = |app, knows: bool| {
        gateway.with(|core| space_clients::stream_closed(&mut core.view(), app, knows));
    };
    let mut seq = 0;
    let mut rings_in = || {
        let mut summary = summary(ProfileId::made_at(1));
        seq += 1;
        (summary.seq, summary.question) = (seq, None);
        let mut asked = summary.clone();
        let report = |summary: Summary| {
            let report = Report::Thread {
                thread,
                target: space.into(),
                summary: Box::new(summary),
            };
            gateway.report(worker, link, vec![report]).unwrap();
        };
        report(summary);
        seq += 1;
        let event = Event {
            seq,
            at_ms: now_ms(),
            kind: EventKind::Asked {
                id: QuestionId::made_at(seq),
                question: "Which?".into(),
                choices: vec![],
                pick: None,
                blocks: false,
                offer: None,
            },
        };
        asked.apply(&event).unwrap();
        let alerts = collect_alerts(&home, || report(asked)).into_iter();
        alerts.map(|(who, _)| who).collect::<Vec<_>>()
    };
    opens(home.laptop.id, true);
    opens(phone, false);
    let spaces = |on| {
        home.bench
            .edits(|state| state.advanced.spaces = on)
            .unwrap()
    };
    assert!(rings_in().is_empty(), "Spaces are off by default");
    spaces(true);
    assert_eq!(count_alerts(&home, || gateway.tick(now_ms())), 0);
    assert_eq!(rings_in(), [home.laptop.id], "a phone goes first otherwise");
    opens(phone, true);
    assert_eq!(rings_in(), [home.laptop.id], "one of its streams is older");
    closes(phone, false);
    assert_eq!(rings_in(), [phone]);
    assert_eq!(count_alerts(&home, || home.asks()), 1);

    gateway.core().view().devices_mut().closes(phone);
    registers_push(gateway, phone, false);
    assert_eq!(
        rings_in(),
        [home.laptop.id],
        "an older phone isn't pushed to"
    );
    registers_push(gateway, phone, true);
    assert!(rings_in().is_empty(), "it's pushed to the phone");
    let due = || notifications::due_alerts(&gateway.core().view(), now_ms());
    assert_eq!(due().pushes.len(), 1);
    spaces(false);
    assert!(rings_in().is_empty());
    assert!(due().pushes.is_empty());
    assert!(gateway.index().spaces.contains_key(&space));
}

#[test]
fn pre_upgrade_unread_subthread_notifications_are_cleared_on_restart() {
    use meh_link::api::notifications::Happened;
    use meh_proto::event::Archived;

    let home = Home::new();
    let now = now_ms();
    let [shown_sub, pending_sub, archived_sub, blocked_sub] =
        [21, 22, 23, 24].map(ThreadId::made_at);
    let make_child = |title: &str, archived: Option<Archived>| {
        let mut s = meh_testing::thread_summary(title, ProfileId::made_at(1), now);
        s.parent = Some(home.thread);
        s.archived = archived;
        s.archived_at_ms = archived.map(|_| now);
        s
    };
    home.says(shown_sub, make_child("Shown", None)).unwrap();
    home.says(pending_sub, make_child("Pending", None)).unwrap();
    home.says(archived_sub, make_child("Merged", Some(Archived::Merged)))
        .unwrap();
    home.says(blocked_sub, make_child("Blocked", None)).unwrap();

    let insert =
        |tx: &crate::base::Tx, thread: ThreadId, id: &str, came_ms: u64, what: Happened| {
            let row = serde_json::json!({
                "is": {
                    "id": id,
                    "thread": thread,
                    "at_ms": now,
                    "came_ms": came_ms,
                    "read_ms": null,
                    "what": what,
                },
                "rang": false,
            });
            tx.execute(
                "INSERT INTO notifications (id, thread, at_ms, is_read, row)
             VALUES (?1, ?2, ?3, 0, ?4)",
                rusqlite::params![id, thread.to_string(), now.cast_signed(), row.to_string()],
            )
            .unwrap();
        };
    home.bench
        .gateway
        .with(|core| {
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                insert(
                    step.tx(),
                    home.thread,
                    "root-fin",
                    now - 10,
                    Happened::Finished,
                );
                insert(
                    step.tx(),
                    shown_sub,
                    "sub-shown",
                    now - 10,
                    Happened::Finished,
                );
                insert(
                    step.tx(),
                    pending_sub,
                    "sub-pending",
                    now + 5 * MINUTE_MS,
                    Happened::Finished,
                );
                insert(
                    step.tx(),
                    archived_sub,
                    "sub-merged",
                    now - 10,
                    Happened::Archived {
                        why: Archived::Merged,
                        pr: Some(7),
                    },
                );
                insert(
                    step.tx(),
                    blocked_sub,
                    "sub-needs",
                    now - 10,
                    Happened::NeedsYou {
                        text: "Which?".into(),
                        sign_in: false,
                    },
                );
                Ok(())
            })
        })
        .unwrap();

    let again = home.bench.opened_again();
    let unread: std::collections::BTreeSet<_> =
        again.index().notifications.unread.keys().copied().collect();
    assert_eq!(
        unread,
        std::collections::BTreeSet::from([home.thread, blocked_sub]),
        "only top-level unread and subthread NeedsYou remain unread after restart"
    );

    let caller = again.lets_in(home.laptop.id, &[Scope::Admin]).unwrap();
    let page = at_once(list_notifications(
        again.clone(),
        caller,
        ListNotifications::default(),
    ))
    .unwrap();
    let history: std::collections::BTreeMap<_, _> = page
        .items
        .into_iter()
        .map(|is| (is.id, is.read_ms.is_some()))
        .collect();
    assert_eq!(history.get("sub-shown"), Some(&true));
    assert_eq!(history.get("sub-merged"), Some(&true));
    assert_eq!(history.get("sub-pending"), None);
    assert_eq!(history.get("sub-needs"), Some(&false));
    assert_eq!(history.get("root-fin"), Some(&false));
}
