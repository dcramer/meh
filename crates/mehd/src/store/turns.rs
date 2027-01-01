use super::{Failure, Reads, Result, Store, StoreError, read_summary};
use meh_link::api::TurnPage;
use meh_proto::{
    compact_events::{Skipped, Turn, outline},
    content::Block,
    event::{CheckedOut, Event, EventKind, SETUP_STEP, TurnEnd, WaitEnd},
    id::ThreadId,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

pub const TABLE: &str = "CREATE TABLE turns (
         thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
         first INTEGER NOT NULL,
         last INTEGER NOT NULL,
         outline TEXT NOT NULL,
         PRIMARY KEY (thread, first)
     ) STRICT, WITHOUT ROWID;";

const LONGEST: i64 = i64::MAX;

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Line {
    Logged(u64),
    Whole(Box<Event>),
}

impl Line {
    fn of(event: Event) -> Self {
        match event.kind {
            EventKind::Skipped(_) => Self::Whole(event.into()),
            _ => Self::Logged(event.seq),
        }
    }

    fn read_or_skip(self, db: &Connection, thread: ThreadId, at_ms: u64) -> Result<Event> {
        let seq = match self {
            Self::Logged(seq) => seq,
            Self::Whole(event) => return Ok(*event),
        };
        match in_brief_at(db, thread, seq) {
            Err(StoreError::Json(error)) => {
                meh_telemetry::report!(error, "gen_ai.conversation.id" = %thread, "skipped a line that can't be read");
                let last = seq;
                let kind = EventKind::Skipped(Skipped {
                    last,
                    ..Skipped::default()
                });
                Ok(Event { seq, at_ms, kind })
            }
            read => read,
        }
    }
}

fn in_brief_at(db: &Connection, thread: ThreadId, seq: u64) -> Result<Event> {
    let mut query = db.prepare_cached("SELECT body FROM events WHERE thread = ?1 AND seq = ?2")?;
    let its = params![thread.to_string(), seq.cast_signed()];
    let body: String = query.query_row(its, |row| row.get(0))?;
    Ok(serde_json::from_str::<Event>(&body)?.brief())
}

pub fn note(db: &Connection, thread: ThreadId, event: &Event) -> Result<()> {
    if !matches!(event.kind, EventKind::TurnFinished { .. }) {
        return Ok(());
    }
    let first = last_finished(db, thread)? + 1;
    let events = match between(db, thread, first, event.seq as i64) {
        Ok(events) => events,
        Err(StoreError::Json(error)) => {
            tracing::warn!("exception.message" = %error, "left a damaged line out of a turn's outline");
            readable_between(db, thread, first, event.seq as i64)?
        }
        Err(error) => return Err(error),
    };
    keep(db, thread, events, lines)
}

fn readable_between(
    db: &Connection,
    thread: ThreadId,
    first: i64,
    last: i64,
) -> Result<Vec<Event>> {
    let mut query = db.prepare_cached(
        "SELECT body FROM events WHERE thread = ?1 AND seq BETWEEN ?2 AND ?3
         AND json_valid(body) ORDER BY seq",
    )?;
    let rows = query.query_map(params![thread.to_string(), first, last], |row| {
        row.get::<_, String>(0)
    })?;
    let mut events = vec![];
    for body in rows {
        match serde_json::from_str::<Event>(&body?) {
            Ok(event) => events.push(event),
            Err(error) => {
                tracing::warn!("exception.message" = %error, "left a line that can't be read out of a turn's outline");
            }
        }
    }
    Ok(events)
}

fn lines(outline: Vec<Event>) -> Vec<Line> {
    outline.into_iter().map(Line::of).collect()
}

pub fn outline_whats_there(tx: &Transaction) -> std::result::Result<(), Failure> {
    let ends = {
        let mut query = tx.prepare(
            "SELECT thread, seq FROM events WHERE body ->> '$.kind' = 'turn_finished'
             ORDER BY thread, seq",
        )?;
        let rows = query.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get(1)?)))?;
        rows.collect::<rusqlite::Result<Vec<(String, i64)>>>()?
    };
    for (thread, end) in ends {
        let Ok(thread) = thread.parse() else {
            continue;
        };
        let first = last_finished(tx, thread)? + 1;
        keep(tx, thread, between(tx, thread, first, end)?, |whole| whole)?;
    }
    Ok(())
}

