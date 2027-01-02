mod awaited;
mod kept_files;
mod prompted;
mod repositories;
mod servers;
mod stored;
#[cfg(test)]
mod tests;
mod tool_receipts;

pub use awaited::{
    AWAITED, AWAITED_DETAILS, HEARS_OF_IT, await_sign_in, awaited, forget_all_awaited,
    forget_awaited, forget_awaited_of_removed,
};
#[cfg(test)]
pub use kept_files::keep_package;
pub use kept_files::{
    KEPT_FILES, PACKAGES, WrittenSkills, forget_files_without_request, keep_files,
    package_of_a_request, skill_of_a_request,
};
pub use prompted::{asker, sentence};
pub use repositories::{
    AskedBy, LOOKS, NamesRepository, asked_by, asked_ms, has_looked, may_look_again,
};
pub use servers::NamesServer;
pub use stored::{
    ApprovedRequest, Asked, StoredRequest, TABLES, add_call, add_message, by_call, can_lift,
    forget_messages, has_asked, has_lifted, is_subthread, of_thread, one, open, refuse_messages,
    set_subthread, why_cant_ask,
};
pub use tool_receipts::{
    TOOL_RECEIPTS, ToolReceiptStatus, delete_tool_receipt, host_supports_idempotency,
    load_tool_receipt, record_host_idempotent, save_tool_receipt_done,
    save_tool_receipt_may_have_worked, save_tool_receipt_started,
};

