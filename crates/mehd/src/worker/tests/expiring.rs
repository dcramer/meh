use super::{news::far_news, *};
use crate::{
    git::git,
    habitat::{LivesIn, Lodging, sandbox::room::Room},
};
use meh_thread::{AsArchived, AsExpired};
use rusqlite::Connection;

impl Bench {
    pub(super) async fn expires(&self, thread: ThreadId) {
        let archived_at_ms = self.worker.summary(thread).unwrap().archived_at_ms;
        let expired = self.worker.expire(thread, archived_at_ms.unwrap());
        expired.await.unwrap();
    }
}

fn is_refused<T: std::fmt::Debug>(asked: Result<T>) {
    assert!(matches!(asked, Err(WorkerError::Expired)), "{asked:?}");
}

#[tokio::test]
async fn only_the_archive_someone_saw_expires() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let worker = bench.worker.clone();
    let expires = |at_ms| worker.expire(thread, at_ms);
    let isnt_it = |expired| matches!(expired, Err(WorkerError::ArchivedAgain));
    assert!(isnt_it(expires(0).await), "it runs");
    let archived = worker.archive(thread, Archived::ByHand);
    archived.await.unwrap();
    let archived_at_ms = worker.summary(thread).unwrap().archived_at_ms.unwrap();
    assert!(isnt_it(expires(archived_at_ms - 1).await), "it was another");
    worker.restore(thread).await.unwrap();
    assert!(isnt_it(expires(archived_at_ms).await), "it's back");
    assert!(!worker.summary(thread).unwrap().has_expired());
}

#[tokio::test]
async fn an_expired_thread_can_only_be_read_renamed_pinned_and_deleted() {
    let mut bench = Bench::new();
    let (thread, _) = archived(&mut bench).await;
    bench.expires(thread).await;
    let worker = bench.worker.clone();
    let before = worker.summary(thread).unwrap();
    assert!(before.has_expired());

    let block = vec![Block::text("Go on")];
    let said = Said::new(block, Some(DeviceId::made_at(1)));
    is_refused(worker.hear(thread, said).await);
    is_refused(worker.restore(thread).await);
    is_refused(worker.unread(thread).await);
    is_refused(worker.stop_turn(thread).await);
    is_refused(worker.rename_as_thread(thread, "Other".into()).await);
    is_refused(worker.record(thread, EventKind::note("Hi")).await);
    worker.put_news(far_news(thread), None).unwrap();
    worker.archive(thread, Archived::ByHand).await.unwrap();
    bench.expires(thread).await;
    assert_eq!(worker.summary(thread).unwrap(), before);

    bench.restart();
    let worker = bench.worker.clone();
    worker.rename(thread, "Found it".into()).await.unwrap();
    worker.pin(thread, true).await.unwrap();
    let now = worker.summary(thread).unwrap();
    assert_eq!((&*now.title, now.pinned), ("Found it", true));
    assert!(now.has_expired() && now.archived.is_some());
    worker.delete(thread).await.unwrap();
    assert!(worker.summary(thread).is_err());
}

#[tokio::test]
async fn what_still_waited_in_an_expired_thread_never_reaches_its_agent() {
    let mut bench = Bench::new();
    let thread = bench.idle_thread().await;
    let archive = bench.worker.archive(thread, Archived::ByHand);
    archive.await.unwrap();
    bench.worker.put_news(far_news(thread), None).unwrap();
    bench.expires(thread).await;
    let db = Connection::open(bench.dir.join("threads.db")).unwrap();
    let left = "SELECT count(*) FROM inbox WHERE state IN ('waiting', 'held', 'handed')
         OR body IS NOT NULL";
    let left: i64 = db.query_row(left, [], |row| row.get(0)).unwrap();
    assert_eq!(left, 0);
    assert_eq!(bench.worker.local(thread).unwrap().session, None);
    let heard = bench.fake.heard().len();
    bench.restart();
    bench.is_settled().await;
    assert_eq!(bench.fake.heard().len(), heard);
}

#[tokio::test]
async fn an_expired_threads_worktree_and_unsaved_work_go_at_once_and_its_branch_stays() {
    let mut bench = Bench::new();
    let (thread, folder) = archived(&mut bench).await;
    std::fs::write(folder.join("notes"), "not committed").unwrap();
    let local = bench.worker.local(thread).unwrap();
    let refs = |of: &str| git(&local.repo, ["for-each-ref", "--format=%(refname)", of]).unwrap();
    bench.expires(thread).await;
    let worker = bench.worker.clone();
    let clean = worker.clean(thread, Some("exit 1".into()), OnUnsaved::SaveSome);
    assert_eq!(
        clean.await.unwrap(),
        Cleanup::Removed,
        "whatever its script says"
    );
    assert!(!folder.exists());
    assert_ne!(refs("refs/meh-uncommitted"), "");
    worker.forget_folder(thread).await.unwrap();
    assert_eq!(refs("refs/meh-uncommitted"), "");
    assert!(refs("refs/heads").contains(&local.worktree.branch));
    assert!(worker.local(thread).unwrap().forgotten);
    let notes = worker.after(thread, 0, 1000).unwrap();
    let last = &notes.last().unwrap().kind;
    assert_eq!(*last, EventKind::Expired, "nothing is said after that");
}

