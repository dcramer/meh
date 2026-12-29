use super::super::{
    APART, STEPS, Store, StoreError, extract_event_blobs, insert_body, insert_event, keep_here,
    tests::{with_old_thread, with_thread},
};
use super::*;
use crate::habitat::Worktree;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use meh_daemon_common::{home::Home, update::rollback};
use meh_link::release::Version;
use meh_proto::{
    compact_events::Turn,
    content::{Block, Data, Looks},
    event::{
        Event, EventKind, FileChange, Step as EventStep, StepKind, StepStatus, TurnEnd, Usage,
    },
    id::MessageId,
};
use serde_json::{Value, json};
use std::{
    fs,
    sync::{Arc, Mutex},
};

mod expiry;
mod left_over;

const THREADS: &str = "threads.db";
const LONG: usize = 5000;

fn ran(command: &str, status: StepStatus, result: Vec<Block>) -> EventKind {
    EventKind::Step(EventStep {
        id: "1".into(),
        kind: StepKind::Run,
        subject: command.into(),
        status,
        files: vec![],
        result,
        helper: None,
        tool: None,
        brief: None,
        about: None,
        mcp: None,
    })
}

fn printed(text: &str) -> EventKind {
    ran("cargo test", StepStatus::Done, vec![Block::text(text)])
}

fn picture(bytes: &[u8]) -> Block {
    Block::Image {
        mime: "image/png".into(),
        data: Data::Base64(STANDARD.encode(bytes)),
        name: None,
        looks: Looks::default(),
    }
}

fn every_kind_of_output() -> Vec<EventKind> {
    let log = "test result: FAILED. 40 passed; 2 failed\né ℹ \u{1f600} \0 \"quoted\"\n";
    let failed = format!("Exit code 101\n{}", log.repeat(500));
    let value = json!({"rows": [1, 2.5, null, "é"], "null": Value::Null});
    let edited = EventKind::Step(EventStep {
        id: "2".into(),
        kind: StepKind::Edit,
        subject: "src/main.rs".into(),
        status: StepStatus::Done,
        files: vec![FileChange {
            path: "src/main.rs".into(),
            added: 1,
            removed: 2,
        }],
        result: vec![Block::text("fine")],
        helper: Some("reviewer".into()),
        tool: None,
        brief: None,
        about: None,
        mcp: None,
    });
    let says = |content| EventKind::AgentMessage {
        id: MessageId::made_at(1),
        content,
    };
    vec![
        EventKind::TurnStarted,
        ran("cargo test", StepStatus::Running, vec![]),
        ran("ls", StepStatus::Done, vec![]),
        ran("ls", StepStatus::Done, vec![Block::text("  \n")]),
        printed("a line"),
        ran("cargo test", StepStatus::Failed, vec![Block::text(&failed)]),
        ran(&"é".repeat(LONG), StepStatus::Done, vec![]),
        ran(&"x".repeat(LONG), StepStatus::Done, vec![Block::text("ok")]),
        ran(
            "query",
            StepStatus::Done,
            vec![
                Block::text(""),
                picture(b"small"),
                picture(&[7; 40_000]),
                Block::Structured { value },
                Block::Structured { value: Value::Null },
                Block::text("after"),
            ],
        ),
        edited,
        says(vec![Block::text("I ran the tests."), picture(&[8; 40_000])]),
        EventKind::Shown {
            content: vec![Block::Resource {
                uri: "file:///log".into(),
                mime: "text/plain".into(),
                data: Data::Text("a line\n".repeat(4000)),
                looks: Looks::default(),
                card: None,
            }],
            by: "show".into(),
            title: None,
        },
        EventKind::turn_finished(TurnEnd::Finished, Usage::default()),
        EventKind::TurnStarted,
        printed(&"still going\n".repeat(300)),
        printed(&STANDARD.encode(noise(60_000))),
    ]
}

struct Kept {
    folder: meh_testing::TestDir,
    thread: ThreadId,
}

#[derive(Debug, PartialEq)]
struct Reads {
    whole: Vec<Event>,
    short: Vec<Event>,
    turns: Vec<Turn>,
    files: Vec<(String, Vec<u8>)>,
}

impl Kept {
    fn old() -> Self {
        Self::after(STEPS.len())
    }

    fn after(steps: usize) -> Self {
        let folder = meh_testing::TestDir::new();
        let mut db = Connection::open(folder.join(THREADS)).unwrap();
        db.pragma_update(None, "journal_mode", "WAL").unwrap();
        db.pragma_update(None, "foreign_keys", true).unwrap();
        migrate(&mut db, None, &STEPS[..steps]).unwrap();
        let mut store = Store::of(db, None);
        let thread = with_old_thread(&store);
        let mut seq = 1;
        for kind in every_kind_of_output() {
            store.append(thread, 2, kind).unwrap();
            seq += 1;
        }
        let as_is = "INSERT INTO settings (key, value) VALUES ('seq', ?1)";
        store.db.execute(as_is, [seq]).unwrap();
        let count = |table: &str| count(&store.db, table);
        assert_eq!((count("blobs"), apart(&store)), (3, 0));
        Self { folder, thread }
    }

