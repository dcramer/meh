use super::{Failure, Reads, Result, StoreError, exists};
use meh_link::api::threads::{NEWEST, ThingPage};
use meh_proto::{
    artifact::{Artifact, ArtifactRef, ArtifactScreen, Kind},
    event::Event,
    id::ThreadId,
};
use rusqlite::{Connection, Row, ToSql, Transaction, params};
use std::collections::BTreeMap;

const MAX_URL_LEN: i64 = 4096;

pub const TABLE: &str = "CREATE TABLE things (
         thread TEXT NOT NULL REFERENCES threads (id) ON DELETE CASCADE,
         seq INTEGER NOT NULL,
         place INTEGER NOT NULL,
         at_ms INTEGER NOT NULL,
         kind TEXT NOT NULL,
         title TEXT,
         url TEXT,
         used_by TEXT,
         used_id TEXT,
         about TEXT,
         PRIMARY KEY (thread, seq, place)
     ) STRICT, WITHOUT ROWID;
     CREATE INDEX things_by_title ON things (thread, title) WHERE title IS NOT NULL;
     CREATE INDEX things_by_url ON things (thread, url) WHERE url IS NOT NULL;
     CREATE INDEX things_by_screen ON things (thread, used_by) WHERE used_by IS NOT NULL;";

const SELECT_ARTIFACTS: &str =
    "SELECT seq, place, at_ms, kind, title, url, used_by, used_id, about FROM things";

const SELECT_RECENT_PAGES_AND_DRAWINGS: &str =
    "SELECT things.seq, things.place, at_ms, kind, title, url, used_by, used_id, about, threads.id
     FROM threads CROSS JOIN things ON things.thread = threads.id
     WHERE archived_at_ms IS NULL AND (things.seq, things.place) IN (
         SELECT seq, place FROM things
         WHERE thread = threads.id AND used_by IS NULL AND kind IN ('page', 'drawing')
         AND (url IS NULL OR length(url) <= ?1)
         ORDER BY seq DESC, place DESC LIMIT ?2)";

pub fn record_event(db: &Connection, thread: ThreadId, event: &Event) -> Result<()> {
    for artifact in Artifact::all_in(event) {
        insert_replacing(db, thread, &artifact)?;
    }
    Ok(())
}

