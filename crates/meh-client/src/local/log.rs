use super::{At, Body, LocalStore, Most, Result, Row};
use meh_link::release::VERSION;
use meh_proto::id::ThreadId;
use rusqlite::{Connection, OptionalExtension as _, params};
use std::{collections::BTreeMap, marker::PhantomData};

pub trait Log: 'static {
    const NAME: &'static str;
    const MOST: Most;

    type Head: Body;
    type Entry: Body;

    fn span(entry: &Self::Entry) -> (u64, u64);
}

#[derive(Clone, Debug, PartialEq)]
pub struct Logged<H, E> {
    pub head: H,
    pub entries: Vec<E>,
    pub is_from_this_app: bool,
}

pub struct LogOf<L> {
    pub(super) store: LocalStore,
    generation: u64,
    which: PhantomData<fn() -> L>,
}

struct Held {
    id: i64,
    cursor: u64,
}

fn at<L: Log>(thread: ThreadId) -> At {
    At {
        collection: L::NAME,
        thread: thread.to_string(),
        name: String::new(),
    }
}

fn app_of(is_from_this_app: bool) -> &'static str {
    match is_from_this_app {
        true => VERSION,
        false => "",
    }
}

impl At {
    fn held(&self, db: &Connection) -> Result<Option<Held>> {
        let mut held = db.prepare_cached(
            "SELECT id, cursor FROM item WHERE collection = ?1 AND thread = ?2 AND name = ?3",
        )?;
        held.query_row(params![self.collection, self.thread, self.name], |row| {
            Ok(Held {
                id: row.get(0)?,
                cursor: row.get::<_, i64>(1)? as u64,
            })
        })
        .optional()
    }
}

fn packed<L: Log>(entries: &[L::Entry]) -> Option<Vec<(i64, i64, Vec<u8>)>> {
    let packed = entries.iter().map(|entry| {
        let (first, last) = L::span(entry);
        Some((first as i64, last as i64, entry.write()?))
    });
    packed.collect()
}

fn insert(db: &Connection, id: i64, entries: &[(i64, i64, Vec<u8>)]) -> Result<()> {
    let mut put = db.prepare_cached("INSERT INTO entry VALUES (?1, ?2, ?3, ?4)")?;
    for (first, last, body) in entries {
        put.execute(params![id, first, last, body])?;
    }
    Ok(())
}

fn size(entries: &[(i64, i64, Vec<u8>)]) -> usize {
    entries.iter().map(|(_, _, body)| body.len()).sum()
}

fn replace<L: Log>(
    db: &Connection,
    at: &At,
    cursor: u64,
    its: &Logged<L::Head, L::Entry>,
) -> Result<bool> {
    let Some((head, entries)) = its.head.write().zip(packed::<L>(&its.entries)) else {
        return Ok(false);
    };
    at.remove(db)?;
    let row = Row {
        app: app_of(its.is_from_this_app),
        cursor,
        bytes: head.len() + size(&entries),
        body: &head,
    };
    let id = at.put(db, &row)?;
    insert(db, id, &entries)?;
    Ok(true)
}

fn join<L: Log>(
    db: &Connection,
    at: &At,
    cursor: u64,
    head: &L::Head,
    entries: &[L::Entry],
) -> Result<bool> {
    let Some(held) = at.held(db)? else {
        return Ok(false);
    };
    let Some((head, entries)) = head.write().zip(packed::<L>(entries)) else {
        return Ok(false);
    };
    let (Some((from, ..)), Some((_, to, _))) = (entries.first(), entries.last()) else {
        return Ok(true);
    };
    let is_whole = entries.windows(2).all(|two| two[0].1 + 1 == two[1].0);
    let before = db
        .prepare_cached(
            "SELECT last FROM entry WHERE item = ?1 AND first < ?2 ORDER BY first DESC LIMIT 1",
        )?
        .query_row(params![held.id, from], |row| row.get::<_, i64>(0))
        .optional()?;
    let (covered, removed) = db
        .prepare_cached(
            "SELECT coalesce(max(last), 0), coalesce(sum(length(body)), 0)
             FROM entry WHERE item = ?1 AND first BETWEEN ?2 AND ?3",
        )?
        .query_row(params![held.id, from, to], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
        })?;
    let after = db
        .prepare_cached(
            "SELECT first FROM entry WHERE item = ?1 AND first > ?2 ORDER BY first LIMIT 1",
        )?
        .query_row(params![held.id, to], |row| row.get::<_, i64>(0))
        .optional()?;
    let fits = is_whole
        && covered <= *to
        && before.is_none_or(|last| last + 1 == *from)
        && after.is_none_or(|first| first == to + 1);
    let ends = held.cursor.max(*to as u64);
    if !fits || cursor > ends {
        return Ok(false);
    }
    db.prepare_cached("DELETE FROM entry WHERE item = ?1 AND first BETWEEN ?2 AND ?3")?
        .execute(params![held.id, from, to])?;
    insert(db, held.id, &entries)?;
    let grows = size(&entries) as i64 - removed;
    if cursor < held.cursor {
        db.prepare_cached("UPDATE item SET bytes = bytes + ?2 WHERE id = ?1")?
            .execute(params![held.id, grows])?;
        return Ok(true);
    }
    db.prepare_cached(
        "UPDATE item SET bytes = bytes + ?2 + ?3 - length(body), body = ?4, cursor = ?5,
             used_ms = ?6
         WHERE id = ?1",
    )?
    .execute(params![
        held.id,
        grows,
        head.len() as i64,
        head,
        cursor as i64,
        crate::now_ms() as i64
    ])?;
    Ok(true)
}

