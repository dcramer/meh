use super::{bearer, problem};
use crate::{Gateway, GatewayError, Result};
use axum::{
    body::{Body, Bytes, HttpBody},
    extract::{Request, State},
    http::{HeaderMap, header},
    middleware::Next,
    response::Response,
};
use hyper::body::{Frame, SizeHint};
use meh_proto::id::DeviceId;
use std::{
    collections::HashMap,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore},
    time::timeout,
};

const MOST_FOR_A_DEVICE: usize = 512;
const NEVER_REFUSED: [&str; 2] = ["/link/orders", "/link/reports"];
const KB: usize = 1024;
const LARGE: usize = 1024 * KB;
const LARGE_ONES_IN_ALL: usize = 256 * 1024 * KB;
const WAITS_ITS_TURN: Duration = Duration::from_secs(20);

#[derive(Clone)]
pub struct Places {
    taken: Arc<Mutex<HashMap<DeviceId, usize>>>,
    most: usize,
}

#[derive(Clone)]
pub struct Room {
    places: Places,
    large: Arc<Semaphore>,
}

impl Default for Room {
    fn default() -> Self {
        Self {
            places: Places::new(MOST_FOR_A_DEVICE),
            large: Arc::new(Semaphore::new(LARGE_ONES_IN_ALL / KB)),
        }
    }
}

pub struct Place {
    places: Places,
    device: DeviceId,
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut taken = self.places.taken.lock().unwrap();
        if let Some(its) = taken.get_mut(&self.device) {
            *its -= 1;
            if *its == 0 {
                taken.remove(&self.device);
            }
        }
    }
}

impl Places {
    pub fn new(most: usize) -> Self {
        Self {
            taken: Arc::default(),
            most,
        }
    }

    pub fn takes(&self, device: DeviceId) -> Option<Place> {
        let mut taken = self.taken.lock().unwrap();
        let its = taken.entry(device).or_default();
        if *its >= self.most {
            return None;
        }
        *its += 1;
        let places = self.clone();
        Some(Place { places, device })
    }
}

impl Room {
    #[cfg(test)]
    pub fn taken_by_all(&self) -> usize {
        self.places.taken.lock().unwrap().values().sum()
    }

    pub(super) async fn for_body(
        &self,
        headers: &HeaderMap,
        most: usize,
    ) -> Result<Option<OwnedSemaphorePermit>> {
        let said = headers.get(header::CONTENT_LENGTH);
        let said = said.and_then(|said| said.to_str().ok()?.parse().ok());
        let size = said.unwrap_or(most).min(most);
        if size <= LARGE {
            return Ok(None);
        }
        let size = size.div_ceil(KB) as u32;
        let its = timeout(WAITS_ITS_TURN, self.large.clone().acquire_many_owned(size)).await;
        let its = its.ok().and_then(std::result::Result::ok);
        its.map(Some).ok_or(GatewayError::Busy)
    }
}

struct Holds {
    body: Body,
    _place: Arc<Place>,
}

impl HttpBody for Holds {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<std::result::Result<Frame<Bytes>, axum::Error>>> {
        Pin::new(&mut self.body).poll_frame(context)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

pub async fn if_theres_room(
    State(gateway): State<Gateway>,
    mut request: Request,
    next: Next,
) -> Response {
    let who = bearer(request.headers()).and_then(|token| gateway.who_has(token).ok());
    let is_never_refused = NEVER_REFUSED.contains(&request.uri().path());
    let Some((who, _)) = who.filter(|_| !is_never_refused) else {
        return next.run(request).await;
    };
    let room = gateway.with(|core| core.view().room());
    let Some(place) = room.places.takes(who.device()) else {
        return problem(&GatewayError::Busy);
    };
    let place = Arc::new(place);
    request.extensions_mut().insert(place.clone());
    let holds = |body| {
        Body::new(Holds {
            body,
            _place: place,
        })
    };
    next.run(request).await.map(holds)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn length(bytes: usize) -> HeaderMap {
        [(header::CONTENT_LENGTH, bytes.into())]
            .into_iter()
            .collect()
    }

    #[test]
    fn a_device_that_never_stops_asking_leaves_room_for_the_others() {
        let room = Places::new(MOST_FOR_A_DEVICE);
        let (busy, other) = (DeviceId::made_at(1), DeviceId::made_at(2));
        let mut open: Vec<_> = (0..MOST_FOR_A_DEVICE).map(|_| room.takes(busy)).collect();
        assert!(open.iter().all(Option::is_some));
        assert!(room.takes(busy).is_none());
        assert!(room.takes(other).is_some());
        open.pop();
        assert!(room.takes(busy).is_some(), "one of its own ended");
        drop(open);
        assert!(room.taken.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn large_bodies_share_what_memory_there_is_and_small_ones_dont_wait() {
        let room = Room::default();
        let most = 64 * 1024 * KB;
        let nothing_said = HeaderMap::new();
        let mut held = vec![];
        for _ in 0..4 {
            held.push(room.for_body(&nothing_said, most).await.unwrap());
        }
        assert!(room.for_body(&length(5), most).await.unwrap().is_none());
        assert!(room.for_body(&nothing_said, LARGE).await.unwrap().is_none());
        let late = meh_testing::quickly(room.for_body(&length(2 * LARGE), most)).await;
        assert!(matches!(late, Err(GatewayError::Busy)));
        held.pop();
        assert!(
            room.for_body(&length(2 * LARGE), most)
                .await
                .unwrap()
                .is_some()
        );
    }
}
