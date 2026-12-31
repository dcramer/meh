use super::{Admitted, Routes, let_ask, problem};
use crate::{Gateway, Result, shared::access::Caller};
use axum::{
    body::{Body, BodyDataStream, Bytes},
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, header},
    response::{
        IntoResponse, Response,
        sse::{Event, KeepAlive, Sse},
    },
};
use meh_link::{
    api::{
        Endpoint,
        endpoint::{IsAFile, Live},
    },
    client::{BUILD, SYSTEM, USER_AGENT},
    release::{BuildNumber, Version},
};
use serde::Serialize;
use std::{
    convert::Infallible,
    marker::PhantomData,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};
use tokio::sync::{mpsc, watch};
use tracing::Span;

const SIGN_OF_LIFE: Duration = Duration::from_secs(15);
const WAITING: usize = 64;

pub type Goes = Pin<Box<dyn Future<Output = ()> + Send>>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Software {
    pub release: String,
    pub number: Option<BuildNumber>,
    pub system: String,
}

impl Software {
    fn of(headers: &HeaderMap) -> Self {
        let text = |name: &str| headers.get(name)?.to_str().ok();
        let agent = text(header::USER_AGENT.as_str());
        let release = agent.and_then(|agent| agent.strip_prefix(USER_AGENT)?.parse().ok());
        Self {
            release: release.map_or_else(String::new, |it: Version| it.to_string()),
            number: text(BUILD).and_then(|number| number.parse().ok()),
            system: text(SYSTEM).unwrap_or_default().to_owned(),
        }
    }
}

pub struct Listener<T> {
    out: mpsc::Sender<Event>,
    of: PhantomData<fn(&T)>,
    pub software: Software,
    #[cfg(test)]
    test_out: Option<mpsc::Sender<String>>,
}

impl<T: Serialize> Listener<T> {
    #[cfg(test)]
    pub fn for_test(cap: usize) -> (Self, mpsc::Receiver<String>) {
        let (out, _rx) = mpsc::channel(1);
        let (test_tx, test_rx) = mpsc::channel(cap);
        (
            Self {
                out,
                of: PhantomData,
                software: Software::of(&HeaderMap::new()),
                test_out: Some(test_tx),
            },
            test_rx,
        )
    }

    pub async fn hears(&self, message: &T) -> bool {
        #[cfg(test)]
        if let Some(tx) = &self.test_out {
            let json = serde_json::to_string(message).expect("messages always serialize");
            return tx.send(json).await.is_ok();
        }
        self.out.send(event(message)).await.is_ok()
    }

    pub async fn leaves(&self) {
        #[cfg(test)]
        if let Some(tx) = &self.test_out {
            tx.closed().await;
            return;
        }
        self.out.closed().await;
    }
}

struct Received(mpsc::Receiver<Event>);

impl futures_core::Stream for Received {
    type Item = std::result::Result<Event, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(context).map(|event| event.map(Ok))
    }
}

pub fn event(message: &impl Serialize) -> Event {
    Event::default().data(serde_json::to_string(message).expect("messages always serialize"))
}

pub fn stream(events: mpsc::Receiver<Event>) -> Response {
    Sse::new(Received(events))
        .keep_alive(KeepAlive::new().interval(SIGN_OF_LIFE))
        .into_response()
}

struct UntilOut {
    rest: BodyDataStream,
    is_out: Goes,
}

impl futures_core::Stream for UntilOut {
    type Item = std::result::Result<Bytes, axum::Error>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.is_out.as_mut().poll(context) {
            Poll::Ready(()) => Poll::Ready(None),
            Poll::Pending => Pin::new(&mut self.rest).poll_next(context),
        }
    }
}

#[derive(Clone)]
pub struct AsItComes;

pub struct Sent {
    pub headers: HeaderMap,
    pub body: Body,
}

impl Sent {
    fn live(body: Body) -> Self {
        let text = |text| HeaderValue::from_static(text);
        let headers = HeaderMap::from_iter([
            (header::CONTENT_TYPE, text("text/event-stream")),
            (header::CACHE_CONTROL, text("no-cache")),
        ]);
        Self { headers, body }
    }
}

fn until_out(sent: Sent, mut session: watch::Receiver<()>) -> Response {
    let Sent { headers, body } = sent;
    let until = UntilOut {
        rest: body.into_data_stream(),
        is_out: Box::pin(async move {
            let _ = session.changed().await;
        }),
    };
    (headers, Body::from_stream(until)).into_response()
}

struct Once<T>(Option<Pin<Box<T>>>);

