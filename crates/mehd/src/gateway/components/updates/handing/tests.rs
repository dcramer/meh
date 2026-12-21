use super::*;
use meh_link::{
    api::UpdateThere,
    build::{Proof, Running, hex},
    pairing::Bytes,
};
use sha2::{Digest, Sha256};

const MINUTE: u64 = 60 * 1000;
const HOUR: u64 = 60 * MINUTE;
const START: u64 = 1_000 * HOUR;

struct Group {
    index: Index,
    gateway: DeviceId,
    is_proven: bool,
    offered: Option<Version>,
    kept: Vec<Build>,
    handed: BTreeMap<DeviceId, Handed>,
    sending: Option<(DeviceId, Percent)>,
    arriving: Vec<(Build, Percent)>,
    turned_down: Option<TurnedDown>,
    now: u64,
}

fn build(kind: &str, version: &str) -> Build {
    let sum = hex(Sha256::new_with_prefix(format!("{kind} {version}")));
    Build {
        file: format!("mehd-{kind}"),
        version: version.into(),
        sum,
        size: 10,
        proof: None,
    }
}

fn signed(build: Build) -> Build {
    let proof = Proof {
        release: String::new(),
        signature: Bytes(vec![]),
        notice: String::new(),
    };
    Build {
        proof: Some(proof),
        ..build
    }
}

fn told(version: &str) -> NewVersion {
    NewVersion {
        version: version.into(),
        ..NewVersion::default()
    }
}

impl Group {
    fn new(kind: &str, version: &str) -> Self {
        let mut group = Self {
            index: Index::default(),
            gateway: DeviceId::made_at(1),
            is_proven: true,
            offered: None,
            kept: vec![],
            handed: BTreeMap::new(),
            sending: None,
            arriving: vec![],
            turned_down: None,
            now: START,
        };
        group.add(group.gateway, kind, version);
        group
    }

    fn add(&mut self, id: DeviceId, kind: &str, version: &str) -> DeviceId {
        let its = build(kind, version);
        let running = Running {
            file: its.file,
            sum: its.sum,
            takes_any: true,
            unpacks: true,
        };
        let info = WorkerInfo {
            online: true,
            update: UpdateThere {
                release: version.into(),
                build: Some(running),
                ..UpdateThere::default()
            },
            ..WorkerInfo::default()
        };
        self.index.workers.insert(id, info);
        self.hears(id);
        id
    }

    fn worker(&mut self, kind: &str, version: &str) -> DeviceId {
        let id = DeviceId::made_at(1 + self.index.workers.len() as u64);
        self.add(id, kind, version)
    }

    fn info(&mut self, id: DeviceId) -> &mut WorkerInfo {
        self.index.workers.get_mut(&id).unwrap()
    }

    fn hears(&mut self, id: DeviceId) {
        let info = self.info(id).clone();
        let now = self.now;
        self.handed.entry(id).or_default().heard(&info, now);
    }

    fn tells(&mut self, id: DeviceId, update: Option<NewVersion>) {
        self.info(id).update.next = update;
        self.hears(id);
    }

    fn now_runs(&mut self, id: DeviceId, version: &str) {
        let info = self.info(id);
        let kind = info.update.build.as_ref().unwrap().file.clone();
        let its = build(kind.strip_prefix("mehd-").unwrap(), version);
        info.update.release = version.into();
        info.update.build.as_mut().unwrap().sum = its.sum;
        info.update.next = None;
        self.hears(id);
    }

    fn is_released(&mut self) {
        for info in self.index.workers.values_mut() {
            info.update.build.as_mut().unwrap().takes_any = false;
        }
    }

