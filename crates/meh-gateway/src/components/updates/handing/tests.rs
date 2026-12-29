use super::*;
use meh_link::{
    api::{UpdateThere, updates::Act},
    build::{Running, hex},
    pairing::Bytes,
    release::BuildNumber,
    release_manifest::{ReleaseManifest, SignedManifest},
};
use sha2::{Digest, Sha256};

const MINUTE: u64 = 60 * 1000;
const HOUR: u64 = 60 * MINUTE;
const START: u64 = 1_000 * HOUR;
const LINUX: &str = "mehd-linux-x64";
const MAC: &str = "mehd-darwin-arm64";
const ARM: &str = "mehd-linux-arm64";

fn sum(file: &str, version: &str) -> String {
    hex(Sha256::new_with_prefix(format!("{file} {version}")))
}

fn number(version: &str) -> u32 {
    match version.split_once("-dev.") {
        Some((_, number)) => number.split('+').next().unwrap().parse().unwrap(),
        None => version.split('.').nth(1).unwrap().parse().unwrap(),
    }
}

fn at(version: &str) -> BuildNumber {
    BuildNumber::new(number(version))
}

fn listed(version: &str, files: &[&str], signature: Option<Bytes>, since_ms: u64) -> Held {
    let is_for = match signature {
        Some(_) => "production",
        None => "dev",
    };
    let mut text = format!("mehd {version}\nbuild {}\nfor {is_for}\n", number(version));
    for file in files {
        text.push_str(&format!("{}  {file}  10\n", sum(file, version)));
    }
    let set = ReleaseManifest::read(&text).unwrap();
    let of = SignedManifest {
        text,
        signature,
        notice: String::new(),
    };
    Held::new(of, set, since_ms)
}

fn own(version: &str, files: &[&str]) -> Held {
    listed(version, files, None, START).with(files)
}

fn release(version: &str) -> Held {
    let signature = Some(Bytes(vec![]));
    listed(version, &[LINUX, MAC, ARM], signature, START)
}

struct Group {
    index: Index,
    gateway: DeviceId,
    channel: Channel,
    is_proven: bool,
    offered: Option<Offer>,
    running: Option<Held>,
    coming: Option<Held>,
    handed: BTreeMap<DeviceId, Handed>,
    sending: Option<(DeviceId, Percent)>,
    arriving: Option<(&'static str, &'static str, Percent)>,
    turned_down: Option<TurnedDown>,
    now: u64,
}

impl Group {
    fn new(version: &str) -> Self {
        let gateway = DeviceId::made_at(1);
        let mut group = Self {
            index: Index::default(),
            gateway,
            channel: Channel::Dev,
            is_proven: true,
            offered: None,
            running: None,
            coming: None,
            handed: BTreeMap::new(),
            sending: None,
            arriving: None,
            turned_down: None,
            now: START,
        };
        group.add(gateway, LINUX, version);
        group
    }

    fn on_releases(version: &str) -> Self {
        let mut group = Self::new(version);
        group.channel = Channel::Stable;
        group
    }

    fn offers(&mut self, version: &str) {
        let build = at(version);
        self.offered = Some(Offer::pretend(version.parse().unwrap(), build));
    }

    fn gets_the_release(&mut self, version: &str) {
        self.offers(version);
        self.coming = Some(release(version).with(&[LINUX, MAC, ARM]));
    }

    fn add(&mut self, id: DeviceId, file: &str, version: &str) {
        let running = Running {
            file: file.into(),
            sum: sum(file, version),
            unpacks: true,
            follows_channels: true,
            cant_be_replaced: false,
        };
        let info = WorkerInfo {
            online: true,
            update: UpdateThere {
                release: version.into(),
                number: Some(at(version)),
                build: Some(running),
                ..UpdateThere::default()
            },
            ..WorkerInfo::default()
        };
        self.index.workers.insert(id, info);
        self.hears(id);
    }

