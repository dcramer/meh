use super::{State, reading::PAGE};
use crate::{
    Gateway, GatewayError, Result, View,
    shared::{
        access::Caller,
        api::{Goes, Listener, asks_about, where_it_runs},
    },
};
use meh_link::api::{ThreadNews, gateway_rpc, threads::FollowThread};
use meh_proto::{
    event::{Event, EventKind, Live, StepStatus},
    id::{DeviceId, ThreadId},
    step_summary::summarize_steps,
    widget::Widget,
};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    future::Future,
    pin::Pin,
    sync::Arc,
    task::Poll,
};
use tokio::sync::broadcast::{self, error::RecvError};
use tracing::{Instrument, Span, field::Empty};

pub type EnrichFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

#[derive(Default)]
pub struct WidgetBatch {
    pub widgets: BTreeMap<u64, Widget>,
    pub complete: bool,
}

pub trait WidgetEnricher: Send + Sync + 'static {
    fn for_turns(
        &self,
        gateway: Gateway,
        caller: Caller,
        thread: ThreadId,
        first: u64,
        last: u64,
    ) -> EnrichFuture<WidgetBatch>;

    fn for_event(
        &self,
        gateway: Gateway,
        thread: ThreadId,
        event: Event,
    ) -> EnrichFuture<WidgetBatch>;
}

type PendingTask = Box<dyn FnOnce() -> EnrichFuture<Option<ThreadNews>> + Send>;

const MAX_IN_FLIGHT_WIDGETS: usize = 16;
const MAX_QUEUED_WIDGETS: usize = 64;

struct PendingWidgets {
    in_flight: Vec<EnrichFuture<Option<ThreadNews>>>,
    queued: VecDeque<PendingTask>,
}

impl PendingWidgets {
    fn new() -> Self {
        Self {
            in_flight: vec![],
            queued: VecDeque::new(),
        }
    }

    fn is_empty(&self) -> bool {
        self.in_flight.is_empty() && self.queued.is_empty()
    }

    fn push(&mut self, start: PendingTask) {
        if self.in_flight.len() < MAX_IN_FLIGHT_WIDGETS {
            self.in_flight.push(start());
            return;
        }
        if self.queued.len() >= MAX_QUEUED_WIDGETS {
            self.queued.pop_front();
        }
        self.queued.push_back(start);
    }

    fn refill(&mut self) {
        while self.in_flight.len() < MAX_IN_FLIGHT_WIDGETS
            && let Some(next) = self.queued.pop_front()
        {
            self.in_flight.push(next());
        }
    }

    async fn next(&mut self) -> ThreadNews {
        std::future::poll_fn(|cx| {
            self.refill();
            let mut i = 0;
            while i < self.in_flight.len() {
                match self.in_flight[i].as_mut().poll(cx) {
                    Poll::Ready(Some(news)) => {
                        drop(self.in_flight.swap_remove(i));
                        self.refill();
                        return Poll::Ready(news);
                    }
                    Poll::Ready(None) => {
                        drop(self.in_flight.swap_remove(i));
                        self.refill();
                    }
                    Poll::Pending => i += 1,
                }
            }
            Poll::Pending
        })
        .await
    }
}

const NEWS_HELD: usize = 1024;

#[derive(Clone)]
pub enum Wake<T> {
    News(T),
    Away,
    Back,
}

#[derive(Clone)]
enum ThreadWake {
    News(ThreadNews),
    LiveStatus { revision: u64, live: Live },
    LiveText { revision: u64, live: Live },
}

struct Watched {
    on: DeviceId,
    by: usize,
    live: Option<Live>,
    live_revision: u64,
    wake: broadcast::Sender<Wake<ThreadWake>>,
}

#[derive(Default)]
pub struct Followed(HashMap<ThreadId, Watched>);

pub fn has_news(view: &mut View, thread: ThreadId, news: ThreadNews) {
    if let Some(watched) = view.mine_mut::<State>().followed.0.get_mut(&thread) {
        let wake = match news {
            ThreadNews::Live { live } => {
                let Some(live) = live.apply_status(&mut watched.live) else {
                    return;
                };
                match &live {
                    Live::Thinking { .. } | Live::Trouble { .. } => {
                        watched.live_revision += 1;
                        ThreadWake::LiveStatus {
                            revision: watched.live_revision,
                            live,
                        }
                    }
                    Live::Text { .. } => {
                        watched.live_revision += 1;
                        ThreadWake::LiveText {
                            revision: watched.live_revision,
                            live,
                        }
                    }
                    _ => ThreadWake::News(ThreadNews::Live { live }),
                }
            }
            ThreadNews::Event { event } => {
                if event.kind.apply_to_live_status(&mut watched.live) {
                    watched.live_revision += 1;
                }
                ThreadWake::News(ThreadNews::Event { event })
            }
            ThreadNews::Gone => {
                watched.live = None;
                watched.live_revision += 1;
                ThreadWake::News(ThreadNews::Gone)
            }
            other => ThreadWake::News(other),
        };
        let _ = watched.wake.send(Wake::News(wake));
    }
}

