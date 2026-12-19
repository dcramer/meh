use crate::carried::Carried;
use meh_client::devices::{self, Act, Update, is_ready};
use meh_link::{
    api::{Index, WorkerInfo},
    build::Build,
    release::Version,
};
use meh_proto::id::DeviceId;

pub fn update(
    index: &Index,
    gateway: Option<DeviceId>,
    id: DeviceId,
    carried: &[Carried],
    now: u64,
) -> Update {
    let said = devices::update(index, id, now);
    let gateway = gateway.filter(|gateway| *gateway == id);
    let sends = gateway.and_then(|gateway| to_send(index, gateway, carried));
    let Some(build) = sends.map(|it| &it.build) else {
        return said;
    };
    Update {
        words: match said.went_wrong {
            true => said.words,
            false => is_ready(&index.workers[&id], &build.version),
        },
        act: Some(Act::Send),
        starts_itself: false,
        ..said
    }
}

pub fn to_send<'a>(
    index: &Index,
    gateway: DeviceId,
    carried: &'a [Carried],
) -> Option<&'a Carried> {
    let is_older_than_offers = index.handouts.is_none();
    let info = index.workers.get(&gateway)?;
    let new = that_fits(index, gateway, carried).filter(|_| is_older_than_offers)?;
    let is_new = info.update.is_proving || is_coming(info, &new.build);
    (!is_new).then_some(new)
}

pub fn that_fits<'a>(index: &Index, id: DeviceId, carried: &'a [Carried]) -> Option<&'a Carried> {
    let info = index.workers.get(&id).filter(|info| info.online)?;
    let (running, own) = (info.update.build.as_ref()?, read(&info.update.release)?);
    let mut carried = carried.iter();
    carried.find(|it| it.build.fits(running, own).is_ok())
}

pub fn unpacks(index: &Index, id: DeviceId) -> bool {
    let build = index
        .workers
        .get(&id)
        .and_then(|info| info.update.build.as_ref());
    build.is_some_and(|build| build.unpacks)
}

fn read(version: &str) -> Option<Version> {
    version.parse().ok()
}

fn coming(info: &WorkerInfo) -> Option<Version> {
    let new = info.update.next.as_ref()?;
    read(&new.version).filter(|_| !new.is_given_up())
}

fn is_coming(info: &WorkerInfo, build: &Build) -> bool {
    let (Some(new), coming) = (&info.update.next, coming(info)) else {
        return false;
    };
    let is_it = new.sum.is_empty() || new.sum == build.sum;
    coming > build.version() || (coming == build.version() && is_it)
}

