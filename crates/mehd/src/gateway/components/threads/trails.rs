use super::{reading::keeps_trail, store};
use crate::{
    gateway::{Gateway, Keep, Result, While, base::db::parse},
    log_error, now_ms,
};
use meh_link::{
    answer::read,
    api::{
        order,
        work::{Key, Kind},
    },
};
use meh_proto::{
    id::{DeviceId, ThreadId},
    thread::Trail,
};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::sync::watch;

const GIVES_UP_AFTER: Duration = Duration::from_secs(15);

#[derive(Default)]
pub struct Trails {
    newest: BTreeMap<ThreadId, u64>,
    came: watch::Sender<()>,
}

impl Trails {
    pub fn has(&mut self, thread: ThreadId, seq: u64) {
        self.newest.insert(thread, seq);
        self.came.send_replace(());
    }

    pub fn are_gone(&mut self, threads: &[ThreadId]) {
        self.newest.retain(|thread, _| !threads.contains(thread));
    }

    pub fn newest(&self, thread: ThreadId) -> Option<u64> {
        self.newest.get(&thread).copied()
    }

    pub fn come(&self) -> watch::Receiver<()> {
        self.came.subscribe()
    }
}

pub async fn trails_of(
    gateway: &Gateway,
    threads: &[ThreadId],
) -> Result<BTreeMap<ThreadId, Arc<Trail>>> {
    let texts = threads.iter().map(|thread| {
        let text = gateway.with(|core| core.view().read(|db| store::unread_trail(db, *thread)))?;
        Ok(text.map(|text| (*thread, text)))
    });
    let texts: Vec<_> = texts.filter_map(Result::transpose).collect::<Result<_>>()?;
    let reads = move || {
        let all = texts.into_iter().filter_map(|(thread, text)| {
            let trail = log_error("couldn't read the trail of a thread", parse::<Trail>(&text));
            Some((thread, Arc::new(trail?)))
        });
        all.collect()
    };
    let read = meh_telemetry::blocking(reads).await;
    read.map_err(|error| crate::gateway::GatewayError::Worker(error.to_string().as_str().into()))
}

pub fn asks_for_newer(gateway: &Gateway, trails: &BTreeMap<ThreadId, Arc<Trail>>, of: &[ThreadId]) {
    gateway.with(|core| {
        let mut view = core.view();
        for thread in of.iter().copied() {
            let Some(listed) = view.index().threads.get(&thread) else {
                continue;
            };
            let (worker, seq) = (listed.worker, listed.summary.seq);
            let known = trails.get(&thread);
            if known.is_some_and(|trail| trail.is_whole(seq)) || !view.is_linked(worker) {
                continue;
            }
            let key = Key::new(Kind::Trails, thread.to_string());
            let asks = asks_for(gateway.clone(), thread, worker);
            let _ = view.work(|work| work.once(key, GIVES_UP_AFTER, asks, now_ms()));
        }
    });
}

async fn asks_for(gateway: Gateway, thread: ThreadId, worker: DeviceId) -> Result<()> {
    let what = order::Trail { thread }.into();
    let told = gateway.ask_device(None, worker, None, what, GIVES_UP_AFTER);
    let trail = read::<order::Trail>(told.await?)?;
    gateway.with(|core| {
        let view = core.view();
        let listed = view.index().threads.get(&thread);
        if listed.map(|its| its.worker) != Some(worker) || !view.is_listed(thread) {
            return Ok(());
        }
        core.save(While::ItsTheGateway, Keep::Soon, |step| {
            keeps_trail(step, thread, &trail)
        })
    })
}
