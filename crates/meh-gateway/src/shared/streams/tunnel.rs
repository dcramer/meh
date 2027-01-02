use super::Asked;
use crate::{
    Gateway, GatewayError, Result,
    shared::{
        access::Caller,
        api::{Goes, Places, where_it_runs},
    },
};
use axum::body::{Body, BodyDataStream, Bytes};
use futures_core::Stream;
use meh_link::{
    api::{gateway_rpc, tunnel::ConnectToPort},
    rpc::{RpcError, RpcErrorKind},
    tunnel::STALLS_FOR,
};
use meh_proto::id::DeviceId;
use std::{
    future::poll_fn,
    io,
    pin::Pin,
    task::{Context, Poll, ready},
};
use tokio::{
    sync::{mpsc, oneshot},
    time::timeout,
};

const MOST_FOR_A_DEVICE: usize = 128;

pub(super) struct State {
    asked: Asked<WorkerSide>,
    places: Places,
}

impl Default for State {
    fn default() -> Self {
        Self {
            asked: Asked::default(),
            places: Places::new(MOST_FOR_A_DEVICE),
        }
    }
}

struct WorkerSide {
    sends: Body,
    hears: oneshot::Sender<Body>,
    is_out: Goes,
}

enum Part {
    Bytes(Bytes),
    End,
}

struct Received {
    parts: mpsc::Receiver<Part>,
    is_over: bool,
}

impl Stream for Received {
    type Item = io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.is_over {
            return Poll::Ready(None);
        }
        let part = ready!(self.parts.poll_recv(context));
        self.is_over = !matches!(part, Some(Part::Bytes(_)));
        Poll::Ready(match part {
            Some(Part::Bytes(bytes)) => Some(Ok(bytes)),
            Some(Part::End) => None,
            None => Some(Err(io::ErrorKind::BrokenPipe.into())),
        })
    }
}

struct Broken;

fn outgoing() -> (mpsc::Sender<Part>, Body) {
    let (to, parts) = mpsc::channel(1);
    let is_over = false;
    (to, Body::from_stream(Received { parts, is_over }))
}

pub async fn connect(
    gateway: Gateway,
    caller: Caller,
    ConnectToPort { thread, port }: ConnectToPort,
    client_sends: Body,
    client_is_out: Goes,
) -> Result<Body> {
    let (device, asked, places) = gateway.with(|core| {
        let view = core.view();
        let device = where_it_runs(&view, thread)?;
        let its = &view.mine::<super::State>().tunnels;
        Ok::<_, GatewayError>((device, its.asked.clone(), its.places.clone()))
    })?;
    let place = |device| places.takes(device).ok_or(GatewayError::Busy);
    let taken = (place(caller.device())?, place(device)?);
    let asks = |to| gateway_rpc::ConnectToPort { thread, port, to };
    let (_, worker) = asked.comes(&gateway, Some(&caller), device, asks).await?;
    let (to_worker, worker_hears) = outgoing();
    let (to_client, client_hears) = outgoing();
    let _ = worker.hears.send(worker_hears);
    tokio::spawn(async move {
        let _taken = taken;
        let both = async {
            tokio::try_join!(
                pass_on(client_sends.into_data_stream(), to_worker),
                pass_on(worker.sends.into_data_stream(), to_client),
            )
        };
        tokio::select! {
            _ = both => {}
            () = client_is_out => {}
            () = worker.is_out => {}
            () = gateway.stops_answering() => {}
        }
    });
    Ok(client_hears)
}

pub async fn join(
    gateway: &Gateway,
    device: DeviceId,
    to: &str,
    sends: Body,
    is_out: Goes,
) -> Result<Body> {
    let asked = gateway.with(|core| {
        let view = core.view();
        view.mine::<super::State>().tunnels.asked.clone()
    });
    let nobody = || RpcError::new(RpcErrorKind::Gone, "this connection is no longer needed");
    let waits = asked.takes(device, to).ok_or_else(nobody)?;
    let (hears, heard) = oneshot::channel();
    let side = WorkerSide {
        sends,
        hears,
        is_out,
    };
    waits.send(side).map_err(|_| nobody())?;
    Ok(heard.await.map_err(|_| nobody())?)
}

async fn pass_on(
    mut from: BodyDataStream,
    to: mpsc::Sender<Part>,
) -> std::result::Result<(), Broken> {
    loop {
        let part = tokio::select! {
            part = poll_fn(|context| Pin::new(&mut from).poll_next(context)) => part,
            () = to.closed() => return Err(Broken),
        };
        let is_end = part.is_none();
        let part = part.transpose().map_err(|_| Broken)?;
        let part = part.map_or(Part::End, Part::Bytes);
        let went = timeout(STALLS_FOR, to.send(part)).await;
        if !matches!(went, Ok(Ok(()))) {
            return Err(Broken);
        }
        if is_end {
            return Ok(());
        }
    }
}