pub fn went_back(info: &WorkerInfo, build: &Build) -> bool {
    let new = info.update.next.as_ref();
    let failed = new.filter(|new| new.is_given_up());
    failed.is_some_and(|new| match new.sum.is_empty() {
        true => read(&new.version) == build.version(),
        false => new.sum == build.sum,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use meh_client::{
        devices::{Sending, Shows, sign},
        limits::capital,
    };
    use meh_link::api::UpdateThere;
    use meh_link::{api::NewVersion, build::Running};
    use std::collections::BTreeMap;

    const NOW: u64 = 1_790_000_000_000;

    pub fn carries(version: &str) -> Carried {
        Carried {
            path: "mehd-linux-x64".into(),
            build: Build {
                file: "mehd-linux-x64".into(),
                version: version.into(),
                sum: format!("sum of {version}"),
                size: 7,
                proof: None,
            },
        }
    }

    #[test]
    fn an_older_gateway_gets_what_this_app_brings_and_workers_nothing() {
        let mut bench = Bench::new();
        let (first, second) = (bench.first, bench.second);
        let newer = "0.5.0-dev.142";
        assert_eq!(bench.says_with(first, newer).act, None, "it never said");
        bench.takes(first, "0.5.0-dev.141", true);
        bench.takes(second, "0.5.0-dev.141", true);
        assert_eq!(bench.says_with(second, newer), Update::default());
        let says = bench.says_with(first, newer);
        assert_eq!(says.words, "Build 142 is ready to install.");
        assert_eq!(says.act, Some(Act::Send));
        let says = bench.says_with(first, "0.5.0-dev.141+abc.changed");
        assert_eq!(says.words, "A different build 141 is ready to install.");
        assert_eq!(bench.says_with(first, "0.5.0-dev.141"), Update::default());
        assert_eq!(bench.says_with(first, "0.5.0-dev.140"), Update::default());
        bench.index.handouts = Some(BTreeMap::new());
        let says = bench.says_with(first, newer);
        assert_eq!(says, Update::default(), "this one decides for itself");
        bench.index.handouts = None;
        bench.at(first).online = false;
        assert_eq!(bench.says_with(first, newer).act, None);

        bench.takes(first, "0.4.3", false);
        bench.at(first).online = true;
        let says = bench.says_with(first, "0.4.4");
        assert_eq!(says.act, None, "nothing proves it");
    }

    #[test]
    fn a_sign_follows_what_this_app_sends() {
        let mut bench = Bench::new();
        let first = bench.first;
        bench.takes(first, "0.5.0-dev.141", true);
        let shown = |sending| {
            let update = bench.says_with(first, "0.5.0-dev.142");
            sign(&update, sending, "linux-01").unwrap()
        };
        let ready = shown(None);
        assert_eq!(
            ready.words,
            "Update linux-01. Build 142 is ready to install."
        );
        assert_eq!((ready.shows, ready.act), (Shows::Ready, Some(Act::Send)));
        let sending = shown(Some(Sending::Now(20)));
        assert_eq!((sending.shows, sending.act), (Shows::Sending(20), None));
        assert_eq!(sending.words, "Updating, 20%");
    }

    #[test]
    fn what_was_sent_waits_or_says_why_it_went_back() {
        let mut bench = Bench::new();
        let first = bench.first;
        bench.takes(first, "0.5.0-dev.141", true);
        let sent = |by_ms, rolled_back: Option<&str>| NewVersion {
            version: "0.5.0-dev.142".into(),
            by_ms,
            rolled_back: rolled_back.map(str::to_owned),
            was_sent: true,
            ..NewVersion::default()
        };
        bench.at(first).update.next = Some(sent(Some(NOW), None));
        assert_eq!(
            bench.says_with(first, "0.5.0-dev.142").act,
            Some(Act::Update)
        );

        let crashed = sent(None, Some("crashed"));
        bench.at(first).update.next = Some(crashed.clone());
        let says = bench.says(first);
        assert_eq!(says.words, capital(&crashed.failure(true).unwrap()));
        assert_eq!((says.act, says.went_wrong), (None, true));
        assert_eq!(bench.says_with(first, "0.5.0-dev.143").act, Some(Act::Send));
    }

    #[test]
    fn another_build_of_the_same_number_isnt_the_one_thats_waiting() {
        let mut bench = Bench::new();
        let first = bench.first;
        bench.takes(first, "0.5.0-dev.141", true);
        let ours = carries("0.5.0-dev.142");
        let offers =
            |bench: &Bench| to_send(&bench.index, first, std::slice::from_ref(&ours)).is_some();
        let waits = |sum: &str, rolled_back: Option<&str>| {
            Some(NewVersion {
                version: "0.5.0-dev.142".into(),
                rolled_back: rolled_back.map(str::to_owned),
                was_sent: true,
                sum: sum.into(),
                ..NewVersion::default()
            })
        };
        bench.at(first).update.next = waits(&ours.build.sum, None);
        assert!(!offers(&bench));
        bench.at(first).update.next = waits("", None);
        assert!(!offers(&bench), "an older mehd doesn't say which it is");
        bench.at(first).update.next = waits("the one before", None);
        assert!(offers(&bench));

        let crashed = "crashed";
        bench.at(first).update.next = waits("the one before", Some(crashed));
        assert!(!went_back(bench.at(first), &ours.build));
        bench.at(first).update.next = waits(&ours.build.sum, Some(crashed));
        assert!(went_back(bench.at(first), &ours.build));
    }

    pub struct Bench {
        pub index: Index,
        pub first: DeviceId,
        pub second: DeviceId,
    }

    impl Bench {
        pub fn new() -> Self {
            let (first, second) = (DeviceId::made_at(1), DeviceId::made_at(2));
            let info = || WorkerInfo {
                online: true,
                update: UpdateThere {
                    release: "0.4.3".into(),
                    ..UpdateThere::default()
                },
                ..WorkerInfo::default()
            };
            let index = Index {
                workers: [(first, info()), (second, info())].into(),
                ..Index::default()
            };
            Self {
                index,
                first,
                second,
            }
        }

        pub fn at(&mut self, id: DeviceId) -> &mut WorkerInfo {
            self.index.workers.get_mut(&id).unwrap()
        }

        pub fn takes(&mut self, id: DeviceId, release: &str, takes_any: bool) {
            let info = self.at(id);
            info.update.release = release.into();
            info.update.build = Some(Running {
                file: "mehd-linux-x64".into(),
                sum: format!("sum of {release}"),
                takes_any,
                unpacks: true,
            });
        }

        fn says(&self, id: DeviceId) -> Update {
            update(&self.index, Some(self.first), id, &[], NOW)
        }
        fn says_with(&self, id: DeviceId, version: &str) -> Update {
            let carried = [carries(version)];
            update(&self.index, Some(self.first), id, &carried, NOW)
        }
    }
}
