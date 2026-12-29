use super::*;
use rusqlite::Connection;
use serde::Deserialize;
use std::{collections::BTreeMap, fs};

struct Icons;

impl Collection for Icons {
    const NAME: &'static str = "icons";
    const MOST: Most = Most::Bytes(1000);

    type Key = String;
    type Item = Vec<u8>;
}

struct Pictures;

impl Collection for Pictures {
    const NAME: &'static str = "pictures";
    const MOST: Most = Most::TheRest;

    type Key = (ThreadId, String);
    type Item = Vec<u8>;
}

struct Talks;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Line {
    first: u64,
    last: u64,
}

impl Log for Talks {
    const NAME: &'static str = "talks";
    const MOST: Most = Most::OneIn(2);

    type Head = Packed<String>;
    type Entry = Packed<Line>;

    fn span(entry: &Self::Entry) -> (u64, u64) {
        (entry.0.first, entry.0.last)
    }
}

const LIMITS: &[Limit] = &[
    Limit::of::<Icons>(),
    Limit::of::<Pictures>(),
    Limit::of_log::<Talks>(),
];

fn lines(spans: &[(u64, u64)]) -> Vec<Packed<Line>> {
    let lines = spans.iter();
    lines
        .map(|&(first, last)| Packed(Line { first, last }))
        .collect()
}

fn titled(title: &str) -> Packed<String> {
    Packed(title.to_owned())
}

fn talk(title: &str, spans: &[(u64, u64)]) -> Logged<Packed<String>, Packed<Line>> {
    Logged {
        head: titled(title),
        entries: lines(spans),
        is_from_this_app: true,
    }
}

fn thread(id: u64) -> ThreadId {
    format!("{id:026}").parse().unwrap()
}

fn blob(id: u64) -> String {
    format!("{id:026}")
}

struct Place(meh_testing::TestDir);

impl Place {
    fn new() -> Self {
        Self(meh_testing::TestDir::new())
    }

    fn open(&self) -> LocalStore {
        LocalStore::on_disk(&self.0, LIMITS)
    }

    fn bytes(&self) -> u64 {
        let files = fs::read_dir(self.0.join("2")).unwrap().flatten();
        let there = files.filter_map(|file| file.metadata().ok());
        there.map(|file| file.len()).sum()
    }
}

fn both(place: &Place) -> [LocalStore; 2] {
    [place.open(), LocalStore::memory()]
}

#[test]
fn what_was_put_is_there_after_a_restart() {
    let place = Place::new();
    let store = place.open();
    store.items::<Icons>().put(&"red".into(), b"png".into());
    let picture = (thread(1), blob(2));
    store.items::<Pictures>().put(&picture, vec![0, 255, 10]);
    store.waits();
    let store = place.open();
    assert_eq!(
        store.items::<Icons>().get(&"red".into()),
        Some(b"png".into())
    );
    assert_eq!(
        store.items::<Pictures>().get(&picture),
        Some(vec![0, 255, 10])
    );
    assert_eq!(store.items::<Icons>().get(&"blue".into()), None);
}

#[test]
fn a_running_turn_is_there_after_a_crash() {
    let place = Place::new();
    let talks = place.open().log::<Talks>();
    talks.replace(thread(1), 8, talk("Fix it", &[(1, 1), (2, 8)]));
    talks.join(thread(1), 9, titled("Fixing it"), lines(&[(9, 9)]));
    talks.join(thread(1), 10, titled("Fixing it now"), lines(&[(10, 10)]));
    talks.store.waits();
    let again = place.open().log::<Talks>();
    let whole = talk("Fixing it now", &[(1, 1), (2, 8), (9, 9), (10, 10)]);
    assert_eq!(again.read(thread(1)), Some(whole));
    assert_eq!(again.cursors(), [(thread(1), 10)].into());
}