    fn path(&self) -> PathBuf {
        self.folder.join(THREADS)
    }

    fn open(&self) -> Store {
        Store::open(&self.path()).unwrap()
    }

    fn reads(&self, store: &mut Store) -> Reads {
        reads(store, self.thread)
    }
}

fn reads(store: &mut Store, thread: ThreadId) -> Reads {
    let short = store.reads().after(thread, 0, 1000).unwrap();
    let whole = short.iter().map(|event| {
        let opened = store.opened(thread, event.seq - 1).unwrap().unwrap();
        assert_eq!(opened.seq, event.seq);
        assert_eq!(opened.clone().brief(), *event);
        opened
    });
    let whole: Vec<_> = whole.collect();
    let mut paged: Vec<Event> = vec![];
    loop {
        let after = paged.last().map_or(0, |last| last.seq);
        match store.opened_after(thread, after, 100).unwrap() {
            page if page.is_empty() => break,
            page => paged.extend(page),
        }
    }
    assert!(paged == whole);
    let files = whole.iter().flat_map(blobs);
    let files = files.map(|id| store.blob(id, thread).unwrap().expect("it's there"));
    let files = files.collect();
    let turns = store.reads().turn_page(thread, None, 100).unwrap().turns;
    Reads {
        whole,
        short,
        turns,
        files,
    }
}

fn blobs(event: &Event) -> Vec<BlobId> {
    let mut kind = event.kind.clone();
    let files = kind.content_mut().iter_mut();
    let files = files.flat_map(Block::data_mut);
    let ids = files.filter_map(|(_, data)| match data {
        Data::Blob { id, .. } => Some(*id),
        _ => None,
    });
    ids.collect()
}

fn count(db: &Connection, table: &str) -> i64 {
    let count = format!("SELECT count(*) FROM {table}");
    db.query_row(&count, [], |row| row.get(0)).unwrap()
}

fn apart(store: &Store) -> i64 {
    let apart = format!("events WHERE body ->> '$.{APART}'");
    count(&store.db, &apart)
}

fn kept(store: &Store) -> (i64, i64) {
    let db = store.output.db().unwrap();
    (count(db, "printed"), count(db, "files"))
}

fn moves_all(store: &mut Store) -> usize {
    let mut pieces = 0;
    while let Some(piece) = store.next_to_move().unwrap() {
        store.moves(&piece.pack().unwrap()).unwrap();
        pieces += 1;
    }
    pieces
}

fn copied(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        if entry.file_type().unwrap().is_file() && !entry.path().ends_with("spare") {
            fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
        }
    }
}

#[test]
fn everything_reads_the_same_before_and_after_it_moves() {
    let old = Kept::old();
    let mut store = old.open();
    let before = old.reads(&mut store);
    assert_eq!(apart(&store), 0, "opening it moves nothing");
    assert_eq!(before.files.len(), 3);
    moves_all(&mut store);
    assert_eq!(old.reads(&mut store), before);
    assert_eq!((apart(&store), kept(&store)), (8, (8, 3)));
    assert_eq!(count(&store.db, "blobs"), 0);
    assert_eq!(moves_all(&mut store), 0, "once is enough");
    drop(store);
    let mut store = old.open();
    assert_eq!(old.reads(&mut store), before);
    assert_eq!(moves_all(&mut store), 0);
}

#[test]
fn what_is_new_goes_there_at_once_and_reads_as_what_moved() {
    let old = Kept::old();
    let mut store = old.open();
    let before = old.reads(&mut store);
    let mut fresh = Store::in_memory().unwrap();
    let (thread, _) = with_thread(&mut fresh);
    for kind in every_kind_of_output() {
        let (whole, _) = fresh.append(thread, 2, kind).unwrap();
        let opened = fresh.opened(thread, whole.seq - 1).unwrap().unwrap();
        assert_eq!(opened, whole);
    }
    assert_eq!((apart(&fresh), kept(&fresh)), (8, (8, 3)));
    assert_eq!(count(&fresh.db, "blobs"), 0);
    let now = reads(&mut fresh, thread);
    assert_eq!(now.files, before.files);
    let steps = |reads: &Reads| {
        let steps = reads.whole.iter().filter_map(packing::step);
        steps.cloned().collect::<Vec<_>>().len()
    };
    assert_eq!(steps(&now), steps(&before));
    assert_eq!(moves_all(&mut fresh), 1, "it only looks");
    assert_eq!(reads(&mut fresh, thread), now);
}

