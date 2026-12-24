use super::{EXPIRES_WITHIN, goes_on, has_expired};
use crate::{
    gateway::{
        Core, Gateway, GatewayError, Result, View,
        base::work::{Did, Every, Job, Next},
        components::{
            devices::measured::sizes_on,
            threads::{Expires, expires_later, is_due_for_long},
        },
        shared::{access::Caller, api::Reached},
    },
    now_ms,
};
use meh_link::{
    answer::read,
    api::{
        ThreadCommand, order,
        threads::{CountExpiring, Expiring},
        work::{Key, Kind},
    },
    disk::Taken,
    shared::advanced::Expiry,
};
use meh_proto::id::{DeviceId, ThreadId};
use meh_thread::{AsArchived, Rules, what_expires};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

const LOOKS_EVERY: Duration = Duration::from_secs(10 * 60);
const LONGEST: Duration = Duration::from_secs(8 * 60);
const MOST_ON_ONE: usize = 20;

pub fn follow(view: &mut View) {
    let job = Job {
        key: Key::new(Kind::ExpiringThreads, ""),
        every: Every {
            open: Some(LOOKS_EVERY),
            closed: Some(LOOKS_EVERY),
        },
        last_ms: None,
        limit: LONGEST,
        is_shown: false,
    };
    view.work(|work| work.want(job, |gateway, _| looks(gateway, Instant::now())));
}

pub async fn looks(gateway: Gateway, at: Instant) -> Did {
    let (began, mut asked) = (Instant::now(), BTreeMap::<DeviceId, usize>::new());
    let next = |core: &mut Core, asked: &_| next(core, asked, now_ms(), at + began.elapsed());
    while let Some((thread, its)) = gateway.with(|core| next(core, &asked))? {
        let answers = expires(&gateway, thread, its).await?;
        let asked = asked.entry(its.on).or_default();
        *asked = if answers { *asked + 1 } else { MOST_ON_ONE };
    }
    Ok(Next::Usual)
}

fn next(
    core: &mut Core,
    asked: &BTreeMap<DeviceId, usize>,
    now_ms: u64,
    at: Instant,
) -> Result<Option<(ThreadId, Expires)>> {
    let mut view = core.view();
    let due = whats_due(&view, view.index().state.advanced.expiry(), now_ms)?;
    let due = is_due_for_long(&mut view, due, at);
    let may_go = |on: &DeviceId| {
        let has_room = asked.get(on).is_none_or(|asked| *asked < MOST_ON_ONE);
        has_room && view.has_said_hello(*on)
    };
    Ok(due.into_iter().find(|(_, its)| may_go(&its.on)))
}

pub async fn count_expiring(gateway: Gateway, _: Caller, asked: CountExpiring) -> Result<Expiring> {
    gateway.with(|core| {
        let (view, now_ms) = (core.view(), now_ms());
        let due = |days, bytes| -> Result<BTreeSet<ThreadId>> {
            let due = whats_due(&view, Expiry { days, bytes }, now_ms)?;
            Ok(due.into_iter().map(|(thread, _)| thread).collect())
        };
        let already = due(asked.from_days, asked.from_bytes)?;
        let wanted = due(asked.days, asked.bytes)?;
        let threads = wanted.difference(&already).count();
        Ok(Expiring { threads })
    })
}

fn whats_due(view: &View, expiry: Expiry, now_ms: u64) -> Result<Vec<(ThreadId, Expires)>> {
    let rules = Rules {
        stays_ms: expiry.stays_ms(),
        most_bytes: expiry.bytes,
    };
    let mut on_each: BTreeMap<DeviceId, Vec<_>> = BTreeMap::new();
    for (thread, listed) in &view.index().threads {
        let seen = AsArchived::of(&listed.summary);
        if let Some(seen) = seen.filter(|_| !goes_on(view, *thread)) {
            let its = on_each.entry(listed.worker).or_default();
            its.push((*thread, seen));
        }
    }
    let mut due = vec![];
    for (on, archived) in on_each {
        let sizes = match rules.most_bytes {
            Some(_) => sizes_on(view, on)?,
            None => BTreeMap::new(),
        };
        let archived = archived.into_iter().map(|(thread, seen)| {
            let bytes = sizes.get(&thread).map_or(0, Taken::record_bytes);
            (thread, seen, bytes)
        });
        let goes = what_expires(archived, rules, now_ms).into_iter();
        due.extend(goes.map(|(thread, seen)| (thread, Expires { on, seen })));
    }
    Ok(due)
}

async fn expires(gateway: &Gateway, thread: ThreadId, its: Expires) -> Result<bool> {
    let what = ThreadCommand::ExpireByItself {
        archived_at_ms: its.seen.archived_at_ms,
        last_active_ms: its.seen.last_active_ms,
    };
    let what = order::Thread::new(thread, what).into();
    match gateway.reaches(None, its.on, what, EXPIRES_WITHIN).await {
        Reached::Answered(Ok(told)) => {
            let expired = read::<ThreadCommand>(told)?;
            let expired_at_ms = expired.and_then(|its| its.expired_at_ms);
            has_expired(gateway, thread, its.on, expired_at_ms)?;
            Ok(true)
        }
        Reached::Answered(Err(GatewayError::Worker(error))) => {
            tracing::info!(%thread, "exception.message" = %error, "a thread doesn't expire yet");
            gateway.with(|core| expires_later(&mut core.view(), thread));
            Ok(true)
        }
        Reached::Answered(Err(_)) | Reached::Not | Reached::Lost => Ok(false),
    }
}
