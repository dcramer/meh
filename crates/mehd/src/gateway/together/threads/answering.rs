use super::{
    delivering, reported,
    sending::{GIVES_UP_AFTER, hears_once, is_restarting, notes},
};
use crate::{
    gateway::{
        Core, Gateway, GatewayError, Keep, Result, View, While,
        components::{notifications, threads},
        shared::{
            access::Caller,
            api::{Reached, where_it_runs},
        },
    },
    now_ms,
    worker::WorkerError,
};
use meh_link::{
    answer::Failure,
    api::{
        HeldAnswer, What, order,
        threads::{AnswerQuestion, AsksAThread as _},
    },
};
use meh_proto::id::DeviceId;

pub async fn answer_question(
    gateway: Gateway,
    caller: Caller,
    asked: AnswerQuestion,
) -> Result<()> {
    let thread = asked.thread;
    let goes = gateway.with(|core| {
        let view = core.view();
        let device = where_it_runs(&view, thread)?;
        let goes = Goes {
            device,
            hears_once: hears_once(&view, device),
            is_restarting: is_restarting(&view, device),
            is_typed: is_typed(&view, &asked),
        };
        Result::Ok((!is_held(&view, &asked)?).then_some(goes))
    })?;
    let Some(goes) = goes else {
        return Ok(());
    };
    let what: What = order::Thread::new(thread, asked.clone().command()).into();
    notes(&gateway, &caller, goes.device, &what)?;
    let reached = match goes.is_restarting {
        true => Reached::Not,
        false => {
            let by = Some(caller.device());
            gateway.reaches(by, goes.device, what, GIVES_UP_AFTER).await
        }
    };
    gateway.with(|core| {
        let may_be_there = match reached {
            Reached::Not => false,
            Reached::Lost | Reached::Answered(Err(GatewayError::TooSlow(_))) => true,
            Reached::Answered(Err(_)) if is_restarting(&core.view(), goes.device) => false,
            Reached::Answered(told) => return told.map(drop),
        };
        if may_be_there && !goes.hears_once {
            let name = core.view().index().state.device_name(goes.device);
            return Err(GatewayError::CutOff(name));
        }
        holds(core, &caller, asked, goes.is_typed, may_be_there)
    })
}

struct Goes {
    device: DeviceId,
    hears_once: bool,
    is_restarting: bool,
    is_typed: bool,
}

fn is_typed(view: &View, asked: &AnswerQuestion) -> bool {
    let its = view.index().threads.get(&asked.thread);
    its.is_none_or(|its| !its.summary.choices.contains(&asked.answer))
}

fn is_held(view: &View, asked: &AnswerQuestion) -> Result<bool> {
    let index = view.index();
    let mut all = threads::waiting_answers(index, asked.thread).iter();
    let held = all.find(|its| its.question == asked.question && threads::may_go(index, its));
    match held {
        Some(its) if its.answer.trim() == asked.answer.trim() => Ok(true),
        Some(_) => Err(Failure::from(WorkerError::NoQuestion).into()),
        None => Ok(false),
    }
}

fn holds(
    core: &mut Core,
    caller: &Caller,
    asked: AnswerQuestion,
    is_typed: bool,
    may_be_there: bool,
) -> Result<()> {
    if is_held(&core.view(), &asked)? {
        return Ok(());
    }
    let AnswerQuestion {
        thread,
        question,
        answer,
    } = asked;
    let view = core.view();
    where_it_runs(&view, thread)?;
    let summary = &view.index().threads[&thread].summary;
    if summary.question != Some(question) && !may_be_there {
        return Err(Failure::from(WorkerError::NoQuestion).into());
    }
    let held = HeldAnswer {
        question,
        is_typed,
        answer,
        by: caller.device(),
        at_ms: now_ms(),
    };
    let turned = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        let turned = threads::hold_answer(step, thread, held)?;
        if let Some(its) = &turned {
            notifications::thread_changed(step, thread, Some(&its.before), &its.now)?;
        }
        Ok(turned)
    })?;
    if let Some(its) = turned {
        reported::has_changed(core, thread, Some(&its.before), &its.now);
    }
    delivering::delivers(&mut core.view(), thread);
    Ok(())
}
