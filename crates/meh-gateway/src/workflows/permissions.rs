mod changes;
mod delivery;
mod execute;
mod repository_look;
mod request;
mod requested_skills;
mod signed_in;
mod skills_finder;
#[cfg(any(test, feature = "test"))]
pub(crate) mod tests;
pub(crate) mod vocabulary;

#[cfg(test)]
pub use changes::CHANGES;
pub use changes::change_called;
pub use delivery::delivers_there;
pub use request::{ask, ask_internal};

use crate::{
    Core, Gateway, GatewayError, Keep, Result, Step, View, While,
    components::{
        notifications,
        permissions::{self as requests, opens},
    },
    log_error,
    shared::{
        access::Caller,
        api::Routes,
        permissions::{self, Approved, Moot, Outcome, StoredRequest, asker},
        threads::Turned,
    },
};
use changes::{ActionKind, handler_of, is_unreadable};
use delivery::delivers;
use execute::carries_out;
use meh_link::{
    api::{
        Listed, News,
        permissions::{
            ApprovalAnswer, ApprovePermission, AwaitedAuth, AwaitedSignIn, ChangedPermission,
            DeclinePermission, GetPermission, PermissionQuestion, PermissionState,
        },
    },
    rpc::RpcError,
    shared::{ToolOwner, setting::CantSet},
};
use meh_proto::id::{DeviceId, MessageId, PermissionId, ThreadId};
use requested_skills::{read_requested_skill, read_requested_skill_file};
use signed_in::follow_sign_ins;
use std::collections::BTreeSet;

const NEWER: &str = "This needs a newer meh on your gateway";
const CHANGED: &str = "This changed since you looked at it";
const ANSWERED_DIFFERENTLY: &str =
    "this request was already answered with different choices, and that answer applies";
const IS_BEING_DONE: &str = "this request was already approved and is in progress";

pub fn routes() -> Routes {
    Routes::default()
        .on(get_permission)
        .on(read_requested_skill)
        .on(read_requested_skill_file)
        .on(approve_permission)
        .on(decline_permission)
}

fn refused(why: impl Into<String>) -> GatewayError {
    RpcError::from(why.into()).into()
}

fn found(view: &View, id: PermissionId) -> Result<StoredRequest> {
    let request = view.read(|db| permissions::one(db, id))?;
    Ok(request.ok_or(CantSet::Gone("request"))?)
}

fn note(request: &StoredRequest) -> String {
    let outcome = request.outcome();
    outcome.map_or_else(|| IS_BEING_DONE.to_owned(), |its| its.note.clone())
}

fn who(view: &View, request: &StoredRequest, by: DeviceId) -> (String, String) {
    let index = view.index();
    let agent = asker(index, request.thread()).agent;
    (agent, index.state.device_name(by))
}

fn is_told(step: &mut Step, request: &StoredRequest, now: Option<&Listed>) -> Result<()> {
    let waits = request.state() == PermissionState::Waiting;
    let agent = asker(step.index(), request.thread()).agent;
    let text = waits.then(|| format!("{agent} needs your permission: {}", request.title()));
    notifications::permission_changed(step, request.thread(), request.id(), text, now)
}

fn save(step: &mut Step, request: &StoredRequest) -> Result<()> {
    request.save(step)?;
    is_told(step, request, None)
}

fn saves(core: &mut Core, request: &StoredRequest) -> Result<()> {
    saves_and_awaits(core, request, None)
}

fn saves_and_awaits(
    core: &mut Core,
    request: &StoredRequest,
    its: Option<(ToolOwner, AwaitedAuth)>,
) -> Result<()> {
    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        if let Some((whose, needs)) = its {
            permissions::await_sign_in(
                step,
                request.thread(),
                AwaitedSignIn {
                    whose,
                    permission: Some(request.id()),
                    needs,
                },
            )?;
        }
        save(step, request)
    })?;
    if request.outcome().is_some() {
        delivers(&mut core.view(), request);
    }
    Ok(())
}

fn is_moot(core: &mut Core, mut request: StoredRequest, moot: &Moot) -> Result<()> {
    request.is_moot(moot);
    let awaits = match moot {
        Moot::Done(outcome) => outcome.awaits,
        Moot::Gone(_) => None,
    };
    saves_and_awaits(core, &request, awaits)
}

fn waits_again(core: &mut Core, mut request: StoredRequest, why: &str) -> Result<()> {
    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        requests::waits_again(step, &mut request, why)?;
        save(step, &request)
    })?;
    if request.outcome().is_some() {
        delivers(&mut core.view(), &request);
    }
    Ok(())
}