    fn fleet(&self) -> Fleet<'_> {
        let kept = self.kept.iter();
        let arriving = self.arriving.iter();
        Fleet {
            index: &self.index,
            gateway: self.gateway,
            is_proven: self.is_proven,
            offered: self.offered,
            kept: kept.collect(),
            handed: &self.handed,
            sending: self.sending,
            arriving: arriving
                .map(|(build, percent)| (build.file.as_str(), (build, *percent)))
                .collect(),
            turned_down: self.turned_down.as_ref(),
            now: self.now,
        }
    }

    fn next(&self) -> Option<(DeviceId, String)> {
        match self.fleet().next() {
            Next::Hand(id, build) => Some((id, build.version.clone())),
            Next::Later(_) => None,
        }
    }

    fn hands(&mut self, id: DeviceId, how: Ended) {
        let (to, version) = self.next().expect("nothing goes out");
        assert_eq!(to, id, "it went to another one");
        let kind = &self.index.workers[&id].update.build.as_ref().unwrap().file;
        let its = self.kept.iter().find(|it| it.file == *kind);
        let its = its.unwrap().clone();
        let handed = self.handed.entry(id).or_default();
        handed.starts(&its, self.now);
        let took = how == Ended::Took;
        handed.ended(&its, how, self.now);
        if took {
            let sent = NewVersion {
                sum: its.sum,
                ..told(&version)
            };
            self.tells(id, Some(sent));
        }
    }

    fn step(&self, id: DeviceId) -> Option<Step> {
        self.handouts().get(&id).map(|it| it.step)
    }

    fn handouts(&self) -> BTreeMap<DeviceId, Handout> {
        let (fleet, workers) = (self.fleet(), self.index.workers.keys());
        let handed = workers.filter_map(|id| Some((*id, fleet.handout(*id)?)));
        handed.collect()
    }
}

#[test]
fn the_gateway_goes_first_and_the_others_once_it_runs_it() {
    let mut group = Group::new("linux-x64", "1.0.0");
    let same = group.worker("linux-x64", "1.0.0");
    let mac = group.worker("darwin-arm64", "0.9.0");
    group.kept = vec![build("linux-x64", "1.1.0"), build("darwin-arm64", "1.1.0")];
    let gateway = group.gateway;
    let shown = group.handouts();
    assert_eq!(shown[&same].after, Some(gateway));
    assert_eq!(shown[&mac].after, Some(gateway));

    group.hands(gateway, Ended::Took);
    assert_eq!(group.next(), None, "the gateway still runs the old one");
    assert_eq!(group.handouts()[&mac].after, Some(gateway));

    group.now_runs(gateway, "1.1.0");
    group.is_proven = false;
    assert_eq!(group.next(), None, "it's still checking that it works");
    group.is_proven = true;
    group.hands(same, Ended::Took);
    group.hands(mac, Ended::Took);
    assert_eq!(group.next(), None);
    assert!(group.handouts().is_empty());
    for id in [same, mac] {
        group.now_runs(id, "1.1.0");
    }
    assert_eq!(group.next(), None);
}

#[test]
fn nothing_newer_than_the_gateway_goes_to_a_worker() {
    let mut group = Group::new("linux-x64", "1.0.0");
    let mac = group.worker("darwin-arm64", "0.9.0");
    let new = build("darwin-arm64", "1.1.0");
    let offered = [new.clone()];
    assert_eq!(group.fleet().wants(&offered, |_| false).len(), 0);
    group.kept = vec![new.clone()];
    assert_eq!(group.next(), None);
    assert_eq!(group.step(mac), None);
    let said = group.fleet().why_not_asked(mac, &new).unwrap_err();
    assert!(said.contains("gateway has to have"), "{said}");

    group.kept = vec![build("darwin-arm64", "1.0.0")];
    assert_eq!(group.next(), Some((mac, "1.0.0".into())));
}

