pub mod migration_backfill;
pub mod migration_v1;
mod queue;

pub use queue::{Known, ReplyAuthor, ReplyTarget, follow};

use super::{
    Local, Result, SavedOutcome, Store, StoreError, read_local, read_summary, retention_queries,
    subthread_summary,
};
use crate::now_ms;
use meh_daemon_common::target_columns;
use meh_link::api::Finished;
use meh_proto::{
    content::{Block, texts},
    event::{CutOff, Event, EventKind, EventOutcome, Offer, ReplyTo, Sender, Wait},
    id::{EventSubscriptionId, MessageId, PermissionId, QuestionId, SecretRequestId, ThreadId},
    thread::{Summary, ThreadTarget, WaitsForYou},
};
use meh_thread::{Hold, ItemKind, PendingOutcome, PrNews, Seen, coming};
use rusqlite::{Connection, OptionalExtension as _, Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Kept {
    pub path: String,
    pub until_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Body {
    Over {
        finished: Box<Finished>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        work: Option<String>,
    },
    WaitOver {
        note: String,
        detail: String,
        #[serde(default)]
        covers: BTreeMap<ThreadId, Seen>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        news: Vec<PrNews>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        is_automatic: bool,
    },
    WaitCancelled {
        text: String,
    },
    Goal {
        text: String,
    },
    Message {
        message: MessageId,
        content: Vec<Block>,
        from_a_person: bool,
        #[serde(default)]
        from: Option<Sender>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        artifact: Option<Box<meh_proto::artifact::ArtifactMessageOrigin>>,
        #[serde(default)]
        queued: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reply_to: Option<ReplyTo>,
    },
    Answer {
        question: QuestionId,
        asked: String,
        #[serde(default)]
        offer: Option<Box<Offer>>,
        answer: String,
        #[serde(default)]
        queued: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<Sender>,
    },
    Secret {
        id: SecretRequestId,
        name: String,
        kept: Option<Kept>,
    },
    PullRequest(PrNews),
    Events {
        subscription: EventSubscriptionId,
        connector: String,
        event: String,
        outcome: EventOutcome,
        arrived_ms: u64,
    },
    GoOn {
        why: GoesOn,
        #[serde(default)]
        steps: Vec<String>,
    },
    Lost {
        by: CutOff,
        #[serde(default)]
        background: Vec<String>,
        #[serde(default)]
        plans: Option<Vec<String>>,
    },
    Setup {
        error: String,
    },
    Emptied,
    App {
        name: String,
        text: String,
    },
    Note {
        text: String,
        #[serde(default)]
        answers: Vec<QuestionId>,
    },
    Past {
        upto: u64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum GoesOn {
    MehRestarted,
    AgentStopped,
    LimitIsOver,
    LimitMayBeOver,
    SignedIn,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    pub body: Body,
    pub starts: bool,
    pub is_doubtful: bool,
    pub event: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Id {
    Is(String),
    OfItsLine(&'static str),
    NextOf(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct NewItem {
    pub id: Id,
    pub body: Body,
    pub starts: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ItemChange {
    Put {
        item: NewItem,
        shown_by: Option<usize>,
    },
    Show {
        id: String,
        by: usize,
    },
    OnlyGoAlong(Vec<String>),
    Withdraw(Vec<String>),
    WithdrawAll(&'static str),
    WithdrawWhatsLeft,
    Hand {
        ids: Vec<String>,
        handover: String,
    },
    Heard(String),
    Sure(String),
    ComeBack {
        handover: String,
        is_doubtful: bool,
    },
    TheseComeBack(Vec<String>),
    KeepOutcome(SavedOutcome),
    Refuse(String),
    TakeBack(MessageId),
}

pub const EVENTS: &str = "events";
pub const GO_ON: &str = "go-on";
pub const PAST: &str = "past";
pub const GOAL: &str = "goal";
pub const GOAL_TURN: &str = "goal-turn";
pub const RENEWED: &str = "renewed";

#[derive(Clone, Debug, PartialEq)]
pub struct Letter {
    pub n: i64,
    pub finished: Finished,
    pub tries: u32,
}

#[derive(Debug, Default)]
pub struct Letters {
    pub next: Vec<(Letter, u64)>,
    pub unreadable: Vec<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Told {
    Here { parent: ThreadId },
    Elsewhere,
}

pub fn over(thread: ThreadId, line: u64) -> String {
    format!("over:{thread}:{line}")
}

pub fn past(session: &str) -> String {
    format!("{PAST}:{session}")
}

pub fn may_be_in_a_session(handover: &str) -> bool {
    handover.contains('-')
}

pub fn answer(question: QuestionId) -> String {
    format!("answer:{question}")
}

pub fn permission(permission: PermissionId) -> String {
    format!("permission:{permission}")
}

pub fn secret(request: SecretRequestId) -> String {
    format!("secret:{request}")
}

pub fn note_whats_coming(
    db: &Connection,
    thread: ThreadId,
    summary: &mut Summary,
    at_ms: u64,
) -> Result<()> {
    let why = whats_held(db, thread, summary)?;
    summary.store_waits_for_you(why, at_ms);
    Ok(())
}

fn whats_held(
    db: &Connection,
    thread: ThreadId,
    summary: &mut Summary,
) -> Result<Option<WaitsForYou>> {
    if !is_put_off(summary) && summary.as_stored().running {
        return Ok(None);
    }
    let coming = whats_coming(db, thread, summary)?;
    summary.store_due(coming == PendingOutcome::Starts);
    Ok(match coming {
        PendingOutcome::Held(why) => Some(why),
        _ => None,
    })
}

fn is_put_off(summary: &Summary) -> bool {
    summary.pause().is_some() || summary.sign_in.is_some() || summary.archived.is_some()
}

pub fn wont_go_on(summary: &Summary) -> bool {
    let its = summary.as_stored();
    let waits = summary.pause().is_some() || summary.sign_in.is_some();
    its.goes_on && !its.due && !waits
}

fn whats_coming(db: &Connection, thread: ThreadId, summary: &Summary) -> Result<PendingOutcome> {
    if is_put_off(summary) {
        return Ok(PendingOutcome::Nothing);
    }
    let mut query = db.prepare_cached(
        "SELECT id, body, starts, doubtful, event FROM inbox
         WHERE thread = ?1 AND state IN ('waiting', 'handed') AND starts",
    )?;
    let mut items = vec![];
    for row in query.query_map([thread.to_string()], raw)? {
        items.extend(Item::read(row?).ok());
    }
    if items.iter().any(|item| item.arrived_ms().is_some()) {
        let (local, now_ms) = (read_local(db, thread)?, now_ms());
        items.retain(|item| item.may_wake(&local, now_ms));
    }
    let items: Vec<_> = items.iter().map(|its| its.known(&summary.waits)).collect();
    if items.is_empty() && !meh_thread::goes_on_for_its_goal(summary, false) {
        return Ok(PendingOutcome::Nothing);
    }
    let local = read_local(db, thread)?;
    let for_its_goal = goes_on_for_its_goal(db, thread, summary, &local, &items)?;
    if items.is_empty() && !for_its_goal {
        return Ok(PendingOutcome::Nothing);
    }
    let asks_a_person = summary.asks_something() || local.holds_a_question();
    let hold = hold_after_the_stop(db, thread, local, &items)?;
    let is_free = hold.next_turn_is_free;
    Ok(coming(
        &items,
        hold.why(),
        is_free,
        for_its_goal,
        asks_a_person,
    ))
}

fn goes_on_for_its_goal(
    db: &Connection,
    thread: ThreadId,
    summary: &Summary,
    local: &Local,
    waiting: &[meh_thread::QueuedItem],
) -> Result<bool> {
    let was_just_changed = waiting.iter().any(meh_thread::QueuedItem::changes_its_goal);
    let holds_a_question = local.unshown.is_some() || local.unshown_secret.is_some();
    let goes_on = meh_thread::goes_on_for_its_goal(summary, was_just_changed) && !holds_a_question;
    Ok(goes_on && !holds_any(db, thread)?)
}

fn holds_any(db: &Connection, thread: ThreadId) -> Result<bool> {
    let held = "SELECT EXISTS (SELECT 1 FROM inbox WHERE thread = ?1 AND state = 'held')";
    let mut query = db.prepare_cached(held)?;
    Ok(query.query_row([thread.to_string()], |row| row.get(0))?)
}

fn withdraw_what_was_of_a_goal(db: &Connection, thread: &str) -> Result<()> {
    db.execute(
        "UPDATE inbox SET state = 'withdrawn', body = NULL
         WHERE thread = ?1 AND id GLOB ?2 AND state = 'waiting'",
        [thread, &format!("{GOAL_TURN}:*")],
    )?;
    db.execute(
        "UPDATE inbox SET state = 'withdrawn', body = NULL
         WHERE thread = ?1 AND id GLOB ?2 AND state = 'waiting' AND EXISTS (
             SELECT 1 FROM events WHERE events.thread = inbox.thread AND seq > inbox.event
             AND body ->> '$.kind' IN ('goal_set', 'goal_edited', 'goal_resumed', 'goal_stuck',
                 'goal_over', 'archived')
         )",
        [thread, &format!("{GOAL}:*")],
    )?;
    Ok(())
}

fn hold_after_the_stop(
    db: &Connection,
    thread: ThreadId,
    local: Local,
    items: &[meh_thread::QueuedItem],
) -> Result<Hold> {
    let Local { mut hold, .. } = local;
    if !hold.is_stopping() {
        return Ok(hold);
    }
    let mut query =
        db.prepare_cached("SELECT id FROM inbox WHERE thread = ?1 AND state = 'handed'")?;
    let handed = query.query_map([thread.to_string()], |row| row.get(0))?;
    hold.stays(handed.collect::<rusqlite::Result<Vec<String>>>()?);
    hold.is_over(items);
    Ok(hold)
}

pub fn handed(db: &Connection, thread: ThreadId) -> Result<Vec<String>> {
    let mut query = db.prepare_cached(
        "SELECT DISTINCT handover FROM inbox
         WHERE thread = ?1 AND state IN ('waiting', 'handed') AND state = 'handed'",
    )?;
    let rows = query.query_map([thread.to_string()], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn tell_the_parent(
    db: &Connection,
    thread: ThreadId,
    summary: &Summary,
    why: &[EventKind],
) -> Result<Option<Told>> {
    let id = thread.to_string();
    let has_moved = why.iter().any(subthread_summary::changes_its_parent);
    let Some(parent) = summary.parent else {
        if has_moved {
            db.prepare_cached("UPDATE threads SET owes_news = 0 WHERE id = ?1")?
                .execute([&id])?;
        }
        return Ok(None);
    };
    let goes_on = summary.goes_on_by_itself();
    let owed: bool = db
        .prepare_cached("SELECT owes_news FROM threads WHERE id = ?1")?
        .query_row([&id], |row| row.get(0))?;
    if owed != goes_on {
        db.prepare_cached("UPDATE threads SET owes_news = ?2 WHERE id = ?1")?
            .execute(params![id, goes_on])?;
    }
    let is_news =
        owed || has_moved || subthread_summary::waits_for_someone_now(db, thread, summary, why)?;
    if goes_on || !is_news {
        return Ok(None);
    }
    tell(
        db,
        parent,
        subthread_summary::of(db, thread, parent, summary, why)?,
    )
}

pub fn tell_of_deleting(db: &Connection, thread: ThreadId) -> Result<Option<Told>> {
    let owed = "SELECT owes_news FROM threads WHERE id = ?1";
    let owed = db.query_row(owed, [thread.to_string()], |row| row.get::<_, bool>(0));
    let summary = read_summary(db, thread)?;
    let Some((parent, summary)) = summary.and_then(|its| Some((its.parent?, its))) else {
        return Ok(None);
    };
    if !owed? {
        return Ok(None);
    }
    tell(
        db,
        parent,
        subthread_summary::of_deleted(thread, parent, &summary),
    )
}

fn tell(db: &Connection, parent: ThreadId, finished: Finished) -> Result<Option<Told>> {
    let elsewhere = elsewhere(db, finished.thread, parent)?;
    let has_parent = match elsewhere {
        Some(_) => false,
        None => read_summary(db, parent)?.is_some(),
    };
    if !has_parent {
        send(db, finished.from(elsewhere))?;
        return Ok(Some(Told::Elsewhere));
    }
    put_news(db, finished, None)?;
    Ok(Some(Told::Here { parent }))
}

fn elsewhere(db: &Connection, thread: ThreadId, parent: ThreadId) -> Result<Option<ThreadTarget>> {
    let its = "SELECT child.project, child.space, child.chat
         FROM threads child LEFT JOIN threads parent ON parent.id = ?2
         WHERE child.id = ?1
             AND (child.project, child.space, child.chat)
                 IS NOT (parent.project, parent.space, parent.chat)";
    let both = [thread.to_string(), parent.to_string()];
    let read = |row: &Row| target_columns::read(row, 0);
    let its = db.prepare_cached(its)?.query_row(both, read);
    Ok(its.optional()?.flatten())
}

fn send(db: &Connection, finished: Finished) -> Result<()> {
    let (to, id) = (
        finished.parent,
        over(finished.thread, finished.line.unwrap_or_default()),
    );
    let work = None;
    let body = serde_json::to_string(&Body::Over {
        finished: Box::new(finished),
        work,
    })?;
    db.execute(
        "INSERT OR IGNORE INTO outbox (to_thread, id, body, tries, next_at_ms)
         VALUES (?1, ?2, ?3, 0, 0)",
        [to.to_string(), id, body],
    )?;
    Ok(())
}

fn put_news(db: &Connection, finished: Finished, work: Option<String>) -> Result<bool> {
    let parent = finished.parent;
    let id = over(finished.thread, finished.line.unwrap_or_default());
    let (id, body, starts) = (
        Id::Is(id),
        Body::Over {
            finished: Box::new(finished),
            work,
        },
        false,
    );
    put(db, parent, &NewItem { id, body, starts }, None)
}

fn id_of(db: &Connection, thread: &str, id: &Id, event: Option<u64>) -> Result<String> {
    let series = match id {
        Id::Is(id) => return Ok(id.clone()),
        Id::OfItsLine(what) => {
            let last = "SELECT coalesce(max(seq), 0) FROM events WHERE thread = ?1";
            let line = match event {
                Some(line) => line as i64,
                None => db.query_row(last, [thread], |row| row.get(0))?,
            };
            return Ok(format!("{what}:{line}"));
        }
        Id::NextOf(series) => series,
    };
    withdraw_all(db, thread, series)?;
    let known = "SELECT count(*) + 1 FROM inbox WHERE thread = ?1 AND id >= ?2 AND id < ?3";
    let its = [thread, &format!("{series}:"), &format!("{series};")];
    let n: i64 = db.query_row(known, its, |row| row.get(0))?;
    Ok(format!("{series}:{n}"))
}

fn withdraw_all(db: &Connection, thread: &str, series: &str) -> Result<()> {
    db.execute(
        "UPDATE inbox SET state = 'withdrawn', body = NULL
         WHERE thread = ?1 AND id >= ?2 AND id < ?3 AND state = 'waiting'",
        [thread, &format!("{series}:"), &format!("{series};")],
    )?;
    Ok(())
}

fn put(db: &Connection, thread: ThreadId, item: &NewItem, event: Option<u64>) -> Result<bool> {
    if retention_queries::has_expired(db, thread)? {
        return Ok(false);
    }
    let id = id_of(db, &thread.to_string(), &item.id, event)?;
    let added = db.execute(
        "INSERT INTO inbox (thread, id, place, body, state, starts, doubtful, event)
         VALUES (?1, ?2, (SELECT coalesce(max(place), 0) + 1 FROM inbox WHERE thread = ?1),
                 ?3, 'waiting', ?4, 0, ?5)
         ON CONFLICT (thread, id) DO UPDATE
         SET place = excluded.place, body = excluded.body, state = excluded.state,
             starts = excluded.starts, event = excluded.event
         WHERE state = 'pending'",
        params![
            thread.to_string(),
            id,
            serde_json::to_string(&item.body)?,
            item.starts,
            event.map(|event| event as i64)
        ],
    )?;
    Ok(added > 0)
}

fn keep_outcome(db: &Connection, thread: ThreadId, outcome: &SavedOutcome) -> Result<()> {
    if retention_queries::has_expired(db, thread)? {
        return Ok(());
    }
    db.execute(
        "INSERT OR IGNORE INTO inbox (thread, id, place, body, state, starts, doubtful)
         VALUES (?1, ?2, (SELECT coalesce(max(place), 0) + 1 FROM inbox WHERE thread = ?1),
                 ?3, 'pending', 0, 0)",
        params![
            thread.to_string(),
            permission(outcome.permission),
            serde_json::to_string(outcome)?
        ],
    )?;
    Ok(())
}

pub fn change(db: &Connection, thread: ThreadId, change: &ItemChange, lines: &[u64]) -> Result<()> {
    let own = thread.to_string();
    let each = |ids: &[String], sql: &str| {
        let mut query = db.prepare_cached(sql)?;
        for id in ids {
            query.execute([&own, id])?;
        }
        Ok::<_, StoreError>(())
    };
    match change {
        ItemChange::Put { item, shown_by } => {
            let line = shown_by.and_then(|by| lines.get(by).copied());
            put(db, thread, item, line)?;
        }
        ItemChange::Show { id, by } => {
            let line = lines.get(*by).map(|line| *line as i64);
            db.execute(
                "UPDATE inbox SET event = ?3 WHERE thread = ?1 AND id = ?2",
                params![own, id, line],
            )?;
        }
        ItemChange::OnlyGoAlong(ids) => each(
            ids,
            "UPDATE inbox SET starts = 0, body = json_set(body, '$.is_a_try', json('false'))
             WHERE thread = ?1 AND id = ?2 AND state = 'waiting'",
        )?,
        ItemChange::Withdraw(ids) => each(
            ids,
            "UPDATE inbox SET state = 'withdrawn', body = NULL
             WHERE thread = ?1 AND id = ?2 AND state = 'waiting'",
        )?,
        ItemChange::WithdrawAll(series) => withdraw_all(db, &own, series)?,
        ItemChange::WithdrawWhatsLeft => {
            db.execute(
                "UPDATE inbox SET body = NULL,
                     state = iif(state IN ('waiting', 'held', 'handed', 'pending'), 'withdrawn',
                         state)
                 WHERE thread = ?1",
                [&own],
            )?;
        }
        ItemChange::Hand { ids, handover } => {
            for id in ids {
                db.execute(
                    "UPDATE inbox SET state = 'handed', handover = ?3
                     WHERE thread = ?1 AND id = ?2 AND state = 'waiting'",
                    [&own, id, handover],
                )?;
            }
        }
        ItemChange::Heard(handover) => hear(db, &own, handover)?,
        ItemChange::Sure(handover) => {
            db.execute(
                "UPDATE inbox SET body = NULL
                 WHERE thread = ?1 AND handover = ?2 AND state = 'heard'
                 AND body ->> '$.is' != 'wait_over'",
                [&own, handover],
            )?;
        }
        ItemChange::ComeBack {
            handover,
            is_doubtful,
        } => {
            db.execute(
                "UPDATE inbox SET state = 'waiting', handover = NULL,
                     doubtful = doubtful OR ?3
                 WHERE thread = ?1 AND body IS NOT NULL
                 AND handover = ?2 AND state IN ('handed', 'heard')",
                params![own, handover, is_doubtful],
            )?;
            withdraw_what_was_of_a_goal(db, &own)?;
        }
        ItemChange::TheseComeBack(ids) => {
            each(
                ids,
                "UPDATE inbox SET state = 'waiting', handover = NULL
                 WHERE thread = ?1 AND id = ?2 AND state = 'handed'",
            )?;
            withdraw_what_was_of_a_goal(db, &own)?;
        }
        ItemChange::KeepOutcome(outcome) => keep_outcome(db, thread, outcome)?,
        ItemChange::Refuse(id) => {
            db.execute(
                "UPDATE inbox SET state = 'refused', body = NULL
                 WHERE thread = ?1 AND id = ?2 AND state = 'handed'",
                [&own, id],
            )?;
        }
        ItemChange::TakeBack(id) => queue::take_back(db, thread, *id)?,
    }
    Ok(())
}

fn hear(db: &Connection, thread: &str, handover: &str) -> Result<()> {
    let handed = {
        let mut query = db.prepare_cached(
            "SELECT id FROM inbox
             WHERE thread = ?1 AND handover = ?2 AND state = 'handed'
             ORDER BY heard_as IS NULL, heard_as, place",
        )?;
        let rows = query.query_map([thread, handover], |row| row.get(0))?;
        rows.collect::<rusqlite::Result<Vec<String>>>()?
    };
    for id in handed {
        db.execute(
            "UPDATE inbox SET state = 'heard',
                 heard_as = (SELECT coalesce(max(heard_as), 0) + 1 FROM inbox WHERE thread = ?1)
             WHERE thread = ?1 AND id = ?2",
            [thread, &id],
        )?;
    }
    Ok(())
}

type Raw = (String, String, bool, bool, Option<i64>);

fn raw(row: &Row<'_>) -> rusqlite::Result<Raw> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
    ))
}

impl Store {
    pub fn waiting(&self, thread: ThreadId) -> Result<Vec<Item>> {
        let mut query = self.db.prepare_cached(
            "SELECT id, body, starts, doubtful, event FROM inbox
             WHERE thread = ?1 AND state = 'waiting'
             ORDER BY heard_as IS NULL, heard_as, place",
        )?;
        let rows = query.query_map([thread.to_string()], raw)?;
        self.read_items(thread, rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn paused(&self, thread: ThreadId) -> Result<Vec<Item>> {
        let mut query = self.db.prepare_cached(
            "SELECT id, body, starts, doubtful, event FROM inbox
             WHERE thread = ?1 AND state = 'held'
             ORDER BY heard_as IS NULL, heard_as, place",
        )?;
        let rows = query.query_map([thread.to_string()], raw)?;
        self.read_items(thread, rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn told_in(&self, thread: ThreadId, handover: &str) -> Result<Vec<Item>> {
        let mut query = self.db.prepare_cached(
            "SELECT id, body, starts, doubtful, event FROM inbox
             WHERE thread = ?1 AND body IS NOT NULL
             AND handover = ?2 AND state IN ('handed', 'heard')
             ORDER BY heard_as IS NULL, heard_as, place",
        )?;
        let rows = query.query_map([&thread.to_string(), handover], raw)?;
        self.read_items(thread, rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn last_heard(&self, thread: ThreadId, but: &[String]) -> Result<Option<String>> {
        let mut query = self.db.prepare_cached(
            "SELECT handover FROM inbox WHERE thread = ?1 AND state = 'heard'
             AND handover GLOB '*-*' GROUP BY handover ORDER BY max(heard_as) DESC",
        )?;
        let rows = query.query_map([thread.to_string()], |row| row.get::<_, String>(0))?;
        for handover in rows {
            let handover = handover?;
            if !but.contains(&handover) {
                return Ok(Some(handover));
            }
        }
        Ok(None)
    }

    fn read_items(&self, thread: ThreadId, rows: Vec<Raw>) -> Result<Vec<Item>> {
        let mut items = vec![];
        for row in rows {
            let id = row.0.clone();
            match Item::read(row) {
                Ok(item) => items.push(item),
                Err(error) => self.leave_unread(thread, &id, &error)?,
            }
        }
        Ok(items)
    }

    fn leave_unread(&self, thread: ThreadId, id: &str, error: &serde_json::Error) -> Result<()> {
        meh_telemetry::report!(error, "gen_ai.conversation.id" = %thread, id, "couldn't read an item of an inbox");
        self.db.execute(
            "UPDATE inbox SET state = 'unreadable' WHERE thread = ?1 AND id = ?2",
            [&thread.to_string(), id],
        )?;
        Ok(())
    }

    pub fn lines_not_heard(&self, thread: ThreadId) -> Result<Vec<u64>> {
        let mut query = self.db.prepare_cached(
            "SELECT event FROM inbox AS its
             WHERE thread = ?1 AND event IS NOT NULL AND (
                 state IN ('waiting', 'held', 'handed', 'refused') OR state = 'withdrawn' AND EXISTS (
                     SELECT 1 FROM inbox AS wait, json_each(
                         iif(json_valid(wait.body), wait.body, '{}'), '$.covers'
                     ) AS seen
                     WHERE wait.thread = ?1 AND wait.state IN ('waiting', 'handed')
                     AND wait.id GLOB 'wait:*' AND its.id GLOB 'over:' || seen.key || ':*'
                 )
             )
             UNION ALL
             SELECT seq FROM events WHERE thread = ?1 AND body ->> '$.kind' = 'answered'
             AND body ->> '$.elicitation' = 1",
        )?;
        let rows = query.query_map([thread.to_string()], |row| row.get::<_, i64>(0))?;
        rows.map(|line| Ok(line? as u64)).collect()
    }

    pub fn has_item(&self, thread: ThreadId, id: &str) -> Result<bool> {
        let known = "SELECT EXISTS (SELECT 1 FROM inbox WHERE thread = ?1 AND id = ?2)";
        let mut query = self.db.prepare_cached(known)?;
        Ok(query.query_row([&thread.to_string(), id], |row| row.get(0))?)
    }

    pub fn has_heard_any(&self, thread: ThreadId, ids: &[String]) -> Result<bool> {
        let heard = "SELECT EXISTS (
             SELECT 1 FROM inbox WHERE thread = ?1 AND id = ?2 AND state = 'heard'
         )";
        let mut query = self.db.prepare_cached(heard)?;
        for id in ids {
            if query.query_row([&thread.to_string(), id], |row| row.get(0))? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn pending_outcome(
        &self,
        thread: ThreadId,
        id: PermissionId,
    ) -> Result<Option<SavedOutcome>> {
        let pending = "SELECT body FROM inbox
             WHERE thread = ?1 AND id = ?2 AND state = 'pending' AND body IS NOT NULL";
        let its = [thread.to_string(), permission(id)];
        let row = |row: &Row<'_>| row.get::<_, String>(0);
        let body = self.db.query_row(pending, its, row).optional()?;
        Ok(body.map(|body| serde_json::from_str(&body)).transpose()?)
    }
    pub fn holds_any(&self, thread: ThreadId) -> Result<bool> {
        holds_any(&self.db, thread)
    }

    pub fn goes_on_for_its_goal(
        &self,
        thread: ThreadId,
        summary: &Summary,
        local: &Local,
        waiting: &[meh_thread::QueuedItem],
    ) -> Result<bool> {
        goes_on_for_its_goal(&self.db, thread, summary, local, waiting)
    }

    pub fn had_the_goal(&self, thread: ThreadId, id: MessageId) -> Result<bool> {
        let had = "SELECT EXISTS (
             SELECT 1 FROM events WHERE thread = ?1 AND body ->> '$.kind' = 'goal_set'
             AND body ->> '$.id' = ?2
         )";
        let its = [thread.to_string(), id.to_string()];
        Ok(self.db.query_row(had, its, |row| row.get(0))?)
    }

    pub fn knows(&self, thread: ThreadId, message: Option<MessageId>) -> Result<bool> {
        let Some(id) = message else { return Ok(false) };
        Ok(self.message(thread, id)? != Known::Never)
    }

    pub fn has_link(&self, thread: ThreadId, uri: &str) -> Result<bool> {
        let mut query = self.db.prepare_cached(
            "SELECT body FROM events WHERE thread = ?1 AND instr(body, ?2)
             AND body ->> '$.kind' IN ('user_message', 'thread_told', 'subthread_started')
             ORDER BY seq DESC",
        )?;
        let bodies = query.query_map(params![thread.to_string(), uri], |row| {
            row.get::<_, String>(0)
        })?;
        let is_it =
            |block: &Block| matches!(block, Block::ResourceLink { uri: its, .. } if its == uri);
        for body in bodies {
            let event: Event = serde_json::from_str(&body?)?;
            let files = match &event.kind {
                EventKind::UserMessage { content, .. } => content,
                EventKind::ThreadTold { files, .. } | EventKind::SubthreadStarted { files, .. } => {
                    files
                }
                _ => continue,
            };
            if files.iter().any(is_it) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn names(&self, thread: ThreadId, paths: &[String]) -> Result<bool> {
        if paths.is_empty() {
            return Ok(false);
        }
        let names: Vec<Option<&str>> = paths
            .iter()
            .map(|path| path.rsplit(['/', '\\']).find(|part| !part.is_empty()))
            .collect();
        let common_name = names.first().and_then(|first| {
            let name = (*first)?;
            let is_simple = name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b" ._+-".contains(&b));
            (is_simple && names.iter().all(|other| *other == Some(name))).then_some(name)
        });
        let matches = |body: &str| -> Result<bool> {
            let event: Event = serde_json::from_str(body)?;
            let (content, question) = match &event.kind {
                EventKind::AgentMessage { content, .. }
                | EventKind::Replied { content, .. }
                | EventKind::UserMessage { content, .. } => (&content[..], None),
                EventKind::Asked { question, .. } => (&[][..], Some(question)),
                EventKind::Step(step) => {
                    let in_files = step.files.iter().any(|file| {
                        let wsl = crate::habitat::windows_to_wsl_path(&file.path);
                        paths.iter().any(|candidate| {
                            file.path == *candidate || wsl.as_deref() == Some(candidate.as_str())
                        })
                    });
                    return Ok(in_files || blocks_name_file(&step.result, paths));
                }
                _ => return Ok(false),
            };
            if blocks_name_file(content, paths) {
                return Ok(true);
            }
            let question = question.map(String::as_str);
            Ok(texts(content)
                .chain(question)
                .any(|text| paths.iter().any(|candidate| names_path(text, candidate))))
        };
        match common_name {
            Some(name) => {
                let mut query = self.db.prepare_cached(
                    "SELECT body FROM events WHERE thread = ?1
                     AND (instr(body, ?2) > 0 OR instr(body, '%') > 0)
                     AND (
                         body ->> '$.kind' IN ('agent_message', 'replied', 'asked', 'user_message')
                         AND (body ->> '$.kind' != 'user_message' OR body ->> '$.from' IS NOT NULL)
                         OR (body ->> '$.kind' = 'step' AND (
                             json_type(body, '$.files') = 'array'
                             OR json_type(body, '$.result') = 'array'
                         ))
                     )
                     ORDER BY seq DESC",
                )?;
                let rows = query.query_map(params![thread.to_string(), name], |row| {
                    row.get::<_, String>(0)
                })?;
                for body in rows {
                    if matches(&body?)? {
                        return Ok(true);
                    }
                }
            }
            None => {
                let mut query = self.db.prepare_cached(
                    "SELECT body FROM events WHERE thread = ?1
                     AND (
                         body ->> '$.kind' IN ('agent_message', 'replied', 'asked', 'user_message')
                         AND (body ->> '$.kind' != 'user_message' OR body ->> '$.from' IS NOT NULL)
                         OR (body ->> '$.kind' = 'step' AND (
                             json_type(body, '$.files') = 'array'
                             OR json_type(body, '$.result') = 'array'
                         ))
                     )
                     ORDER BY seq DESC",
                )?;
                let rows = query.query_map([thread.to_string()], |row| row.get::<_, String>(0))?;
                for body in rows {
                    if matches(&body?)? {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    pub fn has_started_subthreads(&self, thread: ThreadId) -> Result<bool> {
        let has = "SELECT EXISTS (
             SELECT 1 FROM events WHERE thread = ?1 AND (
                 body ->> '$.kind' = 'subthread_started'
                 OR (body ->> '$.kind' = 'suggestion_over'
                     AND body ->> '$.end' = 'started'
                     AND json_extract(body, '$.subthread') = 1)
                 OR (body ->> '$.kind' = 'thread_split_off'
                     AND json_extract(body, '$.subthread') = 1)
             )
         )";
        Ok(self
            .db
            .query_row(has, [thread.to_string()], |row| row.get(0))?)
    }

    pub fn owes_news(&self, thread: ThreadId) -> Result<bool> {
        let owes = "SELECT owes_news FROM threads WHERE id = ?1";
        let row = |row: &Row<'_>| row.get(0);
        Ok(self.db.query_row(owes, [thread.to_string()], row)?)
    }

    pub fn handed(&self, thread: ThreadId) -> Result<Vec<String>> {
        handed(&self.db, thread)
    }

    pub fn is_covered(&self, thread: ThreadId, item: &Item) -> Result<bool> {
        let Body::Over { finished, .. } = &item.body else {
            return Ok(false);
        };
        let mut query = self.db.prepare_cached(
            "SELECT body -> ('$.covers.' || ?2) FROM inbox
             WHERE thread = ?1 AND id GLOB 'wait:*' AND CASE
                 WHEN json_valid(body) THEN body -> ('$.covers.' || ?2) IS NOT NULL
             END",
        )?;
        let its = [thread.to_string(), finished.thread.to_string()];
        let rows = query.query_map(its, |row| row.get::<_, String>(0))?;
        for seen in rows {
            let Ok(seen) = serde_json::from_str::<Seen>(&seen?) else {
                continue;
            };
            let is_the_same = finished.line.unwrap_or_default() <= seen.line;
            let has_told =
                finished.question.is_none() && (seen.needs_you || !finished.waits_for_you);
            if is_the_same && has_told {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn has_news(&self, finished: &Finished) -> Result<bool> {
        let line = finished.line.unwrap_or_default();
        let known = "SELECT EXISTS (SELECT 1 FROM inbox WHERE thread = ?1 AND id = ?2)";
        let its = [finished.parent.to_string(), over(finished.thread, line)];
        Ok(self.db.query_row(known, its, |row| row.get(0))?)
    }

    pub fn has_news_on_its_way(&self, parent: ThreadId, child: ThreadId) -> Result<bool> {
        let its = "SELECT body FROM outbox WHERE to_thread = ?1";
        let mut its = self.db.prepare_cached(its)?;
        let its = its.query_map([parent.to_string()], |row| row.get::<_, String>(0))?;
        for body in its {
            let Ok(Body::Over { finished, .. }) = serde_json::from_str(&body?) else {
                continue;
            };
            if finished.thread == child && !self.has_news(&finished)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn put_news(&mut self, finished: Finished, work: Option<String>) -> Result<bool> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if read_summary(&tx, finished.parent)?.is_none() {
            return Err(StoreError::NoThread);
        }
        let is_new = put_news(&tx, finished, work)?;
        tx.commit()?;
        Ok(is_new)
    }

    pub fn letters(&self) -> Result<Letters> {
        let mut query = self.db.prepare_cached(
            "SELECT n, to_thread, body, tries, next_at_ms FROM outbox ORDER BY n",
        )?;
        let rows = query.query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get(3)?,
                row.get::<_, i64>(4)?,
            ))
        })?;
        let (mut letters, mut has_one) = (Letters::default(), BTreeSet::new());
        for row in rows {
            let (n, to, body, tries, next_at_ms) = row?;
            if has_one.contains(&to) {
                continue;
            }
            let Ok(Body::Over { finished, .. }) = serde_json::from_str(&body) else {
                letters.unreadable.push(n);
                continue;
            };
            has_one.insert(to);
            let letter = Letter {
                n,
                finished: *finished,
                tries,
            };
            letters.next.push((letter, next_at_ms as u64));
        }
        Ok(letters)
    }

    pub fn letter_arrived(&self, n: i64) -> Result<()> {
        self.db.execute("DELETE FROM outbox WHERE n = ?1", [n])?;
        Ok(())
    }

    pub fn try_letter_again(&self, n: i64, at_ms: u64) -> Result<()> {
        self.db.execute(
            "UPDATE outbox SET tries = tries + 1, next_at_ms = ?2 WHERE n = ?1",
            params![n, at_ms as i64],
        )?;
        Ok(())
    }

    pub fn try_letters_now(&self) -> Result<()> {
        self.db
            .execute("UPDATE outbox SET next_at_ms = 0 WHERE next_at_ms > 0", [])?;
        Ok(())
    }
}

impl Item {
    pub fn is_one_of(&self, sent: &[MessageId]) -> bool {
        let is_it =
            |id: &MessageId| self.id == queue::message(*id) || self.id == format!("answer:{id}");
        sent.iter().any(is_it)
    }

    fn read((id, body, starts, is_doubtful, event): Raw) -> serde_json::Result<Self> {
        Ok(Self {
            id,
            body: serde_json::from_str(&body)?,
            starts,
            is_doubtful,
            event: event.map(|event| event as u64),
        })
    }

    pub fn arrived_ms(&self) -> Option<u64> {
        let Body::Events { arrived_ms, .. } = &self.body else {
            return None;
        };
        Some(*arrived_ms)
    }

    pub fn wakes_at_ms(&self, local: &Local, now_ms: u64) -> Option<u64> {
        local.event_wakes.next_ms(self.arrived_ms()?, now_ms)
    }

    pub fn may_wake(&self, local: &Local, now_ms: u64) -> bool {
        self.arrived_ms().is_none()
            || self
                .wakes_at_ms(local, now_ms)
                .is_some_and(|at| at <= now_ms)
    }

    pub fn known(&self, waits: &[Wait]) -> meh_thread::QueuedItem {
        meh_thread::QueuedItem {
            id: self.id.clone(),
            what: self.what(waits),
            starts: self.starts,
        }
    }

    pub fn what(&self, waits: &[Wait]) -> ItemKind {
        match &self.body {
            Body::Message { from_a_person, .. } => ItemKind::Message {
                from_a_person: *from_a_person,
            },
            Body::Answer { from, .. } => ItemKind::Answer {
                from_a_person: from.is_none(),
            },
            Body::Secret { .. } => ItemKind::Answer {
                from_a_person: true,
            },
            Body::Note { answers, .. } if !answers.is_empty() => ItemKind::Answer {
                from_a_person: true,
            },
            Body::Over { finished, .. } => ItemKind::Subthread {
                is_shown: self.event.is_some(),
                is_awaited: waits
                    .iter()
                    .any(|wait| !wait.is_automatic && wait.is_for(finished.thread)),
            },
            Body::GoOn { .. } => ItemKind::GoOn,
            Body::Goal { .. } => ItemKind::Goal,
            Body::Lost { .. } => ItemKind::Lost,
            Body::Past { .. } => ItemKind::Past,
            Body::Events { .. } => ItemKind::Event,
            Body::WaitOver {
                is_automatic: true, ..
            } => ItemKind::AutoWait,
            Body::WaitOver { .. }
            | Body::WaitCancelled { .. }
            | Body::PullRequest(_)
            | Body::Setup { .. }
            | Body::Emptied
            | Body::App { .. }
            | Body::Note { .. } => ItemKind::News,
        }
    }

    pub fn is_message(&self) -> bool {
        matches!(self.what(&[]), ItemKind::Message { .. })
    }

    pub fn goes_on(&self) -> bool {
        self.what(&[]) == ItemKind::GoOn
    }
}

fn is_home_spelling(path: &str) -> bool {
    path == "~" || path.starts_with("~/") || path.starts_with("~\\")
}

fn percent_decode_once(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let hex = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    };
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some((hi, lo)) = bytes.get(i + 1).zip(bytes.get(i + 2))
            && let (Some(hi), Some(lo)) = (hex(*hi), hex(*lo))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_owned())
}

fn markdown_link_destinations(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'[' {
            let mut depth = 0_usize;
            let mut at = i;
            let end_limit = (i + 1000).min(bytes.len());
            let mut close = None;
            while at < end_limit {
                match bytes[at] {
                    b'\\' => at += 2,
                    b'[' => {
                        depth += 1;
                        at += 1;
                    }
                    b']' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            close = Some(at);
                            break;
                        }
                        at += 1;
                    }
                    _ => at += 1,
                }
            }
            if let Some(close) = close
                && bytes.get(close + 1) == Some(&b'(')
            {
                let limit = text.floor_char_boundary((close + 2 + 4096).min(text.len()));
                let rest = &text[close + 2..limit];
                let trimmed = rest.trim_start();
                let dest = if let Some(after) = trimmed.strip_prefix('<') {
                    after
                        .find(['>', '\n'])
                        .and_then(|end| (after.as_bytes()[end] == b'>').then_some(&after[..end]))
                } else {
                    let mut parens = 0_usize;
                    let mut end = 0;
                    let rb = trimmed.as_bytes();
                    while end < rb.len() {
                        match rb[end] {
                            b'\\' => end = (end + 2).min(rb.len()),
                            b'(' => {
                                parens += 1;
                                end += 1;
                            }
                            b')' if parens == 0 => break,
                            b')' => {
                                parens -= 1;
                                end += 1;
                            }
                            b' ' | b'\t' | b'\n' | b'\r' => break,
                            _ => end += 1,
                        }
                    }
                    let after = trimmed[end..].trim_start();
                    let closed = after.starts_with(')')
                        || (after.starts_with(['"', '\'']) && after[1..].contains(')'));
                    (end > 0 && closed).then_some(&trimmed[..end])
                };
                if let Some(dest) = dest {
                    let decoded = percent_decode_once(dest.trim());
                    let normalized = decoded
                        .strip_prefix("file://localhost")
                        .or_else(|| decoded.strip_prefix("file://"))
                        .unwrap_or(&decoded);
                    let normalized = strip_windows_file_slash(normalized);
                    out.push(normalized.to_owned());
                }
                i = close + 2;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn strip_windows_file_slash(path: &str) -> &str {
    let bytes = path.as_bytes();
    let is_drive = bytes.len() >= 4
        && bytes[0] == b'/'
        && bytes[1].is_ascii_alphabetic()
        && bytes[2] == b':'
        && bytes[3] == b'/';
    if is_drive { &path[1..] } else { path }
}

fn file_uri_path(uri: &str) -> Option<String> {
    let rest = uri
        .strip_prefix("file://localhost")
        .or_else(|| uri.strip_prefix("file://"))?;
    let without_query = rest.split(['?', '#']).next()?;
    let decoded = percent_decode_once(without_query);
    let normalized = strip_windows_file_slash(&decoded);
    (!normalized.is_empty()).then(|| normalized.to_owned())
}

fn blocks_name_file(blocks: &[Block], paths: &[String]) -> bool {
    blocks.iter().any(|block| {
        let Block::ResourceLink { uri, .. } = block else {
            return false;
        };
        let Some(path) = file_uri_path(uri) else {
            return false;
        };
        let wsl = crate::habitat::windows_to_wsl_path(&path);
        paths
            .iter()
            .any(|candidate| path == *candidate || wsl.as_deref() == Some(candidate.as_str()))
    })
}

fn names_path(text: &str, path: &str) -> bool {
    if !path.contains(['/', '\\']) {
        return false;
    }
    let in_markdown_link = markdown_link_destinations(text).into_iter().any(|dest| {
        dest == path
            || crate::habitat::strip_line_suffix(&dest).is_some_and(|(bare, _)| bare == path)
    });
    if in_markdown_link {
        return true;
    }
    if is_home_spelling(path) {
        return false;
    }
    let encoded = path.replace(' ', "%20");
    let is_part_of_a_name = |c: char| c.is_alphanumeric() || "_-/\\~@".contains(c);
    let stands_alone = |written: &str, at: usize| {
        let (before, after) = (&text[..at], &text[at + written.len()..]);
        let begins = !before.ends_with(|c| is_part_of_a_name(c) || c == '.' || c == '=');
        let mut after = after.chars();
        let ends = match after.next() {
            Some('.') => !after.next().is_some_and(is_part_of_a_name),
            next => !next.is_some_and(is_part_of_a_name),
        };
        (begins || before.ends_with("file://")) && ends
    };
    let is_written = |written: &str| {
        let mut places = text.match_indices(written);
        places.any(|(at, _)| stands_alone(written, at))
    };
    is_written(path) || is_written(&encoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_named_only_when_its_all_there() {
        for text in [
            "[the report](/tmp/my report.pdf)",
            "[the report](</tmp/my%20report.pdf>)",
            "It's in file:///tmp/my%20report.pdf",
            "`/tmp/my report.pdf`:4",
            "I wrote /tmp/my report.pdf.",
        ] {
            assert!(names_path(text, "/tmp/my report.pdf"), "{text}");
        }
        for text in [
            "/tmp/my report.pdf.old",
            "/tmp/my report.pdf/more",
            "/var/tmp/my report.pdf",
            "~/tmp/my report.pdf",
            "/tmp/my report",
            "https://x.dev/?next=/tmp/my report.pdf",
            "/tmp/my report.pdf@bak",
        ] {
            assert!(!names_path(text, "/tmp/my report.pdf"), "{text}");
        }
        for text in [
            "[Report](~/.local/share/report.md)",
            "[Report](~/.local/share/report.md#L10)",
            "[Report](<~/.local/share/report.md>)",
        ] {
            assert!(names_path(text, "~/.local/share/report.md"), "{text}");
        }
        for text in [
            "I didn't touch ~/.local/share/report.md",
            "`~/.local/share/report.md`",
            r"C:\repo\~/.local/share/report.md",
        ] {
            assert!(!names_path(text, "~/.local/share/report.md"), "{text}");
        }
        assert!(!names_path("read passwd", "passwd"));
    }

    #[test]
    fn only_a_parent_in_the_same_project_or_space_is_told_here() {
        use super::super::tests::made_in;
        use meh_proto::id::{ChatId, ProjectId, SpaceId};

        let [chat, another] = [1, 2].map(|at| ThreadTarget::Chat(ChatId::made_at(at)));
        let [project, other] = [1, 2].map(|at| ThreadTarget::Project(ProjectId::made_at(at)));
        let [space, away] = [1, 2].map(|at| ThreadTarget::Space(SpaceId::made_at(at)));
        for (own, above, is_here) in [
            (project, project, true),
            (project, other, false),
            (project, space, false),
            (space, space, true),
            (space, away, false),
            (space, project, false),
            (chat, chat, true),
            (chat, another, false),
            (chat, project, false),
            (project, chat, false),
            (chat, space, false),
            (
                project,
                ThreadTarget::Chat(ChatId::from_project(project.project().unwrap())),
                false,
            ),
        ] {
            let mut store = super::super::Store::in_memory().unwrap();
            let [child, parent] = [1, 2].map(ThreadId::made_at);
            made_in(&mut store, child, own);
            made_in(&mut store, parent, above);
            let summary = store.summary(child).unwrap().unwrap();
            let finished = subthread_summary::of_deleted(child, parent, &summary);
            let told = tell(&store.db, parent, finished).unwrap();
            let was_here = matches!(told, Some(Told::Here { .. }));
            assert_eq!(was_here, is_here, "{own:?} below {above:?}");
            let from = elsewhere(&store.db, child, parent).unwrap();
            assert_eq!(from, (!is_here).then_some(own));
            let finished = subthread_summary::of_deleted(child, parent, &summary).from(from);
            assert_eq!(finished.from_target(), Ok(from));
        }
    }

    #[test]
    fn names_matches_files_edited_in_a_step() {
        use super::super::tests::with_thread;
        use meh_proto::event::{FileChange, Step, StepKind, StepStatus};

        let mut store = super::super::Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let edited = "/home/me/.meh/accounts/antigravity/.gemini/antigravity-cli/brain/s1/plan.md";
        let step = EventKind::Step(Step {
            id: "1".into(),
            kind: StepKind::Edit,
            subject: edited.into(),
            status: StepStatus::Done,
            files: vec![FileChange {
                path: edited.into(),
                added: 12,
                removed: 0,
            }],
            result: vec![],
            helper: None,
            tool: Some("write_file".into()),
            brief: None,
            about: None,
            mcp: None,
        });
        store.append(thread, 10, step).unwrap();
        assert!(store.names(thread, &[edited.to_owned()]).unwrap());
        assert!(!store.names(thread, &["/tmp/other.md".to_owned()]).unwrap());
    }

    #[test]
    fn names_matches_percent_encoded_and_windows_drive_file_links() {
        use super::super::tests::with_thread;
        use meh_proto::id::MessageId;

        let mut store = super::super::Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let msg = EventKind::AgentMessage {
            id: MessageId::made_at(1),
            content: vec![Block::text(
                "See [cpp](file:///tmp/c%2B%2B-notes.md), [plus](/tmp/A%2BB.md), \
                 and [win](file:///C:/work/report.md).",
            )],
        };
        store.append(thread, 11, msg).unwrap();
        assert!(
            store
                .names(thread, &["/tmp/c++-notes.md".to_owned()])
                .unwrap()
        );
        assert!(store.names(thread, &["/tmp/A+B.md".to_owned()]).unwrap());
        assert!(
            store
                .names(
                    thread,
                    &[
                        "C:/work/report.md".to_owned(),
                        "/mnt/c/work/report.md".to_owned()
                    ]
                )
                .unwrap()
        );
    }

    #[test]
    fn has_started_subthreads_counts_suggested_and_split_off_subthreads() {
        use super::super::tests::with_thread;
        use meh_proto::{
            event::SuggestionEnd,
            id::{SuggestionId, ThreadId},
        };

        let mut store = super::super::Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        assert!(!store.has_started_subthreads(thread).unwrap());
        store
            .append(
                thread,
                10,
                EventKind::SuggestionOver {
                    id: SuggestionId::made_at(1),
                    end: SuggestionEnd::Started {
                        thread: ThreadId::made_at(2),
                        subthread: false,
                    },
                },
            )
            .unwrap();
        store
            .append(
                thread,
                11,
                EventKind::ThreadSplitOff {
                    thread: ThreadId::made_at(3),
                    title: "Top".into(),
                    project: None,
                    subthread: false,
                },
            )
            .unwrap();
        assert!(!store.has_started_subthreads(thread).unwrap());
        store
            .append(
                thread,
                12,
                EventKind::SuggestionOver {
                    id: SuggestionId::made_at(4),
                    end: SuggestionEnd::Started {
                        thread: ThreadId::made_at(5),
                        subthread: true,
                    },
                },
            )
            .unwrap();
        assert!(store.has_started_subthreads(thread).unwrap());

        let mut store = super::super::Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        store
            .append(
                thread,
                10,
                EventKind::ThreadSplitOff {
                    thread: ThreadId::made_at(6),
                    title: "Sub".into(),
                    project: None,
                    subthread: true,
                },
            )
            .unwrap();
        assert!(store.has_started_subthreads(thread).unwrap());
    }

    #[test]
    fn names_matches_result_only_step_file_resource_links_without_matching_prefixed_uris() {
        use super::super::tests::with_thread;
        use meh_proto::event::{Step, StepKind, StepStatus};

        let mut store = super::super::Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let step = EventKind::Step(Step {
            id: "tool-1".into(),
            kind: StepKind::Other,
            subject: "browser.screenshot".into(),
            status: StepStatus::Done,
            files: vec![],
            result: vec![
                Block::ResourceLink {
                    uri: "file:///tmp/tool%20shot.png".into(),
                    name: "shot.png".into(),
                    mime: Some("image/png".into()),
                    bytes: Some(42),
                    resource: None,
                },
                Block::ResourceLink {
                    uri: "notes+file:///tmp/prefixed.txt".into(),
                    name: "prefixed.txt".into(),
                    mime: Some("text/plain".into()),
                    bytes: Some(10),
                    resource: None,
                },
            ],
            helper: None,
            tool: Some("screenshot".into()),
            brief: None,
            about: None,
            mcp: None,
        });
        store.append(thread, 12, step).unwrap();
        assert!(
            store
                .names(thread, &["/tmp/tool shot.png".to_owned()])
                .unwrap()
        );
        assert!(
            !store
                .names(thread, &["/tmp/prefixed.txt".to_owned()])
                .unwrap()
        );
    }

    #[test]
    fn reply_target_resolves_agent_person_other_thread_edited_and_removed_messages() {
        use super::super::tests::with_thread;
        use meh_proto::id::DeviceId;

        let mut store = super::super::Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let agent_id = MessageId::made_at(10);
        let agent_seq = store
            .append(
                thread,
                10,
                EventKind::AgentMessage {
                    id: agent_id,
                    content: vec![Block::text("Initial response")],
                },
            )
            .unwrap()
            .0
            .seq;
        let found = store.reply_target(thread, agent_id).unwrap().unwrap();
        assert_eq!(found.seq, agent_seq);
        assert_eq!(found.author, ReplyAuthor::Agent);
        assert_eq!(found.content, vec![Block::text("Initial response")]);

        let person_id = MessageId::made_at(11);
        let person_seq = store
            .append(
                thread,
                11,
                EventKind::UserMessage {
                    id: person_id,
                    content: vec![Block::text("Before edit")],
                    device: Some(DeviceId::made_at(1)),
                    queued: true,
                    from: None,
                    artifact: None,
                    reply_to: None,
                },
            )
            .unwrap()
            .0
            .seq;
        store
            .append(
                thread,
                12,
                EventKind::MessageEdited {
                    id: person_id,
                    content: vec![Block::text("After edit")],
                },
            )
            .unwrap();
        let edited = store.reply_target(thread, person_id).unwrap().unwrap();
        assert_eq!(edited.seq, person_seq);
        assert_eq!(edited.author, ReplyAuthor::Person);
        assert_eq!(edited.content, vec![Block::text("After edit")]);

        store
            .append(thread, 13, EventKind::MessageRemoved { id: person_id })
            .unwrap();
        assert_eq!(store.reply_target(thread, person_id).unwrap(), None);

        let from_other = MessageId::made_at(14);
        let sender = Sender {
            thread: ThreadId::made_at(99),
            title: "Build".into(),
        };
        store
            .append(
                thread,
                14,
                EventKind::UserMessage {
                    id: from_other,
                    content: vec![Block::text(
                        "From the thread \"Build\", not the person:\n\nArtifacts ready.",
                    )],
                    device: None,
                    queued: false,
                    from: Some(sender),
                    artifact: None,
                    reply_to: None,
                },
            )
            .unwrap();
        let other = store.reply_target(thread, from_other).unwrap().unwrap();
        assert_eq!(other.author, ReplyAuthor::Thread("Build".into()));
        assert_eq!(other.content, vec![Block::text("Artifacts ready.")]);
    }
}