    fn worker(&mut self, file: &str, version: &str) -> DeviceId {
        let id = DeviceId::made_at(1 + self.index.workers.len() as u64);
        self.add(id, file, version);
        id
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

    fn file_of(&self, id: DeviceId) -> String {
        let running = self.index.workers[&id].update.build.as_ref();
        running.unwrap().file.clone()
    }

    fn now_runs(&mut self, id: DeviceId, version: &str) {
        let sum = sum(&self.file_of(id), version);
        let update = &mut self.info(id).update;
        update.release = version.into();
        update.number = Some(at(version));
        update.build.as_mut().unwrap().sum = sum;
        update.next = None;
        self.hears(id);
    }

    fn gateway_takes_it(&mut self) {
        let gateway = self.gateway;
        self.hands(gateway, Ended::Took);
        let version = self.coming.as_ref().unwrap().set.release.clone();
        self.now_runs(gateway, &version);
        self.running = self.coming.take();
    }

    fn went_back(&self, id: DeviceId, version: &str) -> NewVersion {
        NewVersion {
            version: version.into(),
            sum: sum(&self.file_of(id), version),
            rolled_back: Some("crashed".into()),
            failed_ms: Some(self.now),
            ..NewVersion::default()
        }
    }

    fn fleet(&self) -> Fleet<'_> {
        Fleet {
            index: &self.index,
            gateway: self.gateway,
            channel: self.channel,
            is_proven: self.is_proven,
            offered: self.offered.clone(),
            running: self.running.as_ref(),
            coming: self.coming.as_ref(),
            handed: &self.handed,
            sending: self.sending,
            arriving: self.arriving,
            turned_down: self.turned_down.as_ref(),
            now: self.now,
        }
    }

    fn next(&self) -> Option<(DeviceId, String)> {
        match self.fleet().next() {
            Next::Hand(id, build) => Some((id, build.version)),
            Next::Later(_) => None,
        }
    }

    fn hands(&mut self, id: DeviceId, how: Ended) {
        let Next::Hand(to, build) = self.fleet().next() else {
            panic!("nothing goes out");
        };
        assert_eq!(to, id, "it went to another one");
        let handed = self.handed.entry(id).or_default();
        handed.starts(&build, self.now);
        let took = how == Ended::Took;
        handed.ended(&build, how, self.now);
        if took {
            let sent = NewVersion {
                version: build.version,
                sum: build.sum,
                ..NewVersion::default()
            };
            self.tells(id, Some(sent));
        }
    }

    fn gets(&self, id: DeviceId) -> Option<Updating> {
        self.fleet().gets(id)
    }

    fn blocked(&self, id: DeviceId) -> Option<Blocked> {
        self.fleet().states().get(&id)?.is.blocked()
    }

    fn asks_for(&mut self, id: DeviceId, version: &str) {
        self.handed.entry(id).or_default().asked(version);
    }
}

fn waits(version: &str, after: Option<DeviceId>) -> Option<Updating> {
    Some(Updating::Waits {
        version: version.into(),
        after,
        again_ms: None,
    })
}

fn not_sent_there(group: &Group, id: DeviceId) -> (String, Option<u64>) {
    match group.gets(id) {
        Some(Updating::Failed {
            how: Failing::NotSent,
            why,
            again,
            ..
        }) => {
            let at = again.map(|again| match again {
                Again::At { at_ms } => at_ms,
                Again::WithinADay => panic!("it says no time"),
            });
            (why, at)
        }
        other => panic!("{other:?}"),
    }
}

fn hand(version: &str, after: Option<DeviceId>) -> Result<Asking, String> {
    let version = version.into();
    Ok(Asking::Hand { version, after })
}

#[test]
fn the_gateway_goes_first_and_the_others_once_it_runs_it() {
    let mut group = Group::on_releases("1.0.0");
    let same = group.worker(LINUX, "1.0.0");
    let mac = group.worker(MAC, "1.0.0");
    group.gets_the_release("1.1.0");
    let gateway = group.gateway;
    for id in [same, mac] {
        assert_eq!(group.gets(id), waits("1.1.0", Some(gateway)));
    }
    group.hands(gateway, Ended::Took);
    assert_eq!(group.next(), None, "the gateway still runs the old one");

    group.now_runs(gateway, "1.1.0");
    group.running = group.coming.take();
    group.is_proven = false;
    assert_eq!(group.next(), None, "it's still checking that it works");
    group.is_proven = true;
    group.hands(same, Ended::Took);
    group.hands(mac, Ended::Took);
    assert_eq!(group.next(), None);
    assert!(
        [gateway, same, mac]
            .iter()
            .all(|id| group.gets(*id).is_none())
    );
}

