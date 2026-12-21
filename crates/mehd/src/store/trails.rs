use super::{Reads, Result, StoreError, exists};
use meh_proto::{event::Event, id::ThreadId, thread::Trail};
use rusqlite::{OptionalExtension, params};

const TURNS_BACK: i64 = 200;
const AT_ONCE: i64 = 200;

impl Reads<'_> {
    pub fn brings_up_to_date(&self, thread: ThreadId, trail: &mut Trail) -> Result<()> {
        let _at_one_moment = self.db.unchecked_transaction()?;
        if !exists(self.db, thread)? {
            return Err(StoreError::NoThread);
        }
        let id = thread.to_string();
        let mut after = match trail.seq {
            0 => {
                let mut query = self.db.prepare_cached(
                    "SELECT last FROM turns WHERE thread = ?1
                     ORDER BY first DESC LIMIT 1 OFFSET ?2",
                )?;
                let its = params![id, TURNS_BACK];
                let last = query.query_row(its, |row| row.get(0)).optional()?;
                last.unwrap_or_default()
            }
            seq => seq.cast_signed(),
        };
        let mut query = self.db.prepare_cached(
            "SELECT seq, body FROM events WHERE thread = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3",
        )?;
        loop {
            let its = params![id, after, AT_ONCE];
            let rows = query.query_map(its, |row| Ok((row.get(0)?, row.get(1)?)))?;
            let rows = rows.collect::<rusqlite::Result<Vec<(i64, String)>>>()?;
            for (seq, body) in &rows {
                after = *seq;
                match serde_json::from_str::<Event>(body) {
                    Ok(event) => trail.saw(&event),
                    Err(_) => trail.seq = seq.cast_unsigned(),
                }
            }
            if (rows.len() as i64) < AT_ONCE {
                return Ok(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Store, tests::with_thread};
    use meh_proto::{
        content::Block,
        event::{EventKind, TurnEnd, Usage},
        id::MessageId,
    };

    fn asks(store: &mut Store, thread: ThreadId, text: &str) {
        let ends = EventKind::turn_finished(TurnEnd::Finished, Usage::default());
        let says = EventKind::UserMessage {
            id: MessageId::made_at(1),
            content: vec![Block::text(text)],
            device: None,
            queued: false,
            from: None,
        };
        for kind in [says, EventKind::TurnStarted, ends] {
            store.append(thread, 1, kind).unwrap();
        }
    }

    #[test]
    fn it_reads_only_whats_new_and_begins_with_the_last_turns() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let turns = TURNS_BACK as usize + 20;
        for at in 0..turns {
            asks(&mut store, thread, &format!("ask {at}"));
        }
        let mut trail = Trail::default();
        store.reads().brings_up_to_date(thread, &mut trail).unwrap();
        let seq = store.summary(thread).unwrap().unwrap().seq;
        assert_eq!(trail.seq, seq);
        let last = |trail: &Trail| trail.asks.last().unwrap().text.clone();
        assert_eq!(last(&trail), format!("ask {}", turns - 1));
        let before = trail.asks[1..].to_vec();
        asks(&mut store, thread, "and this");
        store.reads().brings_up_to_date(thread, &mut trail).unwrap();
        assert_eq!(last(&trail), "and this");
        assert_eq!(trail.asks[..before.len()], before);
        let gone = ThreadId::made_at(9);
        let gone = store.reads().brings_up_to_date(gone, &mut trail);
        assert!(matches!(gone, Err(StoreError::NoThread)));
    }
}