fn keep<T: Serialize>(
    db: &Connection,
    thread: ThreadId,
    events: Vec<Event>,
    as_kept: impl FnOnce(Vec<Event>) -> T,
) -> Result<()> {
    let (Some(first), Some(last)) = (events.first(), events.last()) else {
        return Ok(());
    };
    let (first, last) = (first.seq as i64, last.seq as i64);
    let outline = serde_json::to_string(&as_kept(outline(events)))?;
    db.prepare_cached("INSERT INTO turns (thread, first, last, outline) VALUES (?1, ?2, ?3, ?4)")?
        .execute(params![thread.to_string(), first, last, outline])?;
    Ok(())
}

pub fn number_whats_there(tx: &Transaction) -> std::result::Result<(), Failure> {
    let turns = {
        let mut query = tx.prepare("SELECT thread, first FROM turns")?;
        let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect::<rusqlite::Result<Vec<(String, i64)>>>()?
    };
    let mut read = tx.prepare("SELECT outline FROM turns WHERE thread = ?1 AND first = ?2")?;
    let mut write = tx.prepare("UPDATE turns SET outline = ?3 WHERE thread = ?1 AND first = ?2")?;
    for (thread, first) in turns {
        let outline: String = read.query_row(params![thread, first], |row| row.get(0))?;
        let (Ok(id), Ok(outline)) = (thread.parse(), serde_json::from_str::<Vec<Event>>(&outline))
        else {
            tracing::warn!("left the outline of a turn that can't be read as it was");
            continue;
        };
        let numbered = outline.into_iter().map(|event| {
            let is_logged = in_brief_at(tx, id, event.seq).is_ok_and(|logged| logged == event);
            match is_logged {
                true => Line::Logged(event.seq),
                false => Line::Whole(event.into()),
            }
        });
        let numbered = serde_json::to_string(&numbered.collect::<Vec<_>>())?;
        write.execute(params![thread, first, numbered])?;
    }
    Ok(())
}

pub fn keep_all_that_was_said(tx: &Transaction) -> std::result::Result<(), Failure> {
    let turns = {
        let mut query = tx.prepare("SELECT thread, first, last FROM turns")?;
        let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        rows.collect::<rusqlite::Result<Vec<(String, i64, i64)>>>()?
    };
    let mut read = tx.prepare("SELECT outline FROM turns WHERE thread = ?1 AND first = ?2")?;
    let mut write = tx.prepare("UPDATE turns SET outline = ?3 WHERE thread = ?1 AND first = ?2")?;
    for (thread, first, last) in turns {
        let before: String = read.query_row(params![thread, first], |row| row.get(0))?;
        let (Ok(id), Ok(before)) = (thread.parse(), serde_json::from_str::<Vec<Line>>(&before))
        else {
            tracing::warn!("left the outline of a turn that can't be read as it was");
            continue;
        };
        let Ok(events) = between(tx, id, first, last) else {
            tracing::warn!("left the outline of a turn that can't be read as it was");
            continue;
        };
        let now = outline(events);
        let split = |line: Line| match line {
            Line::Whole(event) if matches!(event.kind, EventKind::Skipped(_)) => {
                let is_of = |its: &&Event| (event.seq..=event.last_seq()).contains(&its.seq);
                lines(now.iter().filter(is_of).cloned().collect())
            }
            line => vec![line],
        };
        let lines: Vec<Line> = before.into_iter().flat_map(split).collect();
        write.execute(params![thread, first, serde_json::to_string(&lines)?])?;
    }
    Ok(())
}

pub fn mark_those_with_nothing_for_you(tx: &Transaction) -> std::result::Result<(), Failure> {
    let turns = {
        let mut query = tx.prepare("SELECT thread, first, last FROM turns")?;
        let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        rows.collect::<rusqlite::Result<Vec<(String, i64, i64)>>>()?
    };
    for (thread, first, last) in turns {
        let Ok(id) = thread.parse() else {
            continue;
        };
        let Ok(turn) = said_from(tx, id, first, last) else {
            tracing::warn!("left a turn that can't be read as it was");
            continue;
        };
        let went_well = turn.last().is_some_and(|event| {
            let end = TurnEnd::Finished;
            matches!(&event.kind, EventKind::TurnFinished { end: its, .. } if *its == end)
        });
        if went_well && legacy_had_nothing_for_you(&turn) {
            tx.execute(
                "UPDATE events SET body = json_set(body, '$.nothing_for_you', json('true'))
                 WHERE thread = ?1 AND seq = ?2",
                params![thread, last],
            )?;
        }
    }
    Ok(())
}

