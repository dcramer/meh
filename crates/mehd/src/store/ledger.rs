use super::{Failure, Result, Store, StoreError};
use meh_link::api::usage::TurnUsed;
use meh_proto::{
    event::{Event, EventKind, ModelChoice},
    id::{ProfileId, ProjectId, ThreadId},
    thread::Summary,
};
use meh_telemetry::Uuid;
use rusqlite::{Connection, OptionalExtension, Transaction, params};

const TABLES: &str = "CREATE TABLE ledger (id TEXT NOT NULL) STRICT;
     CREATE TABLE used (number INTEGER PRIMARY KEY AUTOINCREMENT, turn TEXT NOT NULL) STRICT;";

pub fn begin(tx: &Transaction) -> std::result::Result<(), Failure> {
    tx.execute_batch(TABLES)?;
    let id = Uuid::new_v4().to_string();
    tx.execute("INSERT INTO ledger VALUES (?1)", [id])?;
    for turn in turns_from_before(tx)? {
        write(tx, &turn)?;
    }
    Ok(())
}

pub fn note(db: &Connection, thread: ThreadId, summary: &Summary, event: &Event) -> Result<()> {
    let id = thread.to_string();
    let project: String =
        db.query_row("SELECT project FROM threads WHERE id = ?1", [&id], |row| {
            row.get(0)
        })?;
    let began: Option<i64> = db
        .prepare_cached(
            "SELECT body ->> '$.at_ms' FROM events
             WHERE thread = ?1 AND body ->> '$.kind' = 'turn_started'
             AND seq >= (SELECT first FROM turns WHERE thread = ?1 ORDER BY first DESC LIMIT 1)
             ORDER BY seq LIMIT 1",
        )?
        .query_row([&id], |row| row.get(0))
        .optional()?;
    let its = Its {
        thread,
        project: project.parse().map_err(|_| StoreError::NoThread)?,
        profile: summary.profile,
    };
    let began_ms = began.map(|at| at as u64);
    match its.turn(&summary.choice, began_ms, event) {
        Some(turn) => write(db, &turn),
        None => Ok(()),
    }
}

struct Its {
    thread: ThreadId,
    project: ProjectId,
    profile: ProfileId,
}

impl Its {
    fn turn(&self, choice: &ModelChoice, began_ms: Option<u64>, event: &Event) -> Option<TurnUsed> {
        let EventKind::TurnFinished { end, usage } = &event.kind else {
            return None;
        };
        Some(TurnUsed {
            number: 0,
            thread: self.thread,
            seq: event.seq,
            project: self.project,
            profile: self.profile,
            choice: choice.clone(),
            began_ms: began_ms.unwrap_or(event.at_ms),
            ended_ms: event.at_ms,
            end: end.into(),
            usage: usage.clone(),
        })
    }
}

fn write(db: &Connection, turn: &TurnUsed) -> Result<()> {
    db.prepare_cached("INSERT INTO used (turn) VALUES (?1)")?
        .execute([serde_json::to_string(turn)?])?;
    Ok(())
}

fn turns_from_before(tx: &Transaction) -> Result<Vec<TurnUsed>> {
    let mut query = tx.prepare(
        "SELECT threads.id, threads.project, events.body FROM threads
         JOIN events ON events.thread = threads.id
         WHERE events.body ->> '$.kind'
             IN ('created', 'model_changed', 'turn_started', 'turn_finished')
         ORDER BY threads.id, events.seq",
    )?;
    let mut rows = query.query([])?;
    let mut found = vec![];
    let mut so_far: Option<(Its, ModelChoice, Option<u64>)> = None;
    while let Some(row) = rows.next()? {
        let (thread, project): (String, String) = (row.get(0)?, row.get(1)?);
        let event = serde_json::from_str::<Event>(&row.get::<_, String>(2)?);
        let (Ok(event), Ok(thread), Ok(project)) = (event, thread.parse(), project.parse()) else {
            continue;
        };
        if let EventKind::Created {
            profile, choice, ..
        } = event.kind
        {
            let its = Its {
                thread,
                project,
                profile,
            };
            so_far = Some((its, choice, None));
            continue;
        }
        let its_own = so_far.as_mut().filter(|(its, ..)| its.thread == thread);
        let Some((its, choice, began_ms)) = its_own else {
            continue;
        };
        match &event.kind {
            EventKind::ModelChanged { choice: new } => *choice = new.clone(),
            EventKind::TurnStarted => *began_ms = began_ms.or(Some(event.at_ms)),
            _ => found.extend(its.turn(choice, began_ms.take(), &event)),
        }
    }
    found.sort_by_key(|turn| turn.ended_ms);
    Ok(found)
}

