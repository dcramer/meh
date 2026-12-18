use super::{Failure, Result, Store, StoreError, read_summary};
use meh_link::api::TurnPage;
use meh_proto::{
    event::{Event, EventKind},
    id::ThreadId,
    outline::{Turn, outline},
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

pub const TABLE: &str = "CREATE TABLE turns (
         thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
         first INTEGER NOT NULL,
         last INTEGER NOT NULL,
         outline TEXT NOT NULL,
         PRIMARY KEY (thread, first)
     ) STRICT, WITHOUT ROWID;";

const LONGEST: i64 = i64::MAX;

pub fn note(db: &Connection, thread: ThreadId, event: &Event) -> Result<()> {
    if !matches!(event.kind, EventKind::TurnFinished { .. }) {
        return Ok(());
    }
    let first = last_finished(db, thread)? + 1;
    let events = between(db, thread, first, event.seq as i64)?;
    keep(db, thread, events)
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
        keep(tx, thread, between(tx, thread, first, end)?)?;
    }
    Ok(())
}

fn keep(db: &Connection, thread: ThreadId, events: Vec<Event>) -> Result<()> {
    let (Some(first), Some(last)) = (events.first(), events.last()) else {
        return Ok(());
    };
    let (first, last) = (first.seq as i64, last.seq as i64);
    let outline = serde_json::to_string(&outline(events))?;
    db.prepare_cached("INSERT INTO turns (thread, first, last, outline) VALUES (?1, ?2, ?3, ?4)")?
        .execute(params![thread.to_string(), first, last, outline])?;
    Ok(())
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

fn in_brief(events: Vec<Event>) -> Option<Turn> {
    Some(Turn {
        first: events.first()?.seq,
        last: events.last()?.seq,
        events: events.into_iter().map(Event::brief).collect(),
    })
}

impl Store {
    pub fn turn_page(
        &mut self,
        thread: ThreadId,
        before: Option<u64>,
        limit: usize,
    ) -> Result<TurnPage> {
        let tx = self.db.transaction()?;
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
            turns.push(Turn {
                first: first as u64,
                last: last as u64,
                events: serde_json::from_str(&outline)?,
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

    pub fn turn(&mut self, thread: ThreadId, at: u64) -> Result<Option<Turn>> {
        let tx = self.db.transaction()?;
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
        Ok(in_brief(between(&tx, thread, first, last)?))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        STEPS, insert_event,
        tests::{with_old_thread, with_thread},
    };
    use super::*;
    use crate::migrate::migrate;
    use meh_proto::{
        content::Block,
        event::{Step, StepKind, StepStatus, TurnEnd, Usage},
        id::MessageId,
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
        };
        let says = EventKind::AgentMessage {
            id: MessageId::made_at(1),
            content: vec![Block::text(said)],
        };
        let end = EventKind::TurnFinished {
            end: TurnEnd::Finished,
            usage: Usage::default().into(),
        };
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

        let newest = store.turn_page(thread, None, 2).unwrap();
        assert_eq!(ranges(&newest), [(10, 13), (14, 14)]);
        assert_eq!((newest.summary.seq, newest.before), (14, Some(10)));
        let older = store.turn_page(thread, newest.before, 2).unwrap();
        assert_eq!(ranges(&older), [(1, 5), (6, 9)]);
        assert_eq!(older.before, None);
        has_all_events(&newest);
        has_all_events(&older);
        assert!(matches!(
            store.turn_page(ThreadId::made_at(9), None, 2),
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
            let end = EventKind::TurnFinished {
                end: TurnEnd::Finished,
                usage: used(output).into(),
            };
            for kind in [started, step, says, end] {
                store.append(thread, at_ms, kind).unwrap();
            }
        }
        store.append(thread, 30, EventKind::TurnStarted).unwrap();
        let unread = "UPDATE events SET body = 'unread' WHERE seq NOT IN (SELECT last FROM turns)";
        store.db.execute(unread, []).unwrap();
        assert_eq!(store.turns(thread).unwrap(), [(10, used(5)), (20, used(7))]);
    }

    #[test]
    fn a_finished_turn_is_an_outline_until_its_asked_for() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let is_skipped = |event: &Event| matches!(event.kind, EventKind::Skipped(_));
        let mut going = 0;
        for kind in turn("one") {
            going = store.append(thread, 1, kind).unwrap().0.seq;
            let page = store.turn_page(thread, None, 5).unwrap();
            let skips = page.turns[0].events.iter().any(is_skipped);
            assert_eq!(skips, going == 5, "only once it's over");
        }
        store.append(thread, 1, EventKind::TurnStarted).unwrap();
        for at in [1, 3, going] {
            let whole = store.turn(thread, at).unwrap().unwrap();
            assert_eq!((whole.first, whole.last), (1, 5));
            assert!(!whole.events.iter().any(is_skipped));
        }
        let last = store.turn(thread, 6).unwrap().unwrap();
        assert_eq!((last.first, last.last), (6, 6));
        store.append(thread, 1, turn("two")[3].clone()).unwrap();
        assert_eq!(store.turn(thread, 99).unwrap(), None);
    }

    #[test]
    fn threads_from_before_get_their_outlines_and_a_deleted_one_takes_them_along() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..4]).unwrap();
        let mut store = Store {
            db,
            spare: None,
            breaks: None,
        };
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
        let page = store.turn_page(thread, None, 5).unwrap();
        assert_eq!(ranges(&page), [(1, 5), (6, 9)]);
        has_all_events(&page);
        store.delete(thread, 1).unwrap();
        assert_eq!(last_finished(&store.db, thread).unwrap(), 0);
    }
}
