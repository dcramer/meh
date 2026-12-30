use super::{
    State,
    build_sets::{SendingBuild, forget_file, percent},
    fleet, put_handed, remember,
    rollout::{CONCURRENT_HANDOUTS, Ended, Handed, Next},
    show,
};
use crate::{Gateway, GatewayError, Keep, Result, While, now_ms};
use axum::{
    body::{Body, Bytes as AxumBytes},
    http::{HeaderValue, header},
    response::{IntoResponse, Response},
};
use meh_daemon_common::{blocking_mutex::block_in_place, update::LocalBuildError};
use meh_link::{
    api::{WorkerCommand, gateway_rpc, updates::Percent, worker_commands},
    build::{Build, PART, STREAM_CHUNK, StreamPacker, hex, pack, sum_of},
    pairing::Bytes,
    release::name,
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::id::DeviceId;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    pin::Pin,
    task::{Context, Poll, ready},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, ReadBuf},
    sync::{oneshot, watch},
    task::{Id as TaskId, JoinSet},
    time::timeout,
};
use tracing::{Instrument, Span, field::Empty};

const SLOWEST_PART: Duration = Duration::from_secs(2 * 60);
const LONGEST_HANDOUT: Duration = Duration::from_secs(4 * 60 * 60);
const TOO_SLOW: &str = "it took more than four hours";
const LOOKS_EVERY: Duration = Duration::from_secs(30);

#[derive(Clone)]
struct Handing {
    to: DeviceId,
    build: Build,
    file: PathBuf,
    token: u64,
}

struct SendingGuard {
    gateway: Gateway,
    to: DeviceId,
    token: u64,
    active: bool,
}

impl SendingGuard {
    fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for SendingGuard {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        self.gateway.with(|core| {
            let mut view = core.view();
            let sets = &mut view.mine_mut::<State>().sets;
            if sets
                .sending
                .get(&self.to)
                .is_some_and(|it| it.token == self.token)
            {
                sets.sending.remove(&self.to);
                show(&mut view);
            }
        });
    }
}

fn finish_joined(
    gateway: &Gateway,
    tracked: &mut HashMap<TaskId, Handing>,
    joined: std::result::Result<(TaskId, Handing, Ended), tokio::task::JoinError>,
) {
    match joined {
        Ok((task_id, handing, ended)) => {
            tracked.remove(&task_id);
            has_handed(gateway, &handing, ended);
        }
        Err(error) => {
            let handing = tracked.remove(&error.id());
            if error.is_panic()
                && let Some(handing) = handing
            {
                has_handed(
                    gateway,
                    &handing,
                    Ended::Refused("handing out stopped unexpectedly".to_owned()),
                );
            }
        }
    }
}

pub async fn hand_out(gateway: Gateway) {
    let changed = gateway.with(|core| {
        let mut view = core.view();
        let state = view.mine_mut::<State>();
        state.sets.sending.clear();
        state.changed.clone()
    });
    let mut in_flight: JoinSet<(TaskId, Handing, Ended)> = JoinSet::new();
    let mut tracked: HashMap<TaskId, Handing> = HashMap::new();
    loop {
        while in_flight.len() < CONCURRENT_HANDOUTS {
            match next(&gateway, in_flight.is_empty()) {
                Ok(handing) => {
                    let gw = gateway.clone();
                    let copy = handing.clone();
                    let handle = in_flight.spawn(async move {
                        let task_id = tokio::task::id();
                        let mut guard = SendingGuard {
                            gateway: gw.clone(),
                            to: handing.to,
                            token: handing.token,
                            active: true,
                        };
                        let ended = hand(&gw, &handing).await;
                        guard.disarm();
                        (task_id, handing, ended)
                    });
                    tracked.insert(handle.id(), copy);
                }
                Err(wait) => {
                    if in_flight.is_empty() {
                        let _ = timeout(wait, changed.notified()).await;
                    } else {
                        tokio::select! {
                            finished = in_flight.join_next() => {
                                if let Some(joined) = finished {
                                    finish_joined(&gateway, &mut tracked, joined);
                                }
                            }
                            _ = timeout(wait, changed.notified()) => {}
                        }
                    }
                    break;
                }
            }
        }
        if in_flight.len() >= CONCURRENT_HANDOUTS
            && let Some(joined) = in_flight.join_next().await
        {
            finish_joined(&gateway, &mut tracked, joined);
        }
    }
}

