use super::{State, comes};
use crate::{Gateway, Result, shared::access::Caller};
use axum::body::{Body, BodyDataStream, Bytes};
use futures_core::Stream;
use meh_daemon_common::http_stream::{ActivityTracker, StreamRewriter, cancel_on, rewrite_stream};
use meh_link::{
    api::{
        files::{About, Had, Wanted},
        gateway_rpc,
    },
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::id::DeviceId;
use std::{
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore},
    time::timeout,
};

const FILES_AT_ONCE: usize = 8;
const ATTACHED_AT_ONCE: usize = 32;
const PREVIEWS_AT_ONCE: usize = 32;
const WAITS_ITS_TURN: Duration = Duration::from_secs(20);
const STALLS_FOR: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub struct Room {
    files: Arc<Semaphore>,
    attached: Arc<Semaphore>,
    previews: Arc<Semaphore>,
}

impl Default for Room {
    fn default() -> Self {
        Self {
            files: Arc::new(Semaphore::new(FILES_AT_ONCE)),
            attached: Arc::new(Semaphore::new(ATTACHED_AT_ONCE)),
            previews: Arc::new(Semaphore::new(PREVIEWS_AT_ONCE)),
        }
    }
}

impl Room {
    async fn takes(self, wanted: &Wanted) -> Result<OwnedSemaphorePermit> {
        let its = match wanted {
            Wanted::Attached { .. } | Wanted::Light { .. } => self.attached,
            Wanted::Preview { .. } => self.previews,
            Wanted::Linked { .. } | Wanted::Enclosed { .. } => self.files,
        };
        let turn = timeout(WAITS_ITS_TURN, its.acquire_owned()).await;
        let turn = turn.ok().and_then(std::result::Result::ok);
        let busy = || {
            let why = "other files are still on their way. Try again in a moment";
            RpcError::new(RpcErrorKind::TimedOut, why)
        };
        Ok(turn.ok_or_else(busy)?)
    }
}

struct Holds {
    rest: BodyDataStream,
    _room: OwnedSemaphorePermit,
}

impl Stream for Holds {
    type Item = std::result::Result<Bytes, axum::Error>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Pin::new(&mut self.rest).poll_next(context)
    }
}

pub async fn passes(
    gateway: &Gateway,
    by: Option<&Caller>,
    device: DeviceId,
    file: Wanted,
    had: Had,
) -> Result<(About, Body)> {
    let room = gateway.with(|core| core.view().mine::<State>().room.clone());
    let room = room.takes(&file).await?;
    let sends = |to| gateway_rpc::SendFile { file, had, to };
    let (about, body) = comes(gateway, by, device, sends).await?;
    let holds = Holds {
        rest: body.into_data_stream(),
        _room: room,
    };
    let activity = ActivityTracker::new();
    let body = rewrite_stream(holds, StreamRewriter::default(), activity.clone());
    let stalls = async move {
        activity.wait_idle(STALLS_FOR).await;
        "nothing of it moved any more".to_owned()
    };
    Ok((about, cancel_on(stalls, body)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::id::{BlobId, ThreadId};

    #[tokio::test]
    async fn files_past_the_limit_wait_their_turn_then_hear_to_try_again() {
        let room = Room::default();
        let thread = ThreadId::made_at(1);
        let link = Wanted::Linked {
            thread,
            link: "a".into(),
        };
        let mut moving = vec![];
        for _ in 0..FILES_AT_ONCE {
            moving.push(room.clone().takes(&link).await.unwrap());
        }
        let attached = Wanted::Attached {
            thread,
            blob: BlobId::made_at(1),
        };
        let picture = room.clone().takes(&attached).await;
        assert!(picture.is_ok(), "pictures have a room of their own");

        let (later, its) = (room.clone(), link.clone());
        let waits = tokio::spawn(async move { later.takes(&its).await });
        meh_testing::comes_to_rest().await;
        assert!(!waits.is_finished(), "it waits its turn");
        drop(moving.pop());
        let came = waits.await.unwrap();
        assert!(came.is_ok(), "one ended, so its turn came");
        let busy = meh_testing::quickly(room.clone().takes(&link)).await;
        let busy = busy.unwrap_err();
        assert_eq!(RpcError::from(busy).kind, RpcErrorKind::TimedOut);
    }
}
