use axum::body::{Body, Bytes as Raw};
use futures_core::Stream as _;
use meh_link::api::Frame;
use meh_screens::host::Sending;
use std::{
    convert::Infallible,
    future::poll_fn,
    pin::{Pin, pin},
    task::{Context, Poll},
};
use tokio::sync::mpsc;

const LARGEST: usize = 12 * 1024 * 1024;

pub struct Followed {
    pub body: Body,
    pub _sending: Sending,
}

impl Followed {
    pub async fn first_picture(self) -> Option<Frame> {
        let mut lines = pin!(self.body.into_data_stream());
        let mut read = vec![];
        while read.len() <= LARGEST {
            let next = poll_fn(|cx| lines.as_mut().poll_next(cx)).await?;
            let mut from = read.len().saturating_sub(1);
            read.extend_from_slice(&next.ok()?);
            while let Some(end) = read[from..].windows(2).position(|two| two == b"\n\n") {
                let line: Vec<u8> = read.drain(..from + end + 2).collect();
                from = 0;
                if let Some(frame) = line.strip_prefix(b"data: ") {
                    return serde_json::from_slice(frame).ok();
                }
            }
        }
        None
    }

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
