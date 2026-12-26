use super::{State, reading::PAGE};
use crate::gateway::{
    Gateway, GatewayError, Result, View,
    shared::{
        access::Caller,
        api::{Goes, Listener, asks_about, where_it_runs},
    },
};
use meh_link::api::{ThreadNews, order, threads::FollowThread};
use meh_proto::{
    brief::in_brief,
    event::Live,
    id::{DeviceId, ThreadId},
};
use std::collections::HashMap;
use tokio::sync::broadcast::{self, error::RecvError};
use tracing::{Instrument, Span, field::Empty};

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
                live.apply_status(&mut watched.live);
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
                if event.kind.clears_live_status() {
                    watched.live = None;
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
        view.send(on, order::Watch { thread, watch });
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
        view.send(device, order::Watch { thread, watch });
    }
    wakes(view, device, &Wake::Back);
}

struct Following {
    gateway: Gateway,
    caller: Caller,
    asked: FollowThread,
    live_revision: u64,
    wake: broadcast::Receiver<Wake<ThreadWake>>,
}

impl Following {
    fn begins(gateway: Gateway, caller: Caller, asked: FollowThread) -> Result<Self> {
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
                view.send(device, order::Watch { thread, watch });
            }
            Result::Ok(wake)
        })?;
        Ok(Self {
            gateway,
            caller,
            asked,
            live_revision: 0,
            wake,
        })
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
            let wake = self.wake.recv().await;
            let news = match wake {
                Ok(Wake::News(ThreadWake::News(ThreadNews::Event { event }))) => {
                    let last = self.asked.after;
                    if event.seq <= last {
                        continue;
                    }
                    if event.seq != last + 1 {
                        return true;
                    }
                    self.asked.after = event.seq;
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

    async fn asks<R>(&self, request: R) -> Result<R::Reply>
    where
        R: meh_link::answer::Request + Into<meh_link::api::What>,
    {
        asks_about(&self.gateway, &self.caller, self.asked.thread, request).await
    }

    async fn catches_up(&mut self, listener: &Listener<ThreadNews>) -> Result<()> {
        let thread = self.asked.thread;
        if let Some(limit) = self.asked.turns
            && self.is_far_behind()?
        {
            let before = None;
            let turns = order::Turns {
                thread,
                before,
                limit,
            };
            match self.asks(turns).await {
                Ok(page) => {
                    self.asked.after = page.summary.seq;
                    let page = Box::new(page);
                    if !listener.hears(&ThreadNews::Turns { page }).await {
                        return Ok(());
                    }
                }
                Err(GatewayError::Worker(why)) => {
                    tracing::info!("exception.message" = %why, "sending a thread by events");
                }
                Err(error) => return Err(error),
            }
        }
        loop {
            let read = order::Read {
                thread,
                after: self.asked.after,
                limit: PAGE,
                brief: true,
            };
            let page = in_brief(self.asks(read).await?);
            let Some(end) = page.last() else {
                return Ok(());
            };
            self.asked.after = end.seq;
            for event in page {
                if !listener.hears(&ThreadNews::Event { event }).await {
                    return Ok(());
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
                view.send(on, order::Watch { thread, watch });
            }
        });
    }
}

pub async fn follow_thread(
    gateway: Gateway,
    caller: Caller,
    asked: FollowThread,
    listener: Listener<ThreadNews>,
) -> Result<Goes> {
    let asked_by = meh_telemetry::here();
    let thread = asked.thread;
    let turns = asked.turns.map(super::reading::turns_at_once);
    let asked = FollowThread { turns, ..asked };
    let following = Following::begins(gateway, caller, asked)?;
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
