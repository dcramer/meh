use super::sending::sends;
use crate::gateway::{
    Gateway, GatewayError, Keep, View, While,
    base::work::{Did, Every, Job, Next},
    components::threads,
};
use meh_link::{
    answer::{Failure, FailureKind},
    api::{
        ThreadCommand,
        work::{Key, Kind},
    },
};
use meh_proto::id::DeviceId;
use std::{collections::BTreeSet, time::Duration};

const LONGEST_DELIVERY: Duration = Duration::from_secs(30 * 60);

fn key(worker: DeviceId) -> Key {
    Key::new(Kind::HeldMessages, worker.to_string())
}

pub fn follow(view: &mut View) {
    let workers = threads::workers_waiting(view);
    let wanted: BTreeSet<_> = workers
        .into_iter()
        .filter(|worker| view.is_linked(*worker))
        .map(key)
        .collect();
    view.work(|work| {
        work.keep_only(Kind::HeldMessages, &wanted);
        for key in wanted {
            let job = Job {
                key,
                every: Every::ONLY_WHEN_ASKED,
                last_ms: None,
                limit: LONGEST_DELIVERY,
                is_shown: false,
            };
            work.want(job, deliver);
        }
    });
}

pub fn poke(view: &mut View, worker: DeviceId) {
    follow(view);
    if view.is_linked(worker) && threads::next_for_worker(view, worker).is_some() {
        view.work(|work| work.again(&key(worker)));
    }
}

fn permanent_reason(failure: &Failure) -> Option<String> {
    Some(match failure.kind {
        FailureKind::Archived => "This thread was archived.".into(),
        FailureKind::Asked => "There's a question first.".into(),
        FailureKind::MovedOn => "There's a newer message.".into(),
        FailureKind::Unreachable | FailureKind::TimedOut | FailureKind::TooOld => return None,
        FailureKind::NoThread | FailureKind::Gone => return None,
        FailureKind::NotARepository
        | FailureKind::NoModel
        | FailureKind::NoMessage
        | FailureKind::Taken
        | FailureKind::Other => {
            let text = failure.words.trim();
            if text.is_empty() {
                "Couldn't send this message.".into()
            } else if text.ends_with('.') {
                text.to_owned()
            } else {
                format!("{text}.")
            }
        }
    })
}

async fn deliver(gateway: Gateway, which: String) -> Did {
    let Ok(worker) = which.parse::<DeviceId>() else {
        return Ok(Next::Never);
    };
    loop {
        let next = gateway.with(|core| {
            let view = core.view();
            if !view.is_linked(worker) {
                return None;
            }
            threads::next_for_worker(&view, worker)
        });
        let Some(message) = next else {
            return Ok(Next::Never);
        };
        let command = ThreadCommand::Send {
            id: Some(message.id),
            content: message.content.clone(),
            from: None,
            seen: message.seen,
        };
        match sends(&gateway, None, message.thread, command, None).await {
            Ok(_) => {
                gateway.with(|core| {
                    core.save(While::ItMoves, Keep::ForSure, |step| {
                        threads::delivered(step, message.thread, message.id)
                    })
                })?;
            }
            Err(GatewayError::NoThread) => {
                gateway.with(|core| {
                    core.save(While::ItMoves, Keep::ForSure, |step| {
                        threads::delivered(step, message.thread, message.id)
                    })
                })?;
            }
            Err(GatewayError::Worker(failure))
                if matches!(failure.kind, FailureKind::NoThread | FailureKind::Gone) =>
            {
                gateway.with(|core| {
                    core.save(While::ItMoves, Keep::ForSure, |step| {
                        threads::delivered(step, message.thread, message.id)
                    })
                })?;
            }
            Err(GatewayError::Worker(failure)) if permanent_reason(&failure).is_some() => {
                let why = permanent_reason(&failure).unwrap_or_default();
                gateway.with(|core| {
                    core.save(While::ItMoves, Keep::ForSure, |step| {
                        threads::refused(step, message.thread, message.id, why)
                    })
                })?;
            }
            Err(GatewayError::Offline(_)) => {
                return Ok(Next::Never);
            }
            Err(error) => {
                return Err(error.into());
            }
        }
    }
}
