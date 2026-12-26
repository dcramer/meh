use super::*;
use crate::store::{Local, output::expiry::SCAN_INTERVAL};
use meh_link::api::threads::SearchThreads;
use meh_proto::{
    content::Looks,
    event::Archived,
    id::{DeviceId, ProjectId},
};
use std::time::Instant;

const DAY: u64 = 24 * 60 * 60 * 1000;
const ARCHIVED: u64 = 10 * DAY;
const GOES: u64 = 40 * DAY;
const START: &str = "beginning";

fn a_long_command() -> EventKind {
    let command = format!("{START} {}", "x ".repeat(LONG));
    ran(&command, StepStatus::Failed, vec![Block::text("no")])
}

fn archive() -> EventKind {
    let why = Archived::ByHand;
    EventKind::archived(why)
}

fn a_message(content: Vec<Block>) -> EventKind {
    EventKind::UserMessage {
        id: MessageId::made_at(3),
        content,
        device: Some(DeviceId::made_at(1)),
        queued: false,
        from: None,
    }
}

fn archived() -> (Kept, Store) {
    let old = Kept::old();
    let mut store = old.open();
    moves_all(&mut store);
    store.append(old.thread, 3, a_long_command()).unwrap();
    store.append(old.thread, ARCHIVED, archive()).unwrap();
    (old, store)
}

fn expired() -> (Kept, Store) {
    let (old, mut store) = archived();
    expires(&mut store, old.thread);
    (old, store)
}

fn expires(store: &mut Store, thread: ThreadId) {
    store.append(thread, GOES, EventKind::Expired).unwrap();
}

fn expire_all(store: &mut Store) -> usize {
    let mut batches = 0;
    let at = store.output_expiry.last_scan.unwrap_or_else(Instant::now) + SCAN_INTERVAL;
    while let Some(thread) = store.next_thread_for_output_cleanup(at).unwrap() {
        match store.expire_output_batch(thread).unwrap() {
            true => batches += 1,
            false => store.remove_from_cleanup_queue(thread),
        }
    }
    batches
}

fn is_as_it_was_but_for_its_output(now: &Event, whole: &Event) -> bool {
    let command = |event| packing::step(event).map(|step| step.subject.clone());
    let is_cut = |step: &EventStep| step.brief.is_some_and(|brief| brief.is_cut);
    match packing::step(whole) {
        Some(step) if step.result.iter().any(prints) => {
            is_gone(now)
                && !packing::step(now).is_some_and(is_cut)
                && command(now) == command(whole)
        }
        _ => now == whole,
    }
}

fn prints(block: &Block) -> bool {
    match block {
        Block::Text { text } => !text.trim().is_empty(),
        Block::Structured { .. } => true,
        _ => false,
    }
}

fn finds(store: &Store, words: &str) -> bool {
    let search = SearchThreads {
        words: words.into(),
        project: None,
        file: None,
    };
    !store.reads().search(&search).unwrap().is_empty()
}

fn is_all_there(store: &mut Store, thread: ThreadId) -> bool {
    finds(store, START) && kept(store) == (9, 3) && reads(store, thread).files.len() == 3
}

#[test]
fn once_a_thread_expires_its_output_goes_and_the_conversation_stays() {
    let (old, mut store) = archived();
    let before = old.reads(&mut store);
    assert_eq!(expire_all(&mut store), 0);
    assert_eq!(old.reads(&mut store), before);

    expires(&mut store, old.thread);
    let turns_of = |store: &Store| {
        let page = store.reads().turn_page(old.thread, None, 100);
        page.unwrap().turns
    };
    let before = Reads {
        short: store.reads().after(old.thread, 0, 1000).unwrap(),
        turns: turns_of(&store),
        ..before
    };
    assert_eq!(expire_all(&mut store), 1);
    assert_eq!(kept(&store), (0, 0));
    assert_eq!(
        store.reads().after(old.thread, 0, 1000).unwrap(),
        before.short
    );
    assert_eq!(turns_of(&store), before.turns);
    for whole in &before.whole {
        let now = store.opened(old.thread, whole.seq - 1).unwrap().unwrap();
        assert!(is_as_it_was_but_for_its_output(&now, whole), "{now:?}");
        for file in blobs(whole) {
            assert_eq!(store.blob(file, old.thread).unwrap(), None);
        }
    }
    assert!(finds(&store, START), "its command stays");
}