#[test]
fn an_own_build_goes_to_every_device_its_made_for_also_with_updates_off() {
    let mut group = Group::new("2.0.0-dev.7");
    let same = group.worker(LINUX, "2.0.0-dev.7");
    let mac = group.worker(MAC, "2.0.0-dev.7");
    group.index.state.no_updates = true;
    group.coming = Some(own("2.0.0-dev.8", &[LINUX]));
    group.gateway_takes_it();
    group.hands(same, Ended::Took);
    group.now_runs(same, "2.0.0-dev.8");
    assert_eq!(group.next(), None);
    assert_eq!(group.gets(mac), None, "it keeps what it has");
}

#[test]
fn the_last_one_installed_wins_among_builds_of_one_number_and_a_lower_one_never_goes() {
    let mut group = Group::new("2.0.0-dev.8+aaaaaaa");
    let away = group.worker(LINUX, "2.0.0-dev.8+bbbbbbb");
    group.info(away).online = false;
    group.coming = Some(own("2.0.0-dev.8+aaaaaaa.changed", &[LINUX]));
    group.gateway_takes_it();
    group.coming = Some(own("2.0.0-dev.8+aaaaaaa", &[LINUX]));
    group.gateway_takes_it();
    group.now += 48 * HOUR;
    group.info(away).online = true;
    assert_eq!(group.next(), Some((away, "2.0.0-dev.8+aaaaaaa".into())));

    group.now_runs(away, "2.0.0-dev.9");
    assert_eq!(group.next(), None, "it has something newer");
    group.coming = Some(own("2.0.0-dev.7", &[LINUX]));
    assert_eq!(group.next(), None);
}

#[test]
fn a_channel_never_gets_what_isnt_for_it() {
    let mut group = Group::new("2.0.0-dev.8");
    let worker = group.worker(LINUX, "2.0.0-dev.7");
    group.running = Some(own("2.0.0-dev.8", &[LINUX]));
    assert_eq!(group.next(), Some((worker, "2.0.0-dev.8".into())));
    for channel in [Channel::Stable, Channel::Nightly] {
        group.channel = channel;
        assert_eq!(group.next(), None);
    }

    let mut group = Group::on_releases("1.1.0");
    let worker = group.worker(LINUX, "1.0.0");
    group.running = Some(release("1.1.0").with(&[LINUX]));
    group.offers("1.1.0");
    assert_eq!(group.next(), Some((worker, "1.1.0".into())));
    group.offers("1.0.0");
    assert_eq!(group.next(), None, "it was withdrawn");
}

#[test]
fn a_release_takes_over_from_an_own_build_of_the_same_number() {
    let mut group = Group::on_releases("1.0.9-dev.10");
    let gateway = group.gateway;
    group.gets_the_release("1.9.0");
    assert_eq!(group.next(), None, "that has fewer commits");
    group.gets_the_release("1.10.0");
    assert_eq!(group.next(), Some((gateway, "1.10.0".into())));
}

#[test]
fn nothing_goes_out_that_the_gateway_doesnt_run() {
    let mut group = Group::new("2.0.0-dev.6");
    group.worker(LINUX, "2.0.0-dev.6");
    group.running = Some(own("2.0.0-dev.8", &[LINUX]));
    assert_eq!(group.next(), None, "it went back to an older one by itself");
}

#[test]
fn what_went_back_on_the_gateway_goes_nowhere_until_its_installed_again() {
    let mut group = Group::new("2.0.0-dev.7");
    let worker = group.worker(LINUX, "2.0.0-dev.7");
    let gateway = group.gateway;
    group.coming = Some(own("2.0.0-dev.8", &[LINUX]));
    group.hands(gateway, Ended::Took);
    group.now += MINUTE;
    let failed = group.went_back(gateway, "2.0.0-dev.8");
    group.tells(gateway, Some(failed));
    group.now += 48 * HOUR;
    assert_eq!(group.next(), None);
    assert_eq!(group.gets(worker), None);

    let files = [LINUX];
    group.coming = Some(listed("2.0.0-dev.8", &files, None, group.now).with(&files));
    assert_eq!(group.next(), Some((gateway, "2.0.0-dev.8".into())));
}

