use super::{
    AnyAction, Approval, GuardedAction, Moot, Outcome, Prompt, awaited::await_sign_in,
    kept_files::forget_files, prompted::sentence,
};
use crate::{
    Result, Step,
    base::db::{Stored, json, parse},
};
use meh_link::api::{
    News,
    permissions::{
        ApprovePermission, AwaitedSignIn, PermissionOutcome, PermissionRequest, PermissionState,
    },
};
use meh_proto::{
    event::PermissionEnd,
    id::{ArtifactId, DeviceId, MessageId, PermissionId, ThreadId},
};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub const TABLES: &str = "CREATE TABLE permissions (
         id TEXT PRIMARY KEY,
         thread TEXT NOT NULL,
         call TEXT NOT NULL,
         is_open INTEGER NOT NULL,
         request TEXT NOT NULL
     ) STRICT, WITHOUT ROWID;
     CREATE UNIQUE INDEX permissions_by_call ON permissions (thread, call);
     CREATE INDEX open_permissions ON permissions (id) WHERE is_open = 1;
     CREATE TABLE client_messages (
         number INTEGER PRIMARY KEY,
         thread TEXT NOT NULL,
         id TEXT NOT NULL,
         can_lift INTEGER NOT NULL
     ) STRICT;
     CREATE UNIQUE INDEX client_messages_by_id ON client_messages (thread, id);
     CREATE TABLE repeated_calls (
         thread TEXT NOT NULL,
         call TEXT NOT NULL,
         permission TEXT NOT NULL,
         PRIMARY KEY (thread, call)
     ) STRICT, WITHOUT ROWID;
     CREATE TABLE subthreads (thread TEXT PRIMARY KEY) STRICT, WITHOUT ROWID;
     INSERT INTO subthreads SELECT id FROM threads
         WHERE iif(json_valid(listed), listed ->> '$.summary.parent', NULL) IS NOT NULL;";

const MOST_FOR_A_THREAD: usize = 500;
const MOST_UNANSWERED: usize = 5;
const TOO_MANY: &str = "this thread asked for too much already";
const NO_ANSWER_YET: &str = "you asked for several things, and they haven't answered yet. Don't ask for anything else until they answer or write to you: do something else or end your turn";
const IS_BEING_DONE: &str = "they said yes to your last request, and it's still being done. Ask again once you hear how it went";
const DO_IT_THERE: &str = "Approve this on a device with permission.";
const REPLACED: &str = "a newer request replaced it";
const UNREADABLE: &str = "A request for your permission";
const DAMAGED: &str = "meh can't read it any more";
const MOST_MESSAGES: u32 = 50;
const MOST_REPEATED_CALLS: u32 = 500;
const LEFT_SOME_OUT: &str = "They left out the rest of what you asked for.";
const DONT_ASK_FOR_THE_REST: &str =
    "Don't ask for it, or anything else from there, until they write to you.";
