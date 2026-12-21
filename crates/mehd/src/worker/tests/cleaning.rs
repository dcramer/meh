use super::*;
use crate::git;

fn run(dir: &Path, line: &str) {
    let mut git = git::command();
    let git = git.args(["-c", "protocol.file.allow=always"]);
    let ran = git.args(line.split(' ')).current_dir(dir).status();
    assert!(ran.unwrap().success(), "{line}");
}

#[tokio::test]
async fn an_archived_worktree_with_a_submodule_goes_once_its_commits_are_pushed() {
    let mut bench = Bench::new();
    let (thread, folder) = archived(&mut bench).await;
    let (remote, worker) = (bench.dir.join("sub.git"), bench.worker.clone());
    let commit = "-c user.name=a -c user.email=a@b.c commit --quiet --allow-empty -m";
    run(&bench.dir, "init --quiet sub");
    run(&bench.dir.join("sub"), &format!("{commit} one"));
    run(&bench.dir, "clone --quiet --bare sub sub.git");
    let add = format!("submodule --quiet add {} sub", remote.display());
    run(&folder, &add);
    run(&folder, &format!("{commit} two"));
    run(&folder.join("sub"), &format!("{commit} three"));
    run(&folder, &format!("{commit} four --all"));

    let unsaved = || async { worker.unsaved_folder(thread).await.unwrap() };
    let clean = || worker.clean(thread, None, None, OnUnsaved::Save);
    assert_eq!(clean().await.unwrap(), Cleanup::Kept, "even after a week");
    assert!(unsaved().await.unwrap().uncommitted);

    run(
        &folder.join("sub"),
        "push --quiet origin HEAD:refs/heads/three",
    );
    assert_eq!(unsaved().await, None, "the rest stays on its branch");
    assert_eq!(clean().await.unwrap(), Cleanup::Removed);
    assert!(!folder.exists());
}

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
async fn a_cleanup_script_whose_worktree_stays_isnt_run_again_until_you_say_so() {
    let mut bench = Bench::new();
    let (thread, folder) = archived(&mut bench).await;
    let ran = bench.dir.join("ran");
    let script = format!("echo x >> {}; git init --quiet nested", ran.display());
    let worker = bench.worker.clone();
    let clean = || worker.clean(thread, Some(script.clone()), None, OnUnsaved::Save);
    let times = || std::fs::read_to_string(&ran).unwrap().lines().count();
    for _ in 0..2 {
        assert_eq!(clean().await.unwrap(), Cleanup::Kept);
        assert_eq!(times(), 1);
    }
    worker.drop_folder(thread).await.unwrap();
    assert_eq!(clean().await.unwrap(), Cleanup::Removed);
    assert!(!folder.exists());
}

#[tokio::test]
async fn a_worktree_that_was_deleted_by_hand_is_done_with_without_its_cleanup_script() {
    let mut bench = Bench::new();
    let (thread, folder) = archived(&mut bench).await;
    std::fs::remove_dir_all(&folder).unwrap();
    let worker = bench.worker.clone();
    let clean = worker.clean(thread, Some("true".into()), None, OnUnsaved::Keep);
    assert_eq!(clean.await.unwrap(), Cleanup::Removed);
    worker.restore(thread).await.unwrap();
    assert!(folder.join(".git").exists());
}
