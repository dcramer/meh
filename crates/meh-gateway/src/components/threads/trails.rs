use super::{State, reading::keeps_trail, store};
use crate::{Gateway, GatewayError, Keep, Result, While, base::db::parse, log_error, now_ms};
use meh_link::{
    api::{
        background_jobs::{JobKey, JobKind},
        gateway_rpc,
    },
    rpc::read,
};
use meh_proto::{
    id::{DeviceId, ThreadId},
    thread::ActivityLog,
};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::{sync::watch, time::Instant};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const DEMAND_GRACE: Duration = Duration::from_secs(5);

struct Demand {
    pages: usize,
    until: Instant,
}

#[derive(Default)]
pub struct Trails {
    revisions: BTreeMap<ThreadId, u64>,
    changes: watch::Sender<()>,
    demands: BTreeMap<ThreadId, Demand>,
}

impl Trails {
    pub fn saved(&mut self, thread: ThreadId, seq: u64) {
        self.revisions.insert(thread, seq);
        self.changes.send_replace(());
    }

    pub fn removed(&mut self, threads: &[ThreadId]) {
        self.revisions.retain(|thread, _| !threads.contains(thread));
    }

    pub fn revision(&self, thread: ThreadId) -> Option<u64> {
        self.revisions.get(&thread).copied()
    }

    pub fn subscribe(&self) -> watch::Receiver<()> {
        self.changes.subscribe()
    }

    fn demand(&mut self, threads: &[ThreadId], change: impl Fn(&mut usize)) {
        let now = Instant::now();
        for thread in threads {
            let demand = self.demands.entry(*thread).or_insert(Demand {
                pages: 0,
                until: now,
            });
            change(&mut demand.pages);
            demand.until = now + DEMAND_GRACE;
        }
        self.demands
            .retain(|_, demand| demand.pages > 0 || demand.until > now);
    }

    fn is_needed(&self, thread: ThreadId) -> bool {
        let demand = self.demands.get(&thread);
        demand.is_some_and(|demand| demand.pages > 0 || demand.until > Instant::now())
    }
}

pub struct OpenPage {
    gateway: Gateway,
    threads: Vec<ThreadId>,
}

impl OpenPage {
    pub fn new(gateway: &Gateway, threads: Vec<ThreadId>) -> Self {
        let page = Self {
            gateway: gateway.clone(),
            threads,
        };
        page.demand(|pages| *pages += 1);
        page
    }

    fn demand(&self, change: impl Fn(&mut usize)) {
        if self.threads.is_empty() {
            return;
        }
        self.gateway.with(|core| {
            let mut view = core.view();
            let state = view.mine_mut::<State>();
            state.trails.demand(&self.threads, change);
        });
    }
}

impl Drop for OpenPage {
    fn drop(&mut self) {
        self.demand(|pages| *pages -= 1);
    }
}

pub async fn load_trails(
    gateway: &Gateway,
    threads: &[ThreadId],
) -> Result<BTreeMap<ThreadId, Arc<ActivityLog>>> {
    let texts = threads.iter().map(|thread| {
        let text = gateway.with(|core| core.view().read(|db| store::trail_json(db, *thread)))?;
        Ok(text.map(|text| (*thread, text)))
    });
    let texts: Vec<_> = texts.filter_map(Result::transpose).collect::<Result<_>>()?;
    let parse_all = move || {
        let all = texts.into_iter().filter_map(|(thread, text)| {
            let trail = log_error(
                "couldn't read the trail of a thread",
                parse::<ActivityLog>(&text),
            );
            Some((thread, Arc::new(trail?)))
        });
        all.collect()
    };
    let parsed = meh_telemetry::blocking(parse_all).await;
    parsed.map_err(|error| GatewayError::Worker(error.to_string().as_str().into()))
}

pub fn refresh_trails(
    gateway: &Gateway,
    trails: &BTreeMap<ThreadId, Arc<ActivityLog>>,
    threads: &[ThreadId],
) {
    gateway.with(|core| {
        let mut view = core.view();
        let state = view.mine_mut::<State>();
        state.trails.demand(threads, |_| {});
        for thread in threads.iter().copied() {
            let Some(listed) = view.index().threads.get(&thread) else {
                continue;
            };
            let (worker, seq) = (listed.worker, listed.summary.seq);
            let saved = trails.get(&thread);
            if saved.is_some_and(|trail| trail.is_whole(seq)) || !view.is_linked(worker) {
                continue;
            }
            let key = JobKey::new(JobKind::Trails, thread.to_string());
            let request = request_trail(gateway.clone(), thread, worker);
            let _ = view.work(|work| work.once(key, REQUEST_TIMEOUT, request, now_ms()));
        }
    });
}

async fn request_trail(gateway: Gateway, thread: ThreadId, worker: DeviceId) -> Result<()> {
    let is_needed = gateway.with(|core| {
        let view = core.view();
        view.mine::<State>().trails.is_needed(thread)
    });
    if !is_needed {
        return Ok(());
    }
    let what = gateway_rpc::Trail { thread }.into();
    let answer = gateway.ask_device(None, worker, None, what, REQUEST_TIMEOUT);
    let trail = read::<gateway_rpc::Trail>(answer.await?)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::advance;

    #[tokio::test(start_paused = true)]
    async fn a_trail_is_needed_while_a_page_shows_it_and_a_moment_longer() {
        let mut trails = Trails::default();
        let [shown, left] = [1, 2].map(ThreadId::made_at);
        assert!(!trails.is_needed(shown));
        trails.demand(&[shown, left], |_| {});
        trails.demand(&[shown], |pages| *pages += 1);
        assert!(trails.is_needed(shown) && trails.is_needed(left));
        advance(DEMAND_GRACE).await;
        assert!(trails.is_needed(shown) && !trails.is_needed(left));
        trails.demand(&[shown], |pages| *pages -= 1);
        assert!(trails.is_needed(shown));
        advance(DEMAND_GRACE).await;
        assert!(!trails.is_needed(shown));
        trails.demand(&[], |_| {});
        assert!(trails.demands.is_empty());
    }
}
