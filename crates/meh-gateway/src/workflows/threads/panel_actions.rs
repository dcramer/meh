use super::{
    archiving::{archives_there, comes_back_along},
    changing::changes_there,
    delivering,
    sending::is_too_old_to_send,
    threads_changed, worker_reports,
};
use crate::{
    Core, Keep, Result, Step, View,
    components::threads::{self, Changed, NewQueuedMessage},
    now_ms,
    shared::{
        access::Caller,
        account::refused,
        api::{isnt_expired, may_go_on, where_it_runs},
    },
};
use meh_extensions::Say;
use meh_link::{
    api::{Scope, StartThread, Starting, ThreadCommand, settings::Change},
    placement::{self, NOT_IN_A_PROJECT},
    rpc::RpcError,
    shared::Where,
};
use meh_proto::{
    content::Block,
    extension::{ExtensionMetadata, fits, may_note, name_of},
    id::{DeviceId, MessageId, ThreadId},
    thread::ThreadTarget,
};
use serde_json::Value;

pub const TOO_MUCH: &str = "that's more than an extension can keep about a thread";

enum Does {
    Sends(MessageId, NewQueuedMessage),
    Starts(Box<Starting>, MessageId, NewQueuedMessage),
    Notes(Changed),
    Chooses(Change),
}

fn written(by: DeviceId, text: String, seen: u64) -> Result<NewQueuedMessage> {
    if text.trim().is_empty() {
        return Err(refused("there's nothing in that message"));
    }
    Ok(NewQueuedMessage {
        by: Some(by),
        from: None,
        artifact: None,
        asked_by: None,
        content: vec![Block::text(text)],
        files: vec![],
        seen: Some(seen),
        saw_earlier: true,
        reply_to: None,
    })
}

fn starts_like(
    view: &View,
    thread: ThreadId,
    title: String,
    notes: ExtensionMetadata,
) -> Result<StartThread> {
    let index = view.index();
    let listed = &index.threads[&thread];
    let on = Where::Computer { id: listed.worker };
    let (target, profile) = (listed.target, listed.summary.profile);
    if target.space().is_some() {
        return Err(refused(NOT_IN_A_PROJECT));
    }
    let choice = listed.summary.choice.clone();
    let wanted = index.inherited_habitat(thread);
    let habitat = wanted.resolve_for(&index.state, target, listed.worker);
    let picked = placement::pick_in_or_wait_for_a_sign_in(
        index,
        (target, wanted),
        profile,
        Some(&choice.model),
        &on,
    );
    if let Some(why) = picked.err().filter(|why| !why.may_be_later()) {
        return Err(RpcError::from(why).into());
    }
    Ok(StartThread {
        id: ThreadId::made_at(now_ms()),
        on,
        target,
        profile,
        choice,
        content: vec![],
        parent: None,
        sender: None,
        artifact: None,
        title: Some(title),
        notes,
        message: None,
        may_wait: true,
        habitat: Some(habitat),
        prompt_source: None,
    })
}