pub async fn handed_out(gateway: &Gateway) {
    let (ask, has_none_left) = oneshot::channel();
    gateway.with(|core| {
        let mut view = core.view();
        let state = view.mine_mut::<State>();
        state.sets.asks.push(ask);
        state.changed.notify_one();
    });
    let _ = has_none_left.await;
}

fn next(gateway: &Gateway, none_in_flight: bool) -> std::result::Result<Handing, Duration> {
    gateway.with(|core| {
        let mut view = core.view();
        let next = match fleet(&view).next() {
            Next::Hand(id, build) if view.is_the_gateway() => Ok((id, *build)),
            Next::Hand(..) | Next::Later(None) => Err(LOOKS_EVERY),
            Next::Later(Some(at)) => {
                let left = Duration::from_millis(at.saturating_sub(now_ms()) + 1);
                Err(left.min(LOOKS_EVERY))
            }
        };
        let next = next.and_then(|(to, build)| {
            let sets = &view.mine::<State>().sets;
            let file = sets.file_of(&build).ok_or(LOOKS_EVERY)?;
            Ok((to, build, file))
        });
        let Ok((to, build, file)) = next else {
            show(&mut view);
            if none_in_flight {
                let asks = std::mem::take(&mut view.mine_mut::<State>().sets.asks);
                for ask in asks {
                    let _: std::result::Result<(), ()> = ask.send(());
                }
            }
            let clears = view.mine::<State>().following.clears_in(now_ms());
            return Err(next.unwrap_err())
                .map_err(|wait| clears.map_or(wait, |clears| wait.min(clears)));
        };
        let (own, starts) = (view.own(), |handed: &mut Handed| {
            handed.starts(&build, now_ms())
        });
        let sets = &mut view.mine_mut::<State>().sets;
        sets.next_send_token = sets.next_send_token.wrapping_add(1);
        let token = sets.next_send_token;
        sets.sending.insert(
            to,
            SendingBuild {
                sum: build.sum.clone(),
                percent: 0,
                token,
            },
        );
        let saved = core.save_by(Some(own), While::ItsTheGateway, Keep::ForSure, |step| {
            let to_whom = step.settings().device_name(to);
            step.log_anyway(format!("sent meh {} to {to_whom}", name(&build.version)));
            put_handed(step, to, starts)
        });
        let mut view = core.view();
        if let Err(error) = saved {
            meh_telemetry::report!(error, "couldn't save that an update started");
            remember(&mut view, to, starts);
        }
        show(&mut view);
        Ok(Handing {
            to,
            build,
            file,
            token,
        })
    })
}

