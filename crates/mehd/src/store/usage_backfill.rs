use meh_daemon_common::migrate::Failure;
use meh_proto::event::Usage;
use rusqlite::{Transaction, params};

pub fn backfill_usage(tx: &Transaction) -> std::result::Result<(), Failure> {
    let threads = {
        let mut query =
            tx.prepare("SELECT id FROM threads WHERE local ->> '$.session' IS NOT NULL")?;
        let rows = query.query_map([], |row| row.get(0))?;
        rows.collect::<rusqlite::Result<Vec<String>>>()?
    };
    for thread in threads {
        let turns = {
            let mut query = tx.prepare_cached(
                "SELECT body -> '$.usage' FROM events
                 WHERE thread = ?1 AND body ->> '$.kind' = 'turn_finished' ORDER BY seq",
            )?;
            let rows = query.query_map([&thread], |row| row.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let turns = turns.iter().map(|usage| serde_json::from_str(usage));
        let turns = turns.collect::<serde_json::Result<Vec<Usage>>>()?;
        let total = serde_json::to_string(&aggregate_usage(&turns))?;
        tx.execute(
            "UPDATE threads SET local = json_set(local, '$.counted', json(?2)) WHERE id = ?1",
            params![thread, total],
        )?;
    }
    Ok(())
}

fn aggregate_usage(turns: &[Usage]) -> Usage {
    turns.iter().fold(Usage::default(), |mut total, turn| {
        let is_cumulative = turn.includes(&total);
        if is_cumulative {
            return *turn;
        }
        total.add(turn);
        total
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::STEPS;
    use meh_daemon_common::migrate::migrate;
    use rusqlite::Connection;

    fn turn(output: u64, cache_read: u64) -> Usage {
        Usage {
            output,
            cache_read,
            cost_micros: Some(output * 10),
            ..Usage::default()
        }
    }

    #[test]
    fn a_turn_that_has_the_whole_thread_in_it_isnt_added_again() {
        let after_a_restart = turn(127, 1700);
        let turns = [
            turn(100, 900),
            turn(20, 500),
            Usage::default(),
            after_a_restart,
            turn(3, 100),
        ];
        assert_eq!(aggregate_usage(&turns), turn(130, 1800));
        assert_eq!(aggregate_usage(&[]), Usage::default());
    }

    #[test]
    fn threads_from_before_know_what_was_counted_and_keep_everything_else() {
        let mut db = Connection::open_in_memory().unwrap();
        migrate(&mut db, None, &STEPS[..6]).unwrap();
        for (thread, local) in [
            ("claude", r#"{"session":"s","delivered":4}"#),
            ("new", r#"{"session":null,"delivered":0}"#),
        ] {
            db.execute(
                "INSERT INTO threads VALUES (?1, 'p', '{}', ?2)",
                [thread, local],
            )
            .unwrap();
        }
        for (seq, usage) in [turn(100, 900), turn(127, 1700)].iter().enumerate() {
            let body = serde_json::json!({"kind": "turn_finished", "usage": usage});
            db.execute(
                "INSERT INTO events VALUES ('claude', ?1, ?2)",
                params![seq as i64, body.to_string()],
            )
            .unwrap();
        }
        migrate(&mut db, None, &STEPS[..7]).unwrap();
        let local = |thread: &str| -> serde_json::Value {
            let query = "SELECT local FROM threads WHERE id = ?1";
            let local: String = db.query_row(query, [thread], |row| row.get(0)).unwrap();
            serde_json::from_str(&local).unwrap()
        };
        let claude = local("claude");
        assert_eq!(claude["delivered"], 4);
        let counted: Usage = serde_json::from_value(claude["counted"].clone()).unwrap();
        assert_eq!(counted, turn(127, 1700));
        assert!(local("new")["counted"].is_null());
    }
}