fn legacy_had_nothing_for_you(turn: &[Event]) -> bool {
    let mut answer = None;
    let (mut has_begun, mut has_news) = (false, false);
    for event in turn {
        match &event.kind {
            EventKind::UserMessage { queued: false, .. }
            | EventKind::Delivered { .. }
            | EventKind::Asked { .. }
            | EventKind::Answered { queued: false, .. }
            | EventKind::SecretAsked(_)
            | EventKind::SecretGiven { .. }
            | EventKind::SecretDeclined { .. }
            | EventKind::GoalStuck { .. }
            | EventKind::GoalOver { .. }
            | EventKind::Replied { .. } => return false,
            EventKind::AgentMessage { content, .. } => answer = Some(content),
            EventKind::TurnStarted => has_begun = true,
            kind => {
                has_news |= !has_begun
                    && match kind {
                        EventKind::WaitOver { end, .. } => *end != WaitEnd::Cancelled,
                        EventKind::PrChanged { note, .. } => !note.is_empty(),
                        EventKind::SubthreadFinished { .. } => true,
                        _ => false,
                    };
            }
        }
    }
    let letters = |text: &str| {
        text.trim_matches(|c: char| !c.is_alphanumeric())
            .to_lowercase()
    };
    answer.map_or(has_news, |content| match content.as_slice() {
        [Block::Text { text }] => letters(text) == "nothing for you",
        _ => false,
    })
}

pub fn rebuild_outlines(tx: &Transaction) -> std::result::Result<(), Failure> {
    let turns = {
        let mut query =
            tx.prepare("SELECT thread, first, last FROM turns ORDER BY thread, first DESC")?;
        let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        rows.collect::<rusqlite::Result<Vec<(String, i64, i64)>>>()?
    };
    let mut rebuilt = None;
    for (thread, first, last) in turns {
        let Ok(id) = thread.parse() else {
            continue;
        };
        if rebuilt.is_some_and(|(previous, start)| previous == id && first >= start) {
            continue;
        }
        if let Some(events) = read_for_outline(tx, id, first, last)? {
            rebuilt = Some((id, save_outlines(tx, id, events)?));
        }
    }
    Ok(())
}

fn read_for_outline(
    db: &Connection,
    thread: ThreadId,
    first: i64,
    last: i64,
) -> Result<Option<Vec<Event>>> {
    let mut read =
        db.prepare_cached("SELECT outline FROM turns WHERE thread = ?1 AND first = ?2")?;
    let old: String = read.query_row(params![thread.to_string(), first], |row| row.get(0))?;
    let Ok(previous) = serde_json::from_str::<Vec<Line>>(&old) else {
        tracing::warn!("left the outline of a turn that can't be read as it was");
        return Ok(None);
    };
    if previous.iter().any(
        |line| matches!(line, Line::Whole(event) if !matches!(event.kind, EventKind::Skipped(_))),
    ) {
        return Ok(None);
    }
    let events = match between(db, thread, first, last) {
        Err(StoreError::Json(_)) => {
            tracing::warn!("left a turn that can't be read as it was");
            return Ok(None);
        }
        read => read?,
    };
    let finished = events
        .iter()
        .find(|event| matches!(event.kind, EventKind::TurnFinished { .. }))
        .is_some_and(|event| event.seq.cast_signed() == last);
    let seqs = events.iter().map(|event| event.seq.cast_signed());
    if !finished || !seqs.eq(first..=last) {
        tracing::warn!("left an incomplete turn as it was");
        return Ok(None);
    }
    Ok(Some(events))
}

fn before_pause(db: &Connection, thread: ThreadId, events: &[Event]) -> Result<Option<Vec<Event>>> {
    let resumed = events.iter().find_map(|event| match event.kind {
        EventKind::TurnStarted => Some(true),
        EventKind::Delivered { .. }
        | EventKind::UserMessage { queued: false, .. }
        | EventKind::Answered { queued: false, .. }
        | EventKind::SecretGiven { .. }
        | EventKind::SecretDeclined { .. } => Some(false),
        _ => None,
    });
    if resumed != Some(true) {
        return Ok(None);
    }
    let first = events[0].seq;
    if first <= 1
        || !matches!(
            in_brief_at(db, thread, first - 1).map(|event| event.kind),
            Ok(EventKind::TurnFinished {
                end: TurnEnd::Interrupted,
                ..
            })
        )
    {
        return Ok(None);
    }
    let mut query = db.prepare_cached(
        "SELECT first, last FROM turns WHERE thread = ?1 AND first < ?2 ORDER BY first DESC LIMIT 1",
    )?;
    let previous = query
        .query_row(params![thread.to_string(), first.cast_signed()], |row| {
            Ok((row.get(0)?, row.get::<_, i64>(1)?))
        })
        .optional()?;
    let Some((start, last)) = previous.filter(|&(_, last)| last == first.cast_signed() - 1) else {
        return Ok(None);
    };
    let previous = read_for_outline(db, thread, start, last)?;
    Ok(previous.filter(|events| {
        events.iter().rev().find_map(|event| match event.kind {
            EventKind::TurnStarted => Some(false),
            EventKind::Paused { .. } | EventKind::SignInNeeded { .. } => Some(true),
            _ => None,
        }) == Some(true)
    }))
}