fn has_handed(gateway: &Gateway, handing: &Handing, ended: Ended) {
    let Handing {
        to: id,
        build,
        token,
        ..
    } = handing;
    let version = &build.version;
    match &ended {
        Ended::Took => tracing::info!(%id, version, "a device has its new mehd"),
        how => tracing::warn!(%id, version, ?how, "couldn't send a device its new mehd"),
    }
    gateway.with(|core| {
        let mut view = core.view();
        let sets = &mut view.mine_mut::<State>().sets;
        if sets.sending.get(id).is_some_and(|it| it.token == *token) {
            sets.sending.remove(id);
        }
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

async fn tells(
    gateway: &Gateway,
    id: DeviceId,
    command: impl Into<WorkerCommand>,
    limit: Duration,
) -> Result<()> {
    let command = command.into();
    let what = gateway_rpc::Worker { command }.into();
    let told = gateway.ask_device(None, id, None, what, limit);
    told.await.map(drop)
}

fn how(error: GatewayError) -> Ended {
    match error {
        GatewayError::TooSlow(_) => Ended::CutOff,
        GatewayError::Worker(rpc)
            if matches!(rpc.kind, RpcErrorKind::Unreachable | RpcErrorKind::TimedOut) =>
        {
            Ended::CutOff
        }
        error if error.is_off() => Ended::CutOff,
        error => Ended::Refused(error.to_string()),
    }
}

fn update_sending_progress(gateway: &Gateway, id: DeviceId, token: u64, next_percent: Percent) {
    gateway.with(|core| {
        let mut view = core.view();
        if let Some(it) = view.mine_mut::<State>().sets.sending.get_mut(&id)
            && it.token == token
            && it.percent != next_percent
        {
            it.percent = next_percent;
            show(&mut view);
        }
    });
}

async fn send_parts(gateway: &Gateway, handing: &Handing) -> Ended {
    let Handing {
        to: id,
        build,
        file,
        token,
    } = handing;
    let (is_own, local_updater, pulls_builds) = gateway.with(|core| {
        let view = core.view();
        let state = view.mine::<State>();
        let is_own = *id == view.own();
        let local = (is_own && state.itself.is_local_install_ready())
            .then(|| (state.home.clone(), state.itself.clone()));
        let pulls = !is_own
            && view
                .index()
                .workers
                .get(id)
                .and_then(|info| info.update.build.as_ref())
                .is_some_and(|running| running.pulls_builds);
        (is_own, local, pulls)
    });
    if let Some((home, itself)) = local_updater {
        if !gateway.with(|core| {
            let view = core.view();
            view.is_the_gateway() && fleet(&view).still_goes(*id, build)
        }) {
            return Ended::Stopped;
        }
        return match itself.take_local_build(&home, build.clone(), file).await {
            Ok(()) => Ended::Took,
            Err(LocalBuildError::Damaged) => {
                forget_file(gateway, build);
                Ended::Stopped
            }
            Err(LocalBuildError::Other(why)) => Ended::Refused(why),
        };
    }
    if pulls_builds && !is_own {
        let pull = worker_commands::PullBuild {
            build: build.clone(),
        };
        return match tells(gateway, *id, pull, LONGEST_HANDOUT).await {
            Ok(()) => Ended::Took,
            Err(_) if !gateway.with(|core| fleet(&core.view()).still_goes(*id, build)) => {
                Ended::Stopped
            }
            Err(error) => how(error),
        };
    }
    if !is_whole(file, &build.sum).await {
        forget_file(gateway, build);
        return Ended::Stopped;
    }
    let begin = worker_commands::TakeBuild {
        build: build.clone(),
    };
    if let Err(error) = tells(gateway, *id, begin, SLOWEST_PART).await {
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
        let bytes = match pack(&bytes) {
            Ok(packed) => packed,
            Err(error) => return Ended::Refused(error.to_string()),
        };
        let take = worker_commands::TakePart {
            at,
            bytes: Bytes(bytes),
            packed: true,
        };
        if let Err(error) = tells(gateway, *id, take, SLOWEST_PART).await {
            return how(error);
        }
        (at, left) = (at + size, left - size);
        update_sending_progress(gateway, *id, *token, percent(at, build.size));
    }
    Ended::Took
}

pub async fn build_file(
    gateway: Gateway,
    device: DeviceId,
    session: watch::Receiver<()>,
    sum: String,
) -> Result<Response> {
    let (build, file, token) = gateway.with(|core| {
        let view = core.view();
        view.still_works()?;
        if !view.is_the_gateway() {
            return Err(RpcError::from("not the gateway").into());
        }
        let state = view.mine::<State>();
        let sending = state
            .sets
            .sending
            .get(&device)
            .filter(|it| it.sum == sum)
            .ok_or_else(|| RpcError::from("no build is being sent to this device"))?;
        let token = sending.token;
        let mut sets = state.sets.running.iter().chain(&state.sets.coming);
        let build = sets
            .find_map(|held| {
                let file_name = held
                    .set
                    .mehds()
                    .find(|name| held.set.sum_of(name) == Some(sum.as_str()))?;
                held.build(file_name, super::channel_of(&view.index().state))
            })
            .ok_or_else(|| RpcError::from("the gateway doesn't have that build"))?;
        if !fleet(&view).still_goes(device, &build) {
            return Err(RpcError::from("that build is no longer being sent").into());
        }
        let path = state
            .sets
            .file_of(&build)
            .ok_or_else(|| RpcError::from("the gateway doesn't have that build"))?;
        Ok::<_, GatewayError>((build, path, token))
    })?;

    let opened = tokio::fs::File::open(&file).await?;
    let stream = BuildFileStream {
        gateway,
        device,
        session,
        token,
        build,
        file: opened,
        buf: vec![0u8; STREAM_CHUNK],
        packer: StreamPacker::default(),
        hash: Sha256::new(),
        sent_uncompressed: 0,
        last_checked: 0,
        shown_percent: 0,
        done: false,
    };
    let headers = [(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    )];
    Ok((headers, Body::from_stream(stream)).into_response())
}

const CHECK_EVERY: u64 = PART as u64;

struct BuildFileStream {
    gateway: Gateway,
    device: DeviceId,
    session: watch::Receiver<()>,
    token: u64,
    build: Build,
    file: tokio::fs::File,
    buf: Vec<u8>,
    packer: StreamPacker,
    hash: Sha256,
    sent_uncompressed: u64,
    last_checked: u64,
    shown_percent: Percent,
    done: bool,
}

impl futures_core::Stream for BuildFileStream {
    type Item = std::result::Result<AxumBytes, io::Error>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        loop {
            if this.done {
                return Poll::Ready(None);
            }
            if this.session.has_changed().unwrap_or(true) {
                this.done = true;
                return Poll::Ready(Some(Err(io::Error::other("update stopped"))));
            }
            if this.sent_uncompressed.saturating_sub(this.last_checked) >= CHECK_EVERY {
                this.last_checked = this.sent_uncompressed;
                let active = this.gateway.with(|core| {
                    let view = core.view();
                    view.still_works().is_ok()
                        && view.is_the_gateway()
                        && view
                            .mine::<State>()
                            .sets
                            .sending
                            .get(&this.device)
                            .is_some_and(|it| it.token == this.token && it.sum == this.build.sum)
                        && fleet(&view).still_goes(this.device, &this.build)
                });
                if !active {
                    this.done = true;
                    return Poll::Ready(Some(Err(io::Error::other("update stopped"))));
                }
            }
            let mut read_buf = ReadBuf::new(&mut this.buf);
            match ready!(Pin::new(&mut this.file).poll_read(cx, &mut read_buf)) {
                Ok(()) => {
                    let n = read_buf.filled().len();
                    if n == 0 {
                        this.done = true;
                        let hash = std::mem::take(&mut this.hash);
                        if this.sent_uncompressed != this.build.size || hex(hash) != this.build.sum
                        {
                            forget_file(&this.gateway, &this.build);
                            return Poll::Ready(Some(Err(io::Error::other(
                                "build file was damaged on disk",
                            ))));
                        }
                        return match block_in_place(|| this.packer.finish()) {
                            Ok(bytes) if !bytes.is_empty() => {
                                Poll::Ready(Some(Ok(AxumBytes::from(bytes))))
                            }
                            Ok(_) => Poll::Ready(None),
                            Err(error) => Poll::Ready(Some(Err(error))),
                        };
                    }
                    let filled = &this.buf[..n];
                    this.sent_uncompressed = this.sent_uncompressed.saturating_add(n as u64);
                    let packed = block_in_place(|| {
                        this.hash.update(filled);
                        this.packer.push(filled)
                    });
                    let next_percent = percent(this.sent_uncompressed, this.build.size);
                    if next_percent != this.shown_percent {
                        this.shown_percent = next_percent;
                        update_sending_progress(
                            &this.gateway,
                            this.device,
                            this.token,
                            next_percent,
                        );
                    }
                    match packed {
                        Ok(bytes) if !bytes.is_empty() => {
                            return Poll::Ready(Some(Ok(AxumBytes::from(bytes))));
                        }
                        Ok(_) => continue,
                        Err(error) => {
                            this.done = true;
                            return Poll::Ready(Some(Err(error)));
                        }
                    }
                }
                Err(error) => {
                    this.done = true;
                    return Poll::Ready(Some(Err(error)));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transient_worker_pull_errors_are_cut_off_not_refused() {
        let unreachable = GatewayError::Worker(RpcError::new(RpcErrorKind::Unreachable, "stalled"));
        let timed_out = GatewayError::Worker(RpcError::new(RpcErrorKind::TimedOut, "timed out"));
        let disk_full = GatewayError::Worker(RpcError::from("the disk is full"));
        assert_eq!(how(unreachable), Ended::CutOff);
        assert_eq!(how(timed_out), Ended::CutOff);
        assert_eq!(
            how(disk_full),
            Ended::Refused("the disk is full".to_owned())
        );
    }
}
