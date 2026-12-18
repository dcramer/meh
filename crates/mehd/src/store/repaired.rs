use crate::migrate::Failure;
use meh_proto::event::{Event, EventKind, Usage};
use rusqlite::{Transaction, params};

const FIXED_MS: u64 = 1_797_613_894_000;

pub fn count_each_turn_once(tx: &Transaction) -> std::result::Result<(), Failure> {
    let threads = {
        let mut query = tx.prepare("SELECT id FROM threads")?;
        let rows = query.query_map([], |row| row.get(0))?;
        rows.collect::<rusqlite::Result<Vec<String>>>()?
    };
    for thread in threads {
        repair(tx, &thread)?;
    }
    Ok(())
}

fn repair(tx: &Transaction, thread: &str) -> std::result::Result<(), Failure> {
    let turns = {
        let mut query = tx.prepare_cached(
            "SELECT turns.first, turns.last, events.body, turns.outline FROM turns
             JOIN events ON events.thread = turns.thread AND events.seq = turns.last
             WHERE turns.thread = ?1 ORDER BY turns.first",
        )?;
        let rows = query.query_map([thread], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?;
        rows.collect::<rusqlite::Result<Vec<(i64, i64, String, String)>>>()?
    };
    let (mut so_far, mut is_repaired) = (Usage::default(), false);
    for (first, last, body, outline) in turns {
        let Ok(mut event) = serde_json::from_str::<Event>(&body) else {
            continue;
        };
        let EventKind::TurnFinished { usage, .. } = &mut event.kind else {
            continue;
        };
        let its_own = if event.at_ms < FIXED_MS {
            its_own(&usage.all, &so_far)
        } else {
            usage.all
        };
        so_far.add(&its_own);
        if its_own == usage.all {
            continue;
        }
        (*usage, is_repaired) = (its_own.into(), true);
        tx.execute(
            "UPDATE events SET body = ?3 WHERE thread = ?1 AND seq = ?2",
            params![thread, last, serde_json::to_string(&event)?],
        )?;
        let Ok(mut outline) = serde_json::from_str::<Vec<Event>>(&outline) else {
            continue;
        };
        if let Some(end) = outline.iter_mut().find(|its| its.seq == event.seq) {
            *end = event;
        }
        tx.execute(
            "UPDATE turns SET outline = ?3 WHERE thread = ?1 AND first = ?2",
            params![thread, first, serde_json::to_string(&outline)?],
        )?;
    }
    if is_repaired {
        tx.execute(
            "UPDATE threads SET summary = json_set(summary, '$.usage', json(?2)) WHERE id = ?1",
            params![thread, serde_json::to_string(&so_far)?],
        )?;
    }
    Ok(())
}

fn its_own(turn: &Usage, so_far: &Usage) -> Usage {
    let could_have_the_whole_thread = so_far.total() > 0 && so_far.cost_micros.is_some();
    if could_have_the_whole_thread && turn.includes(so_far) {
        turn.since(so_far)
    } else {
        *turn
    }
}

#[cfg(test)]
mod tests {
    use super::super::{STEPS, Store, tests::with_thread};
    use super::*;
    use crate::migrate::migrate;
    use meh_proto::{event::TurnEnd, id::ThreadId};
    use rusqlite::Connection;

    fn used(output: u64, cost_micros: Option<u64>) -> Usage {
        Usage {
            output,
            cost_micros,
            ..Usage::default()
        }
    }

    fn repaired(turns: &[Usage]) -> (Store, ThreadId) {
        repaired_at(1, turns)
    }

    fn repaired_at(at_ms: u64, turns: &[Usage]) -> (Store, ThreadId) {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS).unwrap();
        let mut store = Store {
            db,
            spare: None,
            breaks: None,
        };
        let (thread, _) = with_thread(&mut store);
        for usage in turns {
            let end = EventKind::TurnFinished {
                end: TurnEnd::Finished,
                usage: (*usage).into(),
            };
            for kind in [EventKind::TurnStarted, end] {
                store.append(thread, at_ms, kind).unwrap();
            }
        }
        let tx = store.db.transaction().unwrap();
        count_each_turn_once(&tx).unwrap();
        tx.commit().unwrap();
        (store, thread)
    }

    fn outputs(store: &Store, thread: ThreadId) -> Vec<u64> {
        let turns = store.turns(thread).unwrap().into_iter();
        turns.map(|(_, usage)| usage.output).collect()
    }

    #[test]
    fn a_turn_with_the_whole_thread_in_it_keeps_only_its_own() {
        let turn = |output| used(output, Some(output * 10));
        let turns = [turn(100), turn(20), turn(127), turn(3), turn(131)];
        let (mut store, thread) = repaired(&turns);
        assert_eq!(outputs(&store, thread), [100, 20, 7, 3, 1]);
        let page = store.turn_page(thread, None, 10).unwrap();
        assert_eq!(page.summary.usage, turn(131));
        let ends = page.turns.iter().filter_map(|turn| turn.events.last());
        let ends = ends.map(|event| match &event.kind {
            EventKind::TurnFinished { usage, .. } => usage.all.output,
            other => panic!("{other:?}"),
        });
        assert_eq!(ends.collect::<Vec<_>>(), [100, 20, 7, 3, 1]);
    }

    #[test]
    fn a_turn_since_it_was_fixed_may_be_bigger_than_all_before_it() {
        let turns = [100, 900].map(|output| used(output, Some(output * 10)));
        assert_eq!(
            [1, FIXED_MS].map(|at_ms| {
                let (store, thread) = repaired_at(at_ms, &turns);
                outputs(&store, thread)
            }),
            [[100, 800], [100, 900]]
        );
    }

    #[test]
    fn an_agent_that_never_had_this_problem_is_left_alone() {
        let (store, thread) = repaired(&[used(5, None), used(9, None), used(99, None)]);
        assert_eq!(outputs(&store, thread), [5, 9, 99]);
        assert_eq!(store.summary(thread).unwrap().unwrap().usage.output, 113);
    }
}
