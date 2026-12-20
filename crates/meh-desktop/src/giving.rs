use crate::carried::Carried;
use meh_client::{
    devices::Percent,
    link::{Asked, Link},
};
use meh_link::{
    api::{
        Index,
        updates::{BuildTaken, GiveBuildPart, OfferBuilds, Offered},
    },
    build::{Build, MOST_REPEATS},
    client::ClientError,
    pairing::Bytes,
};
use meh_proto::id::DeviceId;
use std::time::Duration;
use tracing::{Instrument, Span, field::Empty};

pub const REST: Duration = Duration::from_secs(10 * 60);

const STEP: Percent = 5;

fn percent(at: u64, whole: u64) -> Percent {
    (at * 100 / whole.max(1)) as Percent
}

#[derive(PartialEq)]
struct Seen {
    gateway: DeviceId,
    carried: Vec<Carried>,
    runs: Vec<(DeviceId, String, String)>,
}

#[derive(Default)]
pub struct Giving {
    seen: Option<Seen>,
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
            carried: carried.to_vec(),
            runs: runs.collect(),
        }
    }
}

impl Giving {
    pub fn next(
        &mut self,
        index: &Index,
        gateway: DeviceId,
        carried: &[Carried],
        now: u64,
    ) -> Option<Vec<Carried>> {
        let knows_who_runs_what = index.workers.contains_key(&gateway);
        if self.is_busy || carried.is_empty() || !knows_who_runs_what {
            return None;
        }
        let seen = Seen::new(index, gateway, carried);
        let is_new = self.seen.as_ref() != Some(&seen);
        let rest = REST.as_millis() as u64;
        let ended = self.ended_ms;
        let has_rested = ended.is_none_or(|ended| now.saturating_sub(ended) >= rest);
        if !is_new && !has_rested {
            return None;
        }
        self.seen = Some(seen);
        self.is_busy = true;
        Some(carried.to_vec())
    }

    pub fn asks_again(&mut self) {
        self.seen = None;
    }

    pub fn has_taken(&mut self, percent: Percent) -> bool {
        let percent = Some(percent - percent % STEP);
        self.is_busy && std::mem::replace(&mut self.sent, percent) != percent
    }

    pub fn ended(&mut self, now: u64) {
        self.is_busy = false;
        self.sent = None;
        self.ended_ms = Some(now);
    }

    pub fn sent(&self) -> Option<Percent> {
        self.sent
    }
}

pub fn give(
    link: &Link,
    carried: Vec<Carried>,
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
        let given = offer(&to, carried, asked_for, has_taken).await;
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
    let Offered { wants } = link.ask(offer).await?;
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
            let part = GiveBuildPart {
                sum: sum.clone(),
                at,
                bytes: Bytes(bytes),
                packed: true,
            };
            let taken: BuildTaken = link.ask(part).await?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::newer::tests::{Bench, carries};

    const NOW: u64 = 1_790_000_000_000;
    const LATER: u64 = NOW + REST.as_millis() as u64;
    const OLD: &str = "0.5.0-dev.141";
    const NEW: &str = "0.5.0-dev.142";

    fn both_have(release: &str) -> Bench {
        let mut bench = Bench::new();
        bench.takes(bench.first, release, true);
        bench.takes(bench.second, release, true);
        bench
    }

    fn next(giving: &mut Giving, bench: &Bench, now: u64) -> Option<Vec<Carried>> {
        giving.next(&bench.index, bench.first, &[carries(NEW)], now)
    }

    #[test]
    fn a_gateway_is_told_what_this_app_brings_when_something_changes() {
        let (mut bench, mut giving) = (both_have(OLD), Giving::default());
        let offer = Some(vec![carries(NEW)]);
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
        giving.ended(LATER);
        assert_eq!(next(&mut giving, &bench, LATER), None);
        giving.asks_again();
        assert_eq!(next(&mut giving, &bench, LATER), offer, "someone asked");
    }

    #[test]
    fn with_updates_off_the_gateway_still_gets_it_and_decides() {
        let (mut bench, mut giving) = (both_have(OLD), Giving::default());
        bench.index.state.no_updates = true;
        assert!(next(&mut giving, &bench, NOW).is_some());
    }
}