#[tokio::test]
async fn what_was_let_go_before_a_thread_expired_is_looked_at_again() {
    let mut bench = Bench::new();
    let (thread, _) = archived(&mut bench).await;
    let worker = bench.worker.clone();
    let clean = worker.clean(thread, None, OnUnsaved::SaveSome).await;
    assert_eq!(clean.unwrap(), Cleanup::Removed);
    worker.forget_folder(thread).await.unwrap();
    assert!(!worker.local(thread).unwrap().forgotten, "it can come back");
    bench.worker.stop().await;
    let db = Connection::open(bench.dir.join("threads.db")).unwrap();
    let forgotten = "UPDATE threads SET local = json_set(local, '$.forgotten', json('true'))";
    db.execute(forgotten, []).unwrap();
    bench.restart();
    let worker = bench.worker.clone();
    assert!(worker.local(thread).unwrap().forgotten);
    bench.expires(thread).await;
    let left = worker.look_up(|reads| reads.to_forget()).unwrap();
    assert_eq!(left.len(), 1);
    worker.forget_folder(thread).await.unwrap();
    let left = worker.look_up(|reads| reads.to_forget()).unwrap();
    assert_eq!(left.len(), 0);
}

#[tokio::test]
async fn an_archive_that_couldnt_come_back_can_still_expire() {
    let mut bench = Bench::new();
    let (thread, _) = archived(&mut bench).await;
    let worker = bench.worker.clone();
    let clean = worker.clean(thread, None, OnUnsaved::SaveSome).await;
    assert_eq!(clean.unwrap(), Cleanup::Removed);
    let local = worker.local(thread).unwrap();
    let aside = local.repo.with_extension("aside");
    std::fs::rename(&local.repo, &aside).unwrap();
    worker.restore(thread).await.unwrap_err();
    std::fs::rename(&aside, &local.repo).unwrap();
    assert!(worker.local(thread).unwrap().is_wanted_back);
    bench.expires(thread).await;
    let clean = worker.clean(thread, None, OnUnsaved::SaveSome).await;
    assert_eq!(clean.unwrap(), Cleanup::Removed);
    worker.forget_folder(thread).await.unwrap();
    assert!(worker.local(thread).unwrap().forgotten);
}

#[tokio::test]
async fn someone_elses_worktree_where_an_archives_was_stays() {
    let mut bench = Bench::new();
    let (thread, folder) = archived(&mut bench).await;
    let worker = bench.worker.clone();
    let clean = worker.clean(thread, None, OnUnsaved::SaveSome).await;
    assert_eq!(clean.unwrap(), Cleanup::Removed);
    let repo = worker.local(thread).unwrap().repo;
    let path = folder.to_str().unwrap();
    git(&repo, ["worktree", "add", "--quiet", "-b", "other", path]).unwrap();
    std::fs::write(folder.join("notes"), "not committed").unwrap();
    worker.restore(thread).await.unwrap_err();
    assert!(worker.local(thread).unwrap().is_wanted_back);
    bench.expires(thread).await;
    assert!(worker.local(thread).unwrap().removed);
    let clean = worker.clean(thread, None, OnUnsaved::GoAnyway).await;
    assert_eq!(clean.unwrap(), Cleanup::Removed);
    worker.forget_folder(thread).await.unwrap();
    assert!(folder.join("notes").exists());
    worker.delete(thread).await.unwrap();
    assert!(folder.join("notes").exists());
}