#[test]
fn a_field_this_mehd_doesnt_know_stays() {
    let mut store = Store::in_memory().unwrap();
    let (thread, _) = with_thread(&mut store);
    let event = Event {
        seq: 2,
        at_ms: 2,
        kind: printed("a line"),
    };
    let mut body = serde_json::to_value(&event).unwrap();
    body["later"] = json!({"a": 1});
    body["result"][0]["later"] = json!(1);
    insert_body(&store.db, thread, 2, &body.to_string()).unwrap();
    insert_body(&store.db, thread, 3, r#"{"seq":3,"at_ms":2,"kind":"new"}"#).unwrap();
    moves_all(&mut store);
    let read = "SELECT body FROM events WHERE seq = ?1";
    let read = |seq: i64| -> Value {
        let body: String = store.db.query_row(read, [seq], |row| row.get(0)).unwrap();
        serde_json::from_str(&body).unwrap()
    };
    assert_eq!(read(2)["later"], json!({"a": 1}));
    let block = json!({"type": "text", "text": "", "later": 1});
    assert_eq!(read(2)["result"], json!([block]));
    assert_eq!(read(2)[APART], json!(true));
    assert_eq!(read(3), json!({"seq": 3, "at_ms": 2, "kind": "new"}));
    assert_eq!(store.opened(thread, 1).unwrap(), Some(event));
}

#[test]
fn wherever_it_stops_everything_is_there_and_it_goes_on() {
    let old = Kept::old();
    let mut store = old.open();
    let before = old.reads(&mut store);
    let stops = old.folder.join("stops");
    let made = Arc::new(Mutex::new(0));
    let stop = || {
        let (from, stops, made) = (old.folder.to_path_buf(), stops.clone(), made.clone());
        move || {
            let mut made = made.lock().unwrap();
            copied(&from, &stops.join(made.to_string()));
            *made += 1;
        }
    };
    store.after_each_commit(stop());
    let then = stop();
    let hook = move |_: &mut rusqlite::hooks::Wal, _| {
        then();
        Ok(())
    };
    store
        .output
        .db
        .as_mut()
        .unwrap()
        .wal_hook(Some(hook))
        .unwrap();
    while let Some(piece) = store.next_to_move().unwrap() {
        store.moves(&piece.pack().unwrap()).unwrap();
    }
    store
        .append(old.thread, 9, printed("the last line"))
        .unwrap();
    store.output.db.as_mut().unwrap().wal_hook(NONE).unwrap();
    let after = old.reads(&mut store);
    store.after_each_commit(|| {});
    drop(store);
    let made = *made.lock().unwrap();
    assert!(made >= 6, "{made}");
    for at in 0..made {
        let mut store = Store::open(&stops.join(at.to_string()).join(THREADS)).unwrap();
        for _ in 0..2 {
            let now = old.reads(&mut store);
            let is_last = now.whole.len() == after.whole.len();
            assert_eq!(now.files, before.files, "{at}");
            assert_eq!(&now, if is_last { &after } else { &before }, "{at}");
            moves_all(&mut store);
        }
        store.forget_what_has_no_event(&[old.thread]).unwrap();
        let steps = apart(&store);
        assert_eq!(kept(&store), (steps, 3), "{at}: nothing is left over");
    }
}

const NONE: Option<fn(&mut rusqlite::hooks::Wal, i32) -> rusqlite::Result<()>> = None;

fn is_full(db: &Connection) {
    let pages: i64 = db
        .pragma_query_value(None, "page_count", |row| row.get(0))
        .unwrap();
    db.pragma_update_and_check(None, "max_page_count", pages, |_| Ok(()))
        .unwrap();
}

fn has_room_again(db: &Connection) {
    db.pragma_update_and_check(None, "max_page_count", 1 << 30, |_| Ok(()))
        .unwrap();
}

#[test]
fn a_full_disk_stops_moving_and_loses_nothing() {
    let old = Kept::old();
    let mut store = old.open();
    let before = old.reads(&mut store);
    for is_output in [true, false] {
        let fills = |store: &Store| match is_output {
            true => is_full(store.output.db().unwrap()),
            false => store.fill(),
        };
        fills(&store);
        let piece = store.next_to_move().unwrap().unwrap();
        let failed = store.moves(&piece.pack().unwrap());
        assert!(failed.is_err() || !is_output);
        assert_eq!(old.reads(&mut store), before);
        has_room_again(store.output.db().unwrap());
        has_room_again(&store.db);
    }
    moves_all(&mut store);
    assert_eq!(old.reads(&mut store), before);
}

#[test]
fn what_doesnt_fit_there_stays_with_the_conversation() {
    let mut store = Store::in_memory().unwrap();
    let (thread, _) = with_thread(&mut store);
    moves_all(&mut store);
    is_full(store.output.db().unwrap());
    let result = vec![
        Block::text("a line\n".repeat(9000)),
        picture(&noise(60_000)),
    ];
    let kind = ran("cargo test", StepStatus::Done, result);
    let (whole, _) = store.append(thread, 2, kind).unwrap();
    let (at_first, before) = ((apart(&store), kept(&store)), reads(&mut store, thread));
    assert_eq!(at_first, (0, (0, 0)));
    assert_eq!(store.opened(thread, 1).unwrap(), Some(whole));
    has_room_again(store.output.db().unwrap());
    moves_all(&mut store);
    assert_eq!((apart(&store), kept(&store)), (1, (1, 1)), "it moves later");
    assert_eq!(reads(&mut store, thread), before);
}

fn noise(size: usize) -> Vec<u8> {
    let mut state = 7u32;
    let next = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 24) as u8
    };
    std::iter::repeat_with(next).take(size).collect()
}