pub(crate) async fn get_permission(
    gateway: Gateway,
    _: Caller,
    asked: GetPermission,
) -> Result<PermissionQuestion> {
    gateway.with(|core| {
        let view = core.view();
        let request = found(&view, asked.permission)?;
        if request.state() != PermissionState::Waiting {
            return Err(refused(note(&request)));
        }
        let kind = handler_of(&request).ok_or_else(|| refused(NEWER))?;
        match (kind.question)(&view, &request)? {
            Ok(question) => Ok(question),
            Err(moot) => {
                let (Moot::Done(Outcome { says: why, .. }) | Moot::Gone(why)) = &moot;
                let why = refused(permissions::sentence(why));
                is_moot(core, request, &moot)?;
                Err(why)
            }
        }
    })
}

fn shown_skills(kind: &ActionKind, view: &View, request: &StoredRequest) -> BTreeSet<String> {
    let question = (kind.question)(view, request).ok().and_then(|its| its.ok());
    let skills = question.map(|its| its.question.skills).unwrap_or_default();
    skills.into_iter().map(|its| its.id).collect()
}

pub(crate) async fn approve_permission(
    gateway: Gateway,
    caller: Caller,
    asked: ApprovePermission,
) -> Result<ApprovalAnswer> {
    gateway.with(|core| {
        let view = core.view();
        let request = found(&view, asked.permission)?;
        match request.state() {
            _ if is_unreadable(&request) => return Err(refused(NEWER)),
            PermissionState::Waiting => {}
            PermissionState::Approved | PermissionState::Done => {
                if !request.has_accepted(&asked) {
                    return Err(refused(ANSWERED_DIFFERENTLY));
                }
                return Ok(ApprovalAnswer::default());
            }
            PermissionState::Declined | PermissionState::Over | PermissionState::Unknown => {
                return Err(refused(note(&request)));
            }
        }
        let kind = handler_of(&request).ok_or_else(|| refused(NEWER))?;
        let (approved, shown) = match (kind.approve)(&view, &caller, &request, &asked)? {
            Approved::Is { request, shown } => (request, shown),
            Approved::Changed(now) => {
                let why = CHANGED.to_owned();
                let changed = Some(ChangedPermission { why, now });
                return Ok(ApprovalAnswer { changed });
            }
            Approved::Moot(moot) => {
                is_moot(core, request, &moot)?;
                return match moot {
                    Moot::Done(_) => Ok(ApprovalAnswer::default()),
                    Moot::Gone(why) => Err(refused(permissions::sentence(&why))),
                };
            }
        };
        let (agent, by) = who(&view, &request, caller.device());
        let title = approved.title().to_owned();
        core.act(&caller, Keep::ForSure, |step| {
            match asked.leaves_out.is_empty() {
                true => requests::is_answered(step, request.thread(), is_readable)?,
                false => requests::is_refused(step, request.thread(), is_readable)?,
            }
            (kind.is_answered)(step, &request, &shown)?;
            approved.save(step)?;
            notifications::permission_changed(step, request.thread(), request.id(), None, None)?;
            step.log_anyway(format!("let {agent} do this from {by}: {title}"));
            Ok(())
        })?;
        carries_out(&mut core.view(), request.id());
        Ok(ApprovalAnswer::default())
    })
}

pub(super) async fn decline_permission(
    gateway: Gateway,
    caller: Caller,
    asked: DeclinePermission,
) -> Result<()> {
    gateway.with(|core| {
        let view = core.view();
        let mut request = found(&view, asked.permission)?;
        match request.state() {
            PermissionState::Waiting => {}
            PermissionState::Approved if !is_unreadable(&request) => {
                return Err(refused(IS_BEING_DONE));
            }
            PermissionState::Approved | PermissionState::Unknown => return Err(refused(NEWER)),
            _ => return Ok(()),
        }
        let (agent, by) = who(&view, &request, caller.device());
        let kind = handler_of(&request);
        let shown = kind.map(|kind| shown_skills(kind, &view, &request));
        request.is_declined();
        core.act(&caller, Keep::ForSure, |step| {
            requests::is_refused(step, request.thread(), is_readable)?;
            if let Some((kind, shown)) = kind.zip(shown) {
                (kind.is_answered)(step, &request, &shown)?;
            }
            save(step, &request)?;
            let title = request.title();
            step.log_anyway(format!("didn't let {agent} do this from {by}: {title}"));
            Ok(())
        })?;
        delivers(&mut core.view(), &request);
        Ok(())
    })
}

fn is_readable(request: &StoredRequest) -> bool {
    !is_unreadable(request)
}

pub fn message_is_accepted(step: &mut Step, thread: ThreadId, message: MessageId) -> Result<()> {
    requests::message_is_accepted(step, thread, message, is_readable)
}

