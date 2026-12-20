use super::State;
use crate::gateway::{
    Gateway, GatewayError, Result,
    shared::{access::Caller, signing_in::random},
};
use axum::body::{Body, BodyDataStream, Bytes};
use futures_core::Stream;
use meh_link::api::{order, screen::FollowScreen};
use meh_proto::id::DeviceId;
use std::{
    collections::HashMap,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard},
    task::{Context, Poll},
    time::Duration,
};
use tokio::{sync::oneshot, time::timeout};

const BEGINS_WITHIN: Duration = Duration::from_secs(20);

#[derive(Debug)]
struct Waits {
    device: DeviceId,
    body: oneshot::Sender<Body>,
}

#[derive(Clone, Debug, Default)]
pub struct Asked(Arc<Mutex<HashMap<String, Waits>>>);

impl PartialEq for Asked {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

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

pub(super) async fn follow(gateway: Gateway, caller: Caller, screen: FollowScreen) -> Result<Body> {
    let (device, name, asked) = gateway.with(|core| {
        let view = core.view();
        let listed = view.index().threads.get(&screen.thread);
        let device = listed.ok_or(GatewayError::NoThread)?.worker;
        let name = view.index().state.device_name(device).to_owned();
        Result::Ok((device, name, view.mine::<State>().screens.clone()))
    })?;
    let (body, comes) = oneshot::channel();
    let to = random();
    asked.all().insert(to.clone(), Waits { device, body });
    let until = Until { asked, to };
    let to = until.to.clone();
    let what = order::ShowScreen { screen, to }.into();
    let told = gateway.ask_device(&caller, device, None, what, BEGINS_WITHIN);
    told.await?;
    let begun = timeout(BEGINS_WITHIN, comes).await;
    let body = begun.ok().and_then(std::result::Result::ok);
    body.ok_or(GatewayError::Offline(name))
}

pub async fn hand_on(gateway: &Gateway, device: DeviceId, to: &str, body: Body) {
    let asked = gateway.with(|core| core.view().mine::<State>().screens.clone());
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