pub fn follow(view: &mut View) {
    let threads = &view.index().threads;
    let followed = &view.mine::<State>().followed.0;
    let mut moved = vec![];
    for (thread, watched) in followed {
        match threads.get(thread).map(|listed| listed.worker) {
            None => drop(
                watched
                    .wake
                    .send(Wake::News(ThreadWake::News(ThreadNews::Gone))),
            ),
            Some(on) if on != watched.on => moved.push((*thread, on)),
            Some(_) => {}
        }
    }
    for (thread, on) in moved {
        let watch = true;
        view.send(on, gateway_rpc::Watch { thread, watch });
        let followed = &mut view.mine_mut::<State>().followed.0;
        if let Some(watched) = followed.get_mut(&thread) {
            watched.on = on;
            if watched.live.take().is_some() {
                watched.live_revision += 1;
            }
            let _ = watched.wake.send(Wake::Back);
        }
    }
}

fn followed_on(view: &View, device: DeviceId) -> Vec<ThreadId> {
    let threads = &view.index().threads;
    let its = view.mine::<State>().followed.0.keys().copied();
    let is_there = |thread: &ThreadId| {
        let listed = threads.get(thread);
        listed.is_some_and(|listed| listed.worker == device)
    };
    its.filter(is_there).collect()
}

fn wakes(view: &View, device: DeviceId, wake: &Wake<ThreadWake>) {
    let followed = &view.mine::<State>().followed.0;
    for thread in followed_on(view, device) {
        let _ = followed[&thread].wake.send(wake.clone());
    }
}

pub fn disconnected(view: &mut View, device: DeviceId) {
    for thread in followed_on(view, device) {
        if let Some(watched) = view.mine_mut::<State>().followed.0.get_mut(&thread)
            && watched.live.take().is_some()
        {
            watched.live_revision += 1;
        }
    }
    wakes(view, device, &Wake::Away);
}

pub fn says_whats_there(view: &mut View, device: DeviceId) {
    for thread in followed_on(view, device) {
        let watch = true;
        view.send(device, gateway_rpc::Watch { thread, watch });
    }
    wakes(view, device, &Wake::Back);
}

struct Following {
    gateway: Gateway,
    caller: Caller,
    asked: FollowThread,
    live_revision: u64,
    wake: broadcast::Receiver<Wake<ThreadWake>>,
    enricher: Option<Arc<dyn WidgetEnricher>>,
    pending_widgets: PendingWidgets,
}

impl Following {
    fn begins(
        gateway: Gateway,
        caller: Caller,
        asked: FollowThread,
        enricher: Option<Arc<dyn WidgetEnricher>>,
    ) -> Result<Self> {
        let thread = asked.thread;
        let wake = gateway.with(|core| {
            let mut view = core.view();
            let device = where_it_runs(&view, thread)?;
            let followed = &mut view.mine_mut::<State>().followed.0;
            let watched = followed.entry(thread).or_insert_with(|| Watched {
                on: device,
                by: 0,
                live: None,
                live_revision: 0,
                wake: broadcast::channel(NEWS_HELD).0,
            });
            watched.by += 1;
            let (is_first, wake) = (watched.by == 1, watched.wake.subscribe());
            if is_first {
                let watch = true;
                view.send(device, gateway_rpc::Watch { thread, watch });
            }
            Result::Ok(wake)
        })?;
        Ok(Self {
            gateway,
            caller,
            asked,
            live_revision: 0,
            wake,
            enricher,
            pending_widgets: PendingWidgets::new(),
        })
    }

    fn enqueue_turns_widgets(&mut self, first: u64, last: u64) {
        if !self.asked.widgets || first > last {
            return;
        }
        let Some(enricher) = self.enricher.clone() else {
            return;
        };
        let gateway = self.gateway.clone();
        let caller = self.caller.clone();
        let thread = self.asked.thread;
        self.pending_widgets.push(Box::new(move || {
            Box::pin(async move {
                let batch = enricher
                    .for_turns(gateway, caller, thread, first, last)
                    .await;
                (!batch.widgets.is_empty() || batch.complete).then_some(ThreadNews::Widgets {
                    widgets: batch.widgets,
                    complete: batch.complete,
                    range: Some((first, last)),
                })
            })
        }));
    }

