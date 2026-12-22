use super::*;

async fn finished_with_work(bench: &mut Bench) -> (ThreadId, PathBuf) {
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    let folder = bench
        .worker
        .local(thread)
        .unwrap()
        .worktree
        .folder()
        .to_owned();
    std::fs::write(folder.join("notes"), "not committed").unwrap();
    (thread, folder)
}

#[tokio::test]
async fn a_finished_threads_worktree_makes_room_and_comes_back_with_its_work() {
    let mut bench = Bench::new();
    let (thread, folder) = finished_with_work(&mut bench).await;
    let worker = bench.worker.clone();
    let clean = worker.clean(thread, None, None, OnUnsaved::Save).await;
    assert_eq!(clean.unwrap(), Cleanup::Kept, "it isn't archived");
    assert_eq!(
        worker.make_room(thread, None).await.unwrap(),
        Cleanup::Removed
    );
    assert!(!folder.exists());
    let summary = worker.summary(thread).unwrap();
    assert_eq!((summary.archived, summary.now().doing), (None, Doing::Over));
    let local = worker.local(thread).unwrap();
    let is_empty = habitat::has_nothing_saved(&local.repo, &local.worktree);
    assert!(!is_empty.unwrap(), "it isn't archived as an empty one");

    bench.say_as_a_person(thread, "go on").await;
    bench.started().await;
    let notes = std::fs::read_to_string(folder.join("notes")).unwrap();
    assert_eq!(notes, "not committed");
    assert!(!worker.local(thread).unwrap().removed);
}

#[tokio::test]
async fn a_worktree_with_nothing_in_it_is_still_known_to_be_empty_once_its_gone() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    bench.worker.make_room(thread, None).await.unwrap();
    let local = bench.worker.local(thread).unwrap();
    assert!(local.removed);
    let is_empty = habitat::has_nothing_saved(&local.repo, &local.worktree);
    assert!(is_empty.unwrap());
}

#[tokio::test]
async fn a_thread_that_works_or_is_pinned_keeps_its_worktree() {
    let mut bench = Bench::new();
    let thread = bench.thread("one").await;
    bench.started().await;
    let worker = bench.worker.clone();
    let makes_room = || async { worker.make_room(thread, None).await.unwrap() };
    assert_eq!(makes_room().await, Cleanup::Kept, "it works");
    bench.finish().await;
    worker.pin(thread, true).await.unwrap();
    assert_eq!(makes_room().await, Cleanup::Kept, "it's pinned");
    worker.pin(thread, false).await.unwrap();
    assert_eq!(makes_room().await, Cleanup::Removed);
}

#[tokio::test]
async fn a_message_stops_making_room_and_the_worktree_stays() {
    let mut bench = Bench::new();
    let (thread, folder) = finished_with_work(&mut bench).await;
    let began = bench.dir.join("began");
    let hangs = Some(format!("echo x > {}; sleep 600", began.display()));
    let worker = bench.worker.clone();
    let cleaning = tokio::spawn(async move { worker.make_room(thread, hangs).await });
    appears(&began).await;
    bench.tell(thread, "from another thread").await;
    bench.started().await;
    assert_eq!(cleaning.await.unwrap().unwrap(), Cleanup::Kept);
    assert!(folder.join("notes").exists());
}

#[tokio::test]
async fn how_many_turns_go_without_you_can_change_and_holds_after_a_restart() {
    let mut bench = Bench::new();
    let fewer = Advanced {
        turns_alone: 1,
        archived_days: None,
        ..Advanced::USUAL
    };
    bench.worker.set_advanced(fewer).unwrap();
    let thread = bench.thread("one").await;
    bench.started().await;
    bench.finish().await;
    bench.tell(thread, "from a thread").await;
    bench.started().await;
    bench.finish().await;
    bench.tell(thread, "and again").await;
    assert!(bench.why_its_unread(thread).is_some(), "it waits");
    bench.restart();
    assert_eq!(bench.worker.advanced(), fewer);
}

