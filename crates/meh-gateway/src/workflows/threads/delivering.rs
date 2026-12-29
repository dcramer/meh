use super::{
    sending::{
        GIVES_UP_AFTER, can_run_goal_command, check_reply, hears_once, is_restarting, knows_edits,
    },
    starting::{can_start, starts_it},
    worker_reports::asks_again,
};
use crate::{
    Core, Gateway, GatewayError, Keep, Result, Step, View, While,
    base::work::{Did, Failed, Next},
    components::threads::{self, schedule_job_after_hello},
    shared::api::{Reached, may_go_on, where_it_runs},
};
use meh_daemon_common::blob_extraction::inline_blobs;
use meh_link::{
    api::{
        HeldAnswer, NotSent, ThreadCommand,
        background_jobs::{JobKey, JobKind},
        gateway_rpc,
        threads::HeldMessage,
    },
    rpc::RpcErrorKind,
};
use meh_proto::{
    content::Block,
    id::{BlobId, DeviceId, EditId, MessageId, ThreadId},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    convert::Infallible,
};

pub fn follow(view: &mut View) {
    for thread in threads::threads_needing_delivery(view) {
        delivers(view, thread);
    }
}

pub fn starts_what_waits(view: &mut View) {
    for thread in threads::all_starting(view) {
        delivers(view, thread);
    }
}

pub fn delivers_there(view: &mut View, on: DeviceId) {
    starts_what_waits(view);
    for thread in threads::threads_needing_delivery(view) {
        if where_it_runs(view, thread).is_ok_and(|its| its == on) {
            delivers(view, thread);
        }
    }
}

pub fn delivers(view: &mut View, thread: ThreadId) {
    if threads::is_starting(view, thread) {
        if can_start(view, thread) {
            let key = JobKey::new(JobKind::HeldMessages, thread.to_string());
            threads::schedule_job(view, key, move |gateway| delivers_all(gateway, thread));
        }
        return;
    }
    let Ok(on) = where_it_runs(view, thread) else {
        return;
    };
    let needs_pause_sync =
        threads::next_pause_sync(view, thread).is_some() && knows_edits(view, on);
    let is_off = may_go_on(view, thread).is_err();
    let first = match is_off {
        true => view.index().first_in_line(thread).cloned(),
        false => threads::next_ready_message(view, thread),
    };
    if needs_pause_sync || first.is_some() || threads::has_answers(view, thread) {
        let key = JobKey::new(JobKind::HeldMessages, thread.to_string());
        let does = move |gateway| delivers_all(gateway, thread);
        match is_off {
            true => threads::schedule_job(view, key, does),
            false => schedule_job_after_hello(view, key, on, does),
        }
    }
}

enum Told {
    Did,
    Not(NotSent),
    Away,
    Lost,
}

pub(super) fn for_good(error: &GatewayError) -> Option<NotSent> {
    let GatewayError::Worker(failure) = error else {
        return None;
    };
    Some(match failure.kind {
        RpcErrorKind::Archived => NotSent::Archived,
        RpcErrorKind::Asked => NotSent::Asked,
        RpcErrorKind::Taken => NotSent::Taken,
        RpcErrorKind::MovedOn => NotSent::MovedOn,
        RpcErrorKind::Unreachable
        | RpcErrorKind::TimedOut
        | RpcErrorKind::NotYet
        | RpcErrorKind::TooOld
        | RpcErrorKind::NoThread
        | RpcErrorKind::Gone => return None,
        RpcErrorKind::NotARepository
        | RpcErrorKind::NoModel
        | RpcErrorKind::NoMessage
        | RpcErrorKind::NoPreview
        | RpcErrorKind::Expired
        | RpcErrorKind::Other => match failure.words.trim() {
            "" => NotSent::Refused("Couldn't send this message".into()),
            words => NotSent::Refused(words.into()),
        },
    })
}

fn available_worker(view: &View, thread: ThreadId) -> Option<DeviceId> {
    let on = where_it_runs(view, thread).ok()?;
    (view.has_said_hello(on) && !is_restarting(view, on)).then_some(on)
}