const ALLOWED: &str = "You allowed this";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
enum Progress {
    Waiting,
    Approved {
        by: DeviceId,
        hash: String,
    },
    Ended {
        outcome: PermissionOutcome,
        delivery: Delivery,
        is_refused: bool,
    },
    #[serde(skip)]
    Unreadable {
        is_open: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
enum Delivery {
    Pending,
    Told { at_ms: u64 },
    Over,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Row {
    id: PermissionId,
    thread: ThreadId,
    call: String,
    action: String,
    values: Value,
    subject: String,
    scopes: BTreeSet<String>,
    format: u32,
    title: String,
    doing: String,
    done: String,
    declined: String,
    asked_ms: u64,
    trouble: Option<String>,
    revision: u32,
    is_unanswered: bool,
    is_replaced: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    leaves_some_out: bool,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    accepted: BTreeSet<AcceptedAnswer>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    notes: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    refuses_the_rest: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    strict_retry: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    card_says: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    target_artifact: Option<ArtifactId>,
    progress: Progress,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct AcceptedAnswer {
    hash: String,
    leaves_out: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    automation: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StoredRequest(Row);

pub struct ApprovedRequest(StoredRequest);

pub struct Asked {
    pub id: PermissionId,
    pub thread: ThreadId,
    pub call: String,
    pub asked_ms: u64,
}

fn over(why: &str) -> PermissionOutcome {
    let note = sentence(why);
    PermissionOutcome {
        end: PermissionEnd::Over,
        for_the_agent: format!("That request is over, and nothing was done. {note}"),
        note,
        renews_agent: false,
    }
}

impl StoredRequest {
    pub fn new(asked: Asked, action: AnyAction, prompt: &Prompt) -> Self {
        let Asked {
            id,
            thread,
            call,
            asked_ms,
        } = asked;
        let AnyAction {
            name,
            values,
            subject,
            scopes,
            package: _,
            skills: _,
            is_same: _,
            note,
        } = action;
        let notes = [(call.clone(), note)].into_iter();
        let notes = notes.filter(|(_, note)| !note.is_empty()).collect();
        let mut its = Self(Row {
            id,
            thread,
            call,
            action: name.to_owned(),
            values,
            subject,
            scopes: scopes.iter().map(|its| its.name().to_owned()).collect(),
            format: 0,
            title: String::new(),
            doing: String::new(),
            done: String::new(),
            declined: String::new(),
            asked_ms,
            trouble: None,
            revision: 0,
            is_unanswered: true,
            is_replaced: false,
            leaves_some_out: false,
            accepted: BTreeSet::new(),
            notes,
            refuses_the_rest: false,
            strict_retry: false,
            card_says: None,
            target_artifact: None,
            progress: Progress::Waiting,
        });
        its.is_now(prompt);
        its
    }

    pub fn signed_in(asked: Asked, what: &str) -> Self {
        let note = format!("You {what}");
        let outcome = PermissionOutcome {
            end: PermissionEnd::Done,
            for_the_agent: format!("They {what}, which you asked for."),
            note: note.clone(),
            renews_agent: true,
        };
        Self(Row {
            id: asked.id,
            thread: asked.thread,
            call: asked.call,
            action: String::new(),
            values: Value::Null,
            subject: String::new(),
            scopes: BTreeSet::new(),
            format: 0,
            title: note.clone(),
            doing: String::new(),
            done: note,
            declined: String::new(),
            asked_ms: asked.asked_ms,
            trouble: None,
            revision: 0,
            is_unanswered: false,
            is_replaced: false,
            leaves_some_out: false,
            accepted: BTreeSet::new(),
            notes: BTreeMap::new(),
            refuses_the_rest: false,
            strict_retry: false,
            card_says: None,
            target_artifact: None,
            progress: Progress::Ended {
                outcome,
                delivery: Delivery::Pending,
                is_refused: false,
            },
        })
    }

    pub fn id(&self) -> PermissionId {
        self.0.id
    }

    pub fn thread(&self) -> ThreadId {
        self.0.thread
    }

    pub fn note_for(&self, call: &str) -> Option<&str> {
        self.0.notes.get(call).map(String::as_str)
    }

    pub fn call(&self) -> &str {
        &self.0.call
    }

    pub fn action(&self) -> &str {
        &self.0.action
    }

    pub fn title(&self) -> &str {
        &self.0.title
    }

    pub fn values(&self) -> &Value {
        &self.0.values
    }

    pub fn asked_ms(&self) -> u64 {
        self.0.asked_ms
    }

    pub fn revision(&self) -> u32 {
        self.0.revision
    }

    pub fn is_unanswered(&self) -> bool {
        let still_counts = self.0.is_replaced || self.state() == PermissionState::Waiting;
        self.0.is_unanswered && still_counts
    }

    pub fn is_for(&self, action: &AnyAction) -> bool {
        self.0.action == action.name && (action.is_same)(&action.values, &self.0.values)
    }

    pub fn state(&self) -> PermissionState {
        match &self.0.progress {
            Progress::Waiting => PermissionState::Waiting,
            Progress::Approved { .. } => PermissionState::Approved,
            Progress::Unreadable { .. } => PermissionState::Unknown,
            Progress::Ended { outcome, .. } => match outcome.end {
                PermissionEnd::Done => PermissionState::Done,
                PermissionEnd::Declined => PermissionState::Declined,
                PermissionEnd::Over | PermissionEnd::Unknown => PermissionState::Over,
            },
        }
    }

    pub fn outcome(&self) -> Option<&PermissionOutcome> {
        match &self.0.progress {
            Progress::Ended { outcome, .. } => Some(outcome),
            _ => None,
        }
    }

    pub fn is_open(&self) -> bool {
        match self.0.progress {
            Progress::Ended { delivery, .. } => delivery != Delivery::Over,
            Progress::Unreadable { is_open } => is_open,
            Progress::Waiting | Progress::Approved { .. } => true,
        }
    }

    pub fn waits_for_its_delivery(&self) -> bool {
        let pending = Delivery::Pending;
        matches!(self.0.progress, Progress::Ended { delivery, .. } if delivery == pending)
    }

    pub fn is_refusal_of(&self, action: &AnyAction) -> bool {
        let is_it = self.0.action == action.name && self.0.subject == action.subject;
        let is_refused =
            matches!(self.0.progress, Progress::Ended { is_refused, .. } if is_refused);
        is_it && (is_refused || self.0.refuses_the_rest)
    }

    pub fn leaves_some_out(&mut self) {
        self.0.leaves_some_out = true;
        self.0.refuses_the_rest = true;
    }

    pub fn require_strict_retry(&mut self) {
        self.0.strict_retry = true;
    }

    pub fn has_accepted(&self, asked: &ApprovePermission) -> bool {
        let has_automation_edit = asked
            .automation
            .as_deref()
            .is_some_and(|edit| !edit.is_empty());
        let is_for_all = !self.0.strict_retry
            && !has_automation_edit
            && asked.leaves_out.is_empty()
            && !self.0.leaves_some_out;
        is_for_all || self.0.accepted.contains(&AcceptedAnswer::of(asked))
    }

    pub fn refuses_the_rest(&self) -> bool {
        self.0.refuses_the_rest
    }

    pub fn is_now(&mut self, prompt: &Prompt) {
        self.0.format = prompt.question.format();
        self.0.title.clone_from(&prompt.title);
        self.0.doing.clone_from(&prompt.doing);
        self.0.done.clone_from(&prompt.done);
        self.0.declined.clone_from(&prompt.declined);
        self.0.card_says.clone_from(&prompt.card_says);
        self.0.target_artifact = prompt.target_artifact;
    }

    fn ends(&mut self, mut outcome: PermissionOutcome) {
        if self.0.leaves_some_out && outcome.end != PermissionEnd::Declined {
            let says = &mut outcome.for_the_agent;
            says.push(' ');
            says.push_str(LEFT_SOME_OUT);
            if self.0.refuses_the_rest {
                says.push(' ');
                says.push_str(DONT_ASK_FOR_THE_REST);
            }
        }
        self.0.trouble = None;
        self.0.progress = Progress::Ended {
            is_refused: outcome.end == PermissionEnd::Declined,
            delivery: Delivery::Pending,
            outcome,
        };
    }

    pub fn is_declined(&mut self) {
        if self.state() == PermissionState::Waiting {
            let title = &self.0.title;
            self.ends(PermissionOutcome {
                end: PermissionEnd::Declined,
                note: self.0.declined.clone(),
                for_the_agent: format!(
                    "They said no to this: {title}. Don't ask for it again until they write to you."
                ),
                renews_agent: false,
            });
            self.0.is_unanswered = false;
        }
    }

    pub fn is_replaced(&mut self) {
        self.is_over(REPLACED);
        self.0.is_replaced = true;
    }

    pub fn is_over(&mut self, why: &str) {
        if self.state() == PermissionState::Waiting {
            self.ends(over(why));
        }
    }

    pub fn is_moot(&mut self, moot: &Moot) {
        let state = self.state();
        if !matches!(state, PermissionState::Waiting | PermissionState::Approved) {
            return;
        }
        self.ends(match moot {
            Moot::Done(outcome) => {
                let note = sentence(&outcome.says);
                PermissionOutcome {
                    end: PermissionEnd::Done,
                    for_the_agent: format!("It's done already. {note}"),
                    note,
                    renews_agent: outcome.renews_agent,
                }
            }
            Moot::Gone(why) => over(why),
        });
    }

    pub fn waits_again(&mut self, why: &str) {
        if self.state() == PermissionState::Approved {
            self.0.trouble = Some(sentence(why));
            self.0.revision += 1;
            self.0.progress = Progress::Waiting;
        }
    }

    pub fn told_ms(&self) -> Option<u64> {
        match self.0.progress {
            Progress::Ended {
                delivery: Delivery::Told { at_ms },
                ..
            } => Some(at_ms),
            _ => None,
        }
    }

    pub fn is_told(&mut self, now_ms: u64) {
        if let Progress::Ended { delivery, .. } = &mut self.0.progress
            && *delivery == Delivery::Pending
        {
            *delivery = Delivery::Told { at_ms: now_ms };
        }
    }

    pub fn is_settled(&mut self) {
        if let Progress::Ended { delivery, .. } = &mut self.0.progress {
            *delivery = Delivery::Over;
        }
    }

    pub fn is_answered(&mut self) {
        self.0.is_unanswered = false;
    }

    pub fn may_be_asked_again(&mut self) {
        self.is_answered();
        self.0.refuses_the_rest = false;
        if let Progress::Ended { is_refused, .. } = &mut self.0.progress {
            *is_refused = false;
        }
    }

    fn is_done(&mut self, outcome: &Outcome) {
        let says = sentence(&outcome.says);
        self.ends(PermissionOutcome {
            end: PermissionEnd::Done,
            for_the_agent: format!("They said yes, and it's done. {says}"),
            note: self.0.done.clone(),
            renews_agent: outcome.renews_agent,
        });
    }

    pub(super) fn approved_as<A: GuardedAction>(&self) -> Option<Approval<A>> {
        let Progress::Approved { by, .. } = &self.0.progress else {
            return None;
        };
        if self.0.action != A::NAME {
            return None;
        }
        let action = serde_json::from_value(self.0.values.clone()).ok()?;
        Some(Approval {
            action,
            by: *by,
            request: Some(self.0.id),
        })
    }

    pub(super) fn approved_hash(&self) -> Option<&str> {
        match &self.0.progress {
            Progress::Approved { hash, .. } => Some(hash),
            _ => None,
        }
    }

    pub(super) fn with_approval<A: GuardedAction>(
        mut self,
        approval: &Approval<A>,
        (hash, asked): (String, &ApprovePermission),
    ) -> ApprovedRequest {
        let by = approval.by;
        self.0.accepted.insert(AcceptedAnswer::of(asked));
        self.0.values = serde_json::json!(approval.action());
        self.0.trouble = None;
        self.0.is_unanswered = false;
        self.0.progress = Progress::Approved { by, hash };
        ApprovedRequest(self)
    }

    pub fn shown(&self, agent: &str) -> PermissionRequest {
        let row = &self.0;
        let (title, says) = match &row.progress {
            Progress::Waiting => match row.card_says.as_deref().filter(|s| !s.is_empty()) {
                Some(custom) => (row.title.clone(), custom.to_owned()),
                None => (
                    format!("{}?", row.title),
                    format!("{agent} needs your permission"),
                ),
            },
            Progress::Approved { .. } => (row.doing.clone(), ALLOWED.to_owned()),
            Progress::Ended { outcome, .. } => (row.title.clone(), outcome.note.clone()),
            Progress::Unreadable { .. } => (row.title.clone(), String::new()),
        };
        PermissionRequest {
            thread: row.thread,
            state: self.state(),
            scopes: row.scopes.clone(),
            format: row.format,
            title,
            says,
            trouble: row.trouble.clone(),
            where_to_answer: DO_IT_THERE.to_owned(),
            asked_ms: row.asked_ms,
            target_artifact: row.target_artifact,
        }
    }

    pub fn shown_as_unreadable(&self, agent: &str, why: &str) -> PermissionRequest {
        PermissionRequest {
            state: PermissionState::Unknown,
            title: self.0.title.clone(),
            says: sentence(why),
            trouble: None,
            ..self.shown(agent)
        }
    }

    pub fn save(&self, step: &mut Step) -> Result<()> {
        let row = &self.0;
        if self.state() == PermissionState::Unknown {
            return Ok(());
        }
        let is_kept = self.state() == PermissionState::Approved
            || step.index().threads.contains_key(&row.thread);
        if !is_kept {
            return self.goes(step);
        }
        step.tx()
            .execute(
                "INSERT INTO permissions (id, thread, call, is_open, request)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (id) DO UPDATE SET
                     is_open = excluded.is_open, request = excluded.request",
                params![
                    row.id.to_string(),
                    row.thread.to_string(),
                    row.call,
                    self.is_open(),
                    json(row)
                ],
            )
            .map_err(crate::StoreError::from)?;
        if self.outcome().is_some() {
            forget_files(step.tx(), row.id)?;
        }
        let listed = step.index().threads.get(&row.thread);
        let agent = listed.map(|its| super::prompted::agent_name(step.index(), its));
        let request = agent.filter(|_| self.is_listed());
        step.show(News::Permission {
            permission: row.id,
            request: request.map(|agent| Box::new(self.shown(&agent))),
        });
        Ok(())
    }

    pub fn is_listed(&self) -> bool {
        self.is_open() && !self.0.is_replaced
    }

    pub fn goes(&self, step: &mut Step) -> Result<()> {
        forget(step.tx(), self.id())?;
        step.show(News::Permission {
            permission: self.id(),
            request: None,
        });
        Ok(())
    }
}

impl AcceptedAnswer {
    fn of(asked: &ApprovePermission) -> Self {
        let automation = asked
            .automation
            .as_deref()
            .filter(|edit| !edit.is_empty())
            .and_then(|edit| serde_json::to_string(edit).ok());
        Self {
            hash: asked.hash.clone(),
            leaves_out: asked.leaves_out.clone(),
            automation,
        }
    }
}

impl ApprovedRequest {
    #[cfg(test)]
    pub fn id(&self) -> PermissionId {
        self.0.id()
    }

    pub fn title(&self) -> &str {
        self.0.title()
    }

    pub fn save(&self, step: &mut Step) -> Result<()> {
        self.0.save(step)
    }
}

pub(super) fn is_done(step: &mut Step, id: PermissionId, outcome: &Outcome) -> Result<()> {
    if let Some(mut request) = one(step.tx(), id)? {
        if let Some((whose, needs)) = outcome.awaits {
            await_sign_in(
                step,
                request.thread(),
                AwaitedSignIn {
                    whose,
                    permission: Some(request.id()),
                    needs,
                },
            )?;
        }
        request.is_done(outcome);
        request.save(step)?;
    }
    Ok(())
}

struct Kept {
    id: PermissionId,
    thread: ThreadId,
    call: String,
    is_open: bool,
    request: Option<String>,
}

fn damaged(is_open: bool) -> Progress {
    let outcome = PermissionOutcome {
        end: PermissionEnd::Over,
        note: sentence(DAMAGED),
        for_the_agent: "That request is over, because meh can't read it any more. Look if it was done before you ask again.".to_owned(),
        renews_agent: false,
    };
    Progress::Ended {
        outcome,
        delivery: match is_open {
            true => Delivery::Pending,
            false => Delivery::Over,
        },
        is_refused: false,
    }
}

fn read(kept: Kept) -> StoredRequest {
    let text = kept.request.unwrap_or_default();
    match parse(&text) {
        Ok(row) => StoredRequest(row),
        Err(error) => {
            tracing::warn!("exception.message" = %error, "kept a permission request that can't be read");
            let known: Option<Value> = parse(&text).ok();
            let progress = match known {
                Some(_) => Progress::Unreadable {
                    is_open: kept.is_open,
                },
                None => damaged(kept.is_open),
            };
            let known = known.unwrap_or_default();
            let text = |name: &str| known[name].as_str().map(str::to_owned);
            StoredRequest(Row {
                id: kept.id,
                thread: kept.thread,
                call: kept.call,
                action: text("action").unwrap_or_default(),
                values: Value::Null,
                subject: text("subject").unwrap_or_default(),
                scopes: BTreeSet::new(),
                format: 0,
                title: text("title").unwrap_or_else(|| UNREADABLE.to_owned()),
                doing: String::new(),
                done: String::new(),
                declined: String::new(),
                asked_ms: known["asked_ms"].as_u64().unwrap_or_default(),
                trouble: None,
                revision: 0,
                is_unanswered: false,
                is_replaced: false,
                leaves_some_out: false,
                accepted: BTreeSet::new(),
                notes: BTreeMap::new(),
                refuses_the_rest: false,
                strict_retry: false,
                card_says: None,
                target_artifact: None,
                progress,
            })
        }
    }
}

fn all(db: &Connection, which: &str, of: &[&str]) -> Stored<Vec<StoredRequest>> {
    let sql = format!("SELECT id, thread, call, is_open, request FROM permissions WHERE {which}");
    let mut query = db.prepare(&sql)?;
    let rows = query.query_map(rusqlite::params_from_iter(of), |row| {
        let text = |at: usize| Ok::<_, rusqlite::Error>(row.get_ref(at)?.as_str().ok());
        let (id, thread) = (text(0)?, text(1)?);
        let id = id.and_then(|id| id.parse().ok());
        let its = id.zip(thread.and_then(|thread| thread.parse().ok()));
        let Some((id, thread)) = its else {
            return Ok(None);
        };
        Ok(Some(Kept {
            id,
            thread,
            call: text(2)?.unwrap_or_default().to_owned(),
            is_open: row.get(3)?,
            request: text(4)?.map(str::to_owned),
        }))
    })?;
    let rows: Vec<Option<Kept>> = rows.collect::<rusqlite::Result<_>>()?;
    Ok(rows.into_iter().flatten().map(read).collect())
}

pub fn one(db: &Connection, id: PermissionId) -> Stored<Option<StoredRequest>> {
    Ok(all(db, "id = ?1", &[&id.to_string()])?.pop())
}

pub fn by_call(db: &Connection, thread: ThreadId, call: &str) -> Stored<Option<StoredRequest>> {
    let which = "thread = ?1 AND (call = ?2 OR id IN
         (SELECT permission FROM repeated_calls WHERE thread = ?1 AND call = ?2))";
    Ok(all(db, which, &[&thread.to_string(), call])?.pop())
}

pub fn of_thread(db: &Connection, thread: ThreadId) -> Stored<Vec<StoredRequest>> {
    all(db, "thread = ?1 ORDER BY id", &[&thread.to_string()])
}

pub fn open(db: &Connection) -> Stored<Vec<StoredRequest>> {
    all(db, "is_open = 1 ORDER BY id", &[])
}

fn forget(db: &Connection, id: PermissionId) -> Stored<()> {
    forget_files(db, id)?;
    let id = id.to_string();
    let calls = "DELETE FROM repeated_calls WHERE permission = ?1
         AND thread = (SELECT thread FROM permissions WHERE id = ?1)";
    db.execute(calls, [&id])?;
    db.execute(
        "DELETE FROM extension_tool_receipts WHERE permission_id = ?1",
        [&id],
    )?;
    db.execute("DELETE FROM permissions WHERE id = ?1", [&id])?;
    Ok(())
}

pub fn add_call(
    step: &mut Step,
    request: &mut StoredRequest,
    (call, note): (&str, &str),
) -> Result<()> {
    let its = "INSERT INTO repeated_calls (thread, call, permission) SELECT ?1, ?2, ?3
         WHERE (SELECT count(*) FROM repeated_calls WHERE thread = ?1) < ?4
         ON CONFLICT DO NOTHING";
    let (thread, id) = (request.thread().to_string(), request.id().to_string());
    let added = params![thread, call, id, MOST_REPEATED_CALLS];
    let added = step.tx().execute(its, added);
    if added.map_err(crate::StoreError::from)? > 0 && !note.is_empty() {
        request.0.notes.insert(call.to_owned(), note.to_owned());
        request.save(step)?;
    }
    Ok(())
}

pub fn has_asked(db: &Connection, thread: ThreadId) -> Stored<bool> {
    let its = "SELECT EXISTS (SELECT 1 FROM permissions WHERE thread = ?1)";
    Ok(db.query_row(its, [thread.to_string()], |row| row.get(0))?)
}

pub fn is_subthread(db: &Connection, thread: ThreadId) -> Stored<bool> {
    let its = "SELECT 1 FROM subthreads WHERE thread = ?1";
    let its = db.query_row(its, [thread.to_string()], |_| Ok(()));
    Ok(its.optional()?.is_some())
}

pub fn set_subthread(db: &Connection, thread: ThreadId, is_one: bool) -> Stored<()> {
    let change = match is_one {
        true => "INSERT INTO subthreads VALUES (?1) ON CONFLICT DO NOTHING",
        false => "DELETE FROM subthreads WHERE thread = ?1",
    };
    db.execute(change, [thread.to_string()])?;
    Ok(())
}

pub fn add_message(db: &Connection, thread: ThreadId, message: MessageId) -> Stored<()> {
    let thread = thread.to_string();
    let its = "INSERT INTO client_messages (thread, id, can_lift) VALUES (?1, ?2, 1)
         ON CONFLICT DO NOTHING";
    db.execute(its, [&thread, &message.to_string()])?;
    let old = "DELETE FROM client_messages WHERE thread = ?1 AND number NOT IN
         (SELECT number FROM client_messages WHERE thread = ?1 ORDER BY number DESC LIMIT ?2)";
    db.execute(old, params![thread, MOST_MESSAGES])?;
    Ok(())
}

pub fn can_lift(db: &Connection, thread: ThreadId, message: MessageId) -> Stored<Option<bool>> {
    let its = "SELECT can_lift FROM client_messages WHERE thread = ?1 AND id = ?2";
    let of = [thread.to_string(), message.to_string()];
    Ok(db.query_row(its, of, |row| row.get(0)).optional()?)
}

pub fn has_lifted(db: &Connection, thread: ThreadId, message: MessageId) -> Stored<()> {
    let its = "UPDATE client_messages SET can_lift = 0 WHERE thread = ?1 AND id = ?2";
    db.execute(its, [thread.to_string(), message.to_string()])?;
    Ok(())
}

pub fn refuse_messages(db: &Connection, thread: ThreadId) -> Stored<()> {
    let its = "UPDATE client_messages SET can_lift = 0 WHERE thread = ?1";
    db.execute(its, [thread.to_string()])?;
    Ok(())
}

pub fn forget_messages(db: &Connection, thread: ThreadId) -> Stored<()> {
    let its = "DELETE FROM client_messages WHERE thread = ?1";
    db.execute(its, [thread.to_string()])?;
    Ok(())
}

pub fn why_cant_ask(all: &[StoredRequest], action: &AnyAction) -> Option<String> {
    let is_approved = |its: &StoredRequest| its.state() == PermissionState::Approved;
    let unanswered = all.iter().filter(|its| its.is_unanswered()).count();
    if all.len() >= MOST_FOR_A_THREAD {
        Some(TOO_MANY.to_owned())
    } else if all.iter().any(is_approved) {
        Some(IS_BEING_DONE.to_owned())
    } else if unanswered >= MOST_UNANSWERED {
        Some(NO_ANSWER_YET.to_owned())
    } else {
        let no = all.iter().find(|its| its.is_refusal_of(action))?;
        let title = no.title();
        if no.refuses_the_rest() && no.state() != PermissionState::Declined {
            return Some(format!(
                "they left out some of what you asked for, and only kept this: {title}. You can't \
                 ask for the rest, or anything else from there, until they write to you"
            ));
        }
        Some(format!(
            "they said no to this: {title}. You can't ask for it again until they write to you"
        ))
    }
}
