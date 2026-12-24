use super::*;
use crate::store::Local;
use meh_link::{api::threads::SearchThreads, shared::advanced::Advanced};
use meh_proto::{
    content::Looks,
    event::Archived,
    id::{DeviceId, ProjectId},
};
use meh_thread::Due;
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

fn looks(store: &mut Store, now_ms: u64) -> Option<ThreadId> {
    let last = store.letting_go.looked.unwrap_or_else(Instant::now);
    let next = store.next_to_let_go(now_ms, last + Due::STAYS_FOR);
    next.unwrap()
}

fn lets_go(store: &mut Store, now_ms: u64) -> usize {
    let mut pieces = 0;
    looks(store, now_ms);
    let mut next = looks(store, now_ms);
    let at = store.letting_go.looked.unwrap_or_else(Instant::now);
    while let Some(thread) = next {
        match store.let_go_of_some(thread, now_ms).unwrap() {
            true => pieces += 1,
            false => store.has_let_go(thread),
        }
        next = store.next_to_let_go(now_ms, at).unwrap();
    }
    pieces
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
fn after_a_month_output_goes_and_the_conversation_stays() {
    let (old, mut store) = archived();
    let before = old.reads(&mut store);
    assert_eq!(lets_go(&mut store, GOES - 1), 0);
    assert_eq!(old.reads(&mut store), before);

    assert_eq!(lets_go(&mut store, GOES), 1);
    assert_eq!(kept(&store), (0, 0));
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
        assert!(is_as_it_was_but_for_its_output(&now, whole), "{now:?}");
        for file in blobs(whole) {
            assert_eq!(store.blob(file, old.thread).unwrap(), None);
        }
    }
    assert!(finds(&store, START), "its command stays");
}

#[test]
fn of_old_threads_only_one_archived_for_longer_than_a_month_loses_anything() {
    const NOW: u64 = 100 * DAY;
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
        archived_on(11, 71, None),
        archived_on(12, 10, Some(EventKind::Restored)),
        old.thread,
    ];
    let goes = archived_on(14, 69, None);
    drop(before_that);

    let mut store = old.open();
    let before = keeps.map(|thread| reads(&mut store, thread));
    let its = reads(&mut store, goes);
    moves_all(&mut store);
    lets_go(&mut store, NOW);
    assert_eq!(keeps.map(|thread| reads(&mut store, thread)), before);
    assert_eq!(kept(&store), (3 * 8, 3 * 3));
    assert_eq!(store.reads().after(goes, 0, 1000).unwrap(), its.short);
    for whole in &its.whole {
        let now = store.opened(goes, whole.seq - 1).unwrap().unwrap();
        assert!(is_as_it_was_but_for_its_output(&now, whole), "{now:?}");
    }
}

#[test]
fn what_isnt_archived_any_more_keeps_everything() {
    let said = a_message(vec![Block::text("Again?")]);
    for keeps in [EventKind::Restored, said] {
        let (old, mut store) = archived();
        store.append(old.thread, GOES - 1, keeps.clone()).unwrap();
        assert_eq!(lets_go(&mut store, 1000 * DAY), 0, "{keeps:?}");
        assert!(is_all_there(&mut store, old.thread), "{keeps:?}");
    }
}

#[test]
fn one_restored_in_the_middle_keeps_what_is_left_and_what_comes() {
    let (old, mut store) = archived();
    for _ in 0..300 {
        store.append(old.thread, 4, printed("a line")).unwrap();
    }
    store.append(old.thread, ARCHIVED, archive()).unwrap();
    assert_eq!(looks(&mut store, GOES), None);
    assert_eq!(looks(&mut store, GOES), Some(old.thread));
    assert!(store.let_go_of_some(old.thread, GOES).unwrap());
    let (steps, _) = kept(&store);
    assert!(steps > 100, "{steps}");
    store.append(old.thread, GOES, EventKind::Restored).unwrap();
    store.append(old.thread, GOES, a_long_command()).unwrap();
    assert!(!store.let_go_of_some(old.thread, GOES).unwrap());
    assert_eq!(kept(&store).0, steps + 1);
}

