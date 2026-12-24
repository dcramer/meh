use super::*;
use crate::store::{
    Local,
    tests::{made_by_an_older_mehd, with_thread},
};
use meh_proto::{
    event::{Archived, EventKind},
    id::ProjectId,
};

const FROM_BEFORE: &str = include_str!("../smaller/before.sql");

struct Bench {
    store: Store,
    created: EventKind,
}

impl Bench {
    fn new() -> Self {
        let mut store = Store::in_memory().unwrap();
        let (thread, _) = with_thread(&mut store);
        let created = store.reads().after(thread, 0, 1).unwrap().remove(0).kind;
        store.delete(thread, 1).unwrap();
        Self { store, created }
    }

    fn thread(&mut self, n: u64, archived_at: Option<u64>, local: &Local) -> ThreadId {
        let (thread, project) = (ThreadId::made_at(n), ProjectId::made_at(1));
        let first = vec![self.created.clone()];
        self.store.create(thread, project, 1, first, local).unwrap();
        if let Some(at_ms) = archived_at {
            let why = Archived::ByHand;
            let archive = EventKind::archived(why);
            self.store.append(thread, at_ms, archive).unwrap();
        }
        thread
    }
}

fn removed(forgotten: bool) -> Local {
    Local {
        removed: true,
        forgotten,
        ..Local::default()
    }
}

#[test]
fn each_question_is_answered_with_only_the_threads_it_is_about() {
    let mut bench = Bench::new();
    let chat = |repo: &str, local| Local {
        repo: repo.into(),
        is_chat: true,
        ..local
    };
    let open = bench.thread(1, None, &chat("/one", Local::default()));
    let later = bench.thread(2, Some(20), &Local::default());
    let sooner = bench.thread(3, Some(10), &chat("/three", Local::default()));
    let to_forget = bench.thread(4, Some(30), &chat("/four", removed(false)));
    let forgotten = bench.thread(5, Some(30), &chat("/five", removed(true)));
    let no_folder = bench.thread(6, None, &removed(false));
    let expired = bench.thread(7, Some(40), &removed(false));
    bench.store.append(expired, 41, EventKind::Expired).unwrap();
    let reads = bench.store.reads();
    assert_eq!(reads.open().unwrap(), [open, no_folder].into());
    assert_eq!(reads.open_without_a_folder().unwrap(), [no_folder].into());
    let folders = reads.with_a_folder().unwrap().into_iter();
    let folders: Vec<_> = folders
        .map(|(id, _, summary, local)| (id, summary.archived_at_ms, local.is_chat))
        .collect();
    let wanted = [
        (open, None, true),
        (later, Some(20), false),
        (sooner, Some(10), true),
    ];
    assert_eq!(folders, wanted);
    let due = |by| {
        let due = reads.to_forget(by).unwrap().into_iter();
        due.map(|(id, _)| id).collect::<Vec<_>>()
    };
    assert_eq!((due(None), due(Some(29))), (vec![expired], vec![expired]));
    assert_eq!(due(Some(30)), [expired, to_forget]);
    let mut repos = reads.repos_of_chats().unwrap();
    repos.sort();
    assert_eq!(repos, ["/four", "/one", "/three"].map(PathBuf::from));
    let these = [later, forgotten, ThreadId::made_at(9)].into();
    let these = reads.these(&these).unwrap().into_iter();
    let these: Vec<_> = these.map(|(id, _, local)| (id, local.removed)).collect();
    assert_eq!(these.len(), 2);
    assert!(these.contains(&(later, false)) && these.contains(&(forgotten, true)));
    assert_eq!(reads.worktrees().unwrap().len(), 7);
}

