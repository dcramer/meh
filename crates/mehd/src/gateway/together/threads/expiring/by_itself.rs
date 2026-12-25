use super::{super::reported::is_gone, EXPIRES_WITHIN, goes_on, has_expired};
use crate::{
    gateway::{
        Core, Gateway, GatewayError, Keep, Result, View, While,
        base::work::{Did, Every, Job, Next},
        components::{
            devices::measured::sizes_on,
            threads::{
                Goes, Seen, didnt_start, each_with_all_below, goes_later, has_copies,
                have_some_below, is_due_for_long,
            },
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
use meh_thread::{AsArchived, Rules, expired_long_ago, what_expires};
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
        let answers = goes(&gateway, thread, its).await?;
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
) -> Result<Option<(ThreadId, Goes)>> {
    let mut view = core.view();
    let due = whats_due(&view, view.index().state.advanced.expiry(), now_ms)?;
    let due = is_due_for_long(&mut view, due, at);
    let above = have_some_below(&view);
    let may_go = |(thread, its): &(ThreadId, Goes)| {
        let has_room = asked.get(&its.on).is_none_or(|asked| *asked < MOST_ON_ONE);
        let is_deleted = matches!(its.seen, Seen::Expired(_));
        let keeps_its_family = !is_deleted || !above.contains(thread);
        has_room && keeps_its_family && view.has_said_hello(its.on)
    };
    Ok(due.into_iter().find(may_go))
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
        let already = all_that_goes(&view, already, now_ms)?;
        let wanted = all_that_goes(&view, wanted, now_ms)?;
        let threads = wanted.difference(&already).count();
        Ok(Expiring { threads })
    })
}

fn all_that_goes(view: &View, expiry: Expiry, now_ms: u64) -> Result<BTreeSet<ThreadId>> {
    let due = whats_due(view, expiry, now_ms)?.into_iter();
    let (deleted, expire): (Vec<_>, Vec<_>) =
        due.partition(|(_, its)| matches!(its.seen, Seen::Expired(_)));
    let deleted: BTreeSet<_> = deleted.into_iter().map(|(thread, _)| thread).collect();
    let families = each_with_all_below(view, deleted.iter().copied()).into_iter();
    let whole = families.filter(|(_, all)| all.iter().all(|(id, _)| deleted.contains(id)));
    let whole = whole.map(|(thread, _)| thread);
    Ok(expire
        .into_iter()
        .map(|(thread, _)| thread)
        .chain(whole)
        .collect())
}

fn whats_due(view: &View, expiry: Expiry, now_ms: u64) -> Result<Vec<(ThreadId, Goes)>> {
    let rules = Rules {
        stays_ms: expiry.stays_ms(),
        most_bytes: expiry.bytes,
    };
    let (mut due, mut on_each) = (vec![], BTreeMap::<DeviceId, Vec<_>>::new());
    for (thread, listed) in &view.index().threads {
        let (on, summary) = (listed.worker, &listed.summary);
        let archived = AsArchived::of(summary);
        let expired = expired_long_ago(summary, expiry.expired_stays_ms(), now_ms);
        if archived.is_none() && expired.is_none() || goes_on(view, *thread) {
            continue;
        }
        if let Some(seen) = archived {
            on_each.entry(on).or_default().push((*thread, seen));
        }
        if let Some(seen) = expired.filter(|_| !has_copies(view, *thread)) {
            let seen = Seen::Expired(seen);
            due.push((*thread, Goes { on, seen }));
        }
    }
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
        due.extend(goes.map(|(thread, seen)| {
            let seen = Seen::Archived(seen);
            (thread, Goes { on, seen })
        }));
    }
    Ok(due)
}

async fn goes(gateway: &Gateway, thread: ThreadId, its: Goes) -> Result<bool> {
    let what = match its.seen {
        Seen::Archived(seen) => ThreadCommand::ExpireByItself {
            archived_at_ms: seen.archived_at_ms,
            last_active_ms: seen.last_active_ms,
        },
        Seen::Expired(seen) => ThreadCommand::DeleteByItself {
            expired_at_ms: seen.expired_at_ms,
            last_active_ms: seen.last_active_ms,
        },
    };
    let what = order::Thread::new(thread, what).into();
    match gateway.reaches(None, its.on, what, EXPIRES_WITHIN).await {
        Reached::Answered(Ok(told)) => {
            let told = read::<ThreadCommand>(told)?;
            match its.seen {
                Seen::Archived(_) => {
                    let expired_at_ms = told.and_then(|its| its.expired_at_ms);
                    has_expired(gateway, thread, its.on, expired_at_ms)?;
                }
                Seen::Expired(_) => gateway.with(|core| {
                    is_gone(core, its.on, thread)?;
                    core.save(While::ItMoves, Keep::ForSure, |step| {
                        didnt_start(step, thread)
                    })
                })?,
            }
            Ok(true)
        }
        Reached::Answered(Err(GatewayError::Worker(error))) => {
            tracing::info!(%thread, "exception.message" = %error, "a thread doesn't expire or go yet");
            gateway.with(|core| goes_later(&mut core.view(), thread));
            Ok(true)
        }
        Reached::Answered(Err(_)) | Reached::Not | Reached::Lost => Ok(false),
    }
}