#[test]
fn of_old_threads_only_an_expired_one_loses_anything() {
    let old = Kept::old();
    let mut before_that = Store::of(Connection::open(old.path()).unwrap(), None);
    let created = before_that
        .reads()
        .after(old.thread, 0, 1)
        .unwrap()
        .remove(0)
        .kind;
    let project = ProjectId::made_at(1);
    let mut archived_on = |n: u64, day: u64, then: Option<EventKind>| {
        let (thread, first) = (ThreadId::made_at(n), vec![created.clone()]);
        let store = &mut before_that;
        store
            .create(thread, project, 1, first, &Local::default())
            .unwrap();
        for kind in every_kind_of_output() {
            store.append(thread, 2, kind).unwrap();
        }
        store.append(thread, day * DAY, archive()).unwrap();
        if let Some(kind) = then {
            store.append(thread, 99 * DAY, kind).unwrap();
        }
        thread
    };
    let keeps = [
        archived_on(11, 1, None),
        archived_on(12, 10, Some(EventKind::Restored)),
        old.thread,
    ];
    let goes = archived_on(14, 69, Some(EventKind::Expired));
    drop(before_that);

    let mut store = old.open();
    let before = keeps.map(|thread| reads(&mut store, thread));
    let its = reads(&mut store, goes);
    moves_all(&mut store);
    expire_all(&mut store);
    assert_eq!(keeps.map(|thread| reads(&mut store, thread)), before);
    assert_eq!(kept(&store), (3 * 8, 3 * 3));
    assert_eq!(store.reads().after(goes, 0, 1000).unwrap(), its.short);
    for whole in &its.whole {
        let now = store.opened(goes, whole.seq - 1).unwrap().unwrap();
        assert!(is_as_it_was_but_for_its_output(&now, whole), "{now:?}");
    }
}

#[test]
fn what_hasnt_expired_keeps_everything_however_old() {
    let said = a_message(vec![Block::text("Again?")]);
    for keeps in [EventKind::Restored, said, archive()] {
        let (old, mut store) = archived();
        store.append(old.thread, GOES - 1, keeps.clone()).unwrap();
        assert_eq!(expire_all(&mut store), 0, "{keeps:?}");
        assert!(is_all_there(&mut store, old.thread), "{keeps:?}");
    }
}

#[test]
fn only_the_expired_thread_loses_anything() {
    let (old, mut store) = archived();
    let (other, project) = (ThreadId::made_at(5), ProjectId::made_at(1));
    let created = store
        .reads()
        .after(old.thread, 0, 1)
        .unwrap()
        .remove(0)
        .kind;
    let first = vec![created, a_long_command(), printed("a line")];
    store
        .create(other, project, 5, first, &Local::default())
        .unwrap();
    let its = reads(&mut store, other);
    expires(&mut store, old.thread);
    expire_all(&mut store);
    assert_eq!(reads(&mut store, other), its);
    assert_eq!(kept(&store), (2, 0));
}

#[test]
fn an_expired_thread_keeps_what_was_pasted_and_no_file_that_was_attached() {
    let (old, mut store) = archived();
    let words = "what they pasted\n".repeat(3000);
    let text = |name: &str| Block::Resource {
        uri: format!("file:///{name}"),
        mime: "text/plain".into(),
        data: Data::Text(words.clone()),
        looks: Looks::default(),
        card: None,
    };
    let content = vec![text("pasted.txt"), text("rows.csv"), picture(&[4; 40_000])];
    let (said, _) = store.append(old.thread, 9, a_message(content)).unwrap();
    let answer = EventKind::AgentMessage {
        id: MessageId::made_at(4),
        content: vec![text("pasted.txt")],
    };
    store.append(old.thread, 9, answer).unwrap();
    store
        .db
        .execute("UPDATE inbox SET body = NULL", [])
        .unwrap();
    store.append(old.thread, ARCHIVED, archive()).unwrap();
    moves_all(&mut store);
    assert_eq!(count(&store.db, "blobs"), 0, "it's heard, so it moved");
    assert_eq!(expire_all(&mut store), 0, "it's only archived");

    expires(&mut store, old.thread);
    let next = store
        .next_thread_for_output_cleanup(Instant::now())
        .unwrap();
    assert_eq!(next, Some(old.thread), "without waiting for the hour");
    expire_all(&mut store);
    assert_eq!(kept(&store), (0, 1));
    let pasted = store.blob(blobs(&said)[0], old.thread).unwrap();
    assert_eq!(pasted.unwrap().1, words.as_bytes());
    assert_eq!(expire_all(&mut store), 0, "that's all");
    store.remove_from_cleanup_queue(old.thread);
    let later = Instant::now() + SCAN_INTERVAL * 2;
    assert_eq!(store.next_thread_for_output_cleanup(later).unwrap(), None);

    let takes = crate::store::output::expiry::output_sizes_in(&old.folder).unwrap();
    assert!(takes[&old.thread] > 0, "what stays takes space too");
    assert_eq!(count(&store.db, "commands"), 3);

    store.delete(old.thread, GOES).unwrap();
    while store.forget_some_of_deleted().unwrap() {}
    assert_eq!(kept(&store), (0, 0), "deleting takes that too");
    assert_eq!(count(&store.db, "commands"), 0, "and the commands");
}