#[test]
fn nothing_looked_for_every_minute_reads_all_threads() {
    let store = Store::in_memory().unwrap();
    for (query, index) in [
        (OPEN, "threads_open"),
        (OPEN_WITHOUT_A_FOLDER, "threads_open"),
        (OPEN_THREADS, "threads_open"),
        (&*JUST_BELOW.replace("?1", "'[]'"), "threads_by_parent"),
        (&*WITH_PR.replace("?1", "9"), "threads_by_pr"),
        (&*WITH_PR.replace("?1", "9"), "pull_requests_by_number"),
        (OF_CHATS, "threads_of_chats"),
        (WITH_A_FOLDER, "threads_with_a_folder"),
        (&*PUT_AWAY.replace("?1", "9"), "threads_to_forget"),
        (&*TO_FORGET.replace("?1", "9"), "threads_to_forget"),
        (EXPIRED_TO_FORGET, "threads_expired_to_forget"),
    ] {
        let plan = format!("EXPLAIN QUERY PLAN {query}");
        let mut plan = store.db.prepare(&plan).unwrap();
        let steps = plan.query_map([], |row| row.get::<_, String>(3)).unwrap();
        let plan = steps
            .map(|step| step.unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(plan.contains(index), "{plan}");
    }
}

#[test]
fn one_that_cant_be_read_never_counts_as_gone() {
    let mut bench = Bench::new();
    let thread = bench.thread(1, Some(1), &removed(true));
    let spoil = |column| format!("UPDATE threads SET {column} = 'x'");
    bench.store.db.execute(&spoil("summary"), []).unwrap();
    assert_eq!(bench.store.reads().open().unwrap(), [thread].into());
    assert!(bench.store.reads().these(&[thread].into()).is_err());
    bench.store.db.execute(&spoil("local"), []).unwrap();
    assert!(bench.store.reads().repos_of_chats().is_err());
}

#[test]
fn a_thread_you_said_to_keep_stays_kept_until_its_deleted() {
    let folder = meh_testing::Folder::new();
    let path = folder.join("threads.db");
    let old = rusqlite::Connection::open(&path).unwrap();
    old.execute_batch(FROM_BEFORE).unwrap();
    drop(old);
    let mut store = Store::open(&path).unwrap();
    let kept = |store: &Store| {
        let all = store.reads().open_threads().unwrap().into_iter();
        all.map(|its| (its.id, its.kept_ms)).collect::<Vec<_>>()
    };
    let thread = kept(&store)[0].0;
    assert_eq!(kept(&store), [(thread, 5000)]);
    let left = "SELECT count(*) FROM settings WHERE key GLOB 'kept/*'";
    let left: i64 = store.db.query_row(left, [], |row| row.get(0)).unwrap();
    assert_eq!(left, 0);
    store.keep(thread, 7000).unwrap();
    assert_eq!(kept(&store), [(thread, 7000)]);
    store.delete(thread, 1).unwrap();
    assert_eq!(kept(&store), []);
}

#[test]
fn a_database_from_before_finds_subthreads_and_whose_a_pull_request_is() {
    let folder = meh_testing::Folder::new();
    let path = folder.join("threads.db");
    let old = made_by_an_older_mehd(&path, 32);
    let [top, child, archived, grandchild] = [1, 2, 3, 4].map(ThreadId::made_at);
    let put = |thread: ThreadId, summary: String| {
        let add = "INSERT INTO threads (id, project, summary, local) VALUES (?1, 'p', ?2, '{}')";
        old.execute(add, [thread.to_string(), summary]).unwrap();
    };
    put(top, r#"{"pr":{"number":7}}"#.into());
    put(child, format!(r#"{{"parent":"{top}"}}"#));
    put(
        archived,
        format!(r#"{{"parent":"{top}","archived_at_ms":5}}"#),
    );
    put(grandchild, format!(r#"{{"parent":"{archived}"}}"#));
    put(ThreadId::made_at(5), "not json".into());
    drop(old);

    let store = Store::open(&path).unwrap();
    let below = |threads: &[ThreadId]| {
        let below = store.reads().just_below(threads).unwrap().into_iter();
        below.map(|its| (its.id, its.is_open)).collect::<Vec<_>>()
    };
    assert_eq!(below(&[top]), [(child, true), (archived, false)]);
    assert_eq!(below(&[child, archived]), [(grandchild, true)]);
    assert_eq!(below(&[grandchild]), []);
    let whose = "SELECT id FROM threads WHERE pr_number = 7";
    let whose: String = store.db.query_row(whose, [], |row| row.get(0)).unwrap();
    assert_eq!(whose, top.to_string());
}
