use super::*;
use crate::store::LettingGo;
use meh_link::api::threads::SearchThreads;
use meh_proto::{event::Archived, id::DeviceId};

const DAY: u64 = 24 * 60 * 60 * 1000;
const ARCHIVED: u64 = 10 * DAY;
const GOES: u64 = 40 * DAY;
const START: &str = "beginning";
const END: &str = "ending";

fn a_long_command() -> EventKind {
    let command = format!("{START} {} {END}", "x ".repeat(LONG));
    ran(&command, StepStatus::Failed, vec![Block::text("no")])
}

fn archive() -> EventKind {
    let why = Archived::ByHand;
    EventKind::Archived { why }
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
    store.lets_go();
    (old, store)
}

fn lets_go(store: &mut Store, now_ms: u64) -> usize {
    let mut pieces = 0;
    while let Some(thread) = store.next_to_let_go(now_ms).unwrap() {
        match store.let_go_of_some(thread, now_ms).unwrap() {
            true => pieces += 1,
            false => store.has_let_go(thread),
        }
    }
    pieces
}

fn finds(store: &Store, words: &str) -> bool {
    let search = SearchThreads {
        words: words.into(),
        project: None,
        file: None,
    };
    !store.search(&search).unwrap().is_empty()
}

fn is_all_there(store: &mut Store, thread: ThreadId) -> bool {
    finds(store, END) && kept(store) == (9, 3) && reads(store, thread).files.len() == 3
}

#[test]
fn it_waits_for_the_page_to_say_what_was_cleared() {
    let (old, mut store) = archived();
    store.letting_go = LettingGo::default();
    assert_eq!(lets_go(&mut store, 1000 * DAY), 0);
    assert!(!store.let_go_of_some(old.thread, 1000 * DAY).unwrap());
    assert!(is_all_there(&mut store, old.thread));
}

#[test]
fn after_a_month_output_goes_and_the_conversation_stays() {
    let (old, mut store) = archived();
    let before = old.reads(&mut store);
    assert_eq!(lets_go(&mut store, GOES - 1), 0);
    assert_eq!(old.reads(&mut store), before);

    store.lets_go();
    assert_eq!(lets_go(&mut store, GOES), 1);
    assert_eq!(kept(&store), (0, 0));
    assert_eq!(store.after(old.thread, 0, 1000).unwrap(), before.short);
    let turns = store.turn_page(old.thread, None, 100).unwrap().turns;
    assert_eq!(turns, before.turns);
    for whole in &before.whole {
        let now = store.opened(old.thread, whole.seq - 1).unwrap().unwrap();
        assert_eq!(is_gone(&now), has_output(whole));
        assert_eq!(now == *whole, !has_output(whole));
        for file in blobs(whole) {
            assert_eq!(store.blob(file, old.thread).unwrap(), None);
        }
    }
    assert!(finds(&store, START), "the start of its command stays");
    assert!(!finds(&store, END), "the rest went");
}

#[test]
fn whats_pinned_or_isnt_archived_keeps_everything() {
    let pinned = EventKind::Pinned { pinned: true };
    let said = a_message(vec![Block::text("Again?")]);
    for keeps in [pinned, EventKind::Restored, said] {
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
    assert_eq!(store.next_to_let_go(GOES).unwrap(), Some(old.thread));
    assert!(store.let_go_of_some(old.thread, GOES).unwrap());
    let (steps, _) = kept(&store);
    assert!(steps > 100, "{steps}");
    store.append(old.thread, GOES, EventKind::Restored).unwrap();
    store.append(old.thread, GOES, a_long_command()).unwrap();
    assert!(!store.let_go_of_some(old.thread, GOES).unwrap());
    assert_eq!(kept(&store).0, steps + 1);
    assert!(finds(&store, END), "it ran this one since");
}

#[test]
fn only_the_archived_thread_loses_anything() {
    let (old, mut store) = archived();
    let (other, project) = (ThreadId::made_at(5), meh_proto::id::ProjectId::made_at(1));
    let created = store.after(old.thread, 0, 1).unwrap().remove(0).kind;
    let first = vec![created, a_long_command(), printed("a line")];
    store
        .create(other, project, 5, first, &crate::store::Local::default())
        .unwrap();
    let its = reads(&mut store, other);
    lets_go(&mut store, GOES);
    assert_eq!(reads(&mut store, other), its);
    assert_eq!(kept(&store), (2, 0));
    assert!(finds(&store, END));
}

#[test]
fn a_picture_no_agent_has_heard_stays_wherever_it_is() {
    let (old, mut store) = archived();
    let shown = store.after(old.thread, 0, 1000).unwrap();
    let before = shown.iter().flat_map(blobs).next().unwrap();
    let again = Block::Image {
        mime: "image/png".into(),
        data: Data::Blob {
            id: before,
            bytes: 40_000,
            text: false,
        },
        name: None,
        size: None,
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
    store.lets_go();
    assert_eq!(store.next_to_let_go(GOES).unwrap(), None, "that's all");

    store.delete(old.thread, GOES).unwrap();
    while store.forget_some_of_deleted().unwrap() {}
    assert_eq!(kept(&store), (0, 0), "deleting takes those too");
}

#[test]
fn what_hadnt_moved_yet_moves_and_goes() {
    let old = Kept::old();
    let mut store = old.open();
    store.append(old.thread, ARCHIVED, archive()).unwrap();
    store.lets_go();
    assert_eq!(lets_go(&mut store, GOES), 0);
    moves_all(&mut store);
    assert_eq!(kept(&store), (8, 3));
    assert_eq!(lets_go(&mut store, GOES), 0, "it only looks once an hour");
    store.lets_go();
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
    assert!(made >= 2, "{made}");
    for at in 0..made {
        let mut store = Store::open(&stops.join(at.to_string()).join(THREADS)).unwrap();
        assert_eq!(store.after(old.thread, 0, 1000).unwrap(), before.short);
        for whole in &before.whole {
            let now = store.opened(old.thread, whole.seq - 1).unwrap().unwrap();
            assert!(now == *whole || is_gone(&now), "{at}: {now:?}");
        }
        store.lets_go();
        lets_go(&mut store, GOES);
        assert_eq!(kept(&store), (0, 0), "{at}");
        assert!(finds(&store, START) && !finds(&store, END), "{at}");
    }
}

#[test]
fn when_nothing_can_be_written_its_put_off_and_nothing_else_is_lost() {
    let (old, mut store) = archived();
    let before = old.reads(&mut store);
    store.db.pragma_update(None, "query_only", true).unwrap();
    assert!(store.let_go_of_some(old.thread, GOES).is_err());
    assert_eq!(old.reads(&mut store), before);
    store.db.pragma_update(None, "query_only", false).unwrap();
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
    store.lets_go();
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
