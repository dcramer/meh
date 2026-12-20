use super::*;
use crate::store::{Local, tests::with_thread};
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
            let archive = EventKind::Archived { why };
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
    let reads = bench.store.reads();
    assert_eq!(reads.open().unwrap(), [open, no_folder].into());
    assert_eq!(reads.open_without_a_folder().unwrap(), [no_folder].into());
    let folders = reads.archived_with_a_folder().unwrap();
    let folders: Vec<_> = folders.into_iter().map(|(at, id, _)| (at, id)).collect();
    assert_eq!(folders, [(10, sooner), (20, later)]);
    let worktrees = reads.with_a_worktree().unwrap().into_iter();
    let worktrees: Vec<_> = worktrees.map(|(id, ..)| id).collect();
    assert_eq!(worktrees, [later], "a chat has none");
    let due = |by| {
        let due = reads.to_forget(by).unwrap().into_iter();
        due.map(|(id, _)| id).collect::<Vec<_>>()
    };
    assert_eq!((due(29), due(30)), (vec![], vec![to_forget]));
    let mut repos = reads.repos_of_chats().unwrap();
    repos.sort();
    assert_eq!(repos, ["/four", "/one", "/three"].map(PathBuf::from));
    let these = [later, forgotten, ThreadId::made_at(9)].into();
    let these = reads.these(&these).unwrap().into_iter();
    let these: Vec<_> = these.map(|(id, _, local)| (id, local.removed)).collect();
    assert_eq!(these.len(), 2);
    assert!(these.contains(&(later, false)) && these.contains(&(forgotten, true)));
    assert_eq!(reads.folders().unwrap().len(), 6);
}

#[test]
fn nothing_looked_for_every_minute_reads_all_threads() {
    let store = Store::in_memory().unwrap();
    for (query, index) in [
        (OPEN, "threads_open"),
        (OPEN_WITHOUT_A_FOLDER, "threads_open"),
        (OPEN_AND_KEPT, "threads_open"),
        (OF_CHATS, "threads_of_chats"),
        (WITH_A_FOLDER, "threads_with_a_folder"),
        (WITH_A_WORKTREE, "threads_with_a_folder"),
        (&*TO_FORGET.replace("?1", "9"), "threads_to_forget"),
    ] {
        let plan = format!("EXPLAIN QUERY PLAN {query}");
        let plan: String = store.db.query_row(&plan, [], |row| row.get(3)).unwrap();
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
        let all = store.reads().open_and_kept().unwrap().into_iter();
        all.map(|(id, _, at)| (id, at)).collect::<Vec<_>>()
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