#[test]
fn entries_join_before_after_and_over_what_is_there() {
    let talks = LocalStore::memory().log::<Talks>();
    talks.replace(thread(1), 9, talk("", &[(5, 5), (6, 9)]));
    talks.join(thread(1), 9, titled(""), lines(&[(1, 2), (3, 4)]));
    talks.join(thread(1), 9, titled(""), lines(&[(6, 7), (8, 9)]));
    talks.join(thread(1), 10, titled(""), lines(&[(8, 9), (10, 10)]));
    let whole = talk("", &[(1, 2), (3, 4), (5, 5), (6, 7), (8, 9), (10, 10)]);
    assert_eq!(talks.read(thread(1)), Some(whole));
    let bytes: (i64, i64) = talks.store.db.reads(|db| {
        let sum =
            "SELECT bytes, length(item.body) + (SELECT sum(length(body)) FROM entry) FROM item";
        db.query_row(sum, [], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
    });
    assert_eq!(bytes.0, bytes.1);
}

#[test]
fn what_doesnt_fit_changes_nothing_and_is_asked_for_whole() {
    let talks = LocalStore::memory().log::<Talks>();
    let whole = talk("Kept", &[(1, 3), (4, 6)]);
    talks.join(thread(1), 7, titled(""), lines(&[(7, 7)]));
    talks.read(thread(1));
    assert!(talks.lacks(thread(1)), "there was nothing to join");
    for (cursor, spans) in [
        (8, &[(8, 8)][..]),
        (5, &[(4, 5)]),
        (9, &[(7, 7), (9, 9)]),
        (8, &[(6, 7), (7, 8)]),
        (9, &[(7, 7)]),
    ] {
        talks.replace(thread(1), 6, whole.clone());
        talks.join(thread(1), cursor, titled("Wrong"), lines(spans));
        assert_eq!(talks.read(thread(1)), Some(whole.clone()), "{spans:?}");
        assert!(talks.lacks(thread(1)), "{spans:?}");
    }
    talks.replace(thread(1), 9, talk("Whole", &[(1, 9)]));
    assert_eq!(talks.read(thread(1)), Some(talk("Whole", &[(1, 9)])));
    assert!(!talks.lacks(thread(1)));
}

#[test]
fn a_window_thats_behind_doesnt_turn_a_log_back() {
    let talks = LocalStore::memory().log::<Talks>();
    talks.replace(thread(1), 10, talk("New", &[(5, 10)]));
    talks.join(thread(1), 8, titled("Old"), lines(&[(1, 4)]));
    talks.replace(thread(1), 8, talk("Old", &[(1, 8)]));
    talks.replace(thread(1), 10, talk("Begins later", &[(7, 10)]));
    let whole = talk("New", &[(1, 4), (5, 10)]);
    assert_eq!(talks.read(thread(1)), Some(whole));
    talks.join(thread(1), 12, titled("Has a gap"), lines(&[(12, 12)]));
    assert!(talks.lacks(thread(1)));
    talks.replace(thread(1), 10, talk("Mended", &[(1, 10)]));
    let mended = talk("Mended", &[(1, 10)]);
    assert_eq!(talks.read(thread(1)), Some(mended));
}

#[test]
fn another_apps_log_stays_another_apps_until_its_whole_again() {
    let talks = LocalStore::memory().log::<Talks>();
    let older = Logged {
        is_from_this_app: false,
        ..talk("", &[(3, 5)])
    };
    talks.replace(thread(1), 5, older);
    talks.join(thread(1), 6, titled(""), lines(&[(6, 6)]));
    talks.join(thread(1), 6, titled(""), lines(&[(1, 2)]));
    assert!(!talks.read(thread(1)).unwrap().is_from_this_app);
    assert_eq!(talks.cursors(), BTreeMap::new());
    talks.replace(thread(1), 6, talk("", &[(4, 6)]));
    let fresh = talks.read(thread(1)).unwrap();
    assert!(fresh.is_from_this_app, "though it's no newer");
    let older = Logged {
        is_from_this_app: false,
        ..talk("", &[(1, 7)])
    };
    talks.replace(thread(1), 7, older);
    assert_eq!(talks.read(thread(1)), Some(fresh));
}

#[test]
fn a_thread_takes_all_that_goes_with_it_along() {
    let store = LocalStore::memory();
    let (pictures, talks) = (store.items::<Pictures>(), store.log::<Talks>());
    for id in 1..=3 {
        pictures.put(&(thread(id), blob(1)), vec![1]);
        talks.replace(thread(id), 1, talk("", &[(1, 1)]));
    }
    store.items::<Icons>().put(&"red".into(), vec![1]);
    store.forgets_thread(thread(1));
    store.threads_are([thread(3)].into());
    let left = [1, 2, 3].map(|id| {
        let has = talks.read(thread(id)).is_some();
        assert_eq!(pictures.get(&(thread(id), blob(1))).is_some(), has);
        has
    });
    assert_eq!(left, [false, false, true]);
    assert!(store.items::<Icons>().get(&"red".into()).is_some());
    let entries = "SELECT count(*) FROM entry";
    let count = |db: &Connection| db.query_row(entries, [], |row| row.get::<_, i64>(0));
    assert_eq!(store.db.reads(count), Ok(1));
}

#[test]
fn a_window_that_closes_late_doesnt_bring_a_deleted_thread_back() {
    let store = LocalStore::memory();
    let (pictures, talks) = (store.items::<Pictures>(), store.log::<Talks>());
    let picture = (thread(1), blob(1));
    let comes = || {
        talks.replace(thread(1), 1, talk("", &[(1, 1)]));
        pictures.put(&picture, vec![1]);
        (
            talks.read(thread(1)).is_some(),
            pictures.get(&picture).is_some(),
        )
    };
    assert_eq!(comes(), (true, true));
    store.forgets_thread(thread(1));
    assert_eq!(comes(), (false, false));
    store.threads_are([thread(1)].into());
    assert_eq!(comes(), (true, true), "the gateway has it after all");
}

#[test]
fn many_small_items_dont_take_more_than_the_limit_either() {
    let place = Place::new();
    let store = place.open();
    let pictures = store.items::<Pictures>();
    for id in 0..4000 {
        pictures.put(&(thread(id), blob(1)), vec![1; 10]);
    }
    store.set_most(300_000);
    store.waits();
    let pages = "SELECT (SELECT page_count FROM pragma_page_count)
                      - (SELECT freelist_count FROM pragma_freelist_count)";
    let held = store
        .db
        .reads(|db| db.query_row(pages, [], |row| row.get::<_, i64>(0)))
        .unwrap()
        * 4096;
    assert!((100_000..330_000).contains(&held), "{held} bytes");
}

#[test]
fn the_janitor_keeps_each_collection_within_its_own_share() {
    let place = Place::new();
    let store = place.open();
    let (icons, pictures) = (store.items::<Icons>(), store.items::<Pictures>());
    for id in 1..=4_u8 {
        icons.put(&id.to_string(), vec![0; 400]);
        pictures.put(&(thread(id.into()), blob(1)), vec![0; 400_000]);
    }
    icons.put(&"large".into(), vec![0; 5000]);
    store.writes(store.generation(), |db| {
        db.execute_batch(
            "UPDATE item SET used_ms = id;
             UPDATE item SET used_ms = 100 WHERE collection = 'icons' AND name IN ('1', 'large');
             INSERT INTO item (collection, thread, name, app, cursor, used_ms, bytes, body)
             VALUES ('of an older app', '', 'a', '', 0, 200, 1, x'00')",
        )
    });
    store.set_most(2_000_000);
    store.waits();
    let names = |collection: &str| -> Vec<String> {
        store.db.reads(|db| {
            let all = "SELECT thread || name FROM item WHERE collection = ?1 ORDER BY id";
            let mut all = db.prepare(all).unwrap();
            let all = all.query_map([collection], |row| row.get(0)).unwrap();
            all.collect::<Result<_>>().unwrap()
        })
    };
    assert_eq!(names("icons"), ["1", "4"], "the last used ones that fit");
    assert_eq!(names("pictures").len(), 2, "999,000 is their share");
    assert!(names("of an older app").is_empty());
}

#[test]
fn nothing_is_left_once_its_cleared_and_what_was_on_its_way_stays_out() {
    let place = Place::new();
    for store in both(&place) {
        let before = store.items::<Pictures>();
        let picture = (thread(1), blob(1));
        before.put(&picture, vec![7; 500_000]);
        store.waits();
        store.clear();
        assert_eq!(store.items::<Pictures>().get(&picture), None);
        before.put(&picture, vec![7; 500_000]);
        store.waits();
        assert_eq!(store.items::<Pictures>().get(&picture), None);
        store.items::<Pictures>().put(&picture, vec![1]);
        store.waits();
        assert_eq!(store.items::<Pictures>().get(&picture), Some(vec![1]));
    }
    assert!(place.bytes() < 150_000, "{} bytes are left", place.bytes());
}

#[test]
fn a_clear_that_was_cut_short_is_finished_at_the_next_start() {
    let place = Place::new();
    let store = place.open();
    store.items::<Icons>().put(&"red".into(), vec![1]);
    store.waits();
    store.db.is_to_be_cleared();
    let again = place.open();
    assert_eq!(again.items::<Icons>().get(&"red".into()), None);
    again.items::<Icons>().put(&"blue".into(), vec![1]);
    again.waits();
    let again = place.open();
    assert_eq!(again.items::<Icons>().get(&"blue".into()), Some(vec![1]));
}

#[test]
fn a_store_that_still_clears_leaves_the_files_of_the_next_one_alone() {
    let place = Place::new();
    let before = place.open();
    before.items::<Icons>().put(&"red".into(), vec![1]);
    before.waits();
    before.db.is_to_be_cleared();
    let next = place.open();
    next.items::<Icons>().put(&"blue".into(), vec![1]);
    next.waits();
    before.db.begins_again();
    before.items::<Icons>().put(&"red".into(), vec![1]);
    before.waits();
    let again = place.open();
    assert_eq!(again.items::<Icons>().get(&"blue".into()), Some(vec![1]));
    assert_eq!(again.items::<Icons>().get(&"red".into()), None);
}

#[test]
fn a_store_that_closes_late_leaves_the_log_of_the_next_one_alone() {
    for clears_late in [false, true] {
        let place = Place::new();
        let before = place.open();
        before.items::<Icons>().put(&"red".into(), vec![1]);
        before.waits();
        let next = place.open();
        next.items::<Icons>().put(&"blue".into(), vec![1]);
        next.waits();
        let log = place.0.join("2/local.db-wal");
        let bytes = fs::metadata(&log).unwrap().len();
        assert!(bytes > 0);
        if clears_late {
            before.clear();
            before.waits();
        }
        before.db.begins_again();
        drop(before);
        assert_eq!(fs::metadata(&log).unwrap().len(), bytes);
        assert!(!place.0.join("2/to-clear").exists());
        let again = place.open();
        assert_eq!(again.items::<Icons>().get(&"blue".into()), Some(vec![1]));
    }
}

#[test]
fn a_damaged_file_is_replaced_and_a_busy_one_isnt() {
    let place = Place::new();
    let file = place.0.join("2/local.db");
    fs::create_dir_all(place.0.join("2")).unwrap();
    fs::write(&file, "not a database, whatever it says".repeat(300)).unwrap();
    let store = place.open();
    store.items::<Icons>().put(&"red".into(), vec![1]);
    store.waits();

    let other = Connection::open(&file).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let kept_out = place.open();
    assert_eq!(kept_out.items::<Icons>().get(&"red".into()), None);
    kept_out.items::<Icons>().put(&"blue".into(), vec![1]);
    kept_out.waits();
    assert!(kept_out.items::<Icons>().get(&"blue".into()).is_some());
    other.execute_batch("ROLLBACK").unwrap();
    let again = place.open();
    assert!(again.items::<Icons>().get(&"red".into()).is_some());
}

#[test]
fn an_older_apps_cache_goes() {
    let place = Place::new();
    fs::create_dir_all(place.0.join("1/threads")).unwrap();
    fs::write(place.0.join("1/threads/a"), "a").unwrap();
    place.open().waits();
    assert!(!place.0.join("1").exists());
}

#[test]
fn tail_and_before_read_only_their_window_and_replace_keeps_earlier_entries() {
    let talks = LocalStore::memory().log::<Talks>();
    let spans: Vec<(u64, u64)> = (1..=20).map(|seq| (seq, seq)).collect();
    talks.replace(thread(1), 20, talk("Full", &spans));

    let tail = talks.read_tail(thread(1), 5).unwrap();
    assert_eq!(tail.entries, lines(&spans[15..]));
    let older = talks.read_before(thread(1), 16, 6).unwrap();
    assert_eq!(older, lines(&spans[9..15]));
    let earliest = talks.read_before(thread(1), 10, 20).unwrap();
    assert_eq!(earliest, lines(&spans[..9]));
    assert_eq!(talks.read_before(thread(1), 1, 5), Some(vec![]));

    talks.replace(
        thread(1),
        22,
        talk(
            "Grew",
            &[
                (16, 16),
                (17, 17),
                (18, 18),
                (19, 19),
                (20, 20),
                (21, 21),
                (22, 22),
            ],
        ),
    );
    let expected: Vec<(u64, u64)> = (1..=22).map(|seq| (seq, seq)).collect();
    assert_eq!(talks.read(thread(1)), Some(talk("Grew", &expected)));

    talks.replace(thread(1), 30, talk("Jumped", &[(25, 30)]));
    assert_eq!(talks.read(thread(1)), Some(talk("Jumped", &[(25, 30)])));
}

#[test]
fn head_span_read_at_and_lacking_tail_repair_behave_safely() {
    let talks = LocalStore::memory().log::<Talks>();
    assert_eq!(talks.head_span(thread(1)), None);
    assert_eq!(talks.read_at(thread(1), 5), None);

    talks.replace(thread(1), 10, talk("Full", &[(1, 3), (4, 6), (7, 10)]));
    assert_eq!(talks.head_span(thread(1)), Some((1, 10, true)));
    assert_eq!(
        talks.read_at(thread(1), 5),
        Some(Packed(Line { first: 4, last: 6 }))
    );
    assert_eq!(talks.read_at(thread(1), 11), None);
    assert_eq!(talks.read_after(thread(1), 4, 2), Some(lines(&[(7, 10)])));
    assert_eq!(
        talks.read_after(thread(1), 1, 2),
        Some(lines(&[(4, 6), (7, 10)]))
    );

    talks.join(thread(1), 12, titled("Gap"), lines(&[(12, 12)]));
    assert!(talks.lacks(thread(1)));

    talks.replace(thread(1), 10, talk("Unfit tail", &[(8, 10)]));
    assert!(
        talks.lacks(thread(1)),
        "a tail that cannot join must not clear lacking"
    );
    assert_eq!(
        talks.read(thread(1)),
        Some(talk("Full", &[(1, 3), (4, 6), (7, 10)]))
    );

    talks.replace(thread(1), 10, talk("Repaired tail", &[(7, 8), (9, 10)]));
    assert!(!talks.lacks(thread(1)));
    assert_eq!(
        talks.read(thread(1)),
        Some(talk("Repaired tail", &[(1, 3), (4, 6), (7, 8), (9, 10)]))
    );
}
