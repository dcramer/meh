use super::{
    asks_the_same_again,
    changes::{ActionKind, action_called, change_called, is_unreadable},
    opened, refused,
};
use crate::{
    Core, Gateway, GatewayError, Keep, Result, View, While,
    components::permissions::is_subthread,
    now_ms,
    shared::permissions::{
        AnyAction, Asked, AskedBy, GuardedAction as _, Leads, Look, Moot, Outcome, StoredRequest,
        asker, await_sign_in, by_call, forget_files_without_request, keep_files, of_thread,
        sentence,
    },
};
use meh_link::{
    api::{
        background_jobs::JobKind,
        permissions::{AwaitedSignIn, PermissionAnswer, PermissionOutcome, PermissionState},
        worker_rpc,
    },
    placement::NOT_IN_A_PROJECT,
};
use meh_proto::{
    event::PermissionEnd,
    id::{PermissionId, ThreadId},
    thread::ThreadTarget,
};

const LONGEST_CALL: usize = 200;
const NO_CALL: &str = "a request needs the ID of its tool call";
const FROM_A_SUBTHREAD: &str = "a subthread can't ask for permission. Say in your result what's needed, and the thread above can ask";
const FROM_UNATTENDED: &str = "an unattended automation run cannot ask for permission";
const AUTOMATION_WAITING: &str =
    "this thread already has an automation proposal waiting for approval";
const ANOTHER_PERMISSION_WAITING: &str =
    "this thread already has another permission waiting for approval";
const IS_ARCHIVED: &str = "this thread is archived";
const SPACE_DELETING: &str = "that space is being deleted";
const THEY_WERE_ASKED: &str = "They've been asked, with a button in this thread, and may answer much later. Only that button counts, not a yes in a message. You'll hear how it went, so do something else or end your turn.";
const NEEDS_A_NEWER_GATEWAY: &str = "An earlier request of yours is kept, but the gateway needs a newer meh to go on with it. Don't ask for anything else: do something else or end your turn.";
const TOOLS_COME_AFTER_THIS_TURN: &str = "If you don't have its tools, meh starts you again with them after this turn, before the next message.";
const ITS_BEING_DONE: &str = "They said yes, and it's being done. You'll hear how it went.";

fn answer(view: &mut View, request: &StoredRequest, call: &str) -> PermissionAnswer {
    let title = request.title();
    let agent = asker(view.index(), request.thread()).agent;
    let can_be_taken_back = request.waits_for_its_delivery()
        && view.work(|work| work.is_held(JobKind::PermissionOutcomes));
    let outcome = request.outcome().filter(|_| !can_be_taken_back).cloned();
    let mut for_the_agent = match (&outcome, request.state()) {
        (Some(outcome), _) => outcome.for_the_agent.clone(),
        (None, _) if is_unreadable(request) => NEEDS_A_NEWER_GATEWAY.to_owned(),
        (None, PermissionState::Approved) => ITS_BEING_DONE.to_owned(),
        (None, _) => format!("{THEY_WERE_ASKED} What for: {title}."),
    };
    if let Some(note) = request.note_for(call).filter(|_| outcome.is_none()) {
        for_the_agent.push(' ');
        for_the_agent.push_str(note);
    }
    PermissionAnswer {
        permission: Some(request.id()),
        note: format!(
            "{agent} needs your permission: {title}. Update meh to answer, or do it in Settings."
        ),
        for_the_agent,
        outcome,
    }
}

fn answered(for_the_agent: String) -> PermissionAnswer {
    PermissionAnswer {
        for_the_agent,
        ..PermissionAnswer::default()
    }
}

fn is_done_already(
    core: &mut Core,
    thread: ThreadId,
    outcome: Outcome,
) -> Result<PermissionAnswer> {
    if let Some((whose, needs)) = outcome.awaits {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            await_sign_in(
                step,
                thread,
                AwaitedSignIn {
                    whose,
                    permission: None,
                    needs,
                },
            )
        })?;
    }
    let says = sentence(&outcome.says);
    if !outcome.renews_agent {
        return Ok(answered(says));
    }
    let for_the_agent = format!("{says} {TOOLS_COME_AFTER_THIS_TURN}");
    Ok(PermissionAnswer {
        for_the_agent: for_the_agent.clone(),
        outcome: Some(PermissionOutcome {
            end: PermissionEnd::Done,
            note: String::new(),
            for_the_agent,
            renews_agent: true,
        }),
        ..PermissionAnswer::default()
    })
}

fn known(view: &mut View, thread: ThreadId, call: &str) -> Result<Option<PermissionAnswer>> {
    let request = view.read(|db| by_call(db, thread, call))?;
    Ok(request.map(|its| answer(view, &its, call)))
}

fn may_ask_base(view: &View, thread: ThreadId) -> Result<ThreadTarget> {
    view.still_works()?;
    let listed = view.index().threads.get(&thread);
    let listed = listed.ok_or(GatewayError::NoThread)?;
    if listed.summary.archived.is_some() {
        return Err(refused(IS_ARCHIVED));
    }
    if listed.is_hidden_automation() {
        return Err(refused(FROM_UNATTENDED));
    }
    if let ThreadTarget::Space(space) = listed.target
        && view
            .index()
            .spaces
            .get(&space)
            .is_some_and(|its| its.deleting)
    {
        return Err(refused(SPACE_DELETING));
    }
    Ok(listed.target)
}

fn may_ask(
    view: &View,
    thread: ThreadId,
    allows_spaces: bool,
    allows_subthreads: bool,
) -> Result<ThreadTarget> {
    let target = may_ask_base(view, thread)?;
    if !allows_subthreads && is_subthread(view, thread)? {
        return Err(refused(FROM_A_SUBTHREAD));
    }
    match target {
        ThreadTarget::Space(_) if !allows_spaces => Err(refused(NOT_IN_A_PROJECT)),
        target @ (ThreadTarget::Project(_) | ThreadTarget::Chat(_) | ThreadTarget::Space(_)) => {
            Ok(target)
        }
    }
}