fn opened(core: &mut Core, action: &permissions::AnyAction, new: &StoredRequest) -> Result<()> {
    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        opens(step, action, new, is_readable)?;
        is_told(step, new, None)
    })?;
    follow(&mut core.view());
    Ok(())
}

pub fn message_arrives(core: &mut Core, thread: ThreadId, message: MessageId) -> Result<()> {
    if !requests::has_to_mark(&core.view(), thread, message)? {
        return Ok(());
    }
    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        requests::message_arrives(step, thread, message)
    })
}

pub fn asks_the_same_again(
    core: &mut Core,
    request: &mut StoredRequest,
    call: (&str, &str),
) -> Result<()> {
    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        requests::asks_the_same_again(step, request, call)
    })
}

pub fn message_is_delivered(core: &mut Core, thread: ThreadId, message: MessageId) -> Result<()> {
    core.save(While::ItsTheGateway, Keep::ForSure, |step| {
        message_is_accepted(step, thread, message)
    })
}

pub fn threads_changed(step: &mut Step, turned: &[Turned]) -> Result<Option<Vec<Turned>>> {
    let changed = requests::threads_changed(step, turned)?;
    for request in &changed {
        let its = turned.iter().find(|its| its.thread == request.thread());
        is_told(step, request, its.map(|its| &its.now))?;
    }
    if changed.iter().all(StoredRequest::is_open) {
        return Ok(None);
    }
    let mut turned = turned.to_vec();
    for its in &mut turned {
        let named = its.now.permission.map(|its| its.id);
        let is_settled = |its: &StoredRequest| !its.is_open() && named == Some(its.id());
        if changed.iter().any(is_settled) {
            its.now.asks_permission(None);
        }
    }
    Ok(Some(turned))
}

pub fn show(view: &mut View) {
    let all = match view.read(permissions::open) {
        Ok(all) => all,
        Err(error) => {
            meh_telemetry::report!(error, "couldn't read the permission requests");
            return;
        }
    };
    for its in &all {
        if its.state() == PermissionState::Approved && !is_unreadable(its) {
            carries_out(view, its.id());
        }
        let is_shown = its.is_listed() && view.index().threads.contains_key(&its.thread());
        if !is_shown {
            continue;
        }
        let agent = asker(view.index(), its.thread()).agent;
        let request = match is_unreadable(its) {
            true => its.shown_as_unreadable(&agent, NEWER),
            false => its.shown(&agent),
        };
        view.show(News::Permission {
            permission: its.id(),
            request: Some(Box::new(request)),
        });
    }
    let awaited = match view.read(permissions::awaited) {
        Ok(all) => all,
        Err(error) => {
            meh_telemetry::report!(error, "couldn't read awaited sign-ins");
            vec![]
        }
    };
    let mut by_thread: std::collections::BTreeMap<ThreadId, Vec<AwaitedSignIn>> =
        std::collections::BTreeMap::new();
    for (thread, entry) in awaited {
        let is_live = view
            .index()
            .threads
            .get(&thread)
            .is_some_and(|its| its.summary.archived.is_none());
        if is_live {
            by_thread.entry(thread).or_default().push(entry);
        }
    }
    for (thread, awaited) in by_thread {
        view.show(News::AwaitedSignIns { thread, awaited });
    }
    follow(view);
}

pub fn follow(view: &mut View) {
    follow_sign_ins(view);
    let all = view.index().permissions.iter();
    let open: Vec<_> = all.map(|(id, its)| (*id, its.state)).collect();
    if open
        .iter()
        .any(|(_, state)| *state == PermissionState::Waiting)
    {
        execute::looks_again(view);
    }
}

fn look_again(core: &mut Core, id: PermissionId) -> Result<()> {
    let view = core.view();
    let Some(mut request) = view.read(|db| permissions::one(db, id))? else {
        return Ok(());
    };
    let kind = handler_of(&request);
    let Some(kind) = kind.filter(|_| request.state() == PermissionState::Waiting) else {
        return Ok(());
    };
    match (kind.prompt)(request.values(), &view)? {
        Err(moot) => is_moot(core, request, &moot),
        Ok(prompt) => {
            let before = request.clone();
            request.is_now(&prompt);
            match request == before {
                true => Ok(()),
                false => saves(core, &request),
            }
        }
    }
}

fn looks_at_all_again(core: &mut Core) {
    let all = core.view().index().permissions.clone();
    for (id, its) in all {
        if its.state == PermissionState::Waiting {
            let looked = look_again(core, id);
            log_error("couldn't look at a permission request again", looked);
        }
    }
}
