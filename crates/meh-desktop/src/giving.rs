use crate::{
    carried::Carried,
    newer::{self, went_back},
};
use meh_client::{
    devices::Percent,
    link::{Asked, Link},
};
use meh_link::{
    api::{BuildPart, BuildTaken, Index, OfferBuilds, Offered, for_worker},
    build::{Build, MOST_REPEATS, PART},
    client::ClientError,
    pairing::Bytes,
};
use meh_proto::id::DeviceId;
use std::time::Duration;
use tracing::{Instrument, Span, field::Empty};

pub const REST: Duration = Duration::from_secs(10 * 60);
const STEP: Percent = 5;

pub fn percent(at: u64, whole: u64) -> Percent {
    (at * 100 / whole.max(1)) as Percent
}

#[derive(Clone, Debug, PartialEq)]
pub enum Give {
    Offer(Vec<Carried>),
    Directly { carried: Carried, packed: bool },
}

#[derive(PartialEq)]
struct Seen {
    gateway: DeviceId,
    takes_offers: bool,
    carried: Vec<Carried>,
    runs: Vec<(DeviceId, String, String)>,
}

#[derive(Default)]
pub struct Giving {
    seen: Option<Seen>,
    is_asked: bool,
    is_busy: bool,
    sent: Option<Percent>,
    ended_ms: Option<u64>,
}

impl Seen {
    fn new(index: &Index, gateway: DeviceId, carried: &[Carried]) -> Self {
        let runs = index.workers.iter().filter_map(|(id, info)| {
            let running = info.update.build.as_ref()?;
            Some((*id, info.update.release.clone(), running.sum.clone()))
        });
        Self {
            gateway,
            takes_offers: index.handouts.is_some(),
            carried: carried.to_vec(),
            runs: runs.collect(),
        }
    }
}

impl Giving {
    pub fn ask(&mut self) {
        self.is_asked = true;
    }

    pub fn next(
        &mut self,
        index: &Index,
        gateway: DeviceId,
        carried: &[Carried],
        now: u64,
    ) -> Option<Give> {
        let knows_who_runs_what = index.workers.contains_key(&gateway);
        if self.is_busy || carried.is_empty() || !knows_who_runs_what {
            return None;
        }
        let seen = Seen::new(index, gateway, carried);
        let is_new = self.seen.as_ref() != Some(&seen);
        let rest = REST.as_millis() as u64;
        let ended = self.ended_ms;
        let has_rested = ended.is_none_or(|ended| now.saturating_sub(ended) >= rest);
        let give = match index.handouts {
            Some(_) => (is_new || has_rested).then(|| Give::Offer(carried.to_vec())),
            None => {
                let new = newer::to_send(index, gateway, carried);
                let is_wanted = new.is_some_and(|new| {
                    let info = &index.workers[&gateway];
                    let is_newer = new.build.version() > info.update.release.parse().ok();
                    let is_automatic = !index.state.no_updates && has_rested && is_newer;
                    self.is_asked || (is_automatic && !went_back(info, &new.build))
                });
                let packed = newer::unpacks(index, gateway);
                let new = new.filter(|_| is_wanted).cloned();
                new.map(|carried| Give::Directly { carried, packed })
            }
        }?;
        self.seen = Some(seen);
        self.is_busy = true;
        if matches!(give, Give::Directly { .. }) {
            self.sent = Some(0);
        }
        Some(give)
    }

    pub fn has_taken(&mut self, percent: Percent) -> bool {
        let percent = Some(percent - percent % STEP);
        self.is_busy && std::mem::replace(&mut self.sent, percent) != percent
    }

    pub fn ended(&mut self, now: u64) -> bool {
        self.is_busy = false;
        self.sent = None;
        self.ended_ms = Some(now);
        std::mem::take(&mut self.is_asked)
    }

    pub fn sent(&self) -> Option<Percent> {
        self.sent
    }
}