#[tokio::test]
async fn it_expires_by_itself_only_as_it_was_seen_and_if_nothing_waits_for_it() {
    let mut bench = Bench::new();
    let (thread, _) = archived(&mut bench).await;
    let worker = bench.worker.clone();
    let seen = || AsArchived::of(&worker.summary(thread).unwrap()).unwrap();
    let isnt_yet = async |seen| {
        let expired = worker.expire_by_itself(thread, seen).await;
        assert!(
            matches!(expired, Err(WorkerError::ArchivedAgain)),
            "{expired:?}"
        );
        assert!(!worker.summary(thread).unwrap().has_expired());
    };
    let before = AsArchived {
        last_active_ms: seen().last_active_ms - 1,
        ..seen()
    };
    isnt_yet(before).await;
    let clean = worker.clean(thread, None, OnUnsaved::SaveSome).await;
    assert_eq!(clean.unwrap(), Cleanup::Removed);
    let local = worker.local(thread).unwrap();
    let aside = local.repo.with_extension("aside");
    std::fs::rename(&local.repo, &aside).unwrap();
    worker.restore(thread).await.unwrap_err();
    isnt_yet(seen()).await;
    std::fs::rename(&aside, &local.repo).unwrap();
    worker.restore(thread).await.unwrap();
    worker.archive(thread, Archived::ByHand).await.unwrap();

    worker.expire_by_itself(thread, seen()).await.unwrap();
    let expired = worker.summary(thread).unwrap();
    assert!(expired.has_expired());
    worker.expire_by_itself(thread, before).await.unwrap();
    assert_eq!(worker.summary(thread).unwrap(), expired);
}

#[tokio::test]
async fn it_doesnt_expire_by_itself_while_a_message_waits_in_it() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.say_as_a_person(thread, "two").await;
    let worker = bench.worker.clone();
    worker.archive(thread, Archived::ByHand).await.unwrap();
    bench.is_settled().await;
    let seen = AsArchived::of(&worker.summary(thread).unwrap()).unwrap();
    let expired = worker.expire_by_itself(thread, seen).await;
    assert!(
        matches!(expired, Err(WorkerError::ArchivedAgain)),
        "{expired:?}"
    );
    bench.say_as_a_person(thread, "three").await;
    bench.started().await;
    assert_eq!(bench.fake.heard(), ["send one", "send two+three"]);
}

#[tokio::test]
async fn an_expired_thread_is_deleted_by_itself_only_once_nothing_else_is_left_of_it() {
    let mut bench = Bench::new();
    let (thread, _) = archived(&mut bench).await;
    let worker = bench.worker.clone();
    let now = || AsExpired::of(&worker.summary(thread).unwrap());
    let stays = async |seen| {
        let why = worker.delete_by_itself(thread, seen).await;
        assert!(worker.summary(thread).is_ok());
        why.unwrap_err()
    };
    let (expired_at_ms, last_active_ms) = (0, 0);
    let never = AsExpired {
        expired_at_ms,
        last_active_ms,
    };
    assert!(matches!(stays(never).await, WorkerError::ArchivedAgain));
    bench.expires(thread).await;
    let mut before = now().unwrap();
    before.last_active_ms -= 1;
    let another = stays(before).await;
    assert!(matches!(another, WorkerError::ArchivedAgain));
    assert!(matches!(
        stays(now().unwrap()).await,
        WorkerError::HasMoreLeft
    ));
    let clean = worker.clean(thread, None, OnUnsaved::SaveSome).await;
    assert_eq!(clean.unwrap(), Cleanup::Removed);
    assert!(matches!(
        stays(now().unwrap()).await,
        WorkerError::HasMoreLeft
    ));
    worker.forget_folder(thread).await.unwrap();
    let deleted = worker.delete_by_itself(thread, now().unwrap()).await;
    deleted.unwrap();
    assert!(worker.summary(thread).is_err());
}

#[tokio::test]
async fn an_expired_thread_stays_while_its_sandbox_has_commits_nothing_else_has() {
    let mut bench = Bench::new();
    let (thread, _) = archived(&mut bench).await;
    bench.expires(thread).await;
    bench.worker.stop().await;
    let room = bench.dir.join("rooms").join(thread.to_string());
    std::fs::create_dir_all(room.join("in/git")).unwrap();
    let lodging = Lodging {
        room: Room::of(&bench.dir.join("rooms"), thread),
        store: bench.dir.join("store"),
        repository: "repo".into(),
    };
    let lives_in = serde_json::to_string(&LivesIn::Sandbox(lodging)).unwrap();
    let db = Connection::open(bench.dir.join("threads.db")).unwrap();
    let is_settled = "UPDATE threads SET local = json_set(local, '$.removed', json('true'),
         '$.forgotten', json('true'), '$.lives_in', json(?1))";
    db.execute(is_settled, [lives_in]).unwrap();
    bench.restart();
    let worker = bench.worker.clone();
    let seen = AsExpired::of(&worker.summary(thread).unwrap()).unwrap();
    let deleted = worker.delete_by_itself(thread, seen).await;
    assert!(matches!(deleted, Err(WorkerError::HasMoreLeft)));
    assert!(worker.summary(thread).is_ok() && room.join("in/git").exists());
}
