use super::{
    State,
    listing::{Listing, put},
    queued_messages::retain_refused_answer,
};
use crate::{
    GatewayError, Result, Step, View,
    base::stored_values::{ValueKind, set},
    shared::{access::is_in, threads::Turned},
};
use meh_link::{
    answer::Failure,
    api::{HeldAnswer, Index, Listed, News, NotSent},
};
use meh_proto::{
    event::EventKind,
    id::{DeviceId, ThreadId},
};

const MOST_FOR_A_THREAD: usize = 100;

pub fn waiting_answers(index: &Index, thread: ThreadId) -> &[HeldAnswer] {
    index.held_answers.get(&thread).map_or(&[], Vec::as_slice)
}

pub fn may_go(index: &Index, answer: &HeldAnswer) -> bool {
    is_in(&index.state, answer.by)
}

pub(super) fn shows(index: &Index, thread: ThreadId, listed: &mut Listed) {
    let asks = listed.summary.question;
    let answers = |its: &&HeldAnswer| asks == Some(its.question) && may_go(index, its);
    if let Some(its) = waiting_answers(index, thread).iter().find(answers) {
        is_answered(its, listed);
    }
}

pub fn has_answers(view: &View, thread: ThreadId) -> bool {
    let as_said = &view.mine::<State>().listing.as_said;
    as_said.contains_key(&thread) || !waiting_answers(view.index(), thread).is_empty()
}

pub fn is_as_said(view: &mut View, thread: ThreadId, listed: &Listed) {
    let waits = !waiting_answers(view.index(), thread).is_empty();
    let as_said = &mut view.mine_mut::<State>().listing.as_said;
    match waits {
        true => drop(as_said.insert(thread, listed.clone())),
        false => drop(as_said.remove(&thread)),
    }
}

pub(super) fn is_now_said_by(
    listing: &mut Listing,
    thread: ThreadId,
    device: DeviceId,
    its_own: Option<Listed>,
) {
    if let Some(said) = listing.as_said.get_mut(&thread) {
        *said = its_own.unwrap_or_else(|| said.clone());
        said.worker = device;
    }
}

pub fn was_last_said(view: &mut View, thread: ThreadId) -> Option<Listed> {
    if !waiting_answers(view.index(), thread).is_empty() {
        return None;
    }
    let said = view.mine_mut::<State>().listing.as_said.remove(&thread)?;
    let listed = view.index().threads.get(&thread)?;
    (said.worker == listed.worker).then_some(said)
}

fn is_answered(answer: &HeldAnswer, listed: &mut Listed) {
    let answered = EventKind::Answered {
        id: answer.question,
        answer: answer.answer.clone(),
        device: answer.by,
        queued: true,
        from: None,
    };
    listed.happens(vec![answered], answer.at_ms);
}

fn keeps(step: &mut Step, thread: ThreadId, answers: Vec<HeldAnswer>) -> Result<()> {
    let value = Some(&answers).filter(|all| !all.is_empty());
    set(step.tx(), ValueKind::HeldAnswer, &thread, value)?;
    step.show(News::HeldAnswers { thread, answers });
    Ok(())
}

pub fn hold_answer(
    step: &mut Step,
    thread: ThreadId,
    answer: HeldAnswer,
) -> Result<Option<Turned>> {
    let before = step.index().threads.get(&thread);
    let before = before.ok_or(GatewayError::NoThread)?.clone();
    let mut all = waiting_answers(step.index(), thread).to_vec();
    all.retain(|its| its.question != answer.question);
    if all.len() >= MOST_FOR_A_THREAD {
        return Err(Failure::from("too many answers wait for this thread already").into());
    }
    all.push(answer.clone());
    keeps(step, thread, all)?;
    if before.summary.question != Some(answer.question) {
        return Ok(None);
    }
    let mut now = before.clone();
    is_answered(&answer, &mut now);
    put(step, thread, now.clone())?;
    let said = before.clone();
    step.change(move |state: &mut State| {
        state.listing.as_said.insert(thread, said);
    });
    Ok(Some(Turned {
        thread,
        before: Some(before),
        now,
    }))
}

fn goes(step: &mut Step, thread: ThreadId, told: &HeldAnswer) -> Result<bool> {
    let mut all = waiting_answers(step.index(), thread).to_vec();
    let Some(at) = all.iter().position(|its| its == told) else {
        return Ok(false);
    };
    all.remove(at);
    keeps(step, thread, all)?;
    Ok(true)
}

pub fn answer_is_over(step: &mut Step, thread: ThreadId, told: &HeldAnswer) -> Result<()> {
    goes(step, thread, told)?;
    let question = told.question;
    step.change(move |state: &mut State| {
        let as_said = &mut state.listing.as_said;
        as_said.retain(|its, said| *its != thread || said.summary.question != Some(question));
    });
    Ok(())
}

pub fn answer_was_refused(
    step: &mut Step,
    thread: ThreadId,
    told: &HeldAnswer,
    why: Option<NotSent>,
) -> Result<()> {
    let is_held = goes(step, thread, told)?;
    match why.filter(|_| is_held && told.is_typed) {
        Some(why) => retain_refused_answer(step, thread, told, why),
        None => Ok(()),
    }
}

pub(super) fn forget_answers(step: &mut Step, thread: ThreadId) -> Result<()> {
    step.change(move |state: &mut State| {
        state.listing.as_said.remove(&thread);
    });
    match waiting_answers(step.index(), thread).is_empty() {
        true => Ok(()),
        false => keeps(step, thread, vec![]),
    }
}

fn each_by(
    step: &mut Step,
    devices: &[DeviceId],
    change: impl Fn(HeldAnswer) -> Option<HeldAnswer>,
) -> Result<()> {
    for (thread, all) in step.index().held_answers.clone() {
        let changes = |its: HeldAnswer| match devices.contains(&its.by) {
            true => change(its),
            false => Some(its),
        };
        let now: Vec<_> = all.iter().cloned().filter_map(changes).collect();
        if now != all {
            keeps(step, thread, now)?;
        }
    }
    Ok(())
}

pub(super) fn forget_those_by(step: &mut Step, devices: &[DeviceId]) -> Result<()> {
    each_by(step, devices, |_| None)
}

pub(super) fn replace_who_answered(step: &mut Step, old: DeviceId, new: DeviceId) -> Result<()> {
    each_by(step, &[old], |its| Some(HeldAnswer { by: new, ..its }))
}