    fn enqueue_event_widget(&mut self, event: Event) {
        if !self.asked.widgets {
            return;
        }
        let EventKind::Step(step) = &event.kind else {
            return;
        };
        if step.status == StepStatus::Running || step.mcp.is_none() {
            return;
        }
        let Some(enricher) = self.enricher.clone() else {
            return;
        };
        let gateway = self.gateway.clone();
        let thread = self.asked.thread;
        let seq = event.seq;
        self.pending_widgets.push(Box::new(move || {
            Box::pin(async move {
                let batch = enricher.for_event(gateway, thread, event).await;
                (!batch.widgets.is_empty() || batch.complete).then_some(ThreadNews::Widgets {
                    widgets: batch.widgets,
                    complete: batch.complete,
                    range: Some((seq, seq)),
                })
            })
        }));
    }

    async fn goes(
        mut self,
        listener: Listener<ThreadNews>,
        mut asked_by: Option<String>,
    ) -> Result<()> {
        loop {
            let (span, from) = (catching_up(asked_by.take().as_deref()), self.asked.after);
            let caught_up = self.catches_up(&listener).instrument(span.clone()).await;
            span.record("meh.events", self.asked.after.saturating_sub(from));
            let state = match caught_up {
                Ok(()) => ThreadNews::CaughtUp,
                Err(error) if error.is_off() => {
                    meh_telemetry::failed(&span, "offline");
                    ThreadNews::Offline
                }
                Err(error) => return Err(error),
            };
            drop(span);
            if !listener.hears(&state).await {
                return Ok(());
            }
            if state == ThreadNews::CaughtUp {
                let (revision, live) = self.current_live();
                self.live_revision = revision;
                if let Some(live) = live
                    && !listener.hears(&ThreadNews::Live { live }).await
                {
                    return Ok(());
                }
            }
            if !self.passes_on(&listener).await {
                return Ok(());
            }
        }
    }

    fn current_live(&self) -> (u64, Option<Live>) {
        self.gateway.with(|core| {
            core.view()
                .mine::<State>()
                .followed
                .0
                .get(&self.asked.thread)
                .map_or((0, None), |watched| {
                    (watched.live_revision, watched.live.clone())
                })
        })
    }

    async fn passes_on(&mut self, listener: &Listener<ThreadNews>) -> bool {
        loop {
            let news = tokio::select! {
                wake = self.wake.recv() => match wake {
                    Ok(Wake::News(ThreadWake::News(ThreadNews::Event { event }))) => {
                        let last = self.asked.after;
                        if event.seq <= last {
                            continue;
                        }
                        if event.seq != last + 1 {
                            return true;
                        }
                        self.asked.after = event.seq;
                        self.enqueue_event_widget(event.clone());
                        let event = event.brief();
                        ThreadNews::Event { event }
                    }
                    Ok(Wake::News(ThreadWake::LiveStatus { revision, live })) => {
                        if revision <= self.live_revision {
                            continue;
                        }
                        self.live_revision = revision;
                        ThreadNews::Live { live }
                    }
                    Ok(Wake::News(ThreadWake::LiveText { revision, live })) => {
                        if revision < self.live_revision {
                            continue;
                        }
                        self.live_revision = revision;
                        ThreadNews::Live { live }
                    }
                    Ok(Wake::News(ThreadWake::News(news))) => news,
                    Ok(Wake::Away) => ThreadNews::Offline,
                    Ok(Wake::Back) | Err(RecvError::Lagged(_)) => return true,
                    Err(RecvError::Closed) => return false,
                },
                news = self.pending_widgets.next(), if !self.pending_widgets.is_empty() => news,
            };
            if !listener.hears(&news).await || news == ThreadNews::Gone {
                return false;
            }
        }
    }

    fn is_far_behind(&self) -> Result<bool> {
        let (thread, last) = (self.asked.thread, self.asked.after);
        let newest = self.gateway.with(|core| {
            let listed = core.view().index().threads.get(&thread).cloned();
            listed.map(|listed| listed.summary.seq)
        });
        let newest = newest.ok_or(GatewayError::NoThread)?;
        Ok(last == 0 || newest.saturating_sub(last) > PAGE as u64)
    }

    async fn asks<R>(&mut self, request: R) -> Result<R::Reply>
    where
        R: meh_link::rpc::RpcRequest + Into<meh_link::api::GatewayRequest>,
    {
        asks_about(&self.gateway, &self.caller, self.asked.thread, request).await
    }

