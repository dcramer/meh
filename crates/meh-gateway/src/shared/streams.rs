mod passing;

pub use passing::passes;

use super::access::Caller;
use crate::{Gateway, GatewayError, Result};
use axum::body::{Body, BodyDataStream, Bytes};
use futures_core::Stream;
use meh_daemon_common::random_token::random_token;
use meh_link::{
    api::GatewayRequest,
    rpc::{RpcRequest, read},
};
use meh_proto::id::DeviceId;
use passing::Room;
use std::{
    collections::HashMap,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard},
    task::{Context, Poll},
    time::Duration,
};
use tokio::{sync::oneshot, time::timeout};

const BEGINS_WITHIN: Duration = Duration::from_secs(20);

struct Waits {
    device: DeviceId,
    body: oneshot::Sender<Body>,
}

#[derive(Default)]
pub struct State {
    asked: Asked,
    room: Room,
}

#[derive(Clone, Default)]
struct Asked(Arc<Mutex<HashMap<String, Waits>>>);

impl Asked {
    fn all(&self) -> MutexGuard<'_, HashMap<String, Waits>> {
        self.0.lock().unwrap()
    }
}

struct Until {
    asked: Asked,
    to: String,
}

impl Drop for Until {
    fn drop(&mut self) {
        self.asked.all().remove(&self.to);
    }
}

struct Handed {
    rest: BodyDataStream,
    _ends: oneshot::Sender<()>,
}

impl Stream for Handed {
    type Item = std::result::Result<Bytes, axum::Error>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Pin::new(&mut self.rest).poll_next(context)
    }
}

pub async fn comes<R: RpcRequest + Into<GatewayRequest>>(
    gateway: &Gateway,
    by: Option<&Caller>,
    device: DeviceId,
    asks: impl FnOnce(String) -> R,
) -> Result<(R::Reply, Body)> {
    let (name, asked) = gateway.with(|core| {
        let view = core.view();
        let name = view.index().state.device_name(device);
        (name, view.mine::<State>().asked.clone())
    });
    let (body, comes) = oneshot::channel();
    let to = random_token();
    asked.all().insert(to.clone(), Waits { device, body });
    let until = Until { asked, to };
    let what = asks(until.to.clone()).into();
    let told = gateway.ask_device(by, device, None, what, BEGINS_WITHIN);
    let answer = read::<R>(told.await?)?;
    let begun = timeout(BEGINS_WITHIN, comes).await;
    let body = begun.ok().and_then(std::result::Result::ok);
    Ok((answer, body.ok_or(GatewayError::TooSlow(name))?))
}

pub async fn hand_on(gateway: &Gateway, device: DeviceId, to: &str, body: Body) {
    let asked = gateway.with(|core| core.view().mine::<State>().asked.clone());
    let waits = {
        let mut all = asked.all();
        let is_its = all.get(to).is_some_and(|waits| waits.device == device);
        is_its.then(|| all.remove(to)).flatten()
    };
    let Some(waits) = waits else { return };
    let (ends, ended) = oneshot::channel();
    let handed = Handed {
        rest: body.into_data_stream(),
        _ends: ends,
    };
    if waits.body.send(Body::from_stream(handed)).is_ok() {
        let _ = ended.await;
    }
}