impl Store {
    pub fn ledger(&self) -> Result<String> {
        let id = self
            .db
            .query_row("SELECT id FROM ledger", [], |row| row.get(0))?;
        Ok(id)
    }

    pub fn used_after(&self, number: u64, limit: usize) -> Result<Vec<TurnUsed>> {
        let mut query = self.db.prepare_cached(
            "SELECT number, turn FROM used WHERE number > ?1 ORDER BY number LIMIT ?2",
        )?;
        let rows = query.query_map(params![number as i64, limit as i64], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.map(|row| {
            let (number, turn) = row?;
            Ok(TurnUsed {
                number: number as u64,
                ..serde_json::from_str(&turn)?
            })
        })
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Change, STEPS, insert_event, tests::with_thread};
    use super::*;
    use crate::migrate::migrate;
    use meh_link::api::usage::Ended;
    use meh_proto::event::{TurnEnd, Usage};

    fn changed(model: &str) -> EventKind {
        EventKind::ModelChanged {
            choice: ModelChoice {
                model: model.into(),
                effort: None,
            },
        }
    }

    fn finished(output: u64) -> EventKind {
        EventKind::TurnFinished {
            end: TurnEnd::Finished,
            usage: Usage {
                output,
                ..Usage::default()
            }
            .into(),
        }
    }

    fn said() -> Vec<(u64, EventKind)> {
        vec![
            (10, EventKind::TurnStarted),
            (12, EventKind::TurnStarted),
            (15, finished(5)),
            (18, changed("sonnet")),
            (20, EventKind::TurnStarted),
            (29, finished(7)),
            (30, EventKind::TurnStarted),
        ]
    }

    fn in_brief(turns: &[TurnUsed]) -> Vec<(u64, u64, &str, u64)> {
        let brief = turns.iter().map(|turn| {
            let output = turn.usage.all.output;
            (
                turn.began_ms,
                turn.ended_ms,
                turn.choice.model.as_str(),
                output,
            )
        });
        brief.collect()
    }

    const EXPECTED: [(u64, u64, &str, u64); 2] = [(10, 15, "opus", 5), (20, 29, "sonnet", 7)];

    #[test]
    fn each_finished_turn_is_written_once_and_outlives_its_thread() {
        let mut store = Store::in_memory().unwrap();
        let (thread, project) = with_thread(&mut store);
        for (at_ms, kind) in said() {
            store.append(thread, at_ms, kind).unwrap();
        }
        let turns = store.used_after(0, 10).unwrap();
        assert_eq!(in_brief(&turns), EXPECTED);
        let numbers: Vec<_> = turns.iter().map(|turn| turn.number).collect();
        assert_eq!(numbers, [1, 2]);
        assert_eq!((turns[0].thread, turns[0].project), (thread, project));
        assert_eq!((turns[0].seq, turns[0].end), (4, Ended::Finished));

        store.delete(thread, 40).unwrap();
        assert_eq!(store.used_after(0, 10).unwrap(), turns);
        assert_eq!(store.used_after(1, 10).unwrap(), turns[1..]);
        assert_eq!(store.used_after(0, 1).unwrap(), turns[..1]);
        assert_eq!(store.used_after(2, 10).unwrap(), []);
    }

    #[test]
    fn a_turn_that_isnt_saved_isnt_counted() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let twice_created = EventKind::Created {
            title: String::new(),
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "opus".into(),
                effort: None,
            },
            parent: None,
        };
        let change = Change {
            events: vec![EventKind::TurnStarted, finished(5), twice_created],
            ..Change::default()
        };
        assert!(store.commit(thread, 1, &change).is_err());
        assert_eq!(store.used_after(0, 10).unwrap(), []);
    }

    #[test]
    fn turns_from_before_are_written_and_what_cant_be_read_is_left_out() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..8]).unwrap();
        let mut store = Store { db, spare: None };
        let (thread, _) = with_thread(&mut store);
        for (seq, (at_ms, kind)) in (2..).zip(said()) {
            insert_event(&store.db, thread, &Event { seq, at_ms, kind }).unwrap();
        }
        let other = "INSERT INTO threads (id, project, summary, local)
             SELECT 'odd', project, summary, local FROM threads";
        store.db.execute(other, []).unwrap();
        for (thread, seq) in [("odd", 1), (thread.to_string().as_str(), 99)] {
            let odd = params![thread, seq, r#"{"kind":"turn_finished"}"#];
            let insert = "INSERT INTO events VALUES (?1, ?2, ?3)";
            store.db.execute(insert, odd).unwrap();
        }
        migrate(&mut store.db, None, &STEPS).unwrap();
        assert_eq!(in_brief(&store.used_after(0, 10).unwrap()), EXPECTED);
        assert!(!store.ledger().unwrap().is_empty());
    }
}
