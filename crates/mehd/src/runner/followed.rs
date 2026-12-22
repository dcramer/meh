use axum::body::{Body, Bytes as Raw};
use meh_screens::host::Sending;
use std::{
    convert::Infallible,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::sync::mpsc;

pub struct Followed {
    pub body: Body,
    pub _sending: Sending,
}

impl Followed {
    pub fn from_lines(lines: mpsc::Receiver<Raw>, sending: Sending) -> Self {
        Self {
            body: Body::from_stream(Lines(lines)),
            _sending: sending,
        }
    }
}

struct Lines(mpsc::Receiver<Raw>);

impl futures_core::Stream for Lines {
    type Item = Result<Raw, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(context).map(|line| line.map(Ok))
    }
}