fn wants(view: &View, caller: &Caller, (thread, by): (ThreadId, &str), say: Say) -> Result<Does> {
    let its = &view.index().threads[&thread];
    Ok(match say {
        Say::Send { text } => {
            is_too_old_to_send(view, thread)?;
            may_go_on(view, thread)?;
            let seen = threads::latest_seq(view.index(), thread);
            let written = written(caller.device(), text, seen)?;
            Does::Sends(MessageId::made_at(now_ms()), written)
        }
        Say::Start { title, text, keep } => {
            if !fits(&keep) {
                return Err(refused(TOO_MUCH));
            }
            let notes = (!keep.is_null()).then(|| (by.to_owned(), keep));
            let mut start = starts_like(view, thread, title, notes.into_iter().collect())?;
            let its = &mut start.message;
            let message = *its.get_or_insert_with(|| MessageId::made_at(now_ms()));
            let starting = Starting {
                start,
                at_ms: now_ms(),
                on: None,
                sent: None,
                has_begun: false,
            };
            Does::Starts(starting.into(), message, written(caller.device(), text, 0)?)
        }
        Say::Keep { keep: note } => {
            isnt_expired(view, thread)?;
            may_note(&its.summary.notes, by, &note).map_err(RpcError::from)?;
            let by = by.to_owned();
            Does::Notes(Changed {
                to: ThreadCommand::Note { by, note },
                at_ms: now_ms(),
            })
        }
        Say::Choose { choice } => {
            if !view.may(caller, Scope::Admin) {
                return Err(refused(
                    "that's turned off for this device. Turn it on under Settings, then Devices, on another device",
                ));
            }
            let by = by.to_owned();
            let choice = Some(choice).filter(|choice| *choice != Value::Null);
            Does::Chooses(match its.target {
                ThreadTarget::Project(project) => Change::ProjectChoice {
                    project,
                    by,
                    choice,
                },
                ThreadTarget::Chat(chat) => Change::ChatChoice { chat, by, choice },
                ThreadTarget::Space(_) => return Err(refused(NOT_IN_A_PROJECT)),
            })
        }
    })
}

fn with_the_last_of_each(said: Vec<Say>) -> Vec<Say> {
    let last = |is_one: fn(&Say) -> bool| said.iter().rposition(is_one);
    let note = last(|say| matches!(say, Say::Keep { .. }));
    let choice = last(|say| matches!(say, Say::Choose { .. }));
    let all = said.into_iter().enumerate();
    let counts = all.filter(|(at, say)| match say {
        Say::Keep { .. } => Some(*at) == note,
        Say::Choose { .. } => Some(*at) == choice,
        Say::Send { .. } | Say::Start { .. } => true,
    });
    counts.map(|(_, say)| say).collect()
}

pub fn does_whats_clicked(
    core: &mut Core,
    caller: &Caller,
    (thread, by): (ThreadId, &str),
    said: Vec<Say>,
    keeps: impl FnOnce(&mut Step, Option<ThreadId>) -> Result<()>,
) -> Result<Option<ThreadId>> {
    let view = core.view();
    let device = where_it_runs(&view, thread)?;
    let all = with_the_last_of_each(said).into_iter();
    let all = all.map(|say| wants(&view, caller, (thread, by), say));
    let all: Vec<_> = all.collect::<Result<_>>()?;
    let sends = all.iter().any(|does| matches!(does, Does::Sends(..)));
    let from = format!("a click in {}", name_of(by));
    let (started, turned) = core.act(caller, Keep::ForSure, |step| {
        let mut started = None;
        let mut turned = match sends {
            true => comes_back_along(step, thread)?,
            false => None,
        };
        for does in all {
            match does {
                Does::Sends(message, written) => {
                    threads::enqueue_message(step, thread, message, written)?;
                    step.log_anyway(format!("sent a message to thread {thread}, with {from}"));
                }
                Does::Starts(starting, message, written) => {
                    let new = starting.start.id;
                    threads::holds_start(step, *starting, message, written)?;
                    step.log_anyway(format!("started thread {new}, with {from}"));
                    started = Some(new);
                }
                Does::Notes(changed) => {
                    turned = threads::changes_after(step, turned, thread, changed)?;
                    step.log_anyway(format!("kept a note about thread {thread}, with {from}"));
                }
                Does::Chooses(choice) => step.set(&choice)?,
            }
        }
        let turned: Vec<_> = turned.into_iter().collect();
        threads_changed(step, &turned)?;
        keeps(step, started)?;
        Ok((started, turned))
    })?;
    worker_reports::have_changed(core, &turned);
    let mut view = core.view();
    if !turned.is_empty() {
        changes_there(&mut view, device);
        archives_there(&mut view, device);
    }
    let to = started.into_iter().chain(sends.then_some(thread));
    to.for_each(|thread| delivering::delivers(&mut view, thread));
    Ok(started)
}
