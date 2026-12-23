mod did;

pub use did::{COUNTED, count_what_each_did};

use super::{Failure, Reads, Result, Store, StoreError};
use crate::habitat::{Counted, MadeSince};
use meh_link::api::usage::TurnUsed;
use meh_proto::{
    event::{Event, EventKind, ModelChoice},
    id::{ProfileId, ProjectId, ThreadId},
    thread::{Pace, Summary, UnderWay},
};
use meh_telemetry::Uuid;
use rusqlite::{Connection, Transaction, params};
use std::collections::BTreeMap;

const TABLES: &str = "CREATE TABLE ledger (id TEXT NOT NULL) STRICT;
     CREATE TABLE used (number INTEGER PRIMARY KEY AUTOINCREMENT, turn TEXT NOT NULL) STRICT;";

pub const PARENTS: &str = "ALTER TABLE ledger ADD COLUMN version INTEGER NOT NULL DEFAULT 0;
     UPDATE used SET turn = json_set(turn, '$.parent', its.parent)
         FROM (SELECT id, summary ->> '$.parent' AS parent FROM threads) AS its
         WHERE its.id = turn ->> '$.thread' AND its.parent IS NOT NULL;
     DELETE FROM settings WHERE key LIKE 'readings/%';";

pub fn renew_after_a_change(db: &Connection) -> Result<()> {
    let version: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
    db.execute(
        "UPDATE ledger SET id = ?1, version = ?2 WHERE version != ?2",
        params![Uuid::new_v4().to_string(), version],
    )?;
    Ok(())
}

pub fn begin(tx: &Transaction) -> std::result::Result<(), Failure> {
    tx.execute_batch(TABLES)?;
    let id = Uuid::new_v4().to_string();
    tx.execute("INSERT INTO ledger VALUES (?1)", [id])?;
    for turn in turns_from_before(tx)? {
        write(tx, &turn)?;
    }
    Ok(())
}

pub fn note(
    db: &Connection,
    thread: ThreadId,
    summary: &Summary,
    under_way: Option<UnderWay>,
    event: &Event,
    says_when_blocked: bool,
) -> Result<()> {
    let id = thread.to_string();
    let project: String =
        db.query_row("SELECT project FROM threads WHERE id = ?1", [&id], |row| {
            row.get(0)
        })?;
    let its = Its {
        thread,
        parent: summary.parent,
        project: project.parse().map_err(|_| StoreError::NoThread)?,
        profile: summary.profile,
    };
    let Some(turn) = its.turn(&summary.choice, under_way, event) else {
        return Ok(());
    };
    write(
        db,
        &TurnUsed {
            pull_request: summary.pr.as_ref().map(|pr| pr.number),
            did: did::count(db, &id, event.seq.cast_signed(), says_when_blocked)?,
            ..turn
        },
    )
}

struct Its {
    thread: ThreadId,
    parent: Option<ThreadId>,
    project: ProjectId,
    profile: ProfileId,
}