#[test]
fn it_asks_for_what_someone_needs_with_its_own_last() {
    let mut group = Group::new("linux-x64", "1.0.0");
    group.worker("darwin-arm64", "1.0.0");
    let offered = ["linux-x64", "linux-arm64", "darwin-arm64"].map(|kind| build(kind, "1.1.0"));
    let wants = |group: &Group| -> Vec<String> {
        let wants = group.fleet();
        let wants = wants.wants(&offered, |_| false);
        wants.into_iter().map(|it| it.file.clone()).collect()
    };
    assert_eq!(wants(&group), ["mehd-darwin-arm64", "mehd-linux-x64"]);
    group.kept = vec![build("linux-x64", "1.2.0")];
    assert_eq!(wants(&group), ["mehd-darwin-arm64"], "it has a newer one");
    assert!(
        group.fleet().wants(&offered, |_| true).is_empty(),
        "it was given each of them before"
    );

    let mut old = Group::new("linux-x64", "1.2.0");
    old.worker("darwin-arm64", "1.2.0");
    assert!(wants(&old).is_empty(), "an older one never comes back");
}

#[test]
fn a_version_that_went_back_on_the_gateway_goes_nowhere() {
    let mut group = Group::new("linux-x64", "1.0.0");
    let same = group.worker("linux-x64", "1.0.0");
    let mac = group.worker("darwin-arm64", "1.0.0");
    let gateway = group.gateway;
    group.kept = vec![
        build("linux-x64", "1.1.0-dev.2"),
        build("darwin-arm64", "1.1.0-dev.2"),
    ];
    group.hands(gateway, Ended::Took);
    let failed = NewVersion {
        sum: build("linux-x64", "1.1.0-dev.2").sum,
        rolled_back: Some("couldn't reach its gateway".into()),
        ..told("1.1.0-dev.2")
    };
    group.tells(gateway, Some(failed));
    group.now += 48 * HOUR;
    assert_eq!(group.next(), None);
    group.tells(gateway, None);
    assert_eq!(group.next(), None, "it remembers");
    for id in [same, mac] {
        assert_eq!(group.step(id), None);
    }

    group.kept[0] = build("linux-x64", "1.2.0");
    assert_eq!(group.next(), Some((gateway, "1.2.0".into())));
}

#[test]
fn a_build_that_went_back_on_a_worker_isnt_sent_there_again() {
    let mut group = Group::new("linux-x64", "1.1.0-dev.2");
    let bad = group.worker("linux-x64", "1.0.0");
    let good = group.worker("linux-x64", "1.0.0");
    let new = build("linux-x64", "1.1.0-dev.2");
    group.kept = vec![new.clone()];
    group.handed.entry(bad).or_default().asked("1.1.0-dev.2");
    group.hands(bad, Ended::Took);
    let failed = NewVersion {
        sum: new.sum.clone(),
        rolled_back: Some("didn't start".into()),
        ..told("1.1.0-dev.2")
    };
    group.tells(bad, Some(failed));
    group.now += 48 * HOUR;
    assert_eq!(group.next(), Some((good, "1.1.0-dev.2".into())));
    group.hands(good, Ended::Took);
    group.now += 48 * HOUR;
    assert_eq!(group.next(), None);
    let said = group.fleet().why_not_asked(bad, &new).unwrap_err();
    assert!(said.contains("went back"), "{said}");
    assert_eq!(group.fleet().ask(bad), Ok(Asking::Start), "it can say why");
}

#[test]
fn a_device_that_had_no_room_keeps_what_it_has_until_a_newer_one() {
    let mut group = Group::new("linux-x64", "1.1.0");
    let worker = group.worker("linux-x64", "1.0.0");
    let new = build("linux-x64", "1.1.0");
    group.kept = vec![new.clone()];
    group.hands(worker, Ended::Took);
    let had_no_room = NewVersion {
        sum: new.sum.clone(),
        problem: Some("Update failed: the disk is full".into()),
        failed_ms: Some(group.now),
        again_ms: Some(group.now + 24 * HOUR),
        ..told("1.1.0")
    };
    group.tells(worker, Some(had_no_room));
    group.now += 23 * HOUR;
    assert_eq!(group.next(), None, "it has the file and tries again itself");
    assert_eq!(group.fleet().ask(worker), Ok(Asking::Start));

    group.now += HOUR;
    group.tells(worker, None);
    assert_eq!(group.next(), Some((worker, "1.1.0".into())), "it lost it");

    group.kept = vec![build("linux-x64", "1.2.0")];
    group.now_runs(group.gateway, "1.2.0");
    assert_eq!(group.next(), Some((worker, "1.2.0".into())));
}

