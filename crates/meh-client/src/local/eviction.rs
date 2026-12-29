use super::{Collection, Log, Result, database::told};
use meh_proto::id::ThreadId;
use rusqlite::{Connection, params};
use std::{
    collections::{BTreeSet, HashMap},
    time::{Duration, Instant},
};

const EVERY: Duration = Duration::from_secs(60);
const GIVES_BACK_EVERY: Duration = Duration::from_secs(10 * 60);
const GIVES_MORE_BACK_AFTER: Duration = Duration::from_secs(5);
const PAGES_AT_ONCE: u32 = 500;
const ROUNDS_PER_LIMIT: u64 = 16;
const USUAL_BYTES: u64 = 200_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Most {
    Bytes(u64),
    OneIn(u64),
    TheRest,
}

#[derive(Clone, Copy, Debug)]
pub struct Limit {
    name: &'static str,
    most: Most,
}

impl Limit {
    #[cfg(test)]
    pub fn most(&self) -> Most {
        self.most
    }

    pub const fn of<C: Collection>() -> Self {
        Self {
            name: C::NAME,
            most: C::MOST,
        }
    }

    pub const fn of_log<L: Log>() -> Self {
        Self {
            name: L::NAME,
            most: L::MOST,
        }
    }
}

pub fn share_of(limits: &[Limit], most: Most, all: u64) -> u64 {
    match most {
        Most::Bytes(bytes) => bytes,
        Most::OneIn(parts) => all / parts,
        Most::TheRest => {
            let others = limits.iter().filter(|its| its.most != Most::TheRest);
            let taken: u64 = others.map(|its| share_of(limits, its.most, all)).sum();
            all.saturating_sub(taken)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Chore {
    KeepWithinLimits,
    GiveSpaceBack,
}

impl Chore {
    const ALL: [Self; 2] = [Self::KeepWithinLimits, Self::GiveSpaceBack];

    fn every(self) -> Duration {
        match self {
            Self::KeepWithinLimits => EVERY,
            Self::GiveSpaceBack => GIVES_BACK_EVERY,
        }
    }

    fn if_it_fails(self) -> &'static str {
        match self {
            Self::KeepWithinLimits => "keep the local store within its limits",
            Self::GiveSpaceBack => "give back what the local store doesn't need",
        }
    }
}

pub struct CacheEviction {
    limits: &'static [Limit],
    most: u64,
    held: u64,
    due: HashMap<Chore, Instant>,
}

impl CacheEviction {
    pub fn new(limits: &'static [Limit]) -> Self {
        let now = Instant::now();
        Self {
            limits,
            most: USUAL_BYTES,
            held: 0,
            due: Chore::ALL.map(|chore| (chore, now + chore.every())).into(),
        }
    }

    pub fn rests(&self) -> Duration {
        EVERY
    }

    pub fn keeps_within(&mut self, most: u64) {
        if most < std::mem::replace(&mut self.most, most) {
            self.due.clear();
        }
    }

    pub fn goes_round(&mut self, db: &mut Connection) -> Result<()> {
        let is_too_much = holds(db)? > self.most.max(self.held) + self.most / ROUNDS_PER_LIMIT;
        for chore in Chore::ALL {
            let is_due = self
                .due
                .get(&chore)
                .is_none_or(|due| *due <= Instant::now());
            if is_due || is_too_much {
                self.due.insert(chore, Instant::now() + chore.every());
                let done = self.does(chore, db);
                if done.as_ref().is_err_and(super::database::is_damaged) {
                    return done;
                }
                told(chore.if_it_fails(), done);
                self.held = holds(db)?;
            }
        }
        Ok(())
    }

    fn does(&mut self, chore: Chore, db: &mut Connection) -> Result<()> {
        match chore {
            Chore::KeepWithinLimits => {
                let tx = db.transaction()?;
                drop_what_nothing_keeps(&tx, self.limits)?;
                let most = most_in_items(&tx, self.most)?;
                for its in self.limits {
                    let_go(&tx, its.name, share_of(self.limits, its.most, most))?;
                }
                tx.commit()
            }
            Chore::GiveSpaceBack => {
                if give_space_back(db)? {
                    self.due
                        .insert(chore, Instant::now() + GIVES_MORE_BACK_AFTER);
                }
                Ok(())
            }
        }
    }
}

fn holds(db: &Connection) -> Result<u64> {
    let ask = |what| db.pragma_query_value(None, what, |row| row.get::<_, i64>(0));
    let pages = ask("page_count")? - ask("freelist_count")?;
    Ok((pages * ask("page_size")?) as u64)
}

fn most_in_items(db: &Connection, most: u64) -> Result<u64> {
    let items = db.query_row("SELECT coalesce(sum(bytes), 0) FROM item", [], |row| {
        row.get::<_, i64>(0)
    })? as u64;
    let held = holds(db)?;
    Ok(match held > most {
        true => (u128::from(most) * u128::from(items) / u128::from(held)) as u64,
        false => most,
    })
}

fn drop_what_nothing_keeps(db: &Connection, limits: &[Limit]) -> Result<()> {
    let mut all = db.prepare("SELECT DISTINCT collection FROM item")?;
    let all = all.query_map([], |row| row.get::<_, String>(0))?;
    let is_kept = |name: &String| limits.iter().any(|its| its.name == name);
    for name in all.collect::<Result<Vec<_>>>()? {
        if !is_kept(&name) {
            db.execute("DELETE FROM item WHERE collection = ?1", [name])?;
        }
    }
    Ok(())
}

fn let_go(db: &Connection, collection: &str, most: u64) -> Result<()> {
    let its = params![collection, most as i64];
    db.execute("DELETE FROM item WHERE collection = ?1 AND bytes > ?2", its)?;
    db.execute(
        "DELETE FROM item WHERE id IN (
             SELECT id FROM (
                 SELECT id, sum(bytes) OVER (ORDER BY used_ms DESC, id DESC) AS so_far
                 FROM item WHERE collection = ?1
             ) WHERE so_far > ?2
         )",
        its,
    )?;
    Ok(())
}

pub fn forgets_thread(db: &Connection, thread: &str) -> Result<()> {
    db.prepare_cached("DELETE FROM item WHERE thread = ?1")?
        .execute([thread])?;
    Ok(())
}

pub fn drop_deleted_threads(db: &Connection, threads: &BTreeSet<ThreadId>) -> Result<()> {
    let mut its = db.prepare("SELECT DISTINCT thread FROM item WHERE thread != ''")?;
    let its: Vec<String> = its
        .query_map([], |row| row.get(0))?
        .collect::<Result<_>>()?;
    let is_gone = |thread: &String| thread.parse().is_ok_and(|it| !threads.contains(&it));
    let mut gone = its.iter().filter(|thread| is_gone(thread));
    gone.try_for_each(|thread| forgets_thread(db, thread))
}

fn give_space_back(db: &Connection) -> Result<bool> {
    let mut frees = db.prepare(&format!("PRAGMA incremental_vacuum({PAGES_AT_ONCE})"))?;
    let mut freed = frees.query([])?;
    while freed.next()?.is_some() {}
    drop(freed);
    db.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()))?;
    let left: i64 = db.pragma_query_value(None, "freelist_count", |row| row.get(0))?;
    Ok(left > 0)
}
