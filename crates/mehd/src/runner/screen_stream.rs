use axum::body::{Body, Bytes};
use meh_screens::host::Sending;
use std::{
    convert::Infallible,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::sync::mpsc;

pub struct ScreenStream {
    pub body: Body,
    pub _sending: Sending,
}

impl ScreenStream {
    pub fn from_lines(lines: mpsc::Receiver<Bytes>, sending: Sending) -> Self {
        Self {
            body: Body::from_stream(LineStream(lines)),
            _sending: sending,
        }
    }
}

struct LineStream(mpsc::Receiver<Bytes>);

impl futures_core::Stream for LineStream {
    type Item = Result<Bytes, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(context).map(|line| line.map(Ok))
    }
}