fn next(
    core: &mut Core,
    thread: ThreadId,
    message_to_reconcile: Option<MessageId>,
) -> Result<Option<Goes>> {
    let view = core.view();
    let refused = may_go_on(&view, thread).err();
    let refused = refused.and_then(|off| for_good(&off));
    if let Some((why, its)) = refused.zip(view.index().first_in_line(thread).cloned()) {
        core.save(While::ItMoves, Keep::ForSure, |step| {
            threads::mark_not_sent(step, &its, why)
        })?;
        return next(core, thread, message_to_reconcile);
    }
    let Some(on) = available_worker(&view, thread) else {
        return Ok(None);
    };
    let (pauses, hears_once) = (knows_edits(&view, on), hears_once(&view, on));
    let goes = |its, attached, what, send_reply_to| {
        let goes = Goes {
            its,
            send_reply_to,
            attached,
            what,
            on,
            pauses,
            hears_once,
        };
        Ok(Some(goes))
    };
    if let Some(its) =
        message_to_reconcile.and_then(|id| threads::queued_message(&view, thread, id))
    {
        let attached = threads::load_attachments(&view, &its).unwrap_or_default();
        let reply_to = its.reply_to.clone();
        return goes(its, attached, Goal::Changes, reply_to);
    }
    if let Some(its) = threads::next_pause_sync(&view, thread).filter(|_| pauses) {
        let reply_to = its.reply_to.clone();
        return goes(its, BTreeMap::new(), Goal::Pauses, reply_to);
    }
    let Some(its) = threads::next_ready_message(&view, thread) else {
        return Ok(None);
    };
    let summary = &view.index().threads[&thread].summary;
    let is_older = |archived_at_ms| its.at_ms <= archived_at_ms;
    let was_archived_since =
        summary.archived.is_some() && summary.archived_at_ms.is_none_or(is_older);
    let mut send_reply_to = its.reply_to.clone();
    let can_run = |reply_to: &mut Option<meh_proto::event::ReplyTo>| {
        can_run_goal_command(view.index(), on, &its.content, its.from.as_ref())
            .and_then(|()| check_reply(view.index(), on, reply_to))
    };
    let attached = match threads::load_attachments(&view, &its) {
        _ if its.from.is_some() && was_archived_since => Err(NotSent::Archived),
        Some(_) if let Err(why) = can_run(&mut send_reply_to) => Err(NotSent::Refused(why.words)),
        Some(attached) => Ok(attached),
        None => Err(cant_be_read()),
    };
    match attached {
        Ok(attached) => goes(its, attached, Goal::Sends, send_reply_to),
        Err(why) => {
            core.save(While::ItMoves, Keep::ForSure, |step| {
                threads::mark_not_sent(step, &its, why)
            })?;
            next(core, thread, None)
        }
    }
}

pub(super) fn cant_be_read() -> NotSent {
    NotSent::Refused("What's attached can't be read".into())
}

#[derive(Clone, Copy, PartialEq)]
enum Goal {
    Sends,
    Changes,
    Pauses,
}

struct Goes {
    its: HeldMessage,
    send_reply_to: Option<meh_proto::event::ReplyTo>,
    attached: BTreeMap<BlobId, Vec<u8>>,
    what: Goal,
    on: DeviceId,
    pauses: bool,
    hears_once: bool,
}

async fn tells(
    gateway: &Gateway,
    (thread, on): (ThreadId, DeviceId),
    by: Option<DeviceId>,
    command: ThreadCommand,
) -> std::result::Result<Told, Failed> {
    let what = gateway_rpc::Thread::new(thread, command).into();
    let reached = gateway.reaches(by, on, what, GIVES_UP_AFTER).await;
    Ok(match reached {
        Reached::Not => Told::Away,
        Reached::Lost => Told::Lost,
        Reached::Answered(Ok(_)) => Told::Did,
        Reached::Answered(Err(_)) if gateway.with(|core| is_restarting(&core.view(), on)) => {
            Told::Away
        }
        Reached::Answered(Err(gone)) if threads::is_thread_missing(&gone) => Told::Did,
        Reached::Answered(Err(error)) => match for_good(&error) {
            Some(why) => Told::Not(why),
            None => return Err(error.into()),
        },
    })
}

pub(super) fn whole(its: &HeldMessage, attached: &BTreeMap<BlobId, Vec<u8>>) -> Vec<Block> {
    let mut content = its.content.clone();
    let Ok(()) = inline_blobs(&mut content, |id| {
        Ok::<_, Infallible>(attached.get(&id).cloned())
    });
    content
}

impl Goes {
    fn content(&self) -> Vec<Block> {
        whole(&self.its, &self.attached)
    }

    fn at(&self) -> (ThreadId, DeviceId) {
        (self.its.thread, self.on)
    }

    async fn sends_it(&self, gateway: &Gateway) -> std::result::Result<Told, Failed> {
        let its = &self.its;
        let own = || gateway.with(|core| core.view().own());
        let by = its.by.or_else(|| its.from.is_none().then(own));
        let send = ThreadCommand::Send {
            id: Some(its.id),
            content: self.content(),
            from: its.from.clone(),
            seen: its.by.and(its.seen),
            saw: its.saw.clone(),
            reply_to: self.send_reply_to.clone(),
        };
        tells(gateway, self.at(), by, send).await
    }

    async fn changes_it(&self, gateway: &Gateway) -> std::result::Result<Told, Failed> {
        let its = &self.its;
        if !its.is_reworded {
            return self.pauses_it(gateway, &its.paused_there).await;
        }
        let edit = ThreadCommand::Edit {
            message: its.id,
            content: self.content(),
            edit: None,
        };
        match tells(gateway, self.at(), its.by, edit).await? {
            Told::Did => self.pauses_it(gateway, &BTreeSet::new()).await,
            told => Ok(told),
        }
    }

