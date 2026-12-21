use super::{
    State,
    builds::{forget_build, percent},
    fleet,
    handing::{Ended, Handed, Next},
    put_handed, remember, show,
};
use crate::{
    gateway::{Gateway, GatewayError, Keep, Result, While},
    now_ms,
};
use meh_link::{
    answer::{Failure, FailureKind},
    api::{WorkerCommand, for_worker, order},
    build::{Build, PART, pack, sum_of},
    pairing::Bytes,
    release::name,
};
use meh_proto::id::DeviceId;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{io::AsyncReadExt, sync::oneshot, time::timeout};
use tracing::{Instrument, Span, field::Empty};

const SLOWEST_PART: Duration = Duration::from_secs(2 * 60);
const LONGEST_HANDOUT: Duration = Duration::from_secs(60 * 60);
const TOO_SLOW: &str = "it took more than an hour";
const LOOKS_EVERY: Duration = Duration::from_secs(30);

struct Handing {
    to: DeviceId,
    build: Build,
    file: PathBuf,
}

pub async fn hand_out(gateway: Gateway) {
    let changed = gateway.with(|core| {
        let mut view = core.view();
        let state = view.mine_mut::<State>();
        state.builds.sending = None;
        state.changed.clone()
    });
    let mut asks = Vec::new();
    loop {
        asks.append(&mut gateway.with(|core| {
            let mut view = core.view();
            std::mem::take(&mut view.mine_mut::<State>().builds.asks)
        }));
        let wait = match next(&gateway) {
            Ok(handing) => {
                let ended = hand(&gateway, &handing).await;
                has_handed(&gateway, &handing, ended);
                continue;
            }
            Err(wait) => wait,
        };
        for ask in asks.drain(..) {
            let _: std::result::Result<(), ()> = ask.send(());
        }
        let _ = timeout(wait, changed.notified()).await;
    }
}

pub async fn handed_out(gateway: &Gateway) {
    let (ask, has_none_left) = oneshot::channel();
    gateway.with(|core| {
        let mut view = core.view();
        let state = view.mine_mut::<State>();
        state.builds.asks.push(ask);
        state.changed.notify_one();
    });
    let _ = has_none_left.await;
}

fn next(gateway: &Gateway) -> std::result::Result<Handing, Duration> {
    gateway.with(|core| {
        let mut view = core.view();
        let next = match fleet(&view).next() {
            Next::Hand(id, build) if view.is_the_gateway() => Ok((id, build.clone())),
            Next::Hand(..) | Next::Later(None) => Err(LOOKS_EVERY),
            Next::Later(Some(at)) => {
                let left = Duration::from_millis(at.saturating_sub(now_ms()) + 1);
                Err(left.min(LOOKS_EVERY))
            }
        };
        let next = next.and_then(|(to, build)| {
            let builds = &view.mine::<State>().builds;
            let kept = builds.has(&build.sum).ok_or(LOOKS_EVERY)?;
            let file = builds.folder.join(&kept.name);
            Ok(Handing { to, build, file })
        });
        let Ok(Handing { to, build, .. }) = &next else {
            show(&mut view);
            let clears = view.mine::<State>().following.clears_in(now_ms());
            return next.map_err(|wait| clears.map_or(wait, |clears| wait.min(clears)));
        };
        let (own, starts) = (view.own(), |handed: &mut Handed| {
            handed.starts(build, now_ms())
        });
        view.mine_mut::<State>().builds.sending = Some((*to, 0));
        let saved = core.save_by(Some(own), While::ItsTheGateway, Keep::ForSure, |step| {
            let to_whom = step.settings().device_name(*to).to_owned();
            step.log_anyway(format!("sent meh {} to {to_whom}", name(&build.version)));
            put_handed(step, *to, starts)
        });
        let mut view = core.view();
        if let Err(error) = saved {
            meh_telemetry::report!(error, "couldn't save that an update started");
            remember(&mut view, *to, starts);
        }
        show(&mut view);
        next
    })
}

