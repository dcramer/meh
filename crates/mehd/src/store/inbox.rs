pub mod begin;

use super::{Local, Result, Store, StoreError, news, read_local, read_summary};
use meh_link::api::Finished;
use meh_proto::{
    event::{EventKind, SubthreadEnd},
    id::ThreadId,
    thread::Summary,
};
use rusqlite::{Connection, Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    pub line: u64,
    pub needs_you: bool,
}

impl Seen {
    pub const DELETED: Self = Self {
        line: u64::MAX,
        needs_you: true,
    };
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Body {
    Over {
        finished: Finished,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        work: Option<String>,
    },
    WaitOver {
        note: String,
        detail: String,
        #[serde(default)]
        covers: BTreeMap<ThreadId, Seen>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    pub place: u64,
    pub body: Body,
    pub starts: bool,
    pub is_doubtful: bool,
    pub event: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NewItem {
    pub id: String,
    pub body: Body,
    pub starts: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ItemChange {
    Put { item: NewItem, shown_by: usize },
    Show { id: String, by: usize },
    Withdraw(Vec<String>),
    Hand { ids: Vec<String>, handover: String },
    Heard,
    ComeBack { is_doubtful: bool },
    TheseComeBack { ids: Vec<String>, is_doubtful: bool },
    Refuse,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Letter {
    pub n: i64,
    pub to: ThreadId,
    pub body: Body,
    pub tries: u32,
}

#[derive(Debug, Default)]
pub struct Letters {
    pub next: Vec<(Letter, u64)>,
    pub unreadable: Vec<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Told {
    Here { parent: ThreadId, is_for_you: bool },
    Elsewhere,
}

pub fn over(thread: ThreadId, line: u64) -> String {
    format!("over:{thread}:{line}")
}

pub fn note_whats_coming(db: &Connection, thread: ThreadId, summary: &mut Summary) -> Result<()> {
    let is_held = summary.pause().is_some() || summary.sign_in.is_some();
    if is_held || summary.archived.is_some() {
        summary.store_due(false);
        return Ok(());
    }
    if summary.as_stored().running {
        return Ok(());
    }
    let local = read_local(db, thread)?;
    let is_told_something = local.nudge.is_some() || local.unheard.is_some();
    let is_due = is_told_something || has_a_message(db, thread, &local)? || {
        let mut query = db.prepare_cached(
            "SELECT EXISTS (
                 SELECT 1 FROM inbox
                 WHERE thread = ?1 AND state IN ('waiting', 'handed') AND starts AND place > ?2
             )",
        )?;
        query.query_row(
            params![thread.to_string(), local.held_items as i64],
            |row| row.get(0),
        )?
    };
    summary.store_due(is_due);
    Ok(())
}

fn has_a_message(db: &Connection, thread: ThreadId, local: &Local) -> Result<bool> {
    let mut query = db.prepare_cached(
        "SELECT EXISTS (
             SELECT 1 FROM events AS said
             WHERE thread = ?1 AND seq > ?2 AND body ->> '$.kind' = 'user_message'
             AND NOT EXISTS (
                 SELECT 1 FROM events
                 WHERE thread = ?1 AND seq > said.seq
                 AND body ->> '$.kind' = 'message_removed'
                 AND body ->> '$.id' = said.body ->> '$.id'
             )
         )",
    )?;
    let after = local.delivered.max(local.held_at) as i64;
    Ok(query.query_row(params![thread.to_string(), after], |row| row.get(0))?)
}

pub fn tell_the_parent(
    db: &Connection,
    thread: ThreadId,
    summary: &Summary,
    why: &[EventKind],
) -> Result<Option<Told>> {
    let Some(parent) = summary.parent else {
        return Ok(None);
    };
    let id = thread.to_string();
    let goes_on = summary.goes_on_by_itself();
    let owed: bool = db
        .prepare_cached("SELECT owes_news FROM threads WHERE id = ?1")?
        .query_row([&id], |row| row.get(0))?;
    if owed != goes_on {
        db.prepare_cached("UPDATE threads SET owes_news = ?2 WHERE id = ?1")?
            .execute(params![id, goes_on])?;
    }
    if goes_on || !(owed || news::has_used_up_its_turns(db, thread, summary, why)?) {
        return Ok(None);
    }
    tell(db, parent, news::of(db, thread, parent, summary, why)?)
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
    tell(db, parent, news::of_deleted(thread, parent, &summary))
}

fn tell(db: &Connection, parent: ThreadId, finished: Finished) -> Result<Option<Told>> {
    let Some(own) = read_summary(db, parent)? else {
        send(db, finished)?;
        return Ok(Some(Told::Elsewhere));
    };
    let is_for_you = news::is_for_you(&finished, &own);
    put_news(db, finished, None)?;
    Ok(Some(Told::Here { parent, is_for_you }))
}

fn send(db: &Connection, finished: Finished) -> Result<()> {
    let (to, id) = (
        finished.parent,
        over(finished.thread, finished.line.unwrap_or_default()),
    );
    let work = None;
    let body = serde_json::to_string(&Body::Over { finished, work })?;
    db.execute(
        "INSERT OR IGNORE INTO outbox (to_thread, id, body, tries, next_at_ms)
         VALUES (?1, ?2, ?3, 0, 0)",
        [to.to_string(), id, body],
    )?;
    Ok(())
}

fn put_news(db: &Connection, finished: Finished, work: Option<String>) -> Result<bool> {
    let parent = finished.parent;
    let id = match finished.line {
        Some(line) => over(finished.thread, line),
        None => format!("over:{}:at:{}", finished.thread, crate::now_ms()),
    };
    let (body, starts) = (Body::Over { finished, work }, false);
    put(db, parent, &NewItem { id, body, starts }, None)
}

fn put(db: &Connection, thread: ThreadId, item: &NewItem, event: Option<u64>) -> Result<bool> {
    let added = db.execute(
        "INSERT OR IGNORE INTO inbox (thread, id, place, body, state, starts, doubtful, event)
         VALUES (?1, ?2, (SELECT coalesce(max(place), 0) + 1 FROM inbox WHERE thread = ?1),
                 ?3, 'waiting', ?4, 0, ?5)",
        params![
            thread.to_string(),
            item.id,
            serde_json::to_string(&item.body)?,
            item.starts,
            event.map(|event| event as i64)
        ],
    )?;
    Ok(added > 0)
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
            put(db, thread, item, lines.get(*shown_by).copied())?;
        }
        ItemChange::Show { id, by } => {
            let line = lines.get(*by).map(|line| *line as i64);
            db.execute(
                "UPDATE inbox SET event = ?3 WHERE thread = ?1 AND id = ?2",
                params![own, id, line],
            )?;
        }
        ItemChange::Withdraw(ids) => each(
            ids,
            "UPDATE inbox SET state = 'withdrawn'
             WHERE thread = ?1 AND id = ?2 AND state = 'waiting'",
        )?,
        ItemChange::Hand { ids, handover } => {
            for id in ids {
                db.execute(
                    "UPDATE inbox SET state = 'handed', handover = ?3
                     WHERE thread = ?1 AND id = ?2 AND state = 'waiting'",
                    [&own, id, handover],
                )?;
            }
        }
        ItemChange::Heard => hear(db, &own)?,
        ItemChange::ComeBack { is_doubtful } => {
            db.execute(
                "UPDATE inbox SET state = 'waiting', handover = NULL, doubtful = doubtful OR ?2
                 WHERE thread = ?1 AND state = 'handed'",
                params![own, is_doubtful],
            )?;
        }
        ItemChange::TheseComeBack { ids, is_doubtful } => {
            for id in ids {
                db.execute(
                    "UPDATE inbox SET state = 'waiting', handover = NULL, doubtful = doubtful OR ?3
                     WHERE thread = ?1 AND id = ?2 AND state = 'handed'",
                    params![own, id, is_doubtful],
                )?;
            }
        }
        ItemChange::Refuse => {
            db.execute(
                "UPDATE inbox SET state = 'refused' WHERE thread = ?1 AND state = 'handed'",
                [&own],
            )?;
        }
    }
    Ok(())
}

pub fn hear(db: &Connection, thread: &str) -> Result<()> {
    let handed = {
        let mut query = db.prepare_cached(
            "SELECT id FROM inbox WHERE thread = ?1 AND state = 'handed' ORDER BY place",
        )?;
        let rows = query.query_map([thread], |row| row.get(0))?;
        rows.collect::<rusqlite::Result<Vec<String>>>()?
    };
    for id in handed {
        db.execute(
            "UPDATE inbox SET state = 'heard',
                 heard_as = (SELECT coalesce(max(heard_as), 0) + 1 FROM inbox WHERE thread = ?1),
                 body = CASE WHEN event IS NOT NULL AND body ->> '$.is' = 'over' THEN NULL
                             ELSE body END
             WHERE thread = ?1 AND id = ?2",
            [thread, &id],
        )?;
    }
    Ok(())
}

type Raw = (String, i64, String, bool, bool, Option<i64>);

fn raw(row: &Row<'_>) -> rusqlite::Result<Raw> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
    ))
}