fn is_gone(event: &Event) -> bool {
    packing::step(event).is_some_and(|step| step.brief.is_some_and(|brief| brief.is_gone))
}

#[test]
fn without_its_output_the_conversation_is_still_there() {
    for damage in ["missing", "damaged", "empty"] {
        let old = Kept::old();
        let mut store = old.open();
        let before = old.reads(&mut store);
        moves_all(&mut store);
        drop(store);
        let output = old.folder.join(FILE);
        private::beside(&output).for_each(|file| private::remove(&file).unwrap());
        match damage {
            "missing" => fs::remove_file(&output).unwrap(),
            "damaged" => fs::write(&output, noise(50_000)).unwrap(),
            _ => fs::write(&output, "").unwrap(),
        }

        let mut store = old.open();
        assert_eq!(
            store.reads().after(old.thread, 0, 1000).unwrap(),
            before.short
        );
        let turns = store
            .reads()
            .turn_page(old.thread, None, 100)
            .unwrap()
            .turns;
        assert_eq!(turns, before.turns);
        for whole in &before.whole {
            let now = store.opened(old.thread, whole.seq - 1).unwrap().unwrap();
            let had_output = has_output(whole);
            assert_eq!(is_gone(&now), had_output, "{damage}");
            assert_eq!(now == *whole, !had_output, "{damage}");
            for file in blobs(whole) {
                assert_eq!(store.blob(file, old.thread).unwrap(), None);
            }
        }
        let is_aside = old.folder.join(DAMAGED).exists();
        assert_eq!(is_aside, damage == "damaged");
        let (new, _) = store.append(old.thread, 9, printed("new")).unwrap();
        assert_eq!(kept(&store), (1, 0), "{damage}: new output is kept");
        drop(store);
        let store = old.open();
        assert_eq!(store.opened(old.thread, new.seq - 1).unwrap(), Some(new));
    }
}

#[test]
fn damage_in_the_middle_costs_neither_the_conversation_nor_what_comes_after() {
    let old = Kept::old();
    let mut store = old.open();
    let before = old.reads(&mut store);
    moves_all(&mut store);
    drop(store);
    let output = old.folder.join(FILE);
    let mut bytes = fs::read(&output).unwrap();
    let from = 4096;
    let noise = noise(bytes.len() - from);
    bytes[from..].copy_from_slice(&noise);
    fs::write(&output, bytes).unwrap();

    let mut store = old.open();
    assert_eq!(
        store.reads().after(old.thread, 0, 1000).unwrap(),
        before.short
    );
    let whole = before.whole.iter().find(|event| has_output(event)).unwrap();
    let opened = store.opened(old.thread, whole.seq - 1);
    assert!(matches!(opened, Err(StoreError::Output(_))));
    for _ in 0..2 {
        let (new, _) = store.append(old.thread, 9, printed("new")).unwrap();
        let opened = store.opened(old.thread, new.seq - 1).unwrap();
        assert_eq!(opened, Some(new));
    }
    assert!(
        !store.keeps_output_well(),
        "it stops trying until a restart"
    );
}