#[test]
fn only_the_archived_thread_loses_anything() {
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
    lets_go(&mut store, GOES);
    assert_eq!(reads(&mut store, other), its);
    assert_eq!(kept(&store), (2, 0));
}

#[test]
fn a_picture_no_agent_has_heard_stays_wherever_it_is() {
    let (old, mut store) = archived();
    let shown = store.reads().after(old.thread, 0, 1000).unwrap();
    let before = shown.iter().flat_map(blobs).next().unwrap();
    let again = Block::Image {
        mime: "image/png".into(),
        data: Data::Blob {
            id: before,
            bytes: 40_000,
            text: false,
        },
        name: None,
        looks: Looks::default(),
    };
    let said = a_message(vec![again, picture(&[4; 40_000])]);
    let (said, _) = store.append(old.thread, 9, said).unwrap();
    store.append(old.thread, ARCHIVED, archive()).unwrap();
    moves_all(&mut store);
    assert_eq!(count(&store.db, "blobs"), 1);
    lets_go(&mut store, GOES);
    assert_eq!(kept(&store), (0, 1));
    assert_eq!(blobs(&said).len(), 2);
    for file in blobs(&said) {
        assert!(store.blob(file, old.thread).unwrap().is_some());
    }
}

#[test]
fn what_someone_pasted_or_attached_stays_and_the_picture_they_sent_goes() {
    let (old, mut store) = archived();
    let words = "what they pasted\n".repeat(3000);
    let pasted = |data| Block::Resource {
        uri: "file:///pasted.txt".into(),
        mime: "text/plain".into(),
        data,
        looks: Looks::default(),
        card: None,
    };
    let content = vec![pasted(Data::Text(words.clone())), picture(&[4; 40_000])];
    let (said, _) = store.append(old.thread, 9, a_message(content)).unwrap();
    let said = blobs(&said);
    let answer = EventKind::AgentMessage {
        id: MessageId::made_at(4),
        content: vec![pasted(Data::Text(words.clone()))],
    };
    let (answer, _) = store.append(old.thread, 9, answer).unwrap();
    store
        .db
        .execute("UPDATE inbox SET body = NULL", [])
        .unwrap();
    store.append(old.thread, ARCHIVED, archive()).unwrap();
    moves_all(&mut store);
    assert_eq!(count(&store.db, "blobs"), 0, "it's heard, so it moved");
    lets_go(&mut store, GOES);
    assert_eq!(kept(&store), (0, 2));
    let is_whole = |store: &Store, id| {
        let file = store.blob(id, old.thread).unwrap();
        file.is_some_and(|(_, bytes)| bytes == words.as_bytes())
    };
    assert!(is_whole(&store, said[0]) && is_whole(&store, blobs(&answer)[0]));
    assert_eq!(store.blob(said[1], old.thread).unwrap(), None);
    assert_eq!(lets_go(&mut store, GOES), 0, "that's all");
    let takes = crate::store::output::letting_go::sizes_in(&old.folder).unwrap();
    assert!(takes[&old.thread] > 0, "what stays takes space too");
    assert_eq!(count(&store.db, "commands"), 3);

    store.delete(old.thread, GOES).unwrap();
    while store.forget_some_of_deleted().unwrap() {}
    assert_eq!(kept(&store), (0, 0), "deleting takes those too");
    assert_eq!(count(&store.db, "commands"), 0, "and the commands");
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
    lets_go(&mut store, GOES);
    assert_eq!(kept(&store), (0, 3), "text stays until it expires");

    store.append(old.thread, GOES, EventKind::Expired).unwrap();
    let next = store.next_to_let_go(GOES, Instant::now()).unwrap();
    assert_eq!(next, Some(old.thread), "without waiting for the hour");
    lets_go(&mut store, GOES);
    assert_eq!(kept(&store), (0, 1));
    let pasted = store.blob(blobs(&said)[0], old.thread).unwrap();
    assert_eq!(pasted.unwrap().1, words.as_bytes());
    assert_eq!(lets_go(&mut store, GOES), 0, "that's all");
    store.has_let_go(old.thread);
    let later = Instant::now() + Due::STAYS_FOR * 2;
    assert_eq!(store.next_to_let_go(GOES, later).unwrap(), None);

    store.delete(old.thread, GOES).unwrap();
    while store.forget_some_of_deleted().unwrap() {}
    assert_eq!(kept(&store), (0, 0), "deleting takes that too");
}