fn save_outlines(db: &Connection, thread: ThreadId, events: Vec<Event>) -> Result<i64> {
    let mut following = vec![];
    let mut part = events;
    while let Some(previous) = before_pause(db, thread, &part)? {
        following.push(part);
        part = previous;
    }
    let earliest = part[0].seq.cast_signed();
    for later in following.into_iter().rev() {
        part.extend(later);
    }
    let mut write = db.prepare_cached(
        "INSERT INTO turns (thread, first, last, outline) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(thread, first) DO UPDATE SET outline = excluded.outline
         WHERE turns.outline <> excluded.outline",
    )?;
    let mut lines = vec![];
    let mut first = earliest;
    for event in outline(part) {
        let last = event.seq.cast_signed();
        let finished = matches!(event.kind, EventKind::TurnFinished { .. });
        lines.push(Line::of(event));
        if finished {
            write.execute(params![
                thread.to_string(),
                first,
                last,
                serde_json::to_string(&lines)?
            ])?;
            lines.clear();
            first = last + 1;
        }
    }
    Ok(earliest)
}

impl Reads<'_> {
    pub fn last_turn_ended_at(&self, thread: ThreadId) -> Result<u64> {
        Ok(last_finished(self.db, thread)?.cast_unsigned())
    }

    pub fn next_turn_began_ms(&self, thread: ThreadId, after: u64) -> Result<Option<u64>> {
        let mut query = self.db.prepare_cached(
            "SELECT body ->> '$.at_ms' FROM events
             WHERE thread = ?1 AND seq > ?2 AND iif(json_valid(body),
                 body ->> '$.kind' = 'turn_started' AND body ->> '$.at_ms' IS NOT NULL, 0)
             ORDER BY seq LIMIT 1",
        )?;
        let its = params![thread.to_string(), after.cast_signed()];
        let began = query
            .query_row(its, |row| row.get::<_, i64>(0))
            .optional()?;
        Ok(began.map(i64::cast_unsigned))
    }
}

fn last_finished(db: &Connection, thread: ThreadId) -> Result<i64> {
    let mut query =
        db.prepare_cached("SELECT last FROM turns WHERE thread = ?1 ORDER BY first DESC LIMIT 1")?;
    let last = query.query_row([thread.to_string()], |row| row.get(0));
    Ok(last.optional()?.unwrap_or(0))
}

fn between(db: &Connection, thread: ThreadId, first: i64, last: i64) -> Result<Vec<Event>> {
    let mut query = db.prepare_cached(
        "SELECT body FROM events WHERE thread = ?1 AND seq BETWEEN ?2 AND ?3 ORDER BY seq",
    )?;
    let rows = query.query_map(params![thread.to_string(), first, last], |row| {
        row.get::<_, String>(0)
    })?;
    rows.map(|body| Ok(serde_json::from_str(&body?)?)).collect()
}

fn said_from(db: &Connection, thread: ThreadId, first: i64, last: i64) -> Result<Vec<Event>> {
    let mut query = db.prepare_cached(
        "SELECT body FROM events WHERE thread = ?1 AND seq BETWEEN ?2 AND ?3
         AND iif(json_valid(body), body ->> '$.kind' <> 'step', 0) ORDER BY seq",
    )?;
    let rows = query.query_map(params![thread.to_string(), first, last], |row| {
        row.get::<_, String>(0)
    })?;
    rows.map(|body| Ok(serde_json::from_str(&body?)?)).collect()
}

fn in_brief(events: Vec<Event>) -> Option<Turn> {
    Some(Turn {
        first: events.first()?.seq,
        last: events.last()?.seq,
        events: events.into_iter().map(Event::brief).collect(),
        checked_out: None,
    })
}