#[test]
fn an_older_worker_says_only_which_version_went_back() {
    let mut group = Group::new("linux-x64", "1.1.0");
    let worker = group.worker("linux-x64", "1.0.0");
    group.kept = vec![build("linux-x64", "1.1.0")];
    let failed = NewVersion {
        rolled_back: Some("didn't start".into()),
        ..told("1.1.0")
    };
    group.tells(worker, Some(failed));
    group.tells(worker, None);
    assert_eq!(group.next(), None);
}

#[test]
fn with_updates_off_only_what_someone_asked_for_goes_out() {
    let mut group = Group::new("linux-x64", "1.0.0");
    let worker = group.worker("linux-x64", "1.0.0");
    let gateway = group.gateway;
    group.index.state.no_updates = true;
    group.kept = vec![build("linux-x64", "1.1.0")];
    assert_eq!(group.next(), None);
    assert_eq!(group.step(gateway), Some(Step::Ready));

    let asking = group.fleet().ask(worker);
    let after = Some(gateway);
    let version = "1.1.0".to_owned();
    let first = Some(version.clone());
    let hand = Asking::Hand {
        version,
        after,
        first,
    };
    assert_eq!(asking, Ok(hand));
    group.handed.entry(worker).or_default().asked("1.1.0");
    assert_eq!(group.next(), None, "its gateway wasn't asked for");
    group.handed.entry(gateway).or_default().asked("1.1.0");
    group.hands(gateway, Ended::Took);
    group.now_runs(gateway, "1.1.0");
    group.hands(worker, Ended::Took);
    group.now_runs(worker, "1.1.0");

    group.kept = vec![build("linux-x64", "1.2.0")];
    assert_eq!(group.next(), None, "it was asked for once");
}

#[test]
fn asking_for_a_worker_never_stops_what_runs_on_the_gateway() {
    let mut group = Group::new("linux-x64", "1.0.0");
    let mac = group.worker("darwin-arm64", "1.0.0");
    let gateway = group.gateway;
    group.index.state.no_updates = true;
    group.kept = vec![build("linux-x64", "1.1.0"), build("darwin-arm64", "1.1.0")];
    let hand = |first: Option<&str>| {
        Ok(Asking::Hand {
            version: "1.1.0".into(),
            after: Some(gateway),
            first: first.map(str::to_owned),
        })
    };
    assert_eq!(group.fleet().ask(mac), hand(Some("1.1.0")));
    for id in [gateway, mac] {
        group.handed.entry(id).or_default().asked("1.1.0");
    }
    group.hands(gateway, Ended::Took);
    assert_eq!(group.next(), None);

    let sent = NewVersion { ..told("1.1.0") };
    group.tells(gateway, Some(sent));
    assert_eq!(group.next(), None, "it already has the update");
    assert_eq!(group.fleet().ask(mac), hand(None));
}

#[test]
fn a_device_thats_off_gets_it_once_its_back() {
    let mut group = Group::new("linux-x64", "1.1.0");
    let away = group.worker("linux-x64", "1.0.0");
    let here = group.worker("linux-x64", "1.0.0");
    group.kept = vec![build("linux-x64", "1.1.0")];
    group.info(away).online = false;
    group.hands(here, Ended::Took);
    assert_eq!(group.next(), None);
    assert_eq!(group.step(away), Some(Step::Waiting));
    group.now += 1000 * HOUR;
    group.info(away).online = true;
    assert_eq!(group.next(), Some((away, "1.1.0".into())));
}

