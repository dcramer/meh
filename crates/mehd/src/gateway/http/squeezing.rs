use crate::gateway::shared::api::AsItComes;
use axum::{
    body::{Body, BodyDataStream, Bytes, HttpBody as _},
    extract::Request,
    http::{
        HeaderMap, HeaderValue,
        header::{ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE},
    },
    middleware::Next,
    response::Response,
};
use futures_core::Stream;
use meh_link::squeeze::{ENCODING, Squeezes};
use std::{
    pin::Pin,
    task::{Context, Poll, ready},
};

const WORTH_IT: u64 = 1024;
const SQUEEZED: [&str; 2] = ["application/json", "text/event-stream"];

pub async fn squeezes(request: Request, next: Next) -> Response {
    let is_understood = says(request.headers(), &ACCEPT_ENCODING, |said| said == ENCODING);
    let response = next.run(request).await;
    match is_understood && is_worth_it(&response) {
        true => squeezed(response),
        false => response,
    }
}

fn says(
    headers: &HeaderMap,
    name: &axum::http::HeaderName,
    is_it: impl FnOnce(&str) -> bool,
) -> bool {
    let said = headers.get(name).and_then(|said| said.to_str().ok());
    said.is_some_and(is_it)
}

fn is_worth_it(response: &Response) -> bool {
    let headers = response.headers();
    let is_small = |most: u64| most < WORTH_IT;
    says(headers, &CONTENT_TYPE, |said| {
        SQUEEZED.iter().any(|kind| said.starts_with(kind))
    }) && !headers.contains_key(CONTENT_ENCODING)
        && response.extensions().get::<AsItComes>().is_none()
        && !response.body().size_hint().upper().is_some_and(is_small)
}

fn squeezed(response: Response) -> Response {
    let (mut parts, body) = response.into_parts();
    parts.headers.remove(CONTENT_LENGTH);
    let encoding = HeaderValue::from_static(ENCODING);
    parts.headers.insert(CONTENT_ENCODING, encoding);
    let body = Body::from_stream(Squeezing {
        rest: Some(body.into_data_stream()),
        squeezes: Squeezes::default(),
    });
    Response::from_parts(parts, body)
}

struct Squeezing {
    rest: Option<BodyDataStream>,
    squeezes: Squeezes,
}

impl Stream for Squeezing {
    type Item = Result<Bytes, axum::Error>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let Some(rest) = &mut self.rest else {
            return Poll::Ready(None);
        };
        let squeezed = match ready!(Pin::new(rest).poll_next(context)) {
            Some(Ok(bytes)) => self.squeezes.more(&bytes),
            Some(Err(error)) => {
                self.rest = None;
                return Poll::Ready(Some(Err(error)));
            }
            None => {
                self.rest = None;
                self.squeezes.ends()
            }
        };
        Poll::Ready(Some(squeezed.map(Into::into).map_err(axum::Error::new)))
    }
}