#[tokio::test]
async fn work_that_couldnt_come_back_stays_saved_until_it_does() {
    let mut bench = Bench::new();
    let (thread, folder) = archived(&mut bench).await;
    std::fs::write(folder.join("notes"), "not committed").unwrap();
    let worker = bench.worker.clone();
    let clean = worker.clean(thread, None, None, OnUnsaved::Save).await;
    assert_eq!(clean.unwrap(), Cleanup::Removed);

    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("in-the-way"), "").unwrap();
    assert!(worker.restore(thread).await.is_err());
    worker.forget_folder(thread, u64::MAX).await.unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    worker.restore(thread).await.unwrap();
    let notes = std::fs::read_to_string(folder.join("notes")).unwrap();
    assert_eq!(notes, "not committed");
}

#[tokio::test]
async fn an_archived_worktree_goes_even_if_its_cleanup_script_keeps_failing() {
    let mut bench = Bench::new();
    let (thread, folder) = archived(&mut bench).await;
    std::fs::write(folder.join("notes"), "not committed").unwrap();
    let ran = bench.dir.join("ran");
    let script = format!("echo x >> {}; exit 1", ran.display());
    let worker = bench.worker.clone();
    let clean = || worker.clean(thread, Some(script.clone()), None, OnUnsaved::SaveSome);
    let times = || std::fs::read_to_string(&ran).unwrap().lines().count();
    for _ in 0..2 {
        assert_eq!(clean().await.unwrap(), Cleanup::Kept);
        assert_eq!(times(), 1, "it isn't run again at once");
    }
    let day = 24 * 60 * 60 * 1000;
    let mut local = worker.local(thread).unwrap();
    let (at_ms, _) = local.cleanup_failed.as_mut().unwrap();
    *at_ms -= day;
    bench.restart_with_its(thread, local);
    let worker = bench.worker.clone();
    let clean = worker.clean(thread, Some(script), None, OnUnsaved::SaveSome);
    assert_eq!(clean.await.unwrap(), Cleanup::Removed);
    assert_eq!(times(), 2);
    assert!(!folder.exists());
    worker.restore(thread).await.unwrap();
    let notes = std::fs::read_to_string(folder.join("notes")).unwrap();
    assert_eq!(notes, "not committed");
}

#[tokio::test]
async fn an_archived_worktree_that_cant_be_saved_stays_until_its_given_up() {
    use std::os::unix::fs::PermissionsExt as _;
    let mut bench = Bench::new();
    let (thread, folder) = archived(&mut bench).await;
    std::fs::write(folder.join("notes"), "not committed").unwrap();
    let unreadable = std::fs::Permissions::from_mode(0o000);
    std::fs::set_permissions(folder.join("notes"), unreadable).unwrap();
    let worker = bench.worker.clone();
    let clean = |script, on_unsaved| worker.clean(thread, script, None, on_unsaved);
    let script = Some("true".to_owned());
    assert!(clean(script, OnUnsaved::SaveSome).await.is_err());
    assert!(folder.exists());
    let given_up = clean(None, OnUnsaved::Lose).await;
    assert_eq!(given_up.unwrap(), Cleanup::Removed);
    assert!(!folder.exists());
}

#[tokio::test]
async fn a_worktree_that_was_deleted_by_hand_is_done_with_without_its_cleanup_script() {
    let mut bench = Bench::new();
    let (thread, folder) = archived(&mut bench).await;
    std::fs::remove_dir_all(&folder).unwrap();
    let worker = bench.worker.clone();
    let clean = worker.clean(thread, Some("true".into()), None, OnUnsaved::Save);
    assert_eq!(clean.await.unwrap(), Cleanup::Removed);
    worker.restore(thread).await.unwrap();
    assert!(folder.join(".git").exists());
}