impl Store {
    pub fn waiting(&self, thread: ThreadId) -> Result<Vec<Item>> {
        let mut query = self.db.prepare_cached(
            "SELECT id, place, body, starts, doubtful, event FROM inbox
             WHERE thread = ?1 AND state = 'waiting' ORDER BY place",
        )?;
        let rows = query.query_map([thread.to_string()], raw)?;
        let mut items = vec![];
        for row in rows.collect::<rusqlite::Result<Vec<_>>>()? {
            let (id, place, body, starts, is_doubtful, event) = row;
            match serde_json::from_str(&body) {
                Ok(body) => items.push(Item {
                    id,
                    place: place as u64,
                    body,
                    starts,
                    is_doubtful,
                    event: event.map(|event| event as u64),
                }),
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

    pub fn last_place(&self, thread: ThreadId) -> Result<u64> {
        let last = "SELECT coalesce(max(place), 0) FROM inbox WHERE thread = ?1";
        let last: i64 = self
            .db
            .query_row(last, [thread.to_string()], |row| row.get(0))?;
        Ok(last as u64)
    }

    pub fn lines_not_heard(&self, thread: ThreadId) -> Result<Vec<u64>> {
        let mut query = self.db.prepare_cached(
            "SELECT event FROM inbox
             WHERE thread = ?1 AND state IN ('waiting', 'handed') AND event IS NOT NULL",
        )?;
        let rows = query.query_map([thread.to_string()], |row| row.get::<_, i64>(0))?;
        rows.map(|line| Ok(line? as u64)).collect()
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
            let is_the_same = match finished.line {
                Some(line) => line <= seen.line,
                None => self.is_the_first(thread, finished.thread, item.place)?,
            };
            if is_the_same && (seen.needs_you || !finished.waits_for_you) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn is_the_first(&self, thread: ThreadId, child: ThreadId, before: u64) -> Result<bool> {
        let others = "SELECT NOT EXISTS (
                 SELECT 1 FROM inbox WHERE thread = ?1 AND id GLOB ?2 AND place < ?3
             )";
        let (thread, its) = (thread.to_string(), format!("over:{child}:*"));
        let first = self
            .db
            .query_row(others, params![thread, its, before as i64], |row| {
                row.get(0)
            })?;
        Ok(first)
    }

    pub fn has_news(&self, finished: &Finished) -> Result<bool> {
        let Some(line) = finished.line else {
            return Ok(false);
        };
        let known = "SELECT EXISTS (SELECT 1 FROM inbox WHERE thread = ?1 AND id = ?2)";
        let its = [finished.parent.to_string(), over(finished.thread, line)];
        Ok(self.db.query_row(known, its, |row| row.get(0))?)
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

    pub fn doubt_whats_handed(&self) -> Result<()> {
        self.db.execute(
            "UPDATE inbox SET state = 'waiting', handover = NULL, doubtful = 1
             WHERE state = 'handed'",
            [],
        )?;
        Ok(())
    }

    pub fn doubt_whats_handed_to(&self, thread: ThreadId) -> Result<()> {
        let is_doubtful = true;
        change(&self.db, thread, &ItemChange::ComeBack { is_doubtful }, &[])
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
            let (Ok(thread), Ok(body)) = (to.parse(), serde_json::from_str(&body)) else {
                letters.unreadable.push(n);
                continue;
            };
            has_one.insert(to);
            let letter = Letter {
                n,
                to: thread,
                body,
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
    pub fn is_awaited(&self, summary: &Summary) -> bool {
        let Body::Over { finished, .. } = &self.body else {
            return false;
        };
        summary
            .waits
            .iter()
            .any(|wait| wait.is_for(finished.thread))
    }

    pub fn note(&self) -> Option<&str> {
        match &self.body {
            Body::WaitOver { note, .. } => Some(note),
            Body::Over { .. } => None,
        }
    }

    pub fn words(&self) -> String {
        let words = match &self.body {
            Body::Over { finished, work } => {
                let work = work.iter().map(|work| format!("\n{work}"));
                format!("{}{}", news_of(finished), work.collect::<String>())
            }
            Body::WaitOver { detail, .. } => detail.clone(),
        };
        if self.is_doubtful {
            format!("{words}\n(You may already have heard this. Look before you do it again.)")
        } else {
            words
        }
    }
}

pub fn news_of(finished: &Finished) -> String {
    let Finished {
        title,
        summary,
        end,
        waits_for_you,
        ..
    } = finished;
    match end {
        _ if *waits_for_you => format!("Your subthread \"{title}\" needs the person. {summary}"),
        SubthreadEnd::Finished => format!("Your subthread \"{title}\" finished: {summary}"),
        SubthreadEnd::Stopped => format!("Your subthread \"{title}\" was stopped."),
        SubthreadEnd::Failed => {
            format!("Your subthread \"{title}\" didn't finish. {summary}")
        }
    }
}