#[test]
fn one_that_fails_rests_longer_each_time_and_doesnt_hold_up_others() {
    let mut group = Group::new("linux-x64", "1.1.0");
    let first = group.worker("linux-x64", "1.0.0");
    let second = group.worker("linux-x64", "1.0.0");
    group.kept = vec![build("linux-x64", "1.1.0")];
    group.hands(first, Ended::Refused("the disk is full".into()));
    group.hands(second, Ended::Took);
    group.now_runs(second, "1.1.0");
    let mut rests = vec![];
    for _ in 0..10 {
        let shown = group.handouts()[&first].clone();
        assert_eq!(shown.problem.as_deref(), Some("the disk is full"));
        let again = shown.again_ms.unwrap();
        assert_eq!(group.fleet().next(), Next::Later(Some(again)));
        rests.push((again - group.now) / MINUTE);
        group.now = again;
        group.hands(first, Ended::Refused("the disk is full".into()));
    }
    assert_eq!(rests[..4], [10, 20, 40, 80]);
    assert_eq!(rests[9], 24 * 60);

    group.handed.entry(first).or_default().asked("1.1.0");
    assert_eq!(group.next(), Some((first, "1.1.0".into())));
}

#[test]
fn a_try_that_was_cut_off_starts_again_after_a_rest() {
    let mut group = Group::new("linux-x64", "1.1.0");
    let worker = group.worker("linux-x64", "1.0.0");
    let new = build("linux-x64", "1.1.0");
    group.kept = vec![new.clone()];
    let started = group.now;
    group.handed.get_mut(&worker).unwrap().starts(&new, started);
    let written = serde_json::to_string(&group.handed).unwrap();
    group.handed = serde_json::from_str(&written).unwrap();
    assert_eq!(group.next(), None);
    for _ in 0..5 {
        group.now += 10 * MINUTE;
        group.hands(worker, Ended::CutOff);
    }

    group.now -= 5 * HOUR;
    assert!(
        group.next().is_some(),
        "a clock that was set back isn't waited for"
    );
}

#[test]
fn another_build_of_the_same_number_is_taken_once() {
    let mut group = Group::new("linux-x64", "1.0.0");
    let gateway = group.gateway;
    let mine = build("linux-x64", "1.0.0");
    let theirs = Build {
        sum: "b".repeat(64),
        ..mine.clone()
    };
    group.kept = vec![theirs.clone()];
    group.hands(gateway, Ended::Took);
    let info = group.info(gateway);
    info.update.build.as_mut().unwrap().sum = theirs.sum.clone();
    info.update.next = None;
    group.hears(gateway);
    group.now += 48 * HOUR;
    group.kept = vec![mine.clone()];
    assert_eq!(group.next(), None, "it ran that one before");
    assert!(group.fleet().wants(&[mine], |_| false).is_empty());
}

fn fetches(group: &Group) -> Vec<String> {
    let fetches = group.fleet().fetches();
    fetches.into_iter().map(str::to_owned).collect()
}

#[test]
fn the_gateway_fetches_a_release_for_itself_and_then_for_the_others() {
    let mut group = Group::new("linux-x64", "1.0.0-dev.9");
    let mac = group.worker("darwin-arm64", "1.0.0");
    let away = group.worker("linux-arm64", "1.0.0");
    let gateway = group.gateway;
    group.info(away).online = false;
    group.is_released();
    assert!(fetches(&group).is_empty(), "nothing is out");
    group.offered = Some("1.1.0".parse().unwrap());
    group.is_proven = false;
    assert!(fetches(&group).is_empty(), "it checks itself first");
    group.is_proven = true;
    assert_eq!(fetches(&group), ["mehd-linux-x64"]);
    assert_eq!(group.step(gateway), Some(Step::Waiting));
    assert_eq!(group.handouts()[&mac].after, Some(gateway));

    group.kept = vec![signed(build("linux-x64", "1.1.0"))];
    assert!(fetches(&group).is_empty(), "it has to prove this one first");
    group.hands(gateway, Ended::Took);
    group.now_runs(gateway, "1.1.0");
    assert_eq!(fetches(&group), ["mehd-darwin-arm64"]);
    group.kept.push(signed(build("darwin-arm64", "1.1.0")));
    group.hands(mac, Ended::Took);
    group.now_runs(mac, "1.1.0");
    assert!(fetches(&group).is_empty());
    group.info(away).online = true;
    assert_eq!(fetches(&group), ["mehd-linux-arm64"]);
}