#[test]
fn an_own_build_that_had_no_room_comes_again_each_time_someone_asks() {
    let mut group = Group::new("2.0.0-dev.7");
    let gateway = group.gateway;
    group.coming = Some(own("2.0.0-dev.8", &[LINUX]));
    for _ in 0..2 {
        group.hands(gateway, Ended::Took);
        let had_no_room = NewVersion {
            rolled_back: None,
            problem: Some("Update failed: the disk is full".into()),
            never_ran: true,
            ..group.went_back(gateway, "2.0.0-dev.8")
        };
        group.tells(gateway, Some(had_no_room.clone()));
        assert!(!has_ended(
            Some(&had_no_room),
            group.coming.as_ref().unwrap(),
            LINUX
        ));
        group.now += 48 * HOUR;
        assert_eq!(group.next(), None, "it would only fail again");
        let state = group.fleet().states()[&gateway].clone();
        assert_eq!(state.can, Some(Act::TryAgain));
        assert!(state.is.needs_a_look(), "it doesn't try by itself");

        assert_eq!(group.fleet().ask(gateway), hand("2.0.0-dev.8", None));
        group.asks_for(gateway, "2.0.0-dev.8");
        group.tells(gateway, Some(had_no_room));
        assert_eq!(group.next(), Some((gateway, "2.0.0-dev.8".into())));
    }
}

#[test]
fn a_device_asks_for_the_newest_also_while_it_has_an_older_one() {
    let mut group = Group::new("2.0.0-dev.8");
    let worker = group.worker(LINUX, "2.0.0-dev.7");
    group.running = Some(own("2.0.0-dev.8", &[LINUX]));
    group.hands(worker, Ended::Took);
    assert_eq!(group.fleet().ask(worker), Ok(Asking::Start));
    group.coming = Some(own("2.0.0-dev.9", &[LINUX]));
    let after = Some(group.gateway);
    assert_eq!(group.fleet().ask(worker), hand("2.0.0-dev.9", after));
}

#[test]
fn a_release_that_went_back_comes_again_a_day_later_or_when_someone_asks() {
    let mut group = Group::on_releases("1.1.0");
    let worker = group.worker(LINUX, "1.0.0");
    group.offers("1.1.0");
    group.running = Some(release("1.1.0").with(&[LINUX]));
    for _ in 0..2 {
        group.hands(worker, Ended::Took);
        let failed = group.went_back(worker, "1.1.0");
        group.tells(worker, Some(failed));
        group.now += 23 * HOUR;
        assert_eq!(group.next(), None);
        assert_eq!(group.fleet().lacking(), Lacking::default());
        group.now += HOUR;
    }
    group.hands(worker, Ended::Took);
    let failed = group.went_back(worker, "1.1.0");
    group.tells(worker, Some(failed));
    assert_eq!(group.next(), None);
    assert_eq!(group.fleet().ask(worker), hand("1.1.0", None));
    group.asks_for(worker, "1.1.0");
    assert_eq!(group.next(), Some((worker, "1.1.0".into())));
}

#[test]
fn a_device_that_had_no_room_keeps_what_it_has_and_tries_again_itself() {
    let mut group = Group::on_releases("1.1.0");
    let worker = group.worker(LINUX, "1.0.0");
    group.offers("1.1.0");
    group.running = Some(release("1.1.0").with(&[LINUX]));
    group.hands(worker, Ended::Took);
    let had_no_room = NewVersion {
        version: "1.1.0".into(),
        sum: sum(LINUX, "1.1.0"),
        problem: Some("Update failed: the disk is full".into()),
        failed_ms: Some(group.now),
        again_ms: Some(group.now + 24 * HOUR),
        ..NewVersion::default()
    };
    group.tells(worker, Some(had_no_room));
    group.now += 23 * HOUR;
    assert_eq!(group.next(), None);
    assert_eq!(group.fleet().ask(worker), Ok(Asking::Start), "it's there");
    group.now += HOUR;
    group.tells(worker, None);
    assert_eq!(group.next(), Some((worker, "1.1.0".into())), "it lost it");
}