pub fn give(
    link: &Link,
    give: Give,
    asked_for: Option<DeviceId>,
    has_taken: impl Fn(Percent) + Send + Sync + 'static,
) -> Asked<()> {
    let to = link.clone();
    let span = tracing::info_span!(
        "give_builds",
        sentry.op = "meh.give_builds",
        sentry.name = "give the gateway a newer mehd",
        otel.status_code = Empty,
        "error.type" = Empty,
        meh.bytes = Empty,
    );
    let giving = async move {
        let given = match give {
            Give::Offer(carried) => offer(&to, carried, asked_for, has_taken).await,
            Give::Directly { carried, packed } => {
                send_directly(&to, &carried, packed, has_taken).await
            }
        };
        if given.is_err() {
            meh_telemetry::failed(&Span::current(), "not_given");
        }
        given
    };
    link.run(giving.instrument(span))
}

async fn offer(
    link: &Link,
    carried: Vec<Carried>,
    asked_for: Option<DeviceId>,
    has_taken: impl Fn(Percent),
) -> Result<(), ClientError> {
    let builds = carried.iter().map(|it| it.build.clone()).collect();
    let offer = OfferBuilds { builds, asked_for };
    let Offered { wants } = link.offer_builds(offer).await?;
    let find = |sum: &String| carried.iter().find(|it| it.build.sum == *sum);
    let wanted: Vec<_> = wants.iter().filter_map(find).collect();
    let whole: u64 = wanted.iter().map(|it| it.build.size).sum();
    Span::current().record("meh.bytes", whole);
    let mut before = 0;
    for carried in wanted {
        let Build { sum, size, .. } = &carried.build;
        let mut parts = carried.open().await.map_err(ClientError::NoBuild)?;
        let (mut at, mut repeats) = (0, 0);
        while at < *size {
            has_taken(percent(before + at, whole));
            let bytes = parts.packed(at).await.map_err(ClientError::NoBuild)?;
            let (bytes, packed) = (Bytes(bytes), true);
            let part = BuildPart { at, bytes, packed };
            let taken: BuildTaken = link.send_part(sum, part).await?;
            repeats += u32::from(taken.at <= at);
            if repeats > MOST_REPEATS {
                let why = std::io::Error::other("the gateway didn't take all of it");
                return Err(ClientError::NoBuild(why));
            }
            at = taken.at;
        }
        before += size;
        has_taken(percent(before, whole));
    }
    Ok(())
}