fn has_handed(gateway: &Gateway, handing: &Handing, ended: Ended) {
    let Handing { to: id, build, .. } = handing;
    let version = &build.version;
    match &ended {
        Ended::Took => tracing::info!(%id, version, "a device has its new mehd"),
        how => tracing::warn!(%id, version, ?how, "couldn't send a device its new mehd"),
    }
    gateway.with(|core| {
        let mut view = core.view();
        view.mine_mut::<State>().builds.sending = None;
        if view.index().workers.contains_key(id) {
            let ends = |handed: &mut Handed| handed.ended(build, ended.clone(), now_ms());
            let saved = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                put_handed(step, *id, ends)
            });
            if let Err(error) = saved {
                meh_telemetry::report!(error, "couldn't save how an update went");
                remember(&mut core.view(), *id, ends);
            }
        }
        show(&mut core.view());
    });
}

async fn hand(gateway: &Gateway, handing: &Handing) -> Ended {
    let span = tracing::info_span!(
        parent: None,
        "hand_out",
        sentry.op = "meh.hand_out",
        sentry.name = "hand out a build",
        otel.status_code = Empty,
        "error.type" = Empty,
        meh.bytes = handing.build.size,
        meh.version = handing.build.version,
    );
    let sending = async {
        let sent = timeout(LONGEST_HANDOUT, send_parts(gateway, handing)).await;
        let ended = sent.unwrap_or_else(|_| Ended::Refused(TOO_SLOW.to_owned()));
        if !matches!(ended, Ended::Took) {
            meh_telemetry::failed(&Span::current(), "not_handed_out");
        }
        ended
    };
    sending.instrument(span).await
}

async fn is_whole(file: &Path, sum: &str) -> bool {
    let file = file.to_owned();
    let is = meh_telemetry::blocking(move || sum_of(&file)).await;
    matches!(is, Ok(Ok(is)) if is == sum)
}

async fn tells(gateway: &Gateway, id: DeviceId, command: impl Into<WorkerCommand>) -> Result<()> {
    let command = command.into();
    let what = order::Worker { command }.into();
    let told = gateway.ask_device(None, id, None, what, SLOWEST_PART);
    told.await.map(drop)
}

fn how(error: GatewayError) -> Ended {
    match error {
        GatewayError::Offline(_) | GatewayError::TooSlow(_) | GatewayError::CutOff(_) => {
            Ended::CutOff
        }
        GatewayError::Worker(Failure {
            kind: FailureKind::Unreachable | FailureKind::TimedOut,
            ..
        }) => Ended::CutOff,
        error => Ended::Refused(error.to_string()),
    }
}

async fn send_parts(gateway: &Gateway, handing: &Handing) -> Ended {
    let Handing {
        to: id,
        build,
        file,
    } = handing;
    if !is_whole(file, &build.sum).await {
        forget_build(gateway, build);
        return Ended::Stopped;
    }
    let is_packed = gateway.with(|core| {
        let view = core.view();
        let info = view.index().workers.get(id);
        let running = info.and_then(|info| info.update.build.as_ref());
        running.is_some_and(|running| running.unpacks)
    });
    let begin = for_worker::TakeBuild {
        build: build.clone(),
    };
    if let Err(error) = tells(gateway, *id, begin).await {
        return how(error);
    }
    let mut file = match tokio::fs::File::open(file).await {
        Ok(file) => file,
        Err(error) => return Ended::Refused(error.to_string()),
    };
    let (mut at, mut left) = (0, build.size);
    while left > 0 {
        if !gateway.with(|core| fleet(&core.view()).still_goes(*id, build)) {
            return Ended::Stopped;
        }
        let mut bytes = vec![0; left.min(PART as u64) as usize];
        if let Err(error) = file.read_exact(&mut bytes).await {
            return Ended::Refused(error.to_string());
        }
        let size = bytes.len() as u64;
        let bytes = match is_packed.then(|| pack(&bytes)) {
            None => bytes,
            Some(Ok(packed)) => packed,
            Some(Err(error)) => return Ended::Refused(error.to_string()),
        };
        let take = for_worker::TakePart {
            at,
            bytes: Bytes(bytes),
            packed: is_packed,
        };
        if let Err(error) = tells(gateway, *id, take).await {
            return how(error);
        }
        (at, left) = (at + size, left - size);
        gateway.with(|core| {
            let mut view = core.view();
            let sent = Some((*id, percent(at, build.size)));
            view.mine_mut::<State>().builds.sending = sent;
            show(&mut view);
        });
    }
    Ended::Took
}