#[test]
fn a_gateway_thats_newer_than_the_release_still_fetches_it_for_an_older_worker() {
    let mut group = Group::new("linux-x64", "1.1.1-dev.4");
    group.worker("darwin-arm64", "1.0.0");
    group.is_released();
    group.offered = Some("1.1.0".parse().unwrap());
    assert_eq!(fetches(&group), ["mehd-darwin-arm64"]);
}

#[test]
fn a_newer_build_someone_made_doesnt_keep_the_release_from_who_only_takes_that() {
    let mut group = Group::new("linux-x64", "1.1.1-dev.4");
    let worker = group.worker("linux-x64", "1.0.0");
    let running = group.info(worker).update.build.as_mut().unwrap();
    running.takes_any = false;
    group.offered = Some("1.1.0".parse().unwrap());
    group.kept = vec![build("linux-x64", "1.1.1-dev.4")];
    assert_eq!(fetches(&group), ["mehd-linux-x64"]);
    group.kept.push(signed(build("linux-x64", "1.1.0")));
    assert!(fetches(&group).is_empty());
    assert_eq!(group.next(), Some((worker, "1.1.0".into())));
}

#[test]
fn one_that_was_asked_for_and_went_back_isnt_tried_again_with_updates_off() {
    let mut group = Group::new("linux-x64", "1.0.0");
    let gateway = group.gateway;
    group.index.state.no_updates = true;
    group.kept = vec![build("linux-x64", "1.1.0")];
    group.handed.entry(gateway).or_default().asked("1.1.0");
    let its = group.kept[0].clone();
    group.handed.get_mut(&gateway).unwrap().starts(&its, START);
    let failed = NewVersion {
        sum: its.sum,
        rolled_back: Some("crashed".into()),
        failed_ms: Some(START),
        ..told("1.1.0")
    };
    group.tells(gateway, Some(failed));
    group.now += 48 * HOUR;
    assert_eq!(group.next(), None);
    assert_eq!(group.step(gateway), Some(Step::Ready));
}

#[test]
fn a_release_that_couldnt_be_fetched_says_why_and_can_be_asked_for() {
    let mut group = Group::new("linux-x64", "1.0.0");
    let gateway = group.gateway;
    group.offered = Some("1.1.0".parse().unwrap());
    group.index.state.no_updates = true;
    assert_eq!(group.handouts().get(&gateway), None);
    let doing = Doing {
        trouble: Some("couldn't reach meh.tools".into()),
        again_ms: Some(START + HOUR),
        ..Doing::default()
    };
    let key = Key::new(Kind::Builds, "");
    group.index.work.insert(key, doing);
    let shown = group.handouts().remove(&gateway).unwrap();
    assert_eq!(shown.problem.as_deref(), Some("couldn't reach meh.tools"));
    assert_eq!(shown.again_ms, Some(START + HOUR));
    let hand = Asking::Hand {
        version: "1.1.0".into(),
        after: None,
        first: None,
    };
    assert_eq!(group.fleet().ask(gateway), Ok(hand));

    let doing = group.index.work.values_mut().next().unwrap();
    (doing.again_ms, doing.since_ms) = (None, Some(START));
    let shown = group.handouts().remove(&gateway).unwrap();
    assert_eq!((shown.step, shown.problem), (Step::Waiting, None));
}