impl<L: Log> LogOf<L> {
    pub(super) fn on(store: LocalStore, generation: u64) -> Self {
        Self {
            store,
            generation,
            which: PhantomData,
        }
    }

    pub fn read(&self, thread: ThreadId) -> Option<Logged<L::Head, L::Entry>> {
        self.store.catches_up();
        let at = at::<L>(thread);
        let (used_ms, is_from_this_app, head, entries) =
            self.store.reads(self.generation, |db| {
                let tx = db.unchecked_transaction()?;
                let found = tx
                    .prepare_cached(
                        "SELECT id, used_ms, app, body FROM item
                     WHERE collection = ?1 AND thread = ?2 AND name = ?3",
                    )?
                    .query_row(params![at.collection, at.thread, at.name], |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, i64>(1)?,
                            row.get::<_, String>(2)? == VERSION,
                            row.get::<_, Vec<u8>>(3)?,
                        ))
                    })
                    .optional()?;
                let Some((id, used_ms, is_from_this_app, head)) = found else {
                    return Ok(None);
                };
                let entries = tx
                    .prepare_cached("SELECT body FROM entry WHERE item = ?1 ORDER BY first")?
                    .query_map([id], |row| row.get::<_, Vec<u8>>(0))?
                    .collect::<Result<Vec<_>>>()?;
                Ok(Some((used_ms, is_from_this_app, head, entries)))
            })?;
        at.says_its_used(&self.store, self.generation, used_ms);
        let entries = entries.into_iter().map(L::Entry::read);
        Some(Logged {
            head: L::Head::read(head)?,
            entries: entries.collect::<Option<_>>()?,
            is_from_this_app,
        })
    }

    pub fn cursors(&self) -> BTreeMap<ThreadId, u64> {
        let all = self.store.reads(self.generation, |db| {
            let mut all =
                db.prepare("SELECT thread, cursor FROM item WHERE collection = ?1 AND app = ?2")?;
            let all = all.query_map([L::NAME, VERSION], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as u64))
            })?;
            all.collect::<Result<Vec<_>>>().map(Some)
        });
        let all = all.unwrap_or_default().into_iter();
        all.filter_map(|(thread, cursor)| Some((thread.parse().ok()?, cursor)))
            .collect()
    }

    pub fn is_current(&self) -> bool {
        self.generation == self.store.generation()
    }

    pub fn lacks(&self, thread: ThreadId) -> bool {
        self.store.lacking().contains(&thread)
    }

    fn does(
        &self,
        thread: ThreadId,
        does: impl FnOnce(&Connection) -> Result<bool> + Send + 'static,
    ) {
        let lacking = self.store.clone();
        self.store.writes(self.generation, move |db| {
            let done = does(db);
            match matches!(done, Ok(true)) {
                true => lacking.lacking().remove(&thread),
                false => lacking.lacking().insert(thread),
            };
            done.map(|_| ())
        });
    }

    pub fn replace(&self, thread: ThreadId, cursor: u64, its: Logged<L::Head, L::Entry>) {
        self.does(thread, move |db| {
            replace::<L>(db, &at::<L>(thread), cursor, &its)
        });
    }

    pub fn replace_if_newer(&self, thread: ThreadId, cursor: u64, its: Logged<L::Head, L::Entry>) {
        self.does(thread, move |db| {
            let at = at::<L>(thread);
            match at.held(db)? {
                Some(held) if held.cursor >= cursor => Ok(true),
                _ => replace::<L>(db, &at, cursor, &its),
            }
        });
    }

    pub fn join(&self, thread: ThreadId, cursor: u64, head: L::Head, entries: Vec<L::Entry>) {
        self.does(thread, move |db| {
            join::<L>(db, &at::<L>(thread), cursor, &head, &entries)
        });
    }
}