fn insert_replacing(db: &Connection, thread: ThreadId, artifact: &Artifact) -> Result<()> {
    let id = thread.to_string();
    let Artifact {
        at,
        at_ms,
        kind,
        title,
        url,
        used,
    } = artifact;
    let used = used.as_ref();
    let (column, match_value) = match (used, url) {
        (Some(used), _) => ("used_by", Some(&used.by)),
        (None, Some(url)) => ("url", Some(url)),
        (None, None) => ("title", title.as_ref()),
    };
    let mut existing = db.prepare_cached(&format!(
        "{SELECT_ARTIFACTS} WHERE thread = ?1 AND {column} = ?2"
    ))?;
    let existing = existing.query_map(params![id, match_value], read_row)?;
    let mut delete_stmt =
        db.prepare_cached("DELETE FROM things WHERE (thread, seq, place) = (?1, ?2, ?3)")?;
    for previous in existing.collect::<rusqlite::Result<Vec<_>>>()? {
        if artifact.replaces(&previous) {
            delete_stmt.execute(params![
                id,
                previous.at.seq.cast_signed(),
                previous.at.index as i64
            ])?;
        }
    }
    let kind = serde_json::to_value(kind)?;
    db.prepare_cached(
        "INSERT INTO things (thread, seq, place, at_ms, kind, title, url, used_by, used_id, about)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?
    .execute(params![
        id,
        at.seq.cast_signed(),
        at.index as i64,
        at_ms.cast_signed(),
        kind.as_str(),
        title,
        url,
        used.map(|used| &used.by),
        used.map(|used| &used.id),
        used.map(|used| &used.about),
    ])?;
    Ok(())
}

fn read_row(row: &Row) -> rusqlite::Result<Artifact> {
    let used: Option<String> = row.get(6)?;
    let used = used.map(|by| {
        Ok::<_, rusqlite::Error>(ArtifactScreen {
            by,
            id: row.get(7)?,
            about: row.get(8)?,
        })
    });
    let kind: String = row.get(3)?;
    Ok(Artifact {
        at: ArtifactRef {
            seq: row.get::<_, i64>(0)?.cast_unsigned(),
            index: row.get::<_, i64>(1)? as usize,
        },
        at_ms: row.get::<_, i64>(2)?.cast_unsigned(),
        kind: serde_json::from_value(kind.into()).unwrap_or(Kind::File),
        title: row.get(4)?,
        url: row.get(5)?,
        used: used.transpose()?,
    })
}

pub fn backfill_artifacts(tx: &Transaction) -> std::result::Result<(), Failure> {
    let mut stmt = tx.prepare(
        "SELECT thread, body FROM events
         WHERE iif(json_valid(body), body ->> '$.kind' IN ('shown', 'screen_used'), 0)
         ORDER BY thread, seq",
    )?;
    let mut rows = stmt.query([])?;
    let mut unreadable = 0;
    while let Some(row) = rows.next()? {
        let (thread, body): (String, String) = (row.get(0)?, row.get(1)?);
        match (thread.parse(), serde_json::from_str(&body)) {
            (Ok(thread), Ok(event)) => record_event(tx, thread, &event)?,
            _ => unreadable += 1,
        }
    }
    if unreadable > 0 {
        tracing::warn!(
            unreadable,
            "left what can't be read out of the list of what was shown"
        );
    }
    Ok(())
}

impl Reads<'_> {
    pub fn recent_pages_and_drawings(&self, thread: ThreadId) -> Result<Vec<Artifact>> {
        let sql = format!(
            "{SELECT_RECENT_PAGES_AND_DRAWINGS} AND threads.id = ?3 ORDER BY seq DESC, place DESC"
        );
        let limits: [&dyn ToSql; 3] = [&MAX_URL_LEN, &(NEWEST as i64), &thread.to_string()];
        let mut query = self.db.prepare_cached(&sql)?;
        let rows = query.query_map(&limits[..], read_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn recent_pages_and_drawings_by_thread(&self) -> Result<BTreeMap<ThreadId, Vec<Artifact>>> {
        let sql = format!("{SELECT_RECENT_PAGES_AND_DRAWINGS} ORDER BY seq DESC, place DESC");
        let mut query = self.db.prepare_cached(&sql)?;
        let mut rows = query.query([MAX_URL_LEN, NEWEST as i64])?;
        let mut grouped = BTreeMap::<_, Vec<_>>::new();
        while let Some(row) = rows.next()? {
            let thread = row.get::<_, String>(9)?.parse();
            let thread = thread.map_err(|_| StoreError::NoThread)?;
            grouped.entry(thread).or_default().push(read_row(row)?);
        }
        Ok(grouped)
    }

    pub fn artifacts(
        &self,
        thread: ThreadId,
        words: &str,
        before: Option<ArtifactRef>,
        limit: usize,
    ) -> Result<ThingPage> {
        let _snapshot = self.db.unchecked_transaction()?;
        if !exists(self.db, thread)? {
            return Err(StoreError::NoThread);
        }
        let id = thread.to_string();
        let mut count = self
            .db
            .prepare_cached("SELECT count(*) FROM things WHERE thread = ?1")?;
        let total: i64 = count.query_row([&id], |row| row.get(0))?;
        let (seq, place) =
            before.map_or((i64::MAX, 0), |at| (at.seq.cast_signed(), at.index as i64));
        let mut query = self.db.prepare_cached(&format!(
            "{SELECT_ARTIFACTS} WHERE thread = ?1 AND (seq, place) < (?2, ?3) ORDER BY seq DESC, place DESC"
        ))?;
        let params: [&dyn ToSql; 3] = [&id, &seq, &place];
        let mut items = vec![];
        for artifact in query.query_map(&params[..], read_row)? {
            let artifact = artifact?;
            if !artifact.has(words) {
                continue;
            }
            items.push(artifact);
            if items.len() > limit {
                break;
            }
        }
        let has_more = items.len() > limit;
        items.truncate(limit);
        Ok(ThingPage {
            next: items.last().filter(|_| has_more).map(|last| last.at),
            total: total as usize,
            items,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{STEPS, Store, tests::with_thread};
    use meh_daemon_common::migrate::{Step, migrate};
    use meh_proto::{
        content::{Block, Data, Looks},
        event::EventKind,
    };

    fn pictures(names: &[&str]) -> EventKind {
        let picture = |name: &&str| Block::Image {
            mime: "image/png".into(),
            data: Data::Text(String::new()),
            name: Some((*name).into()),
            looks: Looks::default(),
        };
        EventKind::Shown {
            content: names.iter().map(picture).collect(),
            by: "show".into(),
            title: None,
        }
    }

    fn titles(page: &ThingPage) -> Vec<&str> {
        let titles = page.items.iter().map(|it| it.title.as_deref());
        titles.map(Option::unwrap_or_default).collect()
    }

    #[test]
    fn each_page_goes_on_where_the_last_one_ended_also_within_one_event() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        store.append(thread, 1, pictures(&["a", "b", "c"])).unwrap();
        store.append(thread, 2, pictures(&["d", "e"])).unwrap();
        let page = |words, before| store.reads().artifacts(thread, words, before, 2).unwrap();
        let first = page("", None);
        let second = page("", first.next);
        let third = page("", second.next);
        assert_eq!(
            [&first, &second, &third].map(titles),
            [vec!["e", "d"], vec!["c", "b"], vec!["a"]]
        );
        assert_eq!((first.total, third.total, third.next), (5, 5, None));
        let found = page("b", None);
        assert_eq!(
            (titles(&found), found.total, found.next),
            (vec!["b"], 5, None)
        );
        let gone = store.reads().artifacts(ThreadId::made_at(9), "", None, 2);
        assert!(matches!(gone, Err(StoreError::NoThread)));
    }

    #[test]
    fn whats_newest_is_a_few_pages_and_drawings_of_a_thread_thats_open() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let page = |url: String| Block::ResourceLink {
            uri: url,
            name: String::new(),
            mime: None,
            bytes: None,
        };
        let shows = |content| EventKind::Shown {
            content,
            by: "show".into(),
            title: None,
        };
        let all = (1..=7).map(|at| page(format!("https://acme.dev/{at}")));
        store.append(thread, 1, shows(all.collect())).unwrap();
        store.append(thread, 2, pictures(&["a", "b"])).unwrap();
        let long = page(format!(
            "https://acme.dev/{}",
            "a".repeat(MAX_URL_LEN as usize)
        ));
        store.append(thread, 3, shows(vec![long])).unwrap();
        let newest = store.reads().recent_pages_and_drawings(thread).unwrap();
        let urls: Vec<_> = newest.iter().filter_map(|its| its.url.as_deref()).collect();
        let last = [7, 6, 5, 4, 3].map(|at| format!("https://acme.dev/{at}"));
        assert_eq!(urls, last);
        let each = store.reads().recent_pages_and_drawings_by_thread().unwrap();
        assert_eq!(each, [(thread, newest)].into());

        let archived = EventKind::archived(meh_proto::event::Archived::ByHand);
        store.append(thread, 4, archived).unwrap();
        assert_eq!(store.reads().recent_pages_and_drawings(thread).unwrap(), []);
        assert!(
            store
                .reads()
                .recent_pages_and_drawings_by_thread()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn what_is_shown_again_moves_to_the_top_and_counts_once() {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        for names in [&["a", "b"][..], &["a"]] {
            store.append(thread, 1, pictures(names)).unwrap();
        }
        let page = store.reads().artifacts(thread, "", None, 100).unwrap();
        assert_eq!((titles(&page), page.total), (vec!["a", "b"], 2));
        assert_eq!(
            store.summary(thread).unwrap().unwrap().last_shown,
            Some(page.items[0].at.seq)
        );
    }

    #[test]
    fn what_was_shown_before_is_listed_and_a_damaged_line_is_left_out() {
        let mut db = Connection::open_in_memory().unwrap();
        let is_ours = |step: &Step| matches!(step, Step::Sql(sql) if *sql == TABLE);
        let before = STEPS.iter().position(is_ours).unwrap();
        migrate(&mut db, None, &STEPS[..before]).unwrap();
        let thread = ThreadId::made_at(1);
        let insert_thread =
            "INSERT INTO threads (id, project, summary, local) VALUES (?1, 'p', '{}', '{}')";
        db.execute(insert_thread, [thread.to_string()]).unwrap();
        let shown = |seq, names| Event {
            seq,
            at_ms: 1,
            kind: pictures(names),
        };
        let line = |event: Event| serde_json::to_string(&event).unwrap();
        let lines = [
            line(shown(1, &["a", "b"])),
            "x".into(),
            r#"{"kind":"shown"}"#.into(),
            line(shown(4, &["a"])),
        ];
        for (seq, body) in (1..).zip(lines) {
            let line = "INSERT INTO events (thread, seq, body) VALUES (?1, ?2, ?3)";
            db.execute(line, params![thread.to_string(), seq, body])
                .unwrap();
        }
        migrate(&mut db, None, &STEPS).unwrap();
        let sql = format!("{SELECT_ARTIFACTS} ORDER BY seq DESC, place DESC");
        let mut stmt = db.prepare(&sql).unwrap();
        let rows = stmt.query_map([], read_row).unwrap();
        let at: Vec<_> = rows.map(|it| it.unwrap().at.to_string()).collect();
        assert_eq!(at, ["4.0", "1.1"]);
    }
}