impl Its {
    fn turn(
        &self,
        choice: &ModelChoice,
        under_way: Option<UnderWay>,
        event: &Event,
    ) -> Option<TurnUsed> {
        let EventKind::TurnFinished { end, usage, .. } = &event.kind else {
            return None;
        };
        let mut under_way = under_way.unwrap_or(UnderWay {
            began_ms: event.at_ms,
            ..UnderWay::default()
        });
        under_way.go_on(event.at_ms);
        Some(TurnUsed {
            number: 0,
            thread: self.thread,
            parent: self.parent,
            seq: event.seq,
            project: self.project,
            profile: self.profile,
            choice: choice.clone(),
            began_ms: under_way.began_ms,
            ended_ms: event.at_ms,
            end: end.into(),
            usage: usage.clone(),
            by_itself: under_way.by_itself,
            rests: under_way.rests,
            pull_request: None,
            did: None,
            made: None,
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
            profile,
            choice,
            parent,
            ..
        } = event.kind
        {
            let its = Its {
                thread,
                parent,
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
            _ => {
                let under_way = began_ms.take().map(|began_ms| UnderWay {
                    began_ms,
                    ..UnderWay::default()
                });
                found.extend(its.turn(choice, under_way, &event));
            }
        }
    }
    found.sort_by_key(|turn| turn.ended_ms);
    Ok(found)
}

pub fn learn_when_each_rested(tx: &Transaction) -> std::result::Result<(), Failure> {
    let mut numbers: BTreeMap<(String, i64), i64> = BTreeMap::new();
    let mut query = tx.prepare(
        "SELECT number, turn ->> '$.thread', turn ->> '$.seq' FROM used
         WHERE iif(json_valid(turn),
             turn ->> '$.thread' IS NOT NULL AND turn ->> '$.seq' IS NOT NULL, 0)",
    )?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        numbers.insert((row.get(1)?, row.get(2)?), row.get(0)?);
    }
    let mut teach = tx.prepare(
        "UPDATE used SET turn = json_set(turn, '$.began_ms', ?2, '$.by_itself', json(?3),
             '$.rests', json(?4)) WHERE number = ?1",
    )?;
    let mut keep = tx.prepare(
        "UPDATE threads SET summary = json_set(summary, '$.pace', json(?2))
         WHERE id = ?1 AND json_valid(summary)",
    )?;
    let mut query = tx.prepare(
        "SELECT thread, body FROM events
         WHERE iif(json_valid(body), body ->> '$.kind' IN ('user_message', 'asked', 'answered',
             'paused', 'sign_in_needed', 'turn_started', 'turn_finished', 'archived'), 0)
         ORDER BY thread, seq",
    )?;
    let mut paces: BTreeMap<String, Pace> = BTreeMap::new();
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let (thread, body): (String, String) = (row.get(0)?, row.get(1)?);
        let Ok(event) = serde_json::from_str::<Event>(&body) else {
            continue;
        };
        let number = numbers.get(&(thread.clone(), event.seq.cast_signed()));
        let pace = paces.entry(thread).or_default();
        let ended = matches!(event.kind, EventKind::TurnFinished { .. });
        if let (Some(number), Some(turn), true) = (number, &mut pace.turn, ended) {
            turn.go_on(event.at_ms);
            teach.execute(params![
                number,
                turn.began_ms.cast_signed(),
                turn.by_itself.to_string(),
                serde_json::to_string(&turn.rests)?,
            ])?;
        }
        pace.follow(&event);
    }
    for (thread, pace) in paces.iter().filter(|(_, pace)| !pace.is_plain()) {
        keep.execute(params![thread, serde_json::to_string(pace)?])?;
    }
    Ok(())
}

impl Store {
    pub fn made(
        &mut self,
        thread: ThreadId,
        seq: u64,
        its: &MadeSince,
        until_ms: u64,
    ) -> Result<bool> {
        let tx = self.db.transaction()?;
        let is_new = did::made(&tx, thread, seq, its, until_ms)?;
        tx.commit()?;
        Ok(is_new)
    }
}