impl Store {
    pub fn has_taken_a_step(&self, thread: ThreadId) -> Result<bool> {
        let mut query = self.db.prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM events WHERE thread = ?1 AND seq > ?2
             AND iif(json_valid(body), body ->> '$.kind' = 'step'
                 AND body ->> '$.id' <> ?3, 0))",
        )?;
        let since = last_finished(&self.db, thread)?;
        let asked = params![thread.to_string(), since, SETUP_STEP];
        Ok(query.query_row(asked, |row| row.get(0))?)
    }

    pub fn this_turn(&self, thread: ThreadId) -> Result<Vec<Event>> {
        said_from(
            &self.db,
            thread,
            last_finished(&self.db, thread)? + 1,
            LONGEST,
        )
    }
}

impl Reads<'_> {
    pub fn turn_page(
        &self,
        thread: ThreadId,
        before: Option<u64>,
        limit: usize,
    ) -> Result<TurnPage> {
        let tx = self.db.unchecked_transaction()?;
        let summary = read_summary(&tx, thread)?.ok_or(StoreError::NoThread)?;
        let mut turns = vec![];
        if before.is_none() {
            let going = between(&tx, thread, last_finished(&tx, thread)? + 1, LONGEST)?;
            turns.extend(in_brief(going));
        }
        let before = before.map_or(LONGEST, |before| before.try_into().unwrap_or(LONGEST));
        let finished = {
            let mut query = tx.prepare_cached(
                "SELECT first, last, outline FROM turns WHERE thread = ?1 AND first < ?2
                 ORDER BY first DESC LIMIT ?3",
            )?;
            let limit = limit.saturating_sub(turns.len()) as i64;
            let rows = query.query_map(params![thread.to_string(), before, limit], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?;
            rows.collect::<rusqlite::Result<Vec<(i64, i64, String)>>>()?
        };
        for (first, last, outline) in finished {
            let lines: Vec<Line> = serde_json::from_str(&outline)?;
            let mut events: Vec<Event> = vec![];
            for line in lines {
                let at_ms = events.last().map_or(0, |event| event.at_ms);
                events.push(line.read_or_skip(&tx, thread, at_ms)?);
            }
            turns.push(Turn {
                first: first as u64,
                last: last as u64,
                events,
                checked_out: None,
            });
        }
        turns.reverse();
        let first = turns.first().map(|turn| turn.first);
        Ok(TurnPage {
            summary,
            turns,
            before: first.filter(|first| *first > 1),
            widgets: Default::default(),
            widgets_complete: false,
        })
    }

    pub fn turn(&self, thread: ThreadId, at: u64) -> Result<Option<Turn>> {
        let tx = self.db.unchecked_transaction()?;
        read_summary(&tx, thread)?.ok_or(StoreError::NoThread)?;
        let at = at.try_into().unwrap_or(LONGEST);
        let finished: Option<(i64, i64)> = {
            let mut query = tx.prepare_cached(
                "SELECT first, last FROM turns WHERE thread = ?1 AND first <= ?2 AND last >= ?2",
            )?;
            let row = |row: &rusqlite::Row<'_>| Ok((row.get(0)?, row.get(1)?));
            query
                .query_row(params![thread.to_string(), at], row)
                .optional()?
        };
        let (first, last) = match finished {
            Some(turn) => turn,
            None => (last_finished(&tx, thread)? + 1, LONGEST),
        };
        let Some(turn) = in_brief(between(&tx, thread, first, last)?) else {
            return Ok(None);
        };
        let checked_out = Some(checked_out(&tx, thread, &turn)?);
        Ok(Some(Turn {
            checked_out,
            ..turn
        }))
    }
}

fn checked_out(db: &Connection, thread: ThreadId, turn: &Turn) -> Result<Vec<CheckedOut>> {
    let is_of = |found: &CheckedOut| (turn.first..=turn.last).contains(&found.at);
    let mut all: Vec<_> = turn.events.iter().filter_map(where_it_is).collect();
    let until_ms = turn.events.last().map_or(0, |event| event.at_ms) + CheckedOut::KNOWN_WITHIN_MS;
    let mut query = db.prepare_cached(
        "SELECT body ->> '$.at_ms', CASE body ->> '$.kind' WHEN 'checked_out' THEN body END
         FROM events WHERE thread = ?1 AND seq > ?2 AND json_valid(body) ORDER BY seq",
    )?;
    let after_it = params![thread.to_string(), turn.last.cast_signed()];
    let mut rows = query.query(after_it)?;
    while let Some(row) = rows.next()? {
        let (at_ms, body): (i64, Option<String>) = (row.get(0)?, row.get(1)?);
        if at_ms > until_ms.cast_signed() {
            break;
        }
        let event = body.map(|body| serde_json::from_str::<Event>(&body));
        all.extend(event.transpose()?.as_ref().and_then(where_it_is));
    }
    all.retain(is_of);
    Ok(all)
}