    async fn pauses_it(
        &self,
        gateway: &Gateway,
        before: &BTreeSet<EditId>,
    ) -> std::result::Result<Told, Failed> {
        let (message, now) = (self.its.id, &self.its.edits);
        let begun = now.difference(before).map(|edit| ThreadCommand::BeginEdit {
            message,
            edit: *edit,
        });
        let left = before.difference(now).map(|edit| ThreadCommand::LeaveEdit {
            message,
            edit: *edit,
        });
        for command in begun.chain(left).filter(|_| self.pauses) {
            let told = tells(gateway, self.at(), self.its.by, command).await?;
            if let Told::Away | Told::Lost = told {
                return Ok(Told::Away);
            }
        }
        Ok(Told::Did)
    }
}

struct Answers {
    its: HeldAnswer,
    on: DeviceId,
    hears_once: bool,
}

fn next_answer(core: &mut Core, thread: ThreadId) -> Result<Option<Answers>> {
    let view = core.view();
    if let Err(off) = may_go_on(&view, thread) {
        let all = threads::waiting_answers(view.index(), thread).to_vec();
        for its in all {
            core.save(While::ItMoves, Keep::ForSure, |step| {
                threads::answer_was_refused(step, thread, &its, for_good(&off))
            })?;
        }
        return Ok(None);
    }
    let Some(on) = available_worker(&view, thread) else {
        return Ok(None);
    };
    if threads::has_blocking_changes(&view, thread) {
        return Ok(None);
    }
    let hears_once = hears_once(&view, on);
    let index = view.index();
    let all = threads::waiting_answers(index, thread).to_vec();
    let (may_go, may_not): (Vec<_>, Vec<_>) =
        all.into_iter().partition(|its| threads::may_go(index, its));
    for its in may_not {
        core.save(While::ItMoves, Keep::ForSure, |step| {
            threads::answer_was_refused(step, thread, &its, None)
        })?;
    }
    let its = may_go.into_iter().next();
    Ok(its.map(|its| Answers {
        its,
        on,
        hears_once,
    }))
}

async fn answers_all(gateway: &Gateway, thread: ThreadId) -> std::result::Result<bool, Failed> {
    while let Some(next) = gateway.with(|core| next_answer(core, thread))? {
        let its = next.its;
        let command = ThreadCommand::Answer {
            question: its.question,
            answer: its.answer.clone(),
        };
        let why = match tells(gateway, (thread, next.on), Some(its.by), command).await? {
            Told::Did => None,
            Told::Not(why) => Some(why),
            Told::Lost if !next.hears_once => Some(NotSent::Refused("It may have arrived".into())),
            Told::Away | Told::Lost => return Ok(false),
        };
        let ends = |step: &mut Step| match why {
            Some(why) => threads::answer_was_refused(step, thread, &its, Some(why)),
            None => threads::answer_is_over(step, thread, &its),
        };
        gateway.with(|core| core.save(While::ItMoves, Keep::ForSure, ends))?;
    }
    gateway.with(|core| asks_again(core, thread))?;
    Ok(true)
}

async fn delivers_all(gateway: Gateway, thread: ThreadId) -> Did {
    if !starts_it(&gateway, thread).await? || !answers_all(&gateway, thread).await? {
        return Ok(Next::Never);
    }
    let mut message_to_reconcile = None;
    while let Some(goes) = gateway.with(|core| next(core, thread, message_to_reconcile))? {
        let told = match goes.what {
            Goal::Sends => goes.sends_it(&gateway).await?,
            Goal::Changes => goes.changes_it(&gateway).await?,
            Goal::Pauses => goes.pauses_it(&gateway, &goes.its.paused_there).await?,
        };
        let Goes {
            its,
            what,
            hears_once,
            ..
        } = goes;
        let reconcile_if_still_queued = what != Goal::Pauses && matches!(told, Told::Did);
        message_to_reconcile = reconcile_if_still_queued.then_some(its.id);
        let may_have_arrived = its.from.is_some() && what == Goal::Sends && !hears_once;
        let told = match told {
            Told::Lost if may_have_arrived => {
                Told::Not(NotSent::Refused("It may have arrived".into()))
            }
            Told::Away | Told::Lost => return Ok(Next::Never),
            told => told,
        };
        let ends = |step: &mut Step| match (told, what) {
            (Told::Did, Goal::Pauses) => threads::record_pause_sync(step, &its),
            (Told::Did, Goal::Sends) if its.is_reworded && hears_once => Ok(()),
            (Told::Did, _) => threads::settle_delivery(step, &its),
            (Told::Not(why), _) => threads::mark_not_sent(step, &its, why),
            (Told::Away | Told::Lost, _) => Ok(()),
        };
        gateway.with(|core| core.save(While::ItMoves, Keep::ForSure, ends))?;
    }
    Ok(Next::Never)
}
