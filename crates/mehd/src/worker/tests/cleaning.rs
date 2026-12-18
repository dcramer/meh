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
    assert!(!unsaved().await.unwrap().uncommitted);
    assert_eq!(clean().await.unwrap(), Cleanup::Removed);
    assert!(!folder.exists());
}
