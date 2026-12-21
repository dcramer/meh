use super::sending::{GIVES_UP_AFTER, hears_once, is_restarting, knows_edits};
use crate::gateway::{
    Core, Gateway, GatewayError, Keep, Step, View, While,
    base::work::{Did, Failed, Next},
    components::threads::{self, wakes},
    shared::api::{Reached, where_it_runs},
};
use meh_link::{
    answer::FailureKind,
    api::{
        NotSent, ThreadCommand, order,
        threads::HeldMessage,
        work::{Key, Kind},
    },
};
use meh_proto::id::{DeviceId, EditId, MessageId, ThreadId};
use std::collections::BTreeSet;

pub fn follow(view: &mut View) {
    for thread in threads::with_held(view) {
        delivers(view, thread);
    }
}

pub fn delivers_there(view: &mut View, on: DeviceId) {
    for thread in threads::with_held(view) {
        if where_it_runs(view, thread).is_ok_and(|its| its == on) {
            delivers(view, thread);
        }
    }
}

pub fn delivers(view: &mut View, thread: ThreadId) {
    let Ok(on) = where_it_runs(view, thread) else {
        return;
    };
    let is_paused = threads::next_to_pause(view, thread).is_some() && knows_edits(view, on);
    if is_paused || threads::next_to_go(view, thread).is_some() {
        let key = Key::new(Kind::HeldMessages, thread.to_string());
        wakes(view, key, on, move |gateway| delivers_all(gateway, thread));
    }
}

enum Told {
    Did,
    Not(NotSent),
    Away,
}

fn for_good(error: &GatewayError) -> Option<NotSent> {
    let GatewayError::Worker(failure) = error else {
        return None;
    };
    Some(match failure.kind {
        FailureKind::Archived => NotSent::Archived,
        FailureKind::Asked => NotSent::Asked,
        FailureKind::Taken => NotSent::Taken,
        FailureKind::MovedOn => NotSent::MovedOn,
        FailureKind::Unreachable
        | FailureKind::TimedOut
        | FailureKind::TooOld
        | FailureKind::NoThread
        | FailureKind::Gone => return None,
        FailureKind::NotARepository
        | FailureKind::NoModel
        | FailureKind::NoMessage
        | FailureKind::Other => match failure.words.trim() {
            "" => NotSent::Refused("Couldn't send this message".into()),
            words => NotSent::Refused(words.into()),
        },
    })
}

fn next(core: &mut Core, thread: ThreadId, there: Option<MessageId>) -> Option<Goes> {
    let view = core.view();
    let on = where_it_runs(&view, thread).ok()?;
    if !view.is_linked(on) || is_restarting(&view, on) {
        return None;
    }
    let (pauses, hears_once) = (knows_edits(&view, on), hears_once(&view, on));
    let goes = |its, what| {
        let goes = Goes {
            its,
            what,
            on,
            pauses,
            hears_once,
        };
        Some(goes)
    };
    if let Some(its) = there.and_then(|id| threads::held(&view, thread, id)) {
        return goes(its, Goal::Changes);
    }
    if let Some(its) = threads::next_to_pause(&view, thread).filter(|_| pauses) {
        return goes(its, Goal::Pauses);
    }
    let its = threads::next_to_go(&view, thread)?;
    goes(its, Goal::Sends)
}

#[derive(Clone, Copy, PartialEq)]
enum Goal {
    Sends,
    Changes,
    Pauses,
}

struct Goes {
    its: HeldMessage,
    what: Goal,
    on: DeviceId,
    pauses: bool,
    hears_once: bool,
}

impl Goes {
    async fn tells(
        &self,
        gateway: &Gateway,
        by: Option<DeviceId>,
        command: ThreadCommand,
    ) -> std::result::Result<Told, Failed> {
        let what = order::Thread::new(self.its.thread, command).into();
        let reached = gateway.reaches(by, self.on, what, GIVES_UP_AFTER).await;
        Ok(match reached {
            Reached::Not | Reached::Lost => Told::Away,
            Reached::Answered(Ok(_)) => Told::Did,
            Reached::Answered(Err(_))
                if gateway.with(|core| is_restarting(&core.view(), self.on)) =>
            {
                Told::Away
            }
            Reached::Answered(Err(gone)) if threads::has_no_such_thread(&gone) => Told::Did,
            Reached::Answered(Err(error)) => match for_good(&error) {
                Some(why) => Told::Not(why),
                None => return Err(error.into()),
            },
        })
    }

    async fn sends_it(&self, gateway: &Gateway) -> std::result::Result<Told, Failed> {
        let its = &self.its;
        let by = its.by;
        let by = by.unwrap_or_else(|| gateway.with(|core| core.view().own()));
        let send = ThreadCommand::Send {
            id: Some(its.id),
            content: its.content.clone(),
            from: None,
            seen: its.by.and(its.seen),
            saw: its.saw.clone(),
        };
        self.tells(gateway, Some(by), send).await
    }

    async fn changes_it(&self, gateway: &Gateway) -> std::result::Result<Told, Failed> {
        let its = &self.its;
        if !its.is_reworded {
            return self.pauses_it(gateway, &its.paused_there).await;
        }
        let edit = ThreadCommand::Edit {
            message: its.id,
            content: its.content.clone(),
            edit: None,
        };
        match self.tells(gateway, its.by, edit).await? {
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
            if let Told::Away = self.tells(gateway, self.its.by, command).await? {
                return Ok(Told::Away);
            }
        }
        Ok(Told::Did)
    }
}

async fn delivers_all(gateway: Gateway, thread: ThreadId) -> Did {
    let mut there = None;
    while let Some(goes) = gateway.with(|core| next(core, thread, there)) {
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
        let is_there = what != Goal::Pauses && matches!(told, Told::Did);
        there = is_there.then_some(its.id);
        if let Told::Away = told {
            return Ok(Next::Never);
        }
        let ends = |step: &mut Step| match (told, what) {
            (Told::Did, Goal::Pauses) => threads::is_paused(step, &its),
            (Told::Did, Goal::Sends) if its.is_reworded && hears_once => Ok(()),
            (Told::Did, _) => threads::is_as_wanted(step, &its),
            (Told::Not(why), _) => threads::was_refused(step, &its, why),
            (Told::Away, _) => Ok(()),
        };
        gateway.with(|core| core.save(While::ItMoves, Keep::ForSure, ends))?;
    }
    Ok(Next::Never)
}