#[test]
fn an_attachment_that_is_kept_apart_after_its_thread_expired_goes_without_waiting() {
    let (old, mut store) = archived();
    store
        .append(old.thread, 9, a_message(vec![picture(&[4; 40_000])]))
        .unwrap();
    store.append(old.thread, ARCHIVED, archive()).unwrap();
    expires(&mut store, old.thread);
    let now = Instant::now();
    while let Some(thread) = store.next_thread_for_output_cleanup(now).unwrap() {
        while store.expire_output_batch(thread).unwrap() {}
        store.remove_from_cleanup_queue(thread);
    }
    assert_eq!(count(&store.db, "blobs"), 1, "it wasn't heard yet");
    store
        .db
        .execute("UPDATE inbox SET body = NULL", [])
        .unwrap();
    moves_all(&mut store);
    assert_eq!(
        store.next_thread_for_output_cleanup(now).unwrap(),
        Some(old.thread)
    );
    expire_all(&mut store);
    assert_eq!((count(&store.db, "blobs"), kept(&store)), (0, (0, 0)));
}

fn an_app_that_shows(rows: &str) -> Vec<Block> {
    vec![Block::App {
        server: "board".into(),
        leads: None,
        uri: "ui://board/a".into(),
        html: Data::Text("<p>Board</p>".into()),
        domains: vec![],
        hosts: None,
        input: serde_json::json!({"sort": "name"}),
        result: serde_json::json!({"rows": rows}),
        given: None,
        card: None,
    }]
}

fn shows(content: Vec<Block>) -> EventKind {
    let by = "board".into();
    EventKind::Shown {
        content,
        by,
        title: None,
    }
}

#[test]
fn what_an_app_was_given_is_kept_apart_once_its_big_and_goes_with_the_output() {
    let (old, mut store) = archived();
    let small = shows(an_app_that_shows("few"));
    let (as_shown, _) = store.append(old.thread, 9, small.clone()).unwrap();
    assert_eq!(as_shown.kind, small);
    let big = shows(an_app_that_shows(&"row\n".repeat(LONG * 10)));
    let (shown, _) = store.append(old.thread, 9, big.clone()).unwrap();
    assert!(serde_json::to_string(&shown).unwrap().len() < 1000);
    let opened = |store: &Store| store.opened(old.thread, shown.seq - 1).unwrap().unwrap();
    assert_eq!(opened(&store).kind, big);

    store.append(old.thread, ARCHIVED, archive()).unwrap();
    moves_all(&mut store);
    assert_eq!(opened(&store).kind, big);
    expires(&mut store, old.thread);
    expire_all(&mut store);
    assert_eq!(store.blob(blobs(&shown)[0], old.thread).unwrap(), None);
    assert_eq!(opened(&store), shown, "it still says that there was more");
}

#[test]
fn what_an_app_was_given_before_is_moved_apart_and_a_steps_output_is_left_alone() {
    let (old, mut store) = archived();
    let big = shows(an_app_that_shows(&"row\n".repeat(LONG * 10)));
    let (shown, _) = store.append(old.thread, 9, shows(vec![])).unwrap();
    let event = Event {
        kind: big.clone(),
        ..shown.clone()
    };
    let before = "UPDATE events SET body = ?2 WHERE seq = ?1";
    let body = serde_json::to_string(&event).unwrap();
    let its = params![shown.seq.cast_signed(), body];
    assert_eq!(store.db.execute(before, its).unwrap(), 1);
    let apart = "SELECT group_concat(seq) FROM events WHERE body ->> '$.apart'";
    let steps = |store: &Store| store.db.query_row(apart, [], |row| row.get::<_, String>(0));
    let had = steps(&store).unwrap();

    let tx = store.db.transaction().unwrap();
    crate::store::keep_what_apps_were_given_apart(&tx).unwrap();
    tx.commit().unwrap();
    let body = "SELECT length(body) FROM events WHERE seq = ?1";
    let row = |row: &rusqlite::Row| row.get::<_, i64>(0);
    let size = store.db.query_row(body, [shown.seq.cast_signed()], row);
    assert!(size.unwrap() < 1000);
    assert_eq!(steps(&store).unwrap(), had);
    let opened = store.opened(old.thread, shown.seq - 1).unwrap().unwrap();
    assert_eq!(opened.kind, big);
}