use super::access::Caller;
use crate::{Gateway, Part, Result, Step, View};
use meh_link::{
    api::{
        Scope,
        permissions::{
            ApprovePermission, AwaitedAuth, PermissionQuestion, PermissionState, Question,
        },
    },
    rpc::RpcError,
    shared::{State, ToolOwner, setting::CantSet},
};
use meh_proto::{
    extension::Package,
    id::{ArtifactId, DeviceId, PermissionId},
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::collections::BTreeSet;

pub const CHANGED_SINCE_THE_YES: &str = "something it depends on changed after you approved it";
const NOTHING_TO_LEAVE_OUT: &str = "nothing of this can be left out";
const LEAVES_ALL_OUT: &str = "everything is excluded. Deny the request instead";
const ISNT_IN_IT: &str = "what you excluded isn't in this request";
const TOO_OLD_TO_SHOW: &str =
    "this version of meh can't show the full request. Update meh to answer";
const CANT_REVISE: &str = "this request cannot be edited during approval";

pub trait GuardedAction: Serialize + DeserializeOwned + Send + Sync + 'static {
    const NAME: &'static str;
    const SCOPES: &'static [Scope];
    const RECHECK_ON_APPLY: bool = true;
    type Prepared: Send;

    fn subject(&self) -> String;

    fn prepared_moot(_: &Self::Prepared) -> Option<Moot> {
        None
    }

    fn is_same(&self, other: &Self) -> bool {
        serde_json::json!(self) == serde_json::json!(other)
    }

    fn narrow(&self, _leaves_out: &BTreeSet<String>) -> Option<Self> {
        None
    }

    fn revise(&self, _view: &View, _asked: &ApprovePermission) -> Result<Option<Self>> {
        Ok(None)
    }

    fn is_answered(&self, _: &mut Step, _shown: &BTreeSet<String>) -> Result<()> {
        Ok(())
    }

    fn prompt(&self, view: &View) -> Result<std::result::Result<Prompt, Moot>>;

    fn why_not(
        _: &Look,
        _: &Approval<Self>,
    ) -> impl Future<Output = Result<Option<String>>> + Send {
        async { Ok(None) }
    }

    fn prepare(
        look: &Look,
        approval: &Approval<Self>,
    ) -> impl Future<Output = Result<Self::Prepared>> + Send;

    fn apply(step: &mut Step, approval: Approval<Self>, ready: Self::Prepared) -> Result<Outcome>;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prompt {
    pub title: String,
    pub doing: String,
    pub done: String,
    pub declined: String,
    pub question: Question,
    pub basis: String,
    pub card_says: Option<String>,
    pub target_artifact: Option<ArtifactId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Moot {
    Done(Outcome),
    Gone(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub says: String,
    pub renews_agent: bool,
    pub awaits: Option<(ToolOwner, AwaitedAuth)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Applied {
    Done(Outcome),
    Moot(Moot),
    Changed,
}

#[derive(Clone, Debug)]
pub struct AnyAction {
    name: &'static str,
    values: Value,
    subject: String,
    scopes: &'static [Scope],
    package: Option<Box<Package>>,
    skills: WrittenSkills,
    note: String,
    is_same: fn(&Value, &Value) -> bool,
}

impl AnyAction {
    pub fn new<A: GuardedAction>(action: &A) -> Self {
        Self {
            name: A::NAME,
            values: serde_json::json!(action),
            subject: action.subject(),
            scopes: A::SCOPES,
            package: None,
            skills: WrittenSkills::new(),
            note: String::new(),
            is_same: |one, other| {
                let read = |its: &Value| serde_json::from_value::<A>(its.clone()).ok();
                let both = read(one).zip(read(other));
                both.is_some_and(|(one, other)| one.is_same(&other))
            },
        }
    }

    pub fn with_package(self, package: Package) -> Self {
        let package = Some(Box::new(package));
        Self { package, ..self }
    }

    pub fn package(&self) -> Option<&Package> {
        self.package.as_deref()
    }

    pub fn with_skills(self, skills: WrittenSkills) -> Self {
        Self { skills, ..self }
    }

    pub fn with_note(self, note: String) -> Self {
        Self { note, ..self }
    }

    pub fn note(&self) -> &str {
        &self.note
    }

    pub fn has_files(&self) -> bool {
        self.package.is_some() || !self.skills.is_empty()
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn values(&self) -> &Value {
        &self.values
    }
}

pub enum Approved {
    Is {
        request: ApprovedRequest,
        shown: BTreeSet<String>,
    },
    Changed(PermissionQuestion),
    Moot(Moot),
}

pub enum Leads {
    Asks(AnyAction),
    IsDone(Outcome),
    Answers(String),
}

#[derive(Debug, Clone)]
pub struct Approval<A> {
    action: A,
    by: DeviceId,
    request: Option<PermissionId>,
}

impl<A> Approval<A> {
    pub fn action(&self) -> &A {
        &self.action
    }

    pub fn into_action(self) -> A {
        self.action
    }

    pub fn by(&self) -> DeviceId {
        self.by
    }

    pub fn request(&self) -> Option<PermissionId> {
        self.request
    }
}

const fn can_guard(scopes: &[Scope]) -> bool {
    let mut at = 0;
    while at < scopes.len() {
        let is_for_a_client = matches!(
            scopes[at],
            Scope::Operate | Scope::Manage | Scope::Admin | Scope::App
        );
        if !is_for_a_client {
            return false;
        }
        at += 1;
    }
    !scopes.is_empty()
}

fn checked<A: GuardedAction>(
    view: &View,
    caller: &Caller,
    action: A,
    request: Option<PermissionId>,
) -> Result<Approval<A>> {
    const {
        assert!(
            can_guard(A::SCOPES),
            "SCOPES needs at least one of operate, manage, admin and app, and nothing else"
        )
    };
    view.admits_all(caller, A::SCOPES)?;
    Ok(Approval {
        action,
        by: caller.device(),
        request,
    })
}

fn action_of<A: GuardedAction>(request: &StoredRequest) -> Result<A> {
    let action = serde_json::from_value(request.values().clone()).ok();
    let action = action.filter(|_| request.action() == A::NAME);
    Ok(action.ok_or(CantSet::Gone("request"))?)
}

pub fn is_answered<A: GuardedAction>(
    step: &mut Step,
    request: &StoredRequest,
    shown: &BTreeSet<String>,
) -> Result<()> {
    action_of::<A>(request)?.is_answered(step, shown)
}

pub fn question<A: GuardedAction>(
    view: &View,
    request: &StoredRequest,
) -> Result<std::result::Result<PermissionQuestion, Moot>> {
    let action = action_of::<A>(request)?;
    let prompt = action.prompt(view)?;
    Ok(prompt.map(|its| shown(view, request, &action, its)))
}

fn shown<A: GuardedAction>(
    view: &View,
    request: &StoredRequest,
    action: &A,
    prompt: Prompt,
) -> PermissionQuestion {
    let prompt = prompt.asked_by(asker(view.index(), request.thread()));
    PermissionQuestion {
        hash: prompted::hash(action, request.revision(), &prompt),
        format: prompt.question.format(),
        question: prompt.question,
    }
}

pub fn approve<A: GuardedAction>(
    view: &View,
    caller: &Caller,
    request: &StoredRequest,
    asked: &ApprovePermission,
) -> Result<Approved> {
    let is_it = asked.permission == request.id() && request.state() == PermissionState::Waiting;
    if !is_it {
        return Err(CantSet::Gone("request").into());
    }
    let approval = checked(view, caller, action_of::<A>(request)?, Some(request.id()))?;
    let action = approval.action();
    let prompt = match action.prompt(view)? {
        Ok(prompt) => prompt,
        Err(moot) => return Ok(Approved::Moot(moot)),
    };
    let hash = prompted::hash(action, request.revision(), &prompt);
    let mut approved = request.clone();
    approved.is_now(&prompt);
    let now = shown(view, request, action, prompt);
    if asked.format < now.format {
        return Err(RpcError::from(TOO_OLD_TO_SHOW).into());
    }
    if asked.hash != now.hash {
        return Ok(Approved::Changed(now));
    }
    let shown: BTreeSet<_> = now
        .question
        .skills
        .iter()
        .map(|its| its.id.clone())
        .collect();
    let has_automation_question = now.question.automation.is_some();
    let has_automation_edit = asked
        .automation
        .as_deref()
        .is_some_and(|edit| !edit.is_empty());
    if has_automation_question {
        approved.require_strict_retry();
    }
    if has_automation_edit {
        if !asked.leaves_out.is_empty() {
            return Err(RpcError::from(NOTHING_TO_LEAVE_OUT).into());
        }
        let Some(action) = approval.action().revise(view, asked)? else {
            return Err(RpcError::from(CANT_REVISE).into());
        };
        let approval = Approval { action, ..approval };
        let prompt = match approval.action().prompt(view)? {
            Ok(prompt) => prompt,
            Err(moot) => return Ok(Approved::Moot(moot)),
        };
        let hash = prompted::hash(approval.action(), request.revision(), &prompt);
        approved.is_now(&prompt);
        approved.require_strict_retry();
        return Ok(Approved::Is {
            request: approved.with_approval(&approval, (hash, asked)),
            shown,
        });
    }
    if asked.leaves_out.is_empty() {
        return Ok(Approved::Is {
            request: approved.with_approval(&approval, (hash, asked)),
            shown,
        });
    }
    let action = narrowed(approval.action(), &now.question, &asked.leaves_out)?;
    let approval = Approval { action, ..approval };
    let prompt = match approval.action().prompt(view)? {
        Ok(prompt) => prompt,
        Err(moot) => return Ok(Approved::Moot(moot)),
    };
    let hash = prompted::hash(approval.action(), request.revision(), &prompt);
    approved.is_now(&prompt);
    approved.leaves_some_out();
    Ok(Approved::Is {
        request: approved.with_approval(&approval, (hash, asked)),
        shown,
    })
}

fn narrowed<A: GuardedAction>(
    action: &A,
    question: &Question,
    leaves_out: &BTreeSet<String>,
) -> Result<A> {
    let asked: BTreeSet<_> = question.skills.iter().map(|its| its.id.clone()).collect();
    let why = match () {
        () if asked.is_empty() => NOTHING_TO_LEAVE_OUT,
        () if !leaves_out.is_subset(&asked) => ISNT_IN_IT,
        () if *leaves_out == asked => LEAVES_ALL_OUT,
        () => match action.narrow(leaves_out) {
            Some(narrowed) => return Ok(narrowed),
            None => NOTHING_TO_LEAVE_OUT,
        },
    };
    Err(RpcError::from(why).into())
}

pub fn approved<A: GuardedAction>(view: &View, id: PermissionId) -> Result<Option<Approval<A>>> {
    let request = view.read(|db| one(db, id))?;
    Ok(request.and_then(|its| its.approved_as()))
}

pub fn approve_by_hand<A: GuardedAction>(
    view: &View,
    caller: &Caller,
    action: A,
) -> Result<Approval<A>> {
    checked(view, caller, action, None)
}

pub fn no_longer_applies<A: GuardedAction>(
    view: &View,
    approval: &Approval<A>,
) -> Result<Option<Applied>> {
    let Some(id) = approval.request else {
        return Ok(None);
    };
    let request = view.read(|db| one(db, id))?;
    Ok(match approval.action.prompt(view)? {
        Err(moot) => Some(Applied::Moot(moot)),
        Ok(now) => {
            let is_same = request.is_some_and(|its| {
                let now = prompted::hash(&approval.action, its.revision(), &now);
                its.approved_hash() == Some(&*now)
            });
            (!is_same).then_some(Applied::Changed)
        }
    })
}

pub fn apply<A: GuardedAction>(
    step: &mut Step,
    approval: Approval<A>,
    prepared: A::Prepared,
) -> Result<Outcome> {
    let request = approval.request;
    let outcome = A::apply(step, approval, prepared)?;
    if let Some(request) = request {
        stored::is_done(step, request, &outcome)?;
    }
    Ok(outcome)
}

pub trait Readable: Part {
    type Data;

    fn data(&self) -> &Self::Data;
}

pub struct Look {
    gateway: Gateway,
}

impl Look {
    pub fn new(gateway: Gateway) -> Self {
        Self { gateway }
    }

    pub fn gateway(&self) -> &Gateway {
        &self.gateway
    }

    pub fn as_approved<A: GuardedAction, T>(
        &self,
        approval: &Approval<A>,
        reads: impl FnOnce(&View) -> T,
    ) -> Result<T> {
        self.gateway.with(|core| {
            let view = core.view();
            match no_longer_applies(&view, approval)? {
                None => Ok(reads(&view)),
                Some(_) => Err(RpcError::from(CHANGED_SINCE_THE_YES).into()),
            }
        })
    }

    pub fn settings<T>(&self, reads: impl FnOnce(&State) -> T) -> T {
        let Self { gateway } = self;
        gateway.with(|core| reads(&core.view().index().state))
    }

    pub fn data<P: Readable, T>(&self, reads: impl FnOnce(&P::Data) -> T) -> T {
        let Self { gateway } = self;
        gateway.with(|core| reads(core.view().mine::<P>().data()))
    }
}
