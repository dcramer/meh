use super::{Core, Gateway, GatewayError, Result};
use meh_link::api::{BlobReply, TerminalChunk, ThreadNews, TurnPage, order};
use meh_proto::{
    brief::in_brief,
    event::Event,
    id::{BlobId, DeviceId, ThreadId},
    outline::Turn,
};
use tokio::sync::{broadcast, mpsc};
use tracing::{Instrument, Span, field::Empty};

const PAGE: usize = 200;
const MOST_TURNS: usize = 100;

pub(super) struct Watched {
    apps: usize,
    pub(super) wake: broadcast::Sender<Wake>,
}

#[derive(Clone)]
pub(super) enum Wake {
    News(ThreadNews),
    Back,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Asked {
    pub(super) after: u64,
    pub(super) brief: bool,
    pub(super) turns: Option<usize>,
}

impl Gateway {
    pub async fn blob(
        &self,
        device: DeviceId,
        thread: ThreadId,
        blob: BlobId,
    ) -> Result<BlobReply> {
        let blob = order::Blob { thread, blob };
        self.order(self.worker_of(thread)?, device, blob).await
    }

    pub async fn events(
        &self,
        device: DeviceId,
        thread: ThreadId,
        after: u64,
        limit: usize,
        brief: bool,
    ) -> Result<Vec<Event>> {
        let read = order::Read {
            thread,
            after,
            limit: limit.min(PAGE),
            brief,
        };
        let page = self.order(self.worker_of(thread)?, device, read).await?;
        Ok(in_brief(page, brief))
    }

    pub async fn turns(
        &self,
        device: DeviceId,
        thread: ThreadId,
        before: Option<u64>,
        limit: usize,
    ) -> Result<TurnPage> {
        let turns = order::Turns {
            thread,
            before,
            limit: limit.clamp(1, MOST_TURNS),
        };
        self.order(self.worker_of(thread)?, device, turns).await
    }

    pub async fn turn(&self, device: DeviceId, thread: ThreadId, at: u64) -> Result<Option<Turn>> {
        let turn = order::Turn { thread, at };
        self.order(self.worker_of(thread)?, device, turn).await
    }

    pub(super) fn terminal(&self, terminal: &str) -> broadcast::Receiver<TerminalChunk> {
        let mut core = self.core();
        core.terminals
            .retain(|_, watchers| watchers.receiver_count() > 0);
        let watchers = core.terminals.entry(terminal.to_owned());
        watchers
            .or_insert_with(|| broadcast::channel(256).0)
            .subscribe()
    }

    pub(super) fn wake(&self, core: &Core, worker: DeviceId, wake: &Wake) {
        for (thread, watched) in &core.watches {
            if core
                .index
                .threads
                .get(thread)
                .is_some_and(|listed| listed.worker == worker)
            {
                let _ = watched.wake.send(wake.clone());
            }
        }
    }

    pub(super) fn watch(&self, thread: ThreadId) -> Result<Watching> {
        let mut core = self.core();
        let worker = core
            .index
            .threads
            .get(&thread)
            .ok_or(GatewayError::NoThread)?
            .worker;
        let watched = core.watches.entry(thread).or_insert_with(|| Watched {
            apps: 0,
            wake: broadcast::channel(1024).0,
        });
        watched.apps += 1;
        let (first, wake) = (watched.apps == 1, watched.wake.subscribe());
        if first {
            let _ = core.send(
                worker,
                None,
                order::Watch {
                    thread,
                    watch: true,
                },
            );
        }
        drop(core);
        Ok(Watching {
            gateway: self.clone(),
            thread,
            worker,
            wake,
        })
    }

    pub(super) async fn follow(
        &self,
        device: DeviceId,
        thread: ThreadId,
        asked: Asked,
        out: mpsc::Sender<ThreadNews>,
        mut asked_by: Option<String>,
    ) -> Result<()> {
        let mut watching = self.watch(thread)?;
        let brief = asked.brief || asked.turns.is_some();
        let mut last = asked.after;
        loop {
            let (span, from) = (catching_up(asked_by.take().as_deref()), last);
            let caught_up = self.catch_up(device, thread, (&mut last, asked), &out);
            let caught_up = caught_up.instrument(span.clone()).await;
            span.record("meh.events", last - from);
            let state = match caught_up {
                Ok(()) => ThreadNews::CaughtUp,
                Err(GatewayError::Offline(_)) => {
                    meh_telemetry::failed(&span, "offline");
                    ThreadNews::Offline
                }
                Err(error) => return Err(error),
            };
            drop(span);
            if out.send(state).await.is_err() {
                return Ok(());
            }
            loop {
                let wake = tokio::select! {
                    wake = watching.wake.recv() => wake,
                    () = out.closed() => return Ok(()),
                };
                let news = match wake {
                    Ok(Wake::News(ThreadNews::Event { event })) if brief => ThreadNews::Event {
                        event: event.brief(),
                    },
                    Ok(Wake::News(news)) => news,
                    Ok(Wake::Back) | Err(broadcast::error::RecvError::Lagged(_)) => break,
                    Err(broadcast::error::RecvError::Closed) => return Ok(()),
                };
                if let ThreadNews::Event { event } = &news {
                    if event.seq <= last {
                        continue;
                    }
                    if event.seq != last + 1 {
                        break;
                    }
                    last = event.seq;
                }
                let gone = news == ThreadNews::Gone;
                if out.send(news).await.is_err() || gone {
                    return Ok(());
                }
            }
        }
    }

    fn is_far_behind(&self, thread: ThreadId, last: u64) -> Result<bool> {
        let core = self.core();
        let listed = core.index.threads.get(&thread);
        let newest = listed.ok_or(GatewayError::NoThread)?.summary.seq;
        Ok(last == 0 || newest.saturating_sub(last) > PAGE as u64)
    }

    async fn catch_up(
        &self,
        device: DeviceId,
        thread: ThreadId,
        (last, asked): (&mut u64, Asked),
        out: &mpsc::Sender<ThreadNews>,
    ) -> Result<()> {
        if let Some(limit) = asked.turns
            && self.is_far_behind(thread, *last)?
        {
            match self.turns(device, thread, None, limit).await {
                Ok(page) => {
                    *last = page.summary.seq;
                    let page = Box::new(page);
                    if out.send(ThreadNews::Turns { page }).await.is_err() {
                        return Ok(());
                    }
                }
                Err(GatewayError::Worker(why)) => {
                    tracing::info!("exception.message" = %why, "sending a thread by events");
                }
                Err(error) => return Err(error),
            }
        }
        let brief = asked.brief || asked.turns.is_some();
        loop {
            let page = self.events(device, thread, *last, PAGE, brief).await?;
            let Some(end) = page.last() else {
                return Ok(());
            };
            *last = end.seq;
            for event in page {
                if out.send(ThreadNews::Event { event }).await.is_err() {
                    return Ok(());
                }
            }
        }
    }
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

pub(super) struct Watching {
    gateway: Gateway,
    thread: ThreadId,
    worker: DeviceId,
    wake: broadcast::Receiver<Wake>,
}

impl Drop for Watching {
    fn drop(&mut self) {
        let mut core = self.gateway.core();
        let Some(watched) = core.watches.get_mut(&self.thread) else {
            return;
        };
        watched.apps -= 1;
        if watched.apps == 0 {
            core.watches.remove(&self.thread);
            let listed = core.index.threads.get(&self.thread);
            let worker = listed.map_or(self.worker, |listed| listed.worker);
            let what = order::Watch {
                thread: self.thread,
                watch: false,
            };
            let _ = core.send(worker, None, what);
        }
    }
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