#[test]
fn what_hadnt_moved_yet_moves_and_goes() {
    let old = Kept::old();
    let mut store = old.open();
    store.append(old.thread, ARCHIVED, archive()).unwrap();
    expires(&mut store, old.thread);
    assert_eq!(expire_all(&mut store), 0);
    moves_all(&mut store);
    assert_eq!(kept(&store), (8, 3));
    expire_all(&mut store);
    assert_eq!(kept(&store), (0, 0));
}

#[test]
fn wherever_expiry_stops_nothing_else_is_lost_and_it_goes_on() {
    let (old, mut store) = expired();
    let before = old.reads(&mut store);
    let stops = old.folder.join("stops");
    let made = Arc::new(Mutex::new(0));
    let stop = || {
        let (from, stops, made) = (old.folder.to_path_buf(), stops.clone(), made.clone());
        move |_: &mut rusqlite::hooks::Wal, _| {
            let mut made = made.lock().unwrap();
            copied(&from, &stops.join(made.to_string()));
            *made += 1;
            Ok(())
        }
    };
    store.db.wal_hook(Some(stop())).unwrap();
    let output = store.output.db.as_mut().unwrap();
    output.wal_hook(Some(stop())).unwrap();
    expire_all(&mut store);
    store.db.wal_hook(NONE).unwrap();
    store.output.db.as_mut().unwrap().wal_hook(NONE).unwrap();
    let made = *made.lock().unwrap();
    assert!(made >= 1, "{made}");
    for at in 0..made {
        let mut store = Store::open(&stops.join(at.to_string()).join(THREADS)).unwrap();
        assert_eq!(
            store.reads().after(old.thread, 0, 1000).unwrap(),
            before.short
        );
        for whole in &before.whole {
            let now = store.opened(old.thread, whole.seq - 1).unwrap().unwrap();
            let is_well = now == *whole || is_as_it_was_but_for_its_output(&now, whole);
            assert!(is_well, "{at}: {now:?}");
        }
        expire_all(&mut store);
        assert_eq!(kept(&store), (0, 0), "{at}");
        for whole in &before.whole {
            let now = store.opened(old.thread, whole.seq - 1).unwrap().unwrap();
            assert!(
                is_as_it_was_but_for_its_output(&now, whole),
                "{at}: {now:?}"
            );
        }
        assert!(finds(&store, START), "{at}");
    }
}

#[test]
fn when_nothing_can_be_written_its_put_off_and_nothing_else_is_lost() {
    let (old, mut store) = expired();
    let before = old.reads(&mut store);
    let output = store.output.db().unwrap();
    output.pragma_update(None, "query_only", true).unwrap();
    assert!(store.expire_output_batch(old.thread).is_err());
    assert_eq!(old.reads(&mut store), before);
    let output = store.output.db().unwrap();
    output.pragma_update(None, "query_only", false).unwrap();
    expire_all(&mut store);
    assert_eq!(kept(&store), (0, 0));
}

#[test]
fn nothing_goes_while_an_update_is_on_trial() {
    let (old, store) = expired();
    drop(store);
    let trial = OnTrial::begin(old);
    let mut store = trial.old.open();
    assert_eq!(expire_all(&mut store), 0);
    let thread = trial.old.thread;
    assert!(!store.expire_output_batch(thread).unwrap());
    assert!(is_all_there(&mut store, thread));
    let old = trial.works();
    assert!(store.settles().unwrap());
    expire_all(&mut store);
    assert_eq!(kept(&store), (0, 0));
    drop(store);
    assert_eq!(kept(&old.open()), (0, 0));
}