#[test]
fn what_cant_be_opened_now_isnt_called_gone() {
    let old = Kept::old();
    let mut store = old.open();
    let before = old.reads(&mut store);
    moves_all(&mut store);
    drop(store);
    let (output, aside) = (old.folder.join(FILE), old.folder.join("aside"));
    fs::rename(&output, &aside).unwrap();
    fs::create_dir(&output).unwrap();

    let mut store = old.open();
    assert_eq!(
        store.reads().after(old.thread, 0, 1000).unwrap(),
        before.short
    );
    let whole = before.whole.iter().find(|event| has_output(event)).unwrap();
    let opened = store.opened(old.thread, whole.seq - 1);
    assert!(matches!(opened, Err(StoreError::Output(_))));
    let file = before.whole.iter().flat_map(blobs).next().unwrap();
    let file = store.blob(file, old.thread);
    assert!(matches!(file, Err(StoreError::Output(_))));
    let new = ran(
        "ls",
        StepStatus::Done,
        vec![Block::text("new"), picture(&[9; 40_000])],
    );
    let (new, _) = store.append(old.thread, 9, new).unwrap();
    assert_eq!(
        store.opened(old.thread, new.seq - 1).unwrap().as_ref(),
        Some(&new)
    );
    assert_eq!(count(&store.db, "blobs"), 1);
    assert!(!store.keeps_output_well());

    fs::remove_dir(&output).unwrap();
    fs::rename(&aside, &output).unwrap();
    store.tries_output_again();
    assert!(store.keeps_output_well(), "without a restart");
    let now = old.reads(&mut store);
    assert_eq!(now.whole[..before.whole.len()], before.whole);
    moves_all(&mut store);
    assert_eq!(count(&store.db, "blobs"), 0, "it looks again");
    assert_eq!(old.reads(&mut store), now);
}

fn has_output(event: &Event) -> bool {
    packing::step(&event.clone().brief()).is_some_and(|step| step.brief.is_some())
}

#[test]
fn deleting_a_thread_deletes_its_output_and_gives_the_room_back() {
    let old = Kept::old();
    let mut store = old.open();
    let (other, project) = (ThreadId::made_at(5), meh_proto::id::ProjectId::made_at(1));
    let local = crate::store::Local {
        worktree: Worktree::default(),
        ..Default::default()
    };
    let created = store
        .reads()
        .after(old.thread, 0, 1)
        .unwrap()
        .remove(0)
        .kind;
    let picture = EventKind::Shown {
        content: vec![picture(&noise(40_000))],
        by: "show".into(),
        title: None,
    };
    store
        .create(other, project, 5, vec![created, picture], &local)
        .unwrap();
    let its = reads(&mut store, other);
    assert_eq!(kept(&store), (0, 1));
    moves_all(&mut store);
    for _ in 0..500 {
        let much = STANDARD.encode(noise(3000));
        store.append(old.thread, 9, printed(&much)).unwrap();
    }
    let size = || {
        let db = store.output.db().unwrap();
        db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
        fs::metadata(old.folder.join(FILE)).unwrap().len()
    };
    let full = size();
    assert!(full > 1_000_000, "{full}");
    let mut store = store;
    store.delete(old.thread, 9).unwrap();
    while store.forget_some_of_deleted().unwrap() {}
    let mut calls = 1;
    while store.give_room_back().unwrap() {
        calls += 1;
    }
    assert!(calls < 10, "{calls}");
    assert_eq!(kept(&store), (0, 1));
    assert_eq!(reads(&mut store, other), its);
    let db = store.output.db().unwrap();
    db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        .unwrap();
    let left = fs::metadata(old.folder.join(FILE)).unwrap().len();
    assert!(left < 200_000, "{left}");
}

#[test]
fn a_thread_made_again_while_its_output_moved_keeps_its_own() {
    let old = Kept::old();
    let mut store = old.open();
    let ready = store.next_to_move().unwrap().unwrap().pack().unwrap();
    let own = r#"{"seq":6,"at_ms":9,"kind":"turn_started"}"#;
    let anew = "UPDATE events SET body = ?1 WHERE thread = ?2";
    store
        .db
        .execute(anew, [own, &old.thread.to_string()])
        .unwrap();
    store.moves(&ready).unwrap();
    assert_eq!((apart(&store), kept(&store)), (0, (0, 0)));
}

#[test]
fn a_change_to_the_tables_of_output_waits_until_an_update_has_settled() {
    assert_eq!(
        super::STEPS.len(),
        1,
        "going back would restore an older output.db beside newer threads, so take the step then"
    );
}

#[test]
fn a_thread_deleted_while_its_output_moves_leaves_none() {
    let old = Kept::old();
    let mut store = old.open();
    let ready = store.next_to_move().unwrap().unwrap().pack().unwrap();
    store.delete(old.thread, 9).unwrap();
    store.moves(&ready).unwrap();
    assert_eq!(kept(&store), (0, 0));
    moves_all(&mut store);
    assert_eq!(kept(&store), (0, 0));

    let old = Kept::old();
    let mut store = old.open();
    let mut ready = None;
    while let Some(piece) = store.next_to_move().unwrap() {
        let are_files = matches!(piece, moving::Piece::Files(_));
        let its = piece.pack().unwrap();
        if are_files {
            ready = Some(its);
            break;
        }
        store.moves(&its).unwrap();
    }
    store.delete(old.thread, 9).unwrap();
    store.moves(&ready.unwrap()).unwrap();
    assert_eq!(kept(&store), (0, 0));
}