#[test]
fn an_attachment_that_is_kept_apart_after_its_thread_expired_goes_without_waiting() {
    let (old, mut store) = archived();
    store
        .append(old.thread, 9, a_message(vec![picture(&[4; 40_000])]))
        .unwrap();
    store.append(old.thread, ARCHIVED, archive()).unwrap();
    store.append(old.thread, GOES, EventKind::Expired).unwrap();
    let now = Instant::now();
    while let Some(thread) = store.next_to_let_go(GOES, now).unwrap() {
        while store.let_go_of_some(thread, GOES).unwrap() {}
        store.has_let_go(thread);
    }
    assert_eq!(count(&store.db, "blobs"), 1, "it wasn't heard yet");
    store
        .db
        .execute("UPDATE inbox SET body = NULL", [])
        .unwrap();
    moves_all(&mut store);
    assert_eq!(store.next_to_let_go(GOES, now).unwrap(), Some(old.thread));
    lets_go(&mut store, GOES);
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
    EventKind::Shown { content, by }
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
    lets_go(&mut store, GOES);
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
    assert_eq!(lets_go(&mut store, GOES), 0);
    moves_all(&mut store);
    assert_eq!(kept(&store), (8, 3));
    lets_go(&mut store, GOES);
    assert_eq!(kept(&store), (0, 0));
}

#[test]
fn wherever_letting_go_stops_nothing_else_is_lost_and_it_goes_on() {
    let (old, mut store) = archived();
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
    lets_go(&mut store, GOES);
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
        lets_go(&mut store, GOES);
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
    let (old, mut store) = archived();
    let before = old.reads(&mut store);
    let output = store.output.db().unwrap();
    output.pragma_update(None, "query_only", true).unwrap();
    assert!(store.let_go_of_some(old.thread, GOES).is_err());
    assert_eq!(old.reads(&mut store), before);
    let output = store.output.db().unwrap();
    output.pragma_update(None, "query_only", false).unwrap();
    lets_go(&mut store, GOES);
    assert_eq!(kept(&store), (0, 0));
}

#[test]
fn nothing_goes_while_an_update_is_on_trial() {
    let (old, store) = archived();
    drop(store);
    let trial = OnTrial::begin(old);
    let mut store = trial.old.open();
    assert_eq!(lets_go(&mut store, 1000 * DAY), 0);
    let thread = trial.old.thread;
    assert!(!store.let_go_of_some(thread, 1000 * DAY).unwrap());
    assert!(is_all_there(&mut store, thread));
    let old = trial.works();
    assert!(store.settles().unwrap());
    lets_go(&mut store, 1000 * DAY);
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
        };
        store.append(old.thread, 9, shown).unwrap();
    }
    store.append(old.thread, ARCHIVED, archive()).unwrap();
    let size = || fs::metadata(old.folder.join(FILE)).unwrap().len();
    let full = size();
    assert!(full > 10_000_000, "{full}");
    let pieces = lets_go(&mut store, GOES);
    assert!((5..=20).contains(&pieces), "{pieces}");
    while store.give_room_back().unwrap() {}
    drop(store);
    assert!(size() < 100_000, "{} of {full}", size());
}