#[test]
fn a_release_that_went_back_comes_again_a_day_later_or_when_someone_asks() {
    let mut group = Group::new("linux-x64", "1.1.0");
    let worker = group.worker("linux-x64", "1.0.0");
    group.offered = Some("1.1.0".parse().unwrap());
    group.kept = vec![build("linux-x64", "1.1.0")];
    let went_back = |group: &Group| NewVersion {
        sum: build("linux-x64", "1.1.0").sum,
        rolled_back: Some("couldn't reach the gateway".into()),
        failed_ms: Some(group.now),
        ..told("1.1.0")
    };
    for _ in 0..2 {
        group.hands(worker, Ended::Took);
        let failed = went_back(&group);
        group.tells(worker, Some(failed));
        group.now += 23 * HOUR;
        assert_eq!(group.next(), None);
        assert!(fetches(&group).is_empty());
        group.now += HOUR;
    }
    group.hands(worker, Ended::Took);
    let failed = went_back(&group);
    group.tells(worker, Some(failed));
    assert_eq!(group.next(), None);
    let hand = Asking::Hand {
        version: "1.1.0".into(),
        after: None,
        first: None,
    };
    assert_eq!(group.fleet().ask(worker), Ok(hand));
    group.handed.entry(worker).or_default().asked("1.1.0");
    assert_eq!(group.next(), Some((worker, "1.1.0".into())));
}

#[test]
fn whats_arriving_shows_on_the_devices_its_for() {
    let mut group = Group::new("linux-x64", "1.0.0");
    let mac = group.worker("darwin-arm64", "1.0.0");
    group.arriving = vec![(build("linux-x64", "1.1.0"), 40)];
    let shown = group.handouts();
    assert_eq!(shown[&group.gateway].step, Step::Arriving);
    assert_eq!(shown[&group.gateway].percent, 40);
    assert!(!shown.contains_key(&mac));

    let running = build("linux-x64", "1.0.0");
    let again = Build {
        sum: build("linux-x64", "1.0.0 again").sum,
        ..running.clone()
    };
    for (arriving, is_shown) in [(again, true), (running, false)] {
        group.arriving = vec![(arriving, 40)];
        assert_eq!(group.handouts().contains_key(&group.gateway), is_shown);
    }
}

#[test]
fn the_gateway_says_why_it_turned_one_down_unless_theres_more_to_say() {
    let mut group = Group::new("linux-x64", "1.0.0");
    let same = group.worker("linux-x64", "1.0.0");
    let gateway = group.gateway;
    group.turned_down = Some(TurnedDown {
        build: signed(build("linux-x64", "1.2.0")),
        why: "it doesn't answer".into(),
    });
    let shown = |group: &Group| {
        let shown = group.handouts().remove(&gateway);
        shown.map(|it| (it.version, it.problem))
    };
    let why = "it doesn't answer".to_owned();
    let turned_down = Some(("1.2.0".to_owned(), Some(why.clone())));
    assert_eq!(shown(&group), turned_down);
    assert_eq!(group.fleet().ask(gateway), Err(why));
    assert_eq!(group.step(same), None);
    assert_eq!(group.next(), None);

    group.arriving = vec![(signed(build("linux-x64", "1.3.0")), 40)];
    assert_eq!(shown(&group), Some(("1.3.0".into(), None)));
    group.arriving.clear();

    group.tells(gateway, Some(told("1.1.0")));
    assert_eq!(shown(&group), None, "that one is on its way");
    assert_eq!(group.fleet().ask(gateway), Ok(Asking::Start));
    let couldnt_install = NewVersion {
        problem: Some("the disk is full".into()),
        again_ms: Some(group.now + 24 * HOUR),
        failed_ms: Some(group.now),
        ..told("1.1.0")
    };
    group.tells(gateway, Some(couldnt_install));
    assert_eq!(shown(&group), None, "that one can be tried again");
    let went_back = NewVersion {
        rolled_back: Some("crashed".into()),
        ..told("1.1.0")
    };
    group.tells(gateway, Some(went_back));
    assert_eq!(shown(&group), turned_down);

    group.now_runs(gateway, "1.3.0");
    assert_eq!(shown(&group), None, "it's older");
}