struct OnTrial {
    old: Kept,
    home: Home,
}

impl OnTrial {
    fn begin(old: Kept) -> Self {
        let home = Home(old.folder.to_path_buf());
        let own = home.0.join("mehd");
        fs::write(&own, "the old one").unwrap();
        rollback::begin_trial(&home, &own, Version::own(), "its sum").unwrap();
        fs::write(&own, "the new one").unwrap();
        Self { old, home }
    }

    fn goes_back(self) -> Kept {
        let trial = rollback::Trial::resume(&self.home).unwrap();
        let own = self.home.0.join("mehd");
        trial.give_up(&self.home, &own, "crashed").unwrap();
        self.old
    }

    fn works(self) -> Kept {
        let trial = rollback::Trial::resume(&self.home).unwrap();
        trial.pass(&self.home).unwrap();
        self.old
    }
}

fn as_an_older_mehd_reads_it(kept: &Kept) -> Vec<Event> {
    let db = Connection::open(kept.path()).unwrap();
    let mut all = db.prepare("SELECT body FROM events ORDER BY seq").unwrap();
    let all = all.query_map([], |row| row.get::<_, String>(0)).unwrap();
    all.map(|body| serde_json::from_str(&body.unwrap()).unwrap())
        .collect()
}

#[test]
fn until_the_first_update_with_it_works_an_older_mehd_reads_everything() {
    let trial = OnTrial::begin(Kept::old());
    let mut store = trial.old.open();
    let result = vec![Block::text("on trial"), picture(&[6; 40_000])];
    let on_trial = ran("ls", StepStatus::Done, result);
    store.append(trial.old.thread, 9, on_trial).unwrap();
    assert_eq!((apart(&store), kept(&store)), (0, (0, 0)));
    let now = trial.old.reads(&mut store);
    drop(store);
    let old = trial.goes_back();
    assert_eq!(as_an_older_mehd_reads_it(&old), now.whole);
    let db = Connection::open(old.path()).unwrap();
    assert_eq!(count(&db, "blobs"), 4);
    let version = |db: &Connection| -> i64 {
        db.pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap()
    };
    assert_eq!(version(&db), STEPS.len() as i64);
}

#[test]
fn once_it_works_output_is_apart_also_while_a_later_one_is_on_trial() {
    let trial = OnTrial::begin(Kept::old());
    let mut store = trial.old.open();
    store
        .append(trial.old.thread, 9, printed("before"))
        .unwrap();
    assert_eq!(apart(&store), 0);
    assert!(!store.settles().unwrap(), "it could still go back");
    let old = trial.works();
    assert!(store.settles().unwrap());
    store.append(old.thread, 9, printed("since")).unwrap();
    assert_eq!(apart(&store), 1);
    let now = old.reads(&mut store);
    drop(store);

    let trial = OnTrial::begin(old);
    let mut store = trial.old.open();
    assert_eq!(trial.old.reads(&mut store), now);
    store.append(trial.old.thread, 9, printed("later")).unwrap();
    assert_eq!(apart(&store), 2);
    let now = trial.old.reads(&mut store);
    let printed_before = kept(&store);
    store.delete(trial.old.thread, 9).unwrap();
    assert!(!store.forget_some_of_deleted().unwrap());
    assert_eq!(kept(&store), printed_before, "it may still go back");
    drop(store);
    let old = trial.goes_back();
    let mut store = old.open();
    assert!(
        store.reads().after(old.thread, 0, 10).is_err(),
        "it stays deleted"
    );
    assert_eq!(now.whole.len(), 20);
    while store.forget_some_of_deleted().unwrap() {}
    assert_eq!(kept(&store), (0, 0));
}

#[test]
fn what_a_version_that_went_back_printed_never_shows_up_in_another_step() {
    let old = Kept::old();
    let mut store = old.open();
    let before = old.folder.join("before");
    store
        .db
        .execute("VACUUM INTO ?1", [before.to_string_lossy()])
        .unwrap();
    for _ in 0..3 {
        let result = vec![Block::text("theirs"), picture(&[5; 40_000])];
        let theirs = ran("ls", StepStatus::Done, result);
        store.append(old.thread, 9, theirs).unwrap();
    }
    assert_eq!(kept(&store), (3, 3));
    drop(store);
    private::beside(&old.path()).for_each(|file| private::remove(&file).unwrap());
    fs::rename(&before, old.path()).unwrap();
    let mut store = old.open();
    let (own, _) = store.append(old.thread, 9, printed("own")).unwrap();
    assert_eq!(kept(&store), (1, 0));
    assert_eq!(store.opened(old.thread, own.seq - 1).unwrap(), Some(own));
}