fn where_it_is(event: &Event) -> Option<CheckedOut> {
    match &event.kind {
        EventKind::CheckedOut(found) => Some(found.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        STEPS, Store, insert_event,
        tests::{with_old_thread, with_thread},
    };
    use super::*;
    use meh_daemon_common::migrate::migrate;
    use meh_proto::{
        content::Block,
        event::{Step, StepKind, StepStatus, Usage, WaitEnd},
        id::{DeviceId, MessageId, WaitId},
    };

    fn says(text: &str) -> EventKind {
        EventKind::AgentMessage {
            id: MessageId::made_at(1),
            content: vec![Block::text(text)],
        }
    }

    fn turn(said: &str) -> [EventKind; 4] {
        let step = Step {
            id: said.into(),
            kind: StepKind::Run,
            subject: "make".into(),
            status: StepStatus::Done,
            files: vec![],
            result: vec![Block::text("Compiling")],
            helper: None,
            tool: None,
            brief: None,
            about: None,
            mcp: None,
        };
        let end = EventKind::turn_finished(TurnEnd::Finished, Usage::default());
        [
            EventKind::TurnStarted,
            EventKind::Step(step),
            says(said),
            end,
        ]
    }

    fn ranges(page: &TurnPage) -> Vec<(u64, u64)> {
        page.turns
            .iter()
            .map(|turn| (turn.first, turn.last))
            .collect()
    }

    fn has_all_events(page: &TurnPage) {
        for turn in &page.turns {
            let mut next = turn.first;
            for event in &turn.events {
                assert_eq!(event.seq, next);
                next = event.last_seq() + 1;
            }
            assert_eq!(next, turn.last + 1);
        }
    }

    #[test]
    fn turns_come_newest_first_a_page_at_a_time() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        for kind in ["one", "two", "three"].into_iter().flat_map(turn) {
            store.append(thread, 1, kind).unwrap();
        }
        store.append(thread, 1, EventKind::TurnStarted).unwrap();

        let newest = store.reads().turn_page(thread, None, 2).unwrap();
        assert_eq!(ranges(&newest), [(10, 13), (14, 14)]);
        assert_eq!((newest.summary.seq, newest.before), (14, Some(10)));
        let older = store.reads().turn_page(thread, newest.before, 2).unwrap();
        assert_eq!(ranges(&older), [(1, 5), (6, 9)]);
        assert_eq!(older.before, None);
        has_all_events(&newest);
        has_all_events(&older);
        assert!(matches!(
            store.reads().turn_page(ThreadId::made_at(9), None, 2),
            Err(StoreError::NoThread)
        ));
    }

    #[test]
    fn what_each_turn_used_is_found_without_reading_the_rest() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let used = |output| Usage {
            output,
            ..Usage::default()
        };
        for (at_ms, output) in [(10, 5), (20, 7)] {
            let [started, step, says, _] = turn("one");
            let end = EventKind::turn_finished(TurnEnd::Finished, used(output));
            for kind in [started, step, says, end] {
                store.append(thread, at_ms, kind).unwrap();
            }
        }
        store.append(thread, 30, EventKind::TurnStarted).unwrap();
        let unread = "UPDATE events SET body = 'unread' WHERE seq NOT IN (SELECT last FROM turns)";
        store.db.execute(unread, []).unwrap();
        assert_eq!(
            store.reads().turns(thread).unwrap(),
            [(10, used(5)), (20, used(7))]
        );
    }

    #[test]
    fn a_turn_knows_what_was_checked_out_however_late_that_was_kept() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let found = |at| {
            EventKind::checked_out(CheckedOut {
                at,
                commit: format!("commit {at}"),
                branch: None,
                repository: None,
            })
        };
        for kind in turn("one") {
            store.append(thread, 1, kind).unwrap();
        }
        for kind in std::iter::repeat_with(|| turn("two")).take(30).flatten() {
            store.append(thread, 2, kind).unwrap();
        }
        for (at_ms, at) in [(3, 2), (4, 5), (5, 6), (99_999, 5)] {
            store.append(thread, at_ms, found(at)).unwrap();
        }
        let its = store.reads().turn(thread, 5).unwrap().unwrap();
        let commits = its.checked_out.unwrap().into_iter().map(|it| it.commit);
        assert_eq!(commits.collect::<Vec<_>>(), ["commit 2", "commit 5"]);
        let late = "UPDATE events SET body = json_set(body, '$.at_ms', 20000) WHERE seq > 5";
        store.db.execute(late, []).unwrap();
        let its = store.reads().turn(thread, 5).unwrap().unwrap();
        assert_eq!(its.checked_out, Some(vec![]));
    }

    #[test]
    fn a_finished_turn_is_an_outline_until_its_asked_for() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let is_skipped = |event: &Event| matches!(event.kind, EventKind::Skipped(_));
        let mut going = 0;
        for kind in turn("one") {
            going = store.append(thread, 1, kind).unwrap().0.seq;
            let page = store.reads().turn_page(thread, None, 5).unwrap();
            let skips = page.turns[0].events.iter().any(is_skipped);
            assert_eq!(skips, going == 5, "only once it's over");
        }
        store.append(thread, 1, EventKind::TurnStarted).unwrap();
        for at in [1, 3, going] {
            let whole = store.reads().turn(thread, at).unwrap().unwrap();
            assert_eq!((whole.first, whole.last), (1, 5));
            assert!(!whole.events.iter().any(is_skipped));
        }
        let last = store.reads().turn(thread, 6).unwrap().unwrap();
        assert_eq!((last.first, last.last), (6, 6));
        store.append(thread, 1, turn("two")[3].clone()).unwrap();
        assert_eq!(store.reads().turn(thread, 99).unwrap(), None);
    }

    fn steer() -> EventKind {
        EventKind::UserMessage {
            id: MessageId::made_at(1),
            content: vec![Block::text("Which branch?")],
            device: Some(DeviceId::made_at(1)),
            queued: false,
            from: None,
            artifact: None,
            reply_to: None,
        }
    }

    #[test]
    fn a_steer_before_a_pause_gets_its_answer_after_the_interruption() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        for kind in [
            EventKind::TurnStarted,
            says("Building."),
            steer(),
            EventKind::Paused {
                window: "5-hour".into(),
                until_ms: 0,
                auto_resume: true,
                tries_again: false,
                cut_off: None,
            },
            EventKind::turn_finished(TurnEnd::Interrupted, Usage::default()),
            EventKind::Resumed,
            EventKind::TurnStarted,
            says("The main branch."),
            says("Running tests."),
            says("Tests passed."),
            EventKind::turn_finished(TurnEnd::Finished, Usage::default()),
        ] {
            store.append(thread, 1, kind).unwrap();
        }
        let page = store.reads().turn_page(thread, None, 2).unwrap();
        has_all_events(&page);
        assert_eq!(ranges(&page), [(1, 6), (7, 12)]);
        let words = page
            .turns
            .iter()
            .flat_map(|turn| &turn.events)
            .filter(|event| matches!(event.kind, EventKind::AgentMessage { .. }))
            .map(|event| event.seq);
        assert_eq!(words.collect::<Vec<_>>(), [3, 9, 10, 11]);
        let before = store.db.total_changes();
        let tx = store.db.transaction().unwrap();
        rebuild_outlines(&tx).unwrap();
        assert_eq!(tx.total_changes(), before);
    }

    #[test]
    fn old_outlines_regain_the_answer_to_a_message_during_work() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..24]).unwrap();
        let mut store = Store::of(db, None);
        let (thread, _) = with_thread(&mut store);
        for kind in [
            EventKind::TurnStarted,
            says("Building."),
            steer(),
            says("The main branch."),
            says("Running tests."),
            says("Tests passed."),
            EventKind::turn_finished(TurnEnd::Finished, Usage::default()),
        ] {
            store.append(thread, 1, kind).unwrap();
        }
        let old = r#"[1,2,3,4,{"seq":5,"at_ms":1,"kind":"skipped","last":6},7,8]"#;
        store
            .db
            .execute("UPDATE turns SET outline = ?1", [old])
            .unwrap();
        let whole = store.reads().turn(thread, 1).unwrap().unwrap();
        let page = store.reads().turn_page(thread, None, 1).unwrap();
        assert_eq!(page.turns[0].events[4].last_seq(), 6);

        migrate(&mut store.db, None, &STEPS).unwrap();
        let page = store.reads().turn_page(thread, None, 1).unwrap();
        has_all_events(&page);
        let events = &page.turns[0].events;
        assert_eq!(events[4], whole.events[4]);
        assert_eq!(events[5], whole.events[5]);
        assert_eq!(events[6], whole.events[6]);
        assert_eq!(store.reads().turn(thread, 1).unwrap().unwrap(), whole);

        let before = store.db.total_changes();
        let tx = store.db.transaction().unwrap();
        rebuild_outlines(&tx).unwrap();
        assert_eq!(tx.total_changes(), before);
    }

    #[test]
    fn rebuilding_leaves_unreadable_outlines_and_damaged_logs_alone() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        for kind in ["one", "two", "three"].into_iter().flat_map(turn) {
            store.append(thread, 1, kind).unwrap();
        }
        let damage = "UPDATE turns SET outline = 'unreadable' WHERE first = 1;
                      UPDATE turns SET outline = '[6,7,8,9]' WHERE first = 6;
                      UPDATE events SET body = 'unreadable' WHERE seq = 7;
                      DELETE FROM events WHERE seq = 11;";
        store.db.execute_batch(damage).unwrap();
        let before = store.db.total_changes();
        let tx = store.db.transaction().unwrap();
        rebuild_outlines(&tx).unwrap();
        assert_eq!(tx.total_changes(), before);
    }

    #[test]
    fn turns_from_before_with_nothing_for_you_are_marked() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..21]).unwrap();
        let mut store = Store::of(db, None);
        let (thread, _) = with_thread(&mut store);
        let asked = EventKind::UserMessage {
            id: MessageId::made_at(1),
            content: vec![Block::text("Look")],
            device: None,
            queued: false,
            from: None,
            artifact: None,
            reply_to: None,
        };
        let over = EventKind::WaitOver {
            id: WaitId::made_at(1),
            end: WaitEnd::Happened,
            note: "60 minutes passed.".into(),
            taken: None,
        };
        for (first, said) in [
            (&asked, "Nothing for you."),
            (&over, "Nothing for you."),
            (&over, "It's merged."),
        ] {
            for kind in [first.clone()].into_iter().chain(turn(said)) {
                store.append(thread, 1, kind).unwrap();
            }
        }
        migrate(&mut store.db, None, &STEPS).unwrap();
        let page = store.reads().turn_page(thread, None, 5).unwrap();
        let ends = page.turns.iter().filter_map(|turn| turn.events.last());
        let had_nothing = ends.map(|event| match event.kind {
            EventKind::TurnFinished {
                nothing_for_you, ..
            } => nothing_for_you,
            _ => panic!("{event:?}"),
        });
        assert_eq!(had_nothing.collect::<Vec<_>>(), [false, true, false]);
        has_all_events(&page);
    }

    #[test]
    fn turns_from_before_get_back_what_was_said_on_the_way() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..26]).unwrap();
        let mut store = Store::of(db, None);
        let (thread, _) = with_thread(&mut store);
        let [started, step, says, end] = turn("Looking.");
        let [_, more, done, _] = turn("Done.");
        for kind in [started, says, step, done, more, end] {
            store.append(thread, 1, kind).unwrap();
        }
        let left_out = Event {
            seq: 3,
            at_ms: 1,
            kind: EventKind::Skipped(Skipped {
                last: 4,
                steps: 1,
                ..Skipped::default()
            }),
        };
        let before = serde_json::json!([1, 2, left_out, 5, 6, 7]).to_string();
        let forgets = "UPDATE turns SET outline = ?1";
        assert_eq!(store.db.execute(forgets, [before]).unwrap(), 1);
        migrate(&mut store.db, None, &STEPS).unwrap();
        let page = store.reads().turn_page(thread, None, 5).unwrap();
        has_all_events(&page);
        let said = page.turns[0]
            .events
            .iter()
            .filter(|event| matches!(event.kind, EventKind::AgentMessage { .. }));
        assert_eq!(said.map(|event| event.seq).collect::<Vec<_>>(), [3, 5]);
    }

    #[test]
    fn threads_from_before_get_their_outlines_and_a_deleted_one_takes_them_along() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..4]).unwrap();
        let mut store = Store::of(db, None);
        let thread = with_old_thread(&store);
        for (seq, kind) in (2..).zip([turn("one"), turn("two")].concat()) {
            let event = Event {
                seq,
                at_ms: 1,
                kind,
            };
            insert_event(&store.db, thread, &event).unwrap();
        }
        migrate(&mut store.db, None, &STEPS).unwrap();
        let page = store.reads().turn_page(thread, None, 5).unwrap();
        assert_eq!(ranges(&page), [(1, 5), (6, 9)]);
        has_all_events(&page);
        store.delete(thread, 1).unwrap();
        assert_eq!(last_finished(&store.db, thread).unwrap(), 0);
    }
}