#[test]
fn only_what_can_be_a_mehd_is_whole() {
    let good = build("linux-x64", "1.0.0");
    assert!(is_whole(&good));
    let bad = [
        Build {
            file: "../mehd-linux-x64".into(),
            ..good.clone()
        },
        Build {
            sum: "short".into(),
            ..good.clone()
        },
        Build {
            size: 0,
            ..good.clone()
        },
        Build {
            version: "new".into(),
            ..good
        },
    ];
    assert!(bad.iter().all(|build| !is_whole(build)));
}

#[test]
fn a_fixed_build_of_a_number_that_went_back_reaches_the_workers() {
    let fixed_versions = ["1.1.0-dev.7+bbbbbbb", "1.1.0-dev.7+aaaaaaa"];
    for fixed in fixed_versions {
        let mut group = Group::new("linux-x64", "1.0.0");
        let mac = group.worker("darwin-arm64", "1.0.0");
        let gateway = group.gateway;
        let broken = NewVersion {
            sum: "broken".into(),
            rolled_back: Some("crashed".into()),
            ..told("1.1.0-dev.7+aaaaaaa")
        };
        group.tells(gateway, Some(broken.clone()));
        group.kept = vec![build("darwin-arm64", "1.1.0-dev.7+aaaaaaa")];
        assert_eq!(group.next(), None);
        group.now_runs(gateway, fixed);
        group.tells(gateway, Some(broken));
        group.kept = vec![build("linux-x64", fixed), build("darwin-arm64", fixed)];
        assert_eq!(group.next(), Some((mac, fixed.to_owned())));
    }
}

#[test]
fn what_went_back_on_the_gateway_stays_away_once_its_newer() {
    let mut group = Group::new("darwin-arm64", "1.0.0");
    let worker = group.worker("linux-x64", "1.0.0");
    let gateway = group.gateway;
    let broken = build("darwin-arm64", "1.1.0");
    let for_worker = build("linux-x64", "1.1.0");
    group.kept = vec![broken.clone(), for_worker.clone()];
    group.hands(gateway, Ended::Took);
    let failed = NewVersion {
        sum: broken.sum,
        rolled_back: Some("crashed".into()),
        ..told("1.1.0")
    };
    group.tells(gateway, Some(failed));
    group.kept[0] = build("darwin-arm64", "1.2.0");
    assert_eq!(group.step(worker), None, "it doesn't wait for that");
    group.hands(gateway, Ended::Took);
    group.now_runs(gateway, "1.2.0");
    assert_eq!(group.next(), None);
    let said = group.fleet().why_not_asked(worker, &for_worker);
    assert_eq!(
        said.unwrap_err(),
        "your gateway went back from 1.1.0 before"
    );
    group.kept.pop();
    let wants = group.fleet().wants(&[for_worker], |_| false).len();
    assert_eq!(wants, 0);
}

#[test]
fn a_device_that_lost_what_it_had_gets_it_again_without_a_longer_rest() {
    let mut group = Group::new("linux-x64", "1.1.0");
    let laptop = group.worker("linux-x64", "1.0.0");
    group.kept = vec![build("linux-x64", "1.1.0")];
    for _ in 0..9 {
        group.hands(laptop, Ended::Took);
        group.now += HOUR;
        group.tells(laptop, None);
    }

    let mut rests = vec![];
    for _ in 0..4 {
        group.hands(laptop, Ended::Took);
        group.now += MINUTE;
        group.tells(laptop, None);
        let Next::Later(Some(again)) = group.fleet().next() else {
            panic!("one that loses it right away can't loop");
        };
        rests.push((again - group.now) / MINUTE);
        group.now = again;
    }
    assert_eq!(rests, [9, 19, 39, 79]);
}

#[test]
fn it_never_goes_back_to_a_build_it_ran() {
    let mut group = Group::new("linux-x64", "1.0.0-dev.5+aaaaaaa");
    let gateway = group.gateway;
    group.now_runs(gateway, "1.0.0-dev.5+bbbbbbb");
    group.kept = vec![build("linux-x64", "1.0.0-dev.5+aaaaaaa")];
    assert_eq!(group.next(), None);
}