#[test]
fn threads_are_made_small_once_everything_moved() {
    let old = Kept::old();
    let mut store = old.open();
    let last = store.reads().after(old.thread, 0, 1000).unwrap().len() as u64;
    let tx = store.db.unchecked_transaction().unwrap();
    for seq in last + 1..last + 701 {
        let mut event = Event {
            seq,
            at_ms: 9,
            kind: ran(
                "cat",
                StepStatus::Done,
                vec![Block::text("y".repeat(30_000)), picture(&noise(20_000))],
            ),
        };
        let files = extract_event_blobs(&mut event);
        keep_here(&store.db, old.thread, &files).unwrap();
        insert_event(&store.db, old.thread, &event).unwrap();
    }
    tx.commit().unwrap();
    assert!(store.could_be_smaller().unwrap().is_none(), "not yet");
    let before = old.reads(&mut store);
    moves_all(&mut store);
    let size = || fs::metadata(old.path()).unwrap().len();
    let small = store.could_be_smaller().unwrap().unwrap();
    store
        .db
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        .unwrap();
    let full = size();
    let reader = store.reader().unwrap().unwrap();
    let all = || reader.reads().after(old.thread, 0, 1000).unwrap();
    let seen = all();
    small.make().unwrap();
    assert_eq!(all(), seen, "someone reading it goes on");
    store.is_small().unwrap();
    assert!(size() * 5 < full, "{} of {full}", size());
    assert_eq!(old.reads(&mut store), before);
    let frees = store
        .db
        .pragma_query_value(None, "auto_vacuum", |row| row.get::<_, i64>(0));
    assert_eq!(frees.unwrap(), 2, "a little at a time from now on");
    assert!(store.could_be_smaller().unwrap().is_none(), "only once");
    let found: i64 = store
        .db
        .query_row(
            "SELECT count(*) FROM pragma_integrity_check WHERE integrity_check = 'ok'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(found, 1);
}

#[test]
fn step_mcp_input_moves_apart_and_reads_back_on_open() {
    use meh_proto::event::{StepMcp, StepMcpSource};

    let mut store = Store::in_memory().unwrap();
    let (thread, _) = with_thread(&mut store);
    let step = EventKind::Step(EventStep {
        id: "mcp-1".into(),
        kind: StepKind::Other,
        subject: "sentry_get_issue_details".into(),
        status: StepStatus::Done,
        files: vec![],
        result: vec![Block::text("issue details")],
        helper: None,
        tool: Some("mcp__meh_connectors__sentry_get_issue_details".into()),
        brief: None,
        about: None,
        mcp: Some(Box::new(StepMcp {
            source: StepMcpSource::Service {
                extension: "sentry".into(),
                installation: "inst-1".into(),
            },
            tool: "get_issue_details".into(),
            input: Some(json!({"issueId": "MEH-1"})),
        })),
    });
    let (whole, _) = store.append(thread, 2, step.clone()).unwrap();
    let short = store
        .reads()
        .after(thread, whole.seq - 1, 1)
        .unwrap()
        .remove(0);
    assert_eq!(short, whole.clone().brief());
    assert_eq!(
        packing::step(&short).unwrap().mcp.as_ref().unwrap().input,
        None
    );
    assert_eq!(store.opened(thread, whole.seq - 1).unwrap(), Some(whole));

    let event = Event {
        seq: 10,
        at_ms: 3,
        kind: step,
    };
    let mut body = serde_json::to_value(&event).unwrap();
    body["mcp"]["later"] = json!(true);
    insert_body(&store.db, thread, 10, &body.to_string()).unwrap();
    moves_all(&mut store);
    let stored: String = store
        .db
        .query_row("SELECT body FROM events WHERE seq = 10", [], |row| {
            row.get(0)
        })
        .unwrap();
    let stored: Value = serde_json::from_str(&stored).unwrap();
    assert_eq!(stored["mcp"].get("input"), None);
    assert_eq!(stored["mcp"]["later"], json!(true));
    assert_eq!(store.opened(thread, 9).unwrap(), Some(event));

    let long_with_input = Event {
        seq: 11,
        at_ms: 4,
        kind: EventKind::Step(EventStep {
            id: "mcp-long".into(),
            kind: StepKind::Run,
            subject: "x".repeat(LONG),
            status: StepStatus::Done,
            files: vec![],
            result: vec![],
            helper: None,
            tool: Some("mcp__meh_connectors__toy_run".into()),
            brief: None,
            about: None,
            mcp: Some(Box::new(StepMcp {
                source: StepMcpSource::Service {
                    extension: "toy".into(),
                    installation: String::new(),
                },
                tool: "run".into(),
                input: Some(json!({"cmd": "x"})),
            })),
        }),
    };
    let (_, printed) = packing::Printed::apart(&long_with_input).unwrap();
    let packed = packing::pack(&printed).unwrap();
    let kept = packing::what_stays(&packed).unwrap().unwrap();
    let stays = packing::that_stayed(&kept).unwrap();
    assert!(!stays.is_all);
}

#[test]
fn widget_steps_filters_by_provenance_skips_running_and_caps_to_latest() {
    use meh_proto::event::{StepMcp, StepMcpSource};
    use std::collections::BTreeMap;

    let mut store = Store::in_memory().unwrap();
    let (thread, _) = with_thread(&mut store);
    let make_step = |id: &str, status: StepStatus, source: StepMcpSource, tool: &str| {
        EventKind::Step(EventStep {
            id: id.into(),
            kind: StepKind::Other,
            subject: tool.into(),
            status,
            files: vec![],
            result: vec![Block::text(format!("out-{id}"))],
            helper: None,
            tool: Some(format!("mcp__meh_connectors__{tool}")),
            brief: None,
            about: None,
            mcp: Some(Box::new(StepMcp {
                source,
                tool: tool.into(),
                input: Some(json!({"id": id})),
            })),
        })
    };
    let svc = |ext: &str| StepMcpSource::Service {
        extension: ext.into(),
        installation: "inst-1".into(),
    };
    let ext = |ext: &str| StepMcpSource::Extension {
        extension: ext.into(),
        mark: "mark-1".into(),
    };

    let (e1, _) = store
        .append(
            thread,
            1,
            make_step("s1", StepStatus::Running, svc("sentry"), "get_issue"),
        )
        .unwrap();
    let (e2, _) = store
        .append(
            thread,
            2,
            make_step("s2", StepStatus::Done, svc("sentry"), "get_issue"),
        )
        .unwrap();
    let (_e3, _) = store
        .append(
            thread,
            3,
            make_step("s3", StepStatus::Done, svc("sentry"), "other_tool"),
        )
        .unwrap();
    let (_e4, _) = store
        .append(
            thread,
            4,
            make_step(
                "s4",
                StepStatus::Done,
                StepMcpSource::Server {
                    name: "sentry".into(),
                },
                "get_issue",
            ),
        )
        .unwrap();
    let (e5, _) = store
        .append(
            thread,
            5,
            make_step("s5", StepStatus::Done, ext("sentry"), "search"),
        )
        .unwrap();
    let (e6, _) = store
        .append(
            thread,
            6,
            make_step("s6", StepStatus::Failed, svc("sentry"), "get_issue"),
        )
        .unwrap();

    let tools = BTreeMap::from([(
        "sentry".to_owned(),
        vec!["get_issue".to_owned(), "search".to_owned()],
    )]);

    let all = store
        .widget_steps(thread, e1.seq, e6.seq, &tools, 10)
        .unwrap();
    assert!(all.complete);
    let seqs: Vec<u64> = all.events.iter().map(|e| e.seq).collect();
    assert_eq!(seqs, vec![e2.seq, e5.seq, e6.seq]);
    assert_eq!(
        packing::step(&all.events[0])
            .unwrap()
            .mcp
            .as_ref()
            .unwrap()
            .input,
        Some(json!({"id": "s2"}))
    );

    let capped = store
        .widget_steps(thread, e1.seq, e6.seq, &tools, 2)
        .unwrap();
    assert!(!capped.complete);
    let capped_seqs: Vec<u64> = capped.events.iter().map(|e| e.seq).collect();
    assert_eq!(capped_seqs, vec![e5.seq, e6.seq]);

    let huge_step = EventKind::Step(EventStep {
        id: "huge".into(),
        kind: StepKind::Other,
        subject: "get_issue".into(),
        status: StepStatus::Done,
        files: vec![],
        result: vec![Block::text("x".repeat(5 * 1024 * 1024))],
        helper: None,
        tool: Some("mcp__meh_connectors__get_issue".into()),
        brief: None,
        about: None,
        mcp: Some(Box::new(StepMcp {
            source: svc("sentry"),
            tool: "get_issue".into(),
            input: None,
        })),
    });
    let (e7, _) = store.append(thread, 7, huge_step).unwrap();
    let bounded = store
        .widget_steps(thread, e1.seq, e7.seq, &tools, 10)
        .unwrap();
    assert!(!bounded.complete);
    let bounded_seqs: Vec<u64> = bounded.events.iter().map(|e| e.seq).collect();
    assert_eq!(bounded_seqs, vec![e2.seq, e5.seq, e6.seq]);
}