#[test]
fn past_the_size_you_set_a_thread_goes_whole_even_if_its_cut_off_halfway() {
    const NOW: u64 = ARCHIVED + DAY;
    let (old, mut store) = archived();
    let set = |store: &Store, most| {
        let advanced = Advanced {
            archived_bytes: most,
            ..Advanced::USUAL
        };
        store.set_advanced(&advanced).unwrap();
    };
    assert_eq!(lets_go(&mut store, NOW), 0, "there's no limit");
    set(&store, Some(u64::MAX));
    assert_eq!(lets_go(&mut store, NOW), 0, "it fits");

    set(&store, Some(1));
    assert_eq!(looks(&mut store, NOW), Some(old.thread));
    set(&store, None);
    drop(store);
    let mut store = old.open();
    moves_all(&mut store);
    assert_eq!(lets_go(&mut store, NOW), 1, "what began is finished");
    assert_eq!(kept(&store), (0, 0));
    assert!(finds(&store, START), "the conversation stays");
}

#[test]
fn a_restored_thread_has_its_old_commands_and_loses_nothing_new() {
    let (old, mut store) = archived();
    let before = old.reads(&mut store);
    lets_go(&mut store, GOES);
    store.append(old.thread, GOES, EventKind::Restored).unwrap();
    let (new, _) = store.append(old.thread, GOES, a_long_command()).unwrap();
    drop(store);
    let mut store = old.open();
    let opened = |store: &Store, seq: u64| store.opened(old.thread, seq - 1).unwrap().unwrap();
    assert_eq!(opened(&store, new.seq), new);

    store.append(old.thread, GOES, archive()).unwrap();
    lets_go(&mut store, 2 * GOES);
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
    lets_go(&mut store, GOES);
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
    lets_go(&mut store, GOES);
    assert_eq!(kept(&store), (0, 0));
    assert_eq!(count(&store.db, "commands"), 0);
    assert_eq!(store.reads().after(old.thread, 0, 1000).unwrap().len(), 19);
}

#[test]
fn commands_that_cant_be_kept_yet_stay_where_they_are() {
    let (old, mut store) = archived();
    let before = old.reads(&mut store);
    store.db.pragma_update(None, "query_only", true).unwrap();
    assert!(store.let_go_of_some(old.thread, GOES).is_err());
    store.db.pragma_update(None, "query_only", false).unwrap();
    assert_eq!(old.reads(&mut store), before);
    assert_eq!(lets_go(&mut store, GOES), 1);
}

#[test]
fn a_thread_that_was_to_make_room_starts_over_once_its_restored() {
    const NOW: u64 = ARCHIVED + DAY;
    let (old, mut store) = archived();
    let limits = |store: &Store, archived_bytes| {
        let advanced = Advanced {
            archived_bytes,
            ..Advanced::USUAL
        };
        store.set_advanced(&advanced).unwrap();
    };
    limits(&store, Some(1));
    assert_eq!(looks(&mut store, NOW), Some(old.thread));
    limits(&store, None);
    store.append(old.thread, NOW, EventKind::Restored).unwrap();
    assert!(store.threads_that_make_room().unwrap().is_empty());
    store.append(old.thread, NOW, archive()).unwrap();
    assert!(!store.let_go_of_some(old.thread, NOW + DAY).unwrap());
    drop(store);
    let mut store = old.open();
    moves_all(&mut store);
    assert_eq!(lets_go(&mut store, NOW + DAY), 0);
    assert!(is_all_there(&mut store, old.thread));
}

#[test]
fn a_thread_from_before_commands_stayed_keeps_them_too() {
    const BEFORE: usize = 46;
    let old = Kept::after(BEFORE);
    let mut store = old.open();
    let before = old.reads(&mut store);
    moves_all(&mut store);
    store.append(old.thread, ARCHIVED, archive()).unwrap();
    lets_go(&mut store, GOES);
    assert_eq!(kept(&store), (0, 0));
    for whole in &before.whole {
        let now = store.opened(old.thread, whole.seq - 1).unwrap().unwrap();
        assert!(is_as_it_was_but_for_its_output(&now, whole), "{now:?}");
    }
}