async fn send_directly(
    link: &Link,
    carried: &Carried,
    packed: bool,
    has_taken: impl Fn(Percent),
) -> Result<(), ClientError> {
    let gateway = link.paired().gateway;
    let build = carried.build.clone();
    let whole = build.size;
    let mut parts = carried.open().await.map_err(ClientError::NoBuild)?;
    let begin = for_worker::TakeBuild { build };
    link.ask_worker(gateway, begin).await?;
    let mut at = 0;
    while at < whole {
        let bytes = match packed {
            true => parts.packed(at).await,
            false => parts.plain(at).await,
        };
        let bytes = Bytes(bytes.map_err(ClientError::NoBuild)?);
        let take = for_worker::TakePart { at, bytes, packed };
        link.ask_worker(gateway, take).await?;
        at = whole.min(at + PART as u64);
        has_taken(percent(at, whole));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::newer::tests::{Bench, carries};
    use meh_link::api::NewVersion;
    use std::collections::BTreeMap;

    const NOW: u64 = 1_790_000_000_000;
    const LATER: u64 = NOW + REST.as_millis() as u64;
    const OLD: &str = "0.5.0-dev.141";
    const NEW: &str = "0.5.0-dev.142";

    fn both_have(release: &str, takes_offers: bool) -> Bench {
        let mut bench = Bench::new();
        bench.takes(bench.first, release, true);
        bench.takes(bench.second, release, true);
        bench.index.handouts = takes_offers.then(BTreeMap::new);
        bench
    }

    fn next(giving: &mut Giving, bench: &Bench, now: u64) -> Option<Give> {
        giving.next(&bench.index, bench.first, &[carries(NEW)], now)
    }

    #[test]
    fn a_gateway_is_told_what_this_app_brings_when_something_changes() {
        let (mut bench, mut giving) = (both_have(OLD, true), Giving::default());
        let offer = Some(Give::Offer(vec![carries(NEW)]));
        assert_eq!(next(&mut giving, &bench, NOW), offer);
        assert_eq!(giving.sent(), None, "it may not want any");
        assert_eq!(next(&mut giving, &bench, NOW), None, "it's still asking");
        assert!(giving.has_taken(3));
        assert!(!giving.has_taken(4));
        assert_eq!(giving.sent(), Some(0));
        giving.ended(NOW);
        assert_eq!(giving.sent(), None);
        assert_eq!(next(&mut giving, &bench, NOW + 1), None);

        bench.at(bench.first).threads.disk_bytes = 9;
        assert_eq!(next(&mut giving, &bench, NOW + 1), None);
        bench.takes(bench.second, "0.5.0-dev.140", true);
        assert_eq!(next(&mut giving, &bench, NOW + 1), offer);
        giving.ended(NOW);
        assert_eq!(
            next(&mut giving, &bench, LATER),
            offer,
            "in case it was cut off"
        );
    }

    #[test]
    fn with_updates_off_the_gateway_still_gets_it_and_decides() {
        let (mut bench, mut giving) = (both_have(OLD, true), Giving::default());
        bench.index.state.no_updates = true;
        assert!(next(&mut giving, &bench, NOW).is_some());
    }

    #[test]
    fn an_older_gateway_is_sent_its_own_directly_and_workers_nothing() {
        let (mut bench, mut giving) = (both_have(OLD, false), Giving::default());
        let first = bench.first;
        let carried = carries(NEW);
        let directly = Some(Give::Directly {
            carried,
            packed: true,
        });
        assert_eq!(next(&mut giving, &bench, NOW), directly);
        assert_eq!(giving.sent(), Some(0));
        giving.ended(NOW);
        assert_eq!(next(&mut giving, &bench, NOW), None, "it rests");
        assert_eq!(next(&mut giving, &bench, LATER), directly);
        giving.ended(LATER);
        let sent = |rolled_back: Option<&str>| NewVersion {
            version: NEW.into(),
            was_sent: true,
            sum: carries(NEW).build.sum,
            rolled_back: rolled_back.map(str::to_owned),
            ..NewVersion::default()
        };
        bench.at(first).update.next = Some(sent(None));
        let much_later = LATER + LATER - NOW;
        assert_eq!(next(&mut giving, &bench, much_later), None, "it has it");
        bench.at(first).update.next = Some(sent(Some("crashed")));
        assert_eq!(next(&mut giving, &bench, much_later), None, "it went back");
        giving.ask();
        assert_eq!(next(&mut giving, &bench, much_later), directly);
        assert!(giving.ended(much_later), "someone asked");

        bench.takes(first, NEW, true);
        bench.at(first).update.next = None;
        assert_eq!(next(&mut giving, &bench, much_later * 2), None);
    }

    #[test]
    fn an_older_gateway_with_updates_off_waits_for_you() {
        let (mut bench, mut giving) = (both_have(OLD, false), Giving::default());
        bench.index.state.no_updates = true;
        assert_eq!(next(&mut giving, &bench, NOW), None);
        giving.ask();
        assert!(next(&mut giving, &bench, NOW).is_some());
    }

    #[test]
    fn an_older_gateway_isnt_sent_another_build_of_its_own_number_by_itself() {
        let (bench, mut giving) = (both_have("0.5.0-dev.142+abc", false), Giving::default());
        assert_eq!(next(&mut giving, &bench, NOW), None);
        giving.ask();
        assert!(next(&mut giving, &bench, NOW).is_some());
    }
}
