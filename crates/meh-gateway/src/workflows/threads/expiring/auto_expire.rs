use super::{EXPIRES_WITHIN, has_expired, is_archived_there};
use crate::{
    Gateway, GatewayError, Result, View,
    base::work::{Did, Every, Job, Next},
    components::{devices::metrics::sizes_on, threads},
    now_ms,
    shared::{access::Caller, api::Reached},
    workflows::threads::deleting,
};
use meh_link::{
    api::{
        ThreadCommand,
        background_jobs::{JobKey, JobKind},
        gateway_rpc,
        threads::{CountExpiring, Expiring},
    },
    rpc::RpcErrorKind,
    shared::limits::Expiry,
    storage_usage::ThreadStorage,
};
use meh_proto::id::{DeviceId, ThreadId};
use meh_thread::{RetentionCandidate, RetentionPolicy, is_purgeable, select_expired};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

const LOOKS_EVERY: Duration = Duration::from_secs(10 * 60);
const LONGEST: Duration = Duration::from_secs(8 * 60);
const DELETES_AT_ONCE: usize = 50;

pub fn follow(view: &mut View) {
    let job = Job {
        key: JobKey::new(JobKind::ExpiringThreads, ""),
        every: Every::always(LOOKS_EVERY),
        last_ms: None,
        limit: LONGEST,
        is_shown: false,
    };
    view.work(|work| work.want(job, |gateway, _| looks(gateway, now_ms(), Instant::now())));
}

pub async fn looks(gateway: Gateway, now_ms: u64, at: Instant) -> Did {
    let (due, expiry) = gateway.with(|core| {
        let mut view = core.view();
        let expiry = view.index().state.advanced.expiry();
        let clock = &mut view.mine_mut::<threads::State>().clock;
        let due = match clock.is_steady(now_ms, at) {
            true => whats_due(&view, expiry, now_ms)?,
            false => Due::default(),
        };
        Result::Ok((due, expiry))
    })?;
    let deleted: Vec<_> = due.deleted.into_iter().rev().collect();
    for some in deleted.chunks(DELETES_AT_ONCE) {
        gateway.with(|core| {
            let view = core.view();
            if !is_still(&view, expiry) {
                return Ok(());
            }
            let owners = artifact_owning_threads(view.index());
            let safe: Vec<_> = some
                .iter()
                .copied()
                .filter(|(tid, _)| !owners.contains(tid))
                .collect();
            if safe.is_empty() {
                return Ok(());
            }
            deleting::goes(core, None, &safe, [])
        })?;
    }
    let mut away = BTreeSet::new();
    for (its, on) in due.expire {
        let is_due = gateway.with(|core| {
            let view = core.view();
            let is_archived = is_archived_there(&view, its.thread, on, its.archived_at_ms);
            is_still(&view, expiry) && view.has_said_hello(on) && is_archived.unwrap_or(false)
        });
        if is_due && !away.contains(&on) && !expires(&gateway, its, on).await? {
            away.insert(on);
        }
    }
    Ok(Next::Usual)
}

fn is_still(view: &View, expiry: Expiry) -> bool {
    view.index().state.advanced.expiry() == expiry
}

pub async fn count_expiring(gateway: Gateway, _: Caller, asked: CountExpiring) -> Result<Expiring> {
    gateway.with(|core| {
        let (view, now_ms) = (core.view(), now_ms());
        let already = Expiry {
            days: asked.from_days,
            bytes: asked.from_bytes,
            expired_days: asked.from_expired_days,
        };
        let wanted = Expiry {
            days: asked.days,
            bytes: asked.bytes,
            expired_days: asked.expired_days,
        };
        let already = whats_due(&view, already, now_ms)?.threads();
        let wanted = whats_due(&view, wanted, now_ms)?.threads();
        let threads = wanted.difference(&already).count();
        Ok(Expiring { threads })
    })
}

#[derive(Default)]
struct Due {
    expire: Vec<(RetentionCandidate, DeviceId)>,
    deleted: BTreeMap<ThreadId, DeviceId>,
}

impl Due {
    fn threads(self) -> BTreeSet<ThreadId> {
        let expire = self.expire.into_iter().map(|(its, _)| its.thread);
        expire.chain(self.deleted.into_keys()).collect()
    }
}

fn artifact_owning_threads(index: &meh_link::api::Index) -> BTreeSet<ThreadId> {
    let mut owners = BTreeSet::new();
    for artifact in index.artifacts.values() {
        owners.insert(artifact.owner);
        owners.insert(meh_link::api::artifacts::root_of(index, artifact.owner));
    }
    owners
}

fn whats_due(view: &View, expiry: Expiry, now_ms: u64) -> Result<Due> {
    let rules = RetentionPolicy {
        stays_ms: expiry.stays_ms(),
        most_bytes: expiry.bytes,
    };
    let artifact_owners = artifact_owning_threads(view.index());
    let (mut over, mut on_each) = (BTreeMap::new(), BTreeMap::<DeviceId, Vec<_>>::new());
    let all = view.index().threads.iter();
    for (thread, listed) in all.filter(|(_, its)| its.target.space().is_none()) {
        let (on, summary) = (listed.worker, &listed.summary);
        if is_purgeable(summary, expiry.expired_stays_ms(), now_ms) {
            over.insert(*thread, on);
        }
        on_each
            .entry(on)
            .or_default()
            .extend(RetentionCandidate::of(*thread, summary, 0));
    }
    let families = threads::each_with_all_below(view, over.keys().copied()).into_iter();
    let whole = families.filter(|(root, all)| {
        !artifact_owners.contains(root)
            && all
                .iter()
                .all(|(id, _)| over.contains_key(id) && !artifact_owners.contains(id))
    });
    let deleted = whole.map(|(thread, _)| (thread, over[&thread])).collect();
    let mut expire = vec![];
    for (on, mut archived) in on_each {
        if rules.most_bytes.is_some() {
            let sizes = sizes_on(view, on)?;
            for its in &mut archived {
                its.bytes = sizes
                    .get(&its.thread)
                    .map_or(0, ThreadStorage::record_bytes);
            }
        }
        let goes = select_expired(archived, rules, now_ms).into_iter();
        expire.extend(goes.map(|its| (its, on)));
    }
    Ok(Due { expire, deleted })
}

async fn expires(gateway: &Gateway, its: RetentionCandidate, on: DeviceId) -> Result<bool> {
    let (thread, archived_at_ms) = (its.thread, its.archived_at_ms);
    let what = gateway_rpc::Thread::new(thread, ThreadCommand::Expire { archived_at_ms });
    match gateway.reaches(None, on, what.into(), EXPIRES_WITHIN).await {
        Reached::Answered(Ok(told)) => has_expired(gateway, thread, on, told).map(|()| true),
        Reached::Answered(Err(GatewayError::Worker(error))) => {
            tracing::info!(%thread, "exception.message" = %error, "a thread doesn't expire yet");
            Ok(!matches!(
                error.kind,
                RpcErrorKind::TooOld | RpcErrorKind::NotYet
            ))
        }
        Reached::Answered(Err(_)) | Reached::Not | Reached::Lost => Ok(false),
    }
}