#[test]
fn with_updates_off_only_what_someone_asked_for_goes_out() {
    let mut group = Group::on_releases("1.0.0");
    let worker = group.worker(LINUX, "1.0.0");
    let gateway = group.gateway;
    group.index.state.no_updates = true;
    group.gets_the_release("1.1.0");
    assert_eq!(group.next(), None);
    assert!(matches!(group.gets(gateway), Some(Updating::Ready { .. })));
    assert_eq!(group.fleet().ask(worker), hand("1.1.0", Some(gateway)));

    group.asks_for(worker, "1.1.0");
    assert_eq!(group.next(), None, "its gateway wasn't asked for");
    group.asks_for(gateway, "1.1.0");
    group.gateway_takes_it();
    group.hands(worker, Ended::Took);
    group.now_runs(worker, "1.1.0");

    group.gets_the_release("1.2.0");
    assert_eq!(group.next(), None, "it was asked for once");
}

#[test]
fn someones_go_is_passed_on_with_the_build() {
    let mut group = Group::on_releases("1.0.0");
    group.gets_the_release("1.1.0");
    let goes = |group: &Group| match group.fleet().next() {
        Next::Hand(_, build) => build.goes,
        Next::Later(_) => panic!("nothing goes out"),
    };
    assert!(!goes(&group));
    group.asks_for(group.gateway, "1.1.0");
    assert!(goes(&group));

    let mut group = Group::new("2.0.0-dev.7");
    group.coming = Some(own("2.0.0-dev.8", &[LINUX]));
    assert!(goes(&group), "installing it was the go");
}

#[test]
fn a_device_thats_off_gets_it_once_its_back() {
    let mut group = Group::new("2.0.0-dev.8");
    let away = group.worker(LINUX, "2.0.0-dev.7");
    let here = group.worker(LINUX, "2.0.0-dev.7");
    group.running = Some(own("2.0.0-dev.8", &[LINUX]));
    group.info(away).online = false;
    group.hands(here, Ended::Took);
    assert_eq!(group.next(), None);
    assert!(matches!(group.gets(away), Some(Updating::Waits { .. })));
    group.now += 1000 * HOUR;
    group.info(away).online = true;
    assert_eq!(group.next(), Some((away, "2.0.0-dev.8".into())));
}

#[test]
fn one_that_fails_rests_longer_each_time_and_doesnt_hold_up_others() {
    let mut group = Group::new("2.0.0-dev.8");
    let first = group.worker(LINUX, "2.0.0-dev.7");
    let second = group.worker(LINUX, "2.0.0-dev.7");
    group.running = Some(own("2.0.0-dev.8", &[LINUX]));
    let full = || Ended::Refused("the disk is full".into());
    group.hands(first, full());
    group.hands(second, Ended::Took);
    let mut rests = vec![];
    for _ in 0..10 {
        let (why, again) = not_sent_there(&group, first);
        assert_eq!(why, "the disk is full");
        let again = again.unwrap();
        assert_eq!(group.fleet().next(), Next::Later(Some(again)));
        rests.push((again - group.now) / MINUTE);
        group.now = again;
        assert_eq!(group.gets(first), waits("2.0.0-dev.8", None));
        group.hands(first, full());
    }
    assert_eq!(rests[..4], [10, 20, 40, 80]);
    assert_eq!(rests[9], 24 * 60);
    group.asks_for(first, "2.0.0-dev.8");
    assert_eq!(group.next(), Some((first, "2.0.0-dev.8".into())));
}

#[test]
fn a_try_that_was_cut_off_starts_again_after_a_rest() {
    let mut group = Group::new("2.0.0-dev.8");
    let worker = group.worker(LINUX, "2.0.0-dev.7");
    group.running = Some(own("2.0.0-dev.8", &[LINUX]));
    let Next::Hand(_, build) = group.fleet().next() else {
        panic!("nothing goes out");
    };
    group.handed.get_mut(&worker).unwrap().starts(&build, START);
    let written = serde_json::to_string(&group.handed).unwrap();
    group.handed = serde_json::from_str(&written).unwrap();
    assert_eq!(group.next(), None);
    for _ in 0..5 {
        group.now += 10 * MINUTE;
        group.hands(worker, Ended::CutOff);
    }
    group.now -= 5 * HOUR;
    assert!(group.next().is_some(), "a clock that was set back");
}

