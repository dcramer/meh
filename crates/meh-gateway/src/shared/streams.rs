mod relay;
pub mod tunnel;

pub use relay::passes;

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
use relay::Room;
use std::{
    collections::HashMap,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard},
    task::{Context, Poll},
    time::Duration,
};
use tokio::{sync::oneshot, time::timeout};

const BEGINS_WITHIN: Duration = Duration::from_secs(20);

struct Waits<T> {
    device: DeviceId,
    came: oneshot::Sender<T>,
}

#[derive(Default)]
pub struct State {
    asked: Asked<Body>,
    room: Room,
    tunnels: tunnel::State,
}

struct Asked<T>(Arc<Mutex<HashMap<String, Waits<T>>>>);

impl<T> Clone for Asked<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Default for Asked<T> {
    fn default() -> Self {
        Self(Arc::default())
    }
}

impl<T> Asked<T> {
    fn all(&self) -> MutexGuard<'_, HashMap<String, Waits<T>>> {
        self.0.lock().unwrap()
    }

    fn takes(&self, device: DeviceId, to: &str) -> Option<oneshot::Sender<T>> {
        let mut all = self.all();
        let is_its = all.get(to).is_some_and(|waits| waits.device == device);
        is_its.then(|| all.remove(to))?.map(|waits| waits.came)
    }

    async fn comes<R: RpcRequest + Into<GatewayRequest>>(
        self,
        gateway: &Gateway,
        by: Option<&Caller>,
        device: DeviceId,
        asks: impl FnOnce(String) -> R,
    ) -> Result<(R::Reply, T)> {
        let (came, comes) = oneshot::channel();
        let to = random_token();
        self.all().insert(to.clone(), Waits { device, came });
        let until = Until { asked: self, to };
        let what = asks(until.to.clone()).into();
        let told = gateway.ask_device(by, device, None, what, BEGINS_WITHIN);
        let answer = read::<R>(told.await?)?;
        let begun = timeout(BEGINS_WITHIN, comes).await;
        let came = begun.ok().and_then(std::result::Result::ok);
        let name = || gateway.with(|core| core.view().index().state.device_name(device));
        Ok((answer, came.ok_or_else(|| GatewayError::TooSlow(name()))?))
    }
}

struct Until<T> {
    asked: Asked<T>,
    to: String,
}

impl<T> Drop for Until<T> {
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
    let asked = gateway.with(|core| core.view().mine::<State>().asked.clone());
    asked.comes(gateway, by, device, asks).await
}

pub async fn hand_on(gateway: &Gateway, device: DeviceId, to: &str, body: Body) {
    let asked = gateway.with(|core| core.view().mine::<State>().asked.clone());
    let Some(waits) = asked.takes(device, to) else {
        return;
    };
    let (ends, ended) = oneshot::channel();
    let handed = Handed {
        rest: body.into_data_stream(),
        _ends: ends,
    };
    if waits.send(Body::from_stream(handed)).is_ok() {
        let _ = ended.await;
    }
}
