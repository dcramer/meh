use super::sending::{GIVES_UP_AFTER, is_restarting};
use crate::gateway::{
    Core, Gateway, GatewayError, Keep, View, While,
    base::work::{Did, Next},
    components::threads,
};
use meh_link::{
    answer::FailureKind,
    api::{ThreadCommand, order, threads::HeldMessage, work::Kind},
};
use meh_proto::id::DeviceId;

pub fn delivers_there(view: &mut View, on: DeviceId) {
    if threads::next_for_worker(view, on).is_some() {
        threads::hears_it(view, Kind::HeldMessages, on, delivers);
    }
}

fn for_good(error: &GatewayError) -> Option<String> {
    let GatewayError::Worker(failure) = error else {
        return None;
    };
    Some(match failure.kind {
        FailureKind::Archived => "This thread was archived.".into(),
        FailureKind::Asked => "There's a question first.".into(),
        FailureKind::MovedOn => "There's a newer message.".into(),
        FailureKind::Unreachable
        | FailureKind::TimedOut
        | FailureKind::TooOld
        | FailureKind::NoThread
        | FailureKind::Gone => return None,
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

async fn delivers(gateway: Gateway, on: DeviceId) -> Did {
    let next = |core: &mut Core| {
        let view = core.view();
        let next = threads::next_for_worker(&view, on);
        next.filter(|_| view.is_linked(on) && !is_restarting(&view, on))
    };
    while let Some(message) = gateway.with(next) {
        let HeldMessage {
            id,
            thread,
            content,
            seen,
            ..
        } = message;
        let command = ThreadCommand::Send {
            id: Some(id),
            content,
            from: None,
            seen,
        };
        let what = order::Thread::new(thread, command).into();
        let told = gateway.ask_device(None, on, None, what, GIVES_UP_AFTER);
        let why_not = match told.await {
            Ok(_) => None,
            Err(error) if error.is_off() => return Ok(Next::Never),
            Err(_) if gateway.with(|core| is_restarting(&core.view(), on)) => {
                return Ok(Next::Never);
            }
            Err(gone) if threads::has_no_such_thread(&gone) => None,
            Err(error) => match for_good(&error) {
                Some(why) => Some(why),
                None => return Err(error.into()),
            },
        };
        gateway.with(|core| {
            core.save(While::ItMoves, Keep::ForSure, |step| match why_not {
                None => threads::delivered(step, thread, id),
                Some(why) => threads::refused(step, thread, id, why),
            })
        })?;
    }
    Ok(Next::Never)
}