#[test]
fn a_device_that_lost_what_it_had_gets_it_again_without_a_longer_rest() {
    let mut group = Group::new("2.0.0-dev.8");
    let laptop = group.worker(LINUX, "2.0.0-dev.7");
    group.running = Some(own("2.0.0-dev.8", &[LINUX]));
    for _ in 0..3 {
        group.hands(laptop, Ended::Took);
        group.now += 25 * HOUR;
        group.tells(laptop, None);
    }
    group.hands(laptop, Ended::Took);
    group.now += MINUTE;
    group.tells(laptop, None);
    let Next::Later(Some(_)) = group.fleet().next() else {
        panic!("one that loses it right away can't loop");
    };
}

#[test]
fn only_so_many_tries_are_remembered() {
    let mut handed = Handed::default();
    for at in 1..100 {
        let held = own(&format!("2.0.0-dev.{at}"), &[LINUX]);
        handed.starts(&held.build(LINUX, Channel::Dev).unwrap(), at);
    }
    assert_eq!(handed.tries.len(), MOST_TRIES);
    let newest = sum(LINUX, "2.0.0-dev.99");
    assert!(handed.tries.contains_key(&newest));
}

#[test]
fn the_gateway_fetches_the_list_then_its_own_file_and_then_the_others() {
    let mut group = Group::on_releases("1.0.0");
    let mac = group.worker(MAC, "1.0.0");
    let away = group.worker(ARM, "1.0.0");
    let gateway = group.gateway;
    group.info(away).online = false;
    let files = |group: &Group| Vec::from_iter(group.fleet().lacking().files);
    assert_eq!(group.fleet().lacking(), Lacking::default());
    group.offers("1.1.0");
    group.is_proven = false;
    assert_eq!(group.fleet().lacking(), Lacking::default());
    group.is_proven = true;
    assert!(group.fleet().lacking().list);
    assert_eq!(group.gets(gateway), waits("1.1.0", None));
    assert_eq!(group.gets(mac), waits("1.1.0", Some(gateway)));

    group.coming = Some(release("1.1.0"));
    assert!(!group.fleet().lacking().list);
    assert_eq!(files(&group), [LINUX]);
    group.coming = Some(release("1.1.0").with(&[LINUX]));
    assert!(files(&group).is_empty(), "it has to prove this one first");
    group.gateway_takes_it();
    assert_eq!(files(&group), [MAC]);
    group.info(away).online = true;
    assert_eq!(files(&group), [MAC, ARM].map(str::to_owned).as_slice());
    assert_eq!(group.fleet().lacks(MAC).unwrap().sum, sum(MAC, "1.1.0"));

    group.channel = Channel::Dev;
    assert_eq!(group.fleet().lacking(), Lacking::default());
}

#[test]
fn a_gateway_with_the_release_gets_the_list_too_for_who_joins() {
    let mut group = Group::on_releases("1.1.0");
    group.offers("1.1.0");
    assert!(group.fleet().lacking().list);
    group.running = Some(release("1.1.0"));
    assert_eq!(group.fleet().lacking(), Lacking::default());
}

#[test]
fn a_release_that_couldnt_be_fetched_says_why_and_can_be_asked_for() {
    let mut group = Group::on_releases("1.0.0");
    let gateway = group.gateway;
    group.offers("1.1.0");
    group.index.state.no_updates = true;
    assert_eq!(group.gets(gateway), None);
    let doing = JobStatus {
        trouble: Some("couldn't reach meh.tools".into()),
        again_ms: Some(START + HOUR),
        ..JobStatus::default()
    };
    let key = JobKey::new(JobKind::Builds, "");
    group.index.work.insert(key, doing);
    let shown = not_sent_there(&group, gateway);
    let why = "couldn't reach meh.tools".to_owned();
    assert_eq!(shown, (why, Some(START + HOUR)));
    assert_eq!(group.fleet().ask(gateway), hand("1.1.0", None));
}

#[test]
fn whats_arriving_shows_on_the_gateway() {
    let mut group = Group::new("2.0.0-dev.7");
    let mac = group.worker(MAC, "2.0.0-dev.7");
    group.arriving = Some(("2.0.0-dev.8", "", 40));
    let arrives = Updating::Arriving {
        version: "2.0.0-dev.8".into(),
        percent: 40,
    };
    assert_eq!(group.gets(group.gateway), Some(arrives));
    assert_eq!(group.gets(mac), None);
}

