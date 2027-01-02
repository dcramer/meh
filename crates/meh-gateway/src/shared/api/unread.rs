use super::LARGEST_BODY;
use axum::{
    Error,
    body::{Body, BodyDataStream, Bytes, HttpBody},
    extract::{MatchedPath, Request},
    middleware::Next,
    response::Response,
};
use futures_core::Stream;
use meh_link::api::{
    Endpoint as _,
    tunnel::{ConnectToPort, WORKER_PATH},
};
use std::{
    future::poll_fn,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{runtime::Handle, time::timeout};

const LONGEST: Duration = Duration::from_secs(10);
const TUNNELS: [&str; 2] = [ConnectToPort::PATH, WORKER_PATH];

struct Sending(Option<BodyDataStream>);

impl Stream for Sending {
    type Item = Result<Bytes, Error>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let Some(body) = &mut self.0 else {
            return Poll::Ready(None);
        };
        let next = Pin::new(body).poll_next(context);
        if !matches!(next, Poll::Pending | Poll::Ready(Some(Ok(_)))) {
            self.0 = None;
        }
        next
    }
}

impl Drop for Sending {
    fn drop(&mut self) {
        if let (Some(rest), Ok(runtime)) = (self.0.take(), Handle::try_current()) {
            runtime.spawn(timeout(LONGEST, takes(rest)));
        }
    }
}

async fn takes(mut rest: BodyDataStream) {
    let mut left = LARGEST_BODY;
    while let Some(Ok(part)) = poll_fn(|context| Pin::new(&mut rest).poll_next(context)).await {
        let Some(less) = left.checked_sub(part.len()) else {
            return;
        };
        left = less;
    }
}

pub async fn hears_the_answer_while_sending(request: Request, next: Next) -> Response {
    let route = request.extensions().get::<MatchedPath>();
    let is_a_tunnel = route.is_some_and(|route| TUNNELS.contains(&route.as_str()));
    let (parts, body) = request.into_parts();
    let body = match is_a_tunnel || body.is_end_stream() {
        true => body,
        false => Body::from_stream(Sending(Some(body.into_data_stream()))),
    };
    next.run(Request::from_parts(parts, body)).await
}
