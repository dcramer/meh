use super::{Failure, Reads, Result, Store, StoreError, read_summary};
use meh_link::api::TurnPage;
use meh_proto::{
    event::{CheckedOut, Event, EventKind, TurnEnd},
    id::ThreadId,
    outline::{Skipped, Turn, outline},
};
use meh_thread::had_nothing_for_you;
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
    let events = between(db, thread, first, event.seq as i64)?;
    let lines = |outline: Vec<Event>| outline.into_iter().map(Line::of).collect::<Vec<_>>();
    keep(db, thread, events, lines)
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
        if went_well && had_nothing_for_you(&turn) {
            tx.execute(
                "UPDATE events SET body = json_set(body, '$.nothing_for_you', json('true'))
                 WHERE thread = ?1 AND seq = ?2",
                params![thread, last],
            )?;
        }
    }
    Ok(())
}

impl Reads<'_> {
    pub fn last_turn_ended_at(&self, thread: ThreadId) -> Result<u64> {
        Ok(last_finished(self.db, thread)?.cast_unsigned())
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
         AND body ->> '$.kind' <> 'step' ORDER BY seq",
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
    use crate::migrate::migrate;
    use meh_proto::{
        content::Block,
        event::{Step, StepKind, StepStatus, Usage, WaitEnd},
        id::{MessageId, WaitId},
    };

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
        };
        let says = EventKind::AgentMessage {
            id: MessageId::made_at(1),
            content: vec![Block::text(said)],
        };
        let end = EventKind::turn_finished(TurnEnd::Finished, Usage::default());
        [EventKind::TurnStarted, EventKind::Step(step), says, end]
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
        };
        let over = EventKind::WaitOver {
            id: WaitId::made_at(1),
            end: WaitEnd::Happened,
            note: "60 minutes passed.".into(),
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