    async fn catches_up(&mut self, listener: &Listener<ThreadNews>) -> Result<()> {
        let thread = self.asked.thread;
        if let Some(limit) = self.asked.turns
            && self.is_far_behind()?
        {
            let before = None;
            let turns = gateway_rpc::Turns {
                thread,
                before,
                limit,
            };
            match self.asks(turns).await {
                Ok(page) => {
                    self.asked.after = page.summary.seq;
                    let range = page
                        .turns
                        .first()
                        .zip(page.turns.last())
                        .map(|(first, last)| (first.first, last.last));
                    let page = Box::new(page);
                    if !listener.hears(&ThreadNews::Turns { page }).await {
                        return Ok(());
                    }
                    if let Some((first, last)) = range {
                        self.enqueue_turns_widgets(first, last);
                        self.asked.widgets_after = Some(self.asked.after);
                    }
                }
                Err(GatewayError::Worker(why)) => {
                    tracing::info!("exception.message" = %why, "sending a thread by events");
                }
                Err(error) => return Err(error),
            }
        }
        loop {
            let read = gateway_rpc::Read {
                thread,
                after: self.asked.after,
                limit: PAGE,
                brief: true,
            };
            let page = summarize_steps(self.asks(read).await?);
            let Some(end) = page.last() else {
                if self.asked.widgets
                    && let Some(from) = self.asked.widgets_after
                    && from < self.asked.after
                {
                    let to = self.asked.after;
                    self.asked.widgets_after = Some(to);
                    self.enqueue_turns_widgets(from.saturating_add(1), to);
                }
                return Ok(());
            };
            let has_mcp_steps = self.asked.widgets
                && page.iter().any(|event| {
                    matches!(
                        &event.kind,
                        EventKind::Step(step)
                            if step.status != StepStatus::Running && step.mcp.is_some()
                    )
                });
            let range = has_mcp_steps
                .then(|| page.first().map(|first| (first.seq, end.seq)))
                .flatten();
            self.asked.after = end.seq;
            for event in page {
                if !listener.hears(&ThreadNews::Event { event }).await {
                    return Ok(());
                }
            }
            if let Some((first, last)) = range {
                self.enqueue_turns_widgets(first, last);
                if self
                    .asked
                    .widgets_after
                    .is_some_and(|from| first <= from.saturating_add(1))
                {
                    self.asked.widgets_after = Some(last);
                }
            }
        }
    }
}

impl Drop for Following {
    fn drop(&mut self) {
        let thread = self.asked.thread;
        self.gateway.with(|core| {
            let mut view = core.view();
            let followed = &mut view.mine_mut::<State>().followed.0;
            let Some(watched) = followed.get_mut(&thread) else {
                return;
            };
            watched.by -= 1;
            let on = watched.on;
            if watched.by == 0 {
                followed.remove(&thread);
                let watch = false;
                view.send(on, gateway_rpc::Watch { thread, watch });
            }
        });
    }
}

#[cfg(test)]
pub async fn follow_thread(
    gateway: Gateway,
    caller: Caller,
    asked: FollowThread,
    listener: Listener<ThreadNews>,
) -> Result<Goes> {
    follow_thread_with(gateway, caller, asked, listener, None).await
}

pub async fn follow_thread_with(
    gateway: Gateway,
    caller: Caller,
    asked: FollowThread,
    listener: Listener<ThreadNews>,
    enricher: Option<Arc<dyn WidgetEnricher>>,
) -> Result<Goes> {
    let asked_by = meh_telemetry::here();
    let thread = asked.thread;
    let turns = asked.turns.map(super::reading::turns_at_once);
    let asked = FollowThread { turns, ..asked };
    let following = Following::begins(gateway, caller, asked, enricher)?;
    Ok(Box::pin(async move {
        if let Err(error) = following.goes(listener, asked_by).await {
            tracing::warn!("exception.message" = %error, "gen_ai.conversation.id" = %thread, "stopped following a thread");
        }
    }))
}

fn catching_up(asked_by: Option<&str>) -> Span {
    tracing::info_span!(
        "catch_up",
        sentry.op = "meh.catch_up",
        sentry.name = "catch up",
        sentry.trace = meh_telemetry::resume(asked_by),
        otel.status_code = Empty,
        "error.type" = Empty,
        meh.events = Empty,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_a_thread_belongs_to_the_trace_of_who_opened_it() {
        let (trace, parent) = ("0af7651916cd43dd8448eb211c80319c", "b7ad6b7169203331");
        let spans = meh_telemetry::testing::spans(false, || {
            catching_up(Some(&format!("00-{trace}-{parent}-01"))).record("meh.events", 667);
        });
        assert_eq!(spans[0].trace.to_string(), trace);
        assert_eq!(spans[0].parent.unwrap().to_string(), parent);
        assert_eq!(spans[0].data["meh.events"], 667);
    }
}