impl<T: Future<Output = String>> futures_core::Stream for Once<T> {
    type Item = std::result::Result<Event, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let Some(work) = &mut self.0 else {
            return Poll::Ready(None);
        };
        work.as_mut().poll(context).map(|answer| {
            self.0 = None;
            Some(Ok(Event::default().data(answer)))
        })
    }
}

pub fn once(work: impl Future<Output = String> + Send + 'static) -> Response {
    Sse::new(Once(Some(Box::pin(work))))
        .keep_alive(KeepAlive::new().interval(SIGN_OF_LIFE))
        .into_response()
}

pub async fn listens<E, T, A>(
    (gateway, caller, asked): (Gateway, Caller, E),
    mut until_out: watch::Receiver<()>,
    headers: &HeaderMap,
    begins: impl FnOnce(Gateway, Caller, E, Listener<T>) -> A,
) -> Result<Response>
where
    T: Serialize + 'static,
    A: Future<Output = Result<Goes>>,
{
    let (out, events) = mpsc::channel(WAITING);
    let left = out.clone();
    let listener = Listener {
        out,
        of: PhantomData,
        software: Software::of(headers),
        #[cfg(test)]
        test_out: None,
    };
    let stops = gateway.clone();
    let goes = begins(gateway, caller, asked, listener).await?;
    let until_its_out = async move {
        tokio::select! {
            biased;
            _ = until_out.changed() => {}
            () = left.closed() => {}
            () = stops.stops_answering() => {}
            () = goes => {}
        }
    };
    tokio::spawn(until_its_out);
    Ok(stream(events))
}

impl Routes {
    pub fn live<E, T, F, A>(self, begins: F) -> Self
    where
        E: Endpoint<Answer = Live<T>>,
        T: Serialize + 'static,
        F: Fn(Gateway, Caller, E, Listener<T>) -> A + Clone + Send + Sync + 'static,
        A: Future<Output = Result<Goes>> + Send + 'static,
    {
        let answers = move |gateway, caller, asked, session, headers: HeaderMap| {
            let begins = begins.clone();
            async move { listens((gateway, caller, asked), session, &headers, begins).await }
        };
        self.streams::<E, _, _>(answers)
    }

    pub fn passed_on<E, T, F, A>(self, begins: F) -> Self
    where
        E: Endpoint<Answer = Live<T>>,
        T: Serialize + 'static,
        F: Fn(Gateway, Caller, E) -> A + Clone + Send + Sync + 'static,
        A: Future<Output = Result<Body>> + Send + 'static,
    {
        let answers = move |gateway, caller, asked, session, _| {
            let begins = begins(gateway, caller, asked);
            async move {
                let mut passes = until_out(Sent::live(begins.await?), session);
                passes.extensions_mut().insert(AsItComes);
                Ok(passes)
            }
        };
        self.streams::<E, _, _>(answers)
    }

    pub fn sends<E, F, A>(self, begins: F) -> Self
    where
        E: Endpoint<Answer: IsAFile>,
        F: Fn(Gateway, Caller, E) -> A + Clone + Send + Sync + 'static,
        A: Future<Output = Result<Sent>> + Send + 'static,
    {
        let answers = move |gateway, caller, asked, session, _| {
            let begins = begins(gateway, caller, asked);
            async move { Ok(until_out(begins.await?, session)) }
        };
        self.streams::<E, _, _>(answers)
    }

    fn streams<E, F, A>(mut self, begins: F) -> Self
    where
        E: Endpoint,
        F: Fn(Gateway, Caller, E, watch::Receiver<()>, HeaderMap) -> A
            + Clone
            + Send
            + Sync
            + 'static,
        A: Future<Output = Result<Response>> + Send + 'static,
    {
        const {
            assert!(
                E::SCOPE.is_for_a_device(),
                "live is for a device that's let in"
            )
        };
        let answers = move |State(gateway): State<Gateway>, request: Request| {
            let begins = begins.clone();
            async move {
                Span::current().record("rpc.method", E::NAME);
                let (parts, body) = request.into_parts();
                let began = async {
                    let Admitted { caller, until_out } = let_ask::<E>(&gateway, &parts)?;
                    let headers = parts.headers.clone();
                    let asked: E = super::read(Request::from_parts(parts, body)).await?;
                    begins(gateway, caller, asked, until_out, headers).await
                };
                began.await.unwrap_or_else(|error| problem(&error))
            }
        };
        assert_eq!(E::METHOD, axum::http::Method::GET, "what's live is read");
        self.adds_at::<E, _, _>(answers);
        self
    }
}
