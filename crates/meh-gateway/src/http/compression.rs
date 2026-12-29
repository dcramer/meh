use crate::shared::api::AsItComes;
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
use meh_link::compression::{DeflateEncoder, ENCODING};
use std::{
    pin::Pin,
    task::{Context, Poll, ready},
};

const MIN_COMPRESS_BYTES: u64 = 1024;
const COMPRESSIBLE_TYPES: [&str; 2] = ["application/json", "text/event-stream"];

pub async fn compress_response(request: Request, next: Next) -> Response {
    let accepts_encoding = header_matches(request.headers(), &ACCEPT_ENCODING, |value| {
        value == ENCODING
    });
    let response = next.run(request).await;
    match accepts_encoding && should_compress(&response) {
        true => compress(response),
        false => response,
    }
}

fn header_matches(
    headers: &HeaderMap,
    name: &axum::http::HeaderName,
    matches: impl FnOnce(&str) -> bool,
) -> bool {
    let value = headers.get(name).and_then(|value| value.to_str().ok());
    value.is_some_and(matches)
}

fn should_compress(response: &Response) -> bool {
    let headers = response.headers();
    let is_too_small = |upper: u64| upper < MIN_COMPRESS_BYTES;
    header_matches(headers, &CONTENT_TYPE, |value| {
        COMPRESSIBLE_TYPES
            .iter()
            .any(|content_type| value.starts_with(content_type))
    }) && !headers.contains_key(CONTENT_ENCODING)
        && response.extensions().get::<AsItComes>().is_none()
        && !response
            .body()
            .size_hint()
            .upper()
            .is_some_and(is_too_small)
}

fn compress(response: Response) -> Response {
    let (mut parts, body) = response.into_parts();
    parts.headers.remove(CONTENT_LENGTH);
    let encoding = HeaderValue::from_static(ENCODING);
    parts.headers.insert(CONTENT_ENCODING, encoding);
    let body = Body::from_stream(CompressedStream {
        body: Some(body.into_data_stream()),
        compressor: DeflateEncoder::default(),
    });
    Response::from_parts(parts, body)
}

struct CompressedStream {
    body: Option<BodyDataStream>,
    compressor: DeflateEncoder,
}

impl Stream for CompressedStream {
    type Item = Result<Bytes, axum::Error>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let Some(body) = &mut self.body else {
            return Poll::Ready(None);
        };
        let chunk = match ready!(Pin::new(body).poll_next(context)) {
            Some(Ok(bytes)) => self.compressor.more(&bytes),
            Some(Err(error)) => {
                self.body = None;
                return Poll::Ready(Some(Err(error)));
            }
            None => {
                self.body = None;
                self.compressor.ends()
            }
        };
        Poll::Ready(Some(chunk.map(Into::into).map_err(axum::Error::new)))
    }
}