pub async fn ask(gateway: &Gateway, asked: worker_rpc::Permission) -> Result<PermissionAnswer> {
    let worker_rpc::Permission {
        thread,
        call,
        change,
        with,
    } = asked;
    if call.is_empty() || call.len() > LONGEST_CALL {
        return Err(refused(NO_CALL));
    }
    let existing = gateway.with(|core| -> Result<_> {
        let mut view = core.view();
        match known(&mut view, thread, &call)? {
            Some(answer) => Ok(Err(answer)),
            None => {
                may_ask_base(&view, thread)?;
                Ok(Ok(()))
            }
        }
    })?;
    if let Err(answer) = existing {
        return Ok(answer);
    }
    let change = change_called(&change).ok_or_else(|| refused("there's no change of that name"))?;
    let allows_spaces = change.allows_spaces();
    let allows_subthreads = change.allows_subthreads();
    let target =
        gateway.with(|core| may_ask(&core.view(), thread, allows_spaces, allows_subthreads))?;
    let look = Look::new(gateway.clone());
    match change.leads(look, AskedBy { thread, target }, with).await? {
        Leads::Answers(text) => Ok(answered(text)),
        Leads::IsDone(outcome) if outcome.awaits.is_none() && !outcome.renews_agent => {
            Ok(answered(sentence(&outcome.says)))
        }
        Leads::IsDone(outcome) => gateway.with(|core| {
            may_ask(&core.view(), thread, allows_spaces, allows_subthreads)?;
            is_done_already(core, thread, outcome)
        }),
        Leads::Asks(action) => gateway.with(|core| asks(core, (thread, call), action, false)),
    }
}

pub fn ask_internal(
    core: &mut Core,
    thread: ThreadId,
    call: String,
    action: AnyAction,
) -> Result<PermissionAnswer> {
    if call.is_empty() || call.len() > LONGEST_CALL {
        return Err(refused(NO_CALL));
    }
    asks(core, (thread, call), action, true)
}

fn asks(
    core: &mut Core,
    (thread, call): (ThreadId, String),
    action: AnyAction,
    allows_spaces: bool,
) -> Result<PermissionAnswer> {
    let mut view = core.view();
    if let Some(answer) = known(&mut view, thread, &call)? {
        return Ok(answer);
    }
    may_ask(&view, thread, allows_spaces, false)?;
    let mut open = view.read(|db| of_thread(db, thread))?;
    open.retain(StoredRequest::is_open);
    if open.iter().any(is_unreadable) {
        return Err(refused(NEEDS_A_NEWER_GATEWAY));
    }
    let waiting: Vec<_> = open
        .into_iter()
        .filter(|its| its.state() == PermissionState::Waiting)
        .collect();
    if let Some(mut same) = waiting.iter().find(|its| its.is_for(&action)).cloned() {
        asks_the_same_again(core, &mut same, (&call, action.note()))?;
        return Ok(answer(&mut core.view(), &same, &call));
    }
    let is_automation = matches!(action.name(), "create_automation" | "update_automation");
    if is_automation
        && waiting
            .iter()
            .any(|its| matches!(its.action(), "create_automation" | "update_automation"))
    {
        return Err(refused(AUTOMATION_WAITING));
    }
    if action.name() == crate::workflows::extension_tools::ExtensionToolAction::NAME {
        let incoming = serde_json::from_value::<
            crate::workflows::extension_tools::ExtensionToolAction,
        >(action.values().clone())
        .ok();
        let has_different_waiting = waiting.iter().any(|its| {
            if its.action() != crate::workflows::extension_tools::ExtensionToolAction::NAME {
                return true;
            }
            let existing = serde_json::from_value::<
                crate::workflows::extension_tools::ExtensionToolAction,
            >(its.values().clone())
            .ok();
            match (&incoming, &existing) {
                (Some(inc), Some(ext)) => !inc.same_target_slot(ext),
                _ => true,
            }
        });
        if has_different_waiting {
            return Err(refused(ANOTHER_PERMISSION_WAITING));
        }
    }
    let kind = action_called(action.name()).ok_or_else(|| refused("nothing does that"))?;
    let id = PermissionId::made_at(now_ms());
    if action.has_files() {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            keep_files(step.tx(), (id, thread), &action)
        })?;
    }
    let answer = opens_with(core, kind, (id, thread, call), &action);
    let is_open = answer.as_ref().is_ok_and(|its| its.permission.is_some());
    if action.has_files() && !is_open {
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            Ok(forget_files_without_request(step.tx())?)
        })?;
    }
    answer
}

fn opens_with(
    core: &mut Core,
    kind: &ActionKind,
    (id, thread, call): (PermissionId, ThreadId, String),
    action: &AnyAction,
) -> Result<PermissionAnswer> {
    let view = core.view();
    let prompt = match (kind.prompt)(action.values(), &view)? {
        Ok(prompt) => prompt,
        Err(Moot::Done(outcome)) => {
            let says = format!("there's nothing to ask. {}", sentence(&outcome.says));
            return is_done_already(core, thread, Outcome { says, ..outcome });
        }
        Err(Moot::Gone(why)) => return Err(refused(why)),
    };
    let asked = Asked {
        id,
        thread,
        call,
        asked_ms: now_ms(),
    };
    let request = StoredRequest::new(asked, action.clone(), &prompt);
    opened(core, action, &request)?;
    Ok(answer(&mut core.view(), &request, request.call()))
}