#[test]
fn it_goes_in_small_pieces_and_the_file_gets_smaller() {
    let (old, mut store) = archived();
    for n in 0..30 {
        let shown = EventKind::Shown {
            content: vec![picture(&noise(500_000 + n))],
            by: "show".into(),
            title: None,
        };
        store.append(old.thread, 9, shown).unwrap();
    }
    store.append(old.thread, ARCHIVED, archive()).unwrap();
    let size = || fs::metadata(old.folder.join(FILE)).unwrap().len();
    let full = size();
    assert!(full > 10_000_000, "{full}");
    expires(&mut store, old.thread);
    let pieces = expire_all(&mut store);
    assert!((5..=20).contains(&pieces), "{pieces}");
    while store.give_room_back().unwrap() {}
    drop(store);
    assert!(size() < 100_000, "{} of {full}", size());
}

#[test]
fn output_pruned_by_an_older_mehd_remains_readable_after_restore() {
    let (old, mut store) = archived();
    let before = old.reads(&mut store);
    expires(&mut store, old.thread);
    expire_all(&mut store);
    let just_archived = "UPDATE threads SET summary = json_remove(summary, '$.expired_at_ms')";
    store.db.execute(just_archived, []).unwrap();
    store.append(old.thread, GOES, EventKind::Restored).unwrap();
    let (new, _) = store.append(old.thread, GOES, a_long_command()).unwrap();
    drop(store);
    let mut store = old.open();
    let opened = |store: &Store, seq: u64| store.opened(old.thread, seq - 1).unwrap().unwrap();
    assert_eq!(opened(&store, new.seq), new);

    store.append(old.thread, GOES, archive()).unwrap();
    assert_eq!(expire_all(&mut store), 0);
    assert_eq!(opened(&store, new.seq), new);
    expires(&mut store, old.thread);
    expire_all(&mut store);
    for whole in before.whole.iter().chain([&new]) {
        let now = opened(&store, whole.seq);
        assert!(is_as_it_was_but_for_its_output(&now, whole), "{now:?}");
    }
}

#[test]
fn a_long_command_that_only_printed_blanks_still_printed_nothing() {
    let (old, mut store) = archived();
    let blanks = ran(
        &"x".repeat(LONG),
        StepStatus::Done,
        vec![Block::text(" \n")],
    );
    let (blanks, _) = store.append(old.thread, ARCHIVED, blanks).unwrap();
    store.append(old.thread, ARCHIVED, archive()).unwrap();
    expires(&mut store, old.thread);
    expire_all(&mut store);
    let now = store.opened(old.thread, blanks.seq - 1).unwrap().unwrap();
    let (now, whole) = (packing::step(&now), packing::step(&blanks));
    assert_eq!(now.unwrap().brief, None);
    assert_eq!(now.unwrap().subject, whole.unwrap().subject);
}

#[test]
fn output_that_cant_be_read_goes_and_holds_up_nothing() {
    let (old, mut store) = archived();
    let output = store.output.db().unwrap();
    let damaged = "UPDATE printed SET packed = x'00'";
    assert_eq!(output.execute(damaged, []).unwrap(), 9);
    expires(&mut store, old.thread);
    expire_all(&mut store);
    assert_eq!(kept(&store), (0, 0));
    assert_eq!(count(&store.db, "commands"), 0);
    assert_eq!(store.reads().after(old.thread, 0, 1000).unwrap().len(), 20);
}

#[test]
fn commands_that_cant_be_kept_yet_stay_where_they_are() {
    let (old, mut store) = expired();
    let before = old.reads(&mut store);
    store.db.pragma_update(None, "query_only", true).unwrap();
    assert!(store.expire_output_batch(old.thread).is_err());
    store.db.pragma_update(None, "query_only", false).unwrap();
    assert_eq!(old.reads(&mut store), before);
    assert_eq!(expire_all(&mut store), 1);
}

#[test]
fn a_thread_from_before_commands_stayed_keeps_them_too() {
    const BEFORE: usize = 46;
    let old = Kept::after(BEFORE);
    let mut store = old.open();
    let before = old.reads(&mut store);
    moves_all(&mut store);
    store.append(old.thread, ARCHIVED, archive()).unwrap();
    expires(&mut store, old.thread);
    expire_all(&mut store);
    assert_eq!(kept(&store), (0, 0));
    for whole in &before.whole {
        let now = store.opened(old.thread, whole.seq - 1).unwrap().unwrap();
        assert!(is_as_it_was_but_for_its_output(&now, whole), "{now:?}");
    }
}