#[test]
fn a_file_the_gateway_turned_down_says_why_and_isnt_fetched_again() {
    let mut group = Group::on_releases("1.0.0");
    let gateway = group.gateway;
    group.offers("1.1.0");
    group.coming = Some(release("1.1.0"));
    let why = "it doesn't answer".to_owned();
    group.turned_down = Some(TurnedDown {
        sum: sum(LINUX, "1.1.0"),
        version: "1.1.0".into(),
        why: why.clone(),
    });
    assert_eq!(group.fleet().lacking(), Lacking::default());
    assert_eq!(group.next(), None);
    assert_eq!(not_sent_there(&group, gateway), (why.clone(), None));
    assert_eq!(group.fleet().ask(gateway), Err(why));
}

#[test]
fn one_that_only_takes_releases_never_gets_an_own_build_but_does_get_a_release() {
    let mut group = Group::new("2.0.0-dev.8");
    let first = group.worker(LINUX, "1.0.0");
    let running = group.info(first).update.build.as_mut().unwrap();
    running.follows_channels = false;
    group.running = Some(own("2.0.0-dev.8", &[LINUX]));
    assert_eq!(group.next(), None);
    assert_eq!(group.gets(first), None);
    assert_eq!(group.blocked(first), Some(Blocked::OnlyTakesReleases));
    assert_eq!(group.blocked(group.gateway), None);

    group.channel = Channel::Stable;
    group.offers("1.9.0");
    group.gets_the_release("1.9.0");
    assert_eq!(group.blocked(first), None, "it gets the release");
    group.coming = None;
    group.now_runs(group.gateway, "1.9.0");
    group.offers("1.9.0");
    group.running = Some(release("1.9.0").with(&[LINUX]));
    assert_eq!(group.next(), Some((first, "1.9.0".into())));
}

#[test]
fn one_that_cant_be_replaced_is_left_alone() {
    let mut group = Group::new("2.0.0-dev.8");
    let packaged = group.worker(LINUX, "2.0.0-dev.7");
    group.running = Some(own("2.0.0-dev.8", &[LINUX]));
    let running = group.info(packaged).update.build.as_mut().unwrap();
    running.cant_be_replaced = true;
    assert_eq!(group.next(), None);
    assert_eq!(group.gets(packaged), None);
    assert_eq!(group.blocked(packaged), Some(Blocked::CantReplaceItself));
    group.now_runs(packaged, "2.0.0-dev.8");
    assert_eq!(group.blocked(packaged), None, "it's the same build");
    group.now_runs(packaged, "2.0.0-dev.7");
    group.info(packaged).online = false;
    assert_eq!(group.blocked(packaged), None, "nobody can do it now");
}

#[test]
fn one_that_only_has_to_wait_doesnt_need_anybody() {
    let mut group = Group::new("2.0.0-dev.8");
    let behind = group.worker(LINUX, "2.0.0-dev.7");
    let ahead = group.worker(LINUX, "2.0.0-dev.9");
    let other = group.worker(ARM, "2.0.0-dev.7");
    group.running = Some(own("2.0.0-dev.8", &[LINUX]));
    assert_eq!(group.blocked(ahead), Some(Blocked::WaitsForTheNext));
    assert_eq!(group.blocked(other), Some(Blocked::NothingForIt));
    assert_eq!(group.blocked(behind), None, "it's next");

    group.channel = Channel::Stable;
    assert_eq!(group.blocked(behind), None, "no release is known yet");
    group.offers("1.5.0");
    assert_eq!(group.blocked(behind), Some(Blocked::WaitsForTheNext));
    assert!(!Blocked::WaitsForTheNext.needs_you());
}

#[test]
fn the_gateway_only_moves_to_what_runs_a_build_of_its_set() {
    let mut group = Group::new("2.0.0-dev.8");
    let [same, behind] = ["2.0.0-dev.8", "2.0.0-dev.7"].map(|version| group.worker(MAC, version));
    let rebuilt = group.worker(LINUX, "2.0.0-dev.8+another");
    group.running = Some(own("2.0.0-dev.8", &[LINUX, MAC]));
    assert!(group.fleet().could_go_on(same));
    assert!(!group.fleet().could_go_on(behind));
    assert!(!group.fleet().could_go_on(rebuilt));
}