impl Reads<'_> {
    pub fn commits_counted(&self, thread: ThreadId) -> Result<Counted> {
        did::counted(self.db, thread)
    }

    pub fn commits_uncounted(&self, only: Option<ThreadId>, now_ms: u64) -> Result<Vec<TurnUsed>> {
        did::uncounted(self.db, only, now_ms)
    }

    pub fn ledger(&self) -> Result<String> {
        let id = self
            .db
            .query_row("SELECT id FROM ledger", [], |row| row.get(0))?;
        Ok(id)
    }

    pub fn used_after(&self, number: u64, limit: usize) -> Result<Vec<TurnUsed>> {
        let mut query = self
            .db
            .prepare_cached("SELECT number, turn FROM used WHERE number > ?1 ORDER BY number")?;
        let mut rows = query.query([number as i64])?;
        let mut turns = vec![];
        while turns.len() < limit
            && let Some(row) = rows.next()?
        {
            let number = row.get::<_, i64>(0)? as u64;
            match serde_json::from_str::<TurnUsed>(&row.get::<_, String>(1)?) {
                Ok(turn) => turns.push(TurnUsed { number, ..turn }),
                Err(error) => {
                    tracing::warn!("exception.message" = %error, number, "left out a turn that can't be read");
                }
            }
        }
        Ok(turns)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Change, STEPS, insert_event, tests::with_thread};
    use super::*;
    use crate::migrate::migrate;
    use meh_link::api::usage::Ended;
    use meh_proto::{
        event::{TurnEnd, Usage},
        id::{DeviceId, MessageId, QuestionId},
        thread::Rest,
    };

    fn changed(model: &str) -> EventKind {
        EventKind::ModelChanged {
            choice: ModelChoice {
                model: model.into(),
                effort: None,
            },
        }
    }

    fn finished(output: u64) -> EventKind {
        EventKind::turn_finished(
            TurnEnd::Finished,
            Usage {
                output,
                ..Usage::default()
            },
        )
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
        let turns = store.reads().used_after(0, 10).unwrap();
        assert_eq!(in_brief(&turns), EXPECTED);
        let numbers: Vec<_> = turns.iter().map(|turn| turn.number).collect();
        assert_eq!(numbers, [1, 2]);
        assert_eq!((turns[0].thread, turns[0].project), (thread, project));
        assert_eq!((turns[0].seq, turns[0].end), (4, Ended::Finished));

        store.delete(thread, 40).unwrap();
        assert_eq!(store.reads().used_after(0, 10).unwrap(), turns);
        assert_eq!(store.reads().used_after(1, 10).unwrap(), turns[1..]);
        assert_eq!(store.reads().used_after(0, 1).unwrap(), turns[..1]);
        assert_eq!(store.reads().used_after(2, 10).unwrap(), []);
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
            is_sandboxed: false,
        };
        let change = Change {
            events: vec![EventKind::TurnStarted, finished(5), twice_created],
            ..Change::default()
        };
        assert!(store.commit(thread, 1, &change).is_err());
        assert_eq!(store.reads().used_after(0, 10).unwrap(), []);
    }

    #[test]
    fn turns_from_before_are_written_and_what_cant_be_read_is_left_out() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..8]).unwrap();
        let mut store = Store::of(db, None);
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
        assert_eq!(
            in_brief(&store.reads().used_after(0, 10).unwrap()),
            EXPECTED
        );
        assert!(!store.reads().ledger().unwrap().is_empty());
    }

    #[test]
    fn turns_written_before_parents_were_learn_theirs() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..10]).unwrap();
        let (parent, child, gone) = (
            ThreadId::made_at(1),
            ThreadId::made_at(2),
            ThreadId::made_at(3),
        );
        let turn = |thread| TurnUsed {
            number: 0,
            thread,
            parent: None,
            seq: 3,
            project: ProjectId::made_at(1),
            profile: ProfileId::made_at(1),
            choice: ModelChoice {
                model: "opus".into(),
                effort: None,
            },
            began_ms: 1,
            ended_ms: 2,
            end: Ended::Finished,
            usage: Usage::default().into(),
            by_itself: false,
            rests: vec![],
            pull_request: None,
            did: None,
            made: None,
        };
        for thread in [parent, child, gone] {
            write(&db, &turn(thread)).unwrap();
        }
        let summaries = [(parent, None), (child, Some(parent))];
        for (thread, parent) in summaries {
            let summary = serde_json::json!({"parent": parent}).to_string();
            let insert =
                "INSERT INTO threads (id, project, summary, local) VALUES (?1, 'p', ?2, '{}')";
            db.execute(insert, [thread.to_string(), summary]).unwrap();
        }
        let old = "INSERT INTO settings VALUES ('readings/p', '[]'), ('places', '[]')";
        db.execute(old, []).unwrap();
        migrate(&mut db, None, &STEPS).unwrap();
        let store = Store::of(db, None);
        let parents = store.reads().used_after(0, 10).unwrap();
        let parents: Vec<_> = parents.iter().map(|turn| turn.parent).collect();
        assert_eq!(parents, [None, Some(parent), None]);
        let kept = "SELECT group_concat(key) FROM settings";
        let kept: String = store.db.query_row(kept, [], |row| row.get(0)).unwrap();
        assert_eq!(kept, "places");
    }

    fn asked(id: QuestionId) -> EventKind {
        EventKind::Asked {
            id,
            question: "Which?".into(),
            choices: vec![],
            pick: None,
            blocks: true,
            offer: None,
        }
    }

    fn one_that_rests() -> Vec<(u64, EventKind)> {
        let (id, device) = (QuestionId::made_at(1), DeviceId::made_at(1));
        let answered = EventKind::Answered {
            id,
            answer: "This".into(),
            device,
            queued: false,
            from: None,
        };
        let wrote = EventKind::UserMessage {
            id: MessageId::made_at(1),
            content: vec![],
            device: Some(device),
            queued: false,
            from: None,
        };
        vec![
            (10, EventKind::TurnStarted),
            (12, asked(id)),
            (18, answered),
            (20, finished(5)),
            (30, wrote),
            (31, EventKind::TurnStarted),
            (35, asked(id)),
            (40, finished(7)),
            (50, EventKind::TurnStarted),
            (55, asked(id)),
        ]
    }

    #[test]
    fn a_turn_says_when_it_rested_also_one_from_before_that_was_kept() {
        let rest = |from_ms, to_ms| Rest {
            from_ms,
            to_ms,
            for_you: true,
        };
        let check = |store: &Store, thread| {
            let turns = store.reads().used_after(0, 10).unwrap();
            let its = turns.into_iter().map(|it| (it.by_itself, it.rests));
            assert_eq!(
                its.collect::<Vec<_>>(),
                [
                    (true, vec![rest(12, Some(18))]),
                    (false, vec![rest(35, Some(40))])
                ]
            );
            let now = store.summary(thread).unwrap().unwrap().pace.turn.unwrap();
            assert_eq!((now.began_ms, now.rests), (50, vec![rest(55, None)]));
        };
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        for (at_ms, kind) in one_that_rests() {
            store.append(thread, at_ms, kind).unwrap();
        }
        check(&store, thread);

        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..8]).unwrap();
        let mut store = Store::of(db, None);
        let (thread, _) = with_thread(&mut store);
        for (seq, (at_ms, kind)) in (2..).zip(one_that_rests()) {
            insert_event(&store.db, thread, &Event { seq, at_ms, kind }).unwrap();
        }
        migrate(&mut store.db, None, &STEPS[..22]).unwrap();
        store
            .db
            .execute("INSERT INTO used (turn) VALUES ('{}')", [])
            .unwrap();
        let damaged = "INSERT INTO events VALUES (?1, 99, 'x')";
        store.db.execute(damaged, [thread.to_string()]).unwrap();
        store
            .db
            .execute("INSERT INTO used (turn) VALUES ('x')", [])
            .unwrap();
        let turns = store.reads().used_after(0, 10).unwrap();
        assert!(turns.iter().all(|turn| turn.rests.is_empty()));
        migrate(&mut store.db, None, &STEPS).unwrap();
        check(&store, thread);
    }

    #[test]
    fn a_database_thats_put_back_goes_by_the_ledger_it_had() {
        let store = Store::in_memory().unwrap();
        let before = store.reads().ledger().unwrap();
        renew_after_a_change(&store.db).unwrap();
        assert_eq!(store.reads().ledger().unwrap(), before, "nothing changed");
        let changes = |to: i64| {
            store.db.pragma_update(None, "user_version", to).unwrap();
            renew_after_a_change(&store.db).unwrap();
            store.reads().ledger().unwrap()
        };
        let next = STEPS.len() as i64 + 1;
        let (first, second) = (changes(next), changes(next + 1));
        assert!(before != first && first != second && before != second);
    }

    #[test]
    fn a_turn_knows_the_pull_request_it_left_open_and_an_older_one_can_be_read() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let opened = EventKind::PrChanged {
            pr: serde_json::from_value(serde_json::json!({
                "number": 12,
                "url": "https://github.com/acme/api/pull/12",
                "state": "open",
                "checks": "none",
                "changes_requested": false,
            }))
            .unwrap(),
            note: String::new(),
        };
        for (at_ms, kind) in (1..).zip([finished(1), opened, finished(2)]) {
            store.append(thread, at_ms, kind).unwrap();
        }
        let turns = store.reads().used_after(0, 9).unwrap();
        let numbers: Vec<_> = turns.iter().map(|turn| turn.pull_request).collect();
        assert_eq!(numbers, [None, Some(12)]);

        let mut old = serde_json::to_value(&turns[1]).unwrap();
        old.as_object_mut().unwrap().remove("pull_request");
        let old: TurnUsed = serde_json::from_value(old).unwrap();
        assert_eq!(old.pull_request, None);
    }

    #[test]
    fn a_turn_that_cant_be_read_doesnt_hold_up_the_rest() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let odd = "INSERT INTO used (turn) VALUES ('{}')";
        for _ in 0..3 {
            store.db.execute(odd, []).unwrap();
        }
        store.append(thread, 1, EventKind::TurnStarted).unwrap();
        store.append(thread, 2, finished(5)).unwrap();
        let turns = store.reads().used_after(0, 1).unwrap();
        assert_eq!((turns.len(), turns[0].number), (1, 4));
    }
}
