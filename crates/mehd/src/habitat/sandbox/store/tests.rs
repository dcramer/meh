use super::{super::fixture::Project, *};
use crate::{
    git::commit_at,
    repository::fixture::{commit, give_identity},
};

fn has(store: &Path, commit: &str) -> bool {
    git(store, ["cat-file", "-e", commit]).is_ok()
}

fn head(repo: &Path) -> String {
    git(repo, ["rev-parse", "HEAD"]).unwrap()
}

#[test]
fn a_store_has_a_name_that_two_spellings_share() {
    let stores = Path::new("/stores");
    let at = Path::new("/stores/acme/api.git");
    assert_eq!(store_of(stores, "acme/api"), at);
    assert_eq!(store_of(stores, "Acme/API"), at);
}

#[test]
fn nothing_that_isnt_on_the_remote_gets_into_the_store() {
    let project = Project::new();
    let (repo, store) = (project.repo(), &project.store);
    let public = head(&repo);
    let of_a_thread = project.fixture.thread("Private");
    commit(&of_a_thread.path, "of-a-thread");
    let of_a_thread = head(&of_a_thread.path);
    fs::write(repo.join("README.md"), "stashed").unwrap();
    git(&repo, ["stash", "--quiet"]).unwrap();
    let stashed = git(&repo, ["rev-parse", "stash@{0}"]).unwrap();
    commit(&repo, "not-pushed");
    let not_pushed = head(&repo);
    git(&repo, ["tag", "local"]).unwrap();
    let pretends = "refs/remotes/origin/pretends";
    git(&repo, ["update-ref", pretends, &not_pushed]).unwrap();
    let grafts = repo.join(".git/info/grafts");
    fs::write(&grafts, format!("{public} {not_pushed}\n")).unwrap();
    git(&repo, ["replace", &public, &not_pushed]).unwrap();

    fs::remove_dir_all(store).unwrap();
    project.updates_the_store();
    assert!(has(store, &public));
    for private in [of_a_thread, stashed, not_pushed] {
        assert!(!has(store, &private), "{private}");
    }
    let all = refs(store).unwrap();
    assert_eq!(all.into_keys().collect::<Vec<_>>(), ["refs/heads/main"]);
    let config = fs::read_to_string(store.join("config")).unwrap();
    assert!(!config.contains("remote"), "{config}");
}

#[test]
fn the_store_follows_the_remote_and_keeps_what_rooms_borrow() {
    let project = Project::new();
    let (repo, store) = (project.repo(), &project.store);
    let remote = project.fixture.dir.join("remote.git");
    let push = |what: &[&str]| {
        let push = ["push", "--quiet", "--force", "origin"];
        git(&repo, push.iter().chain(what)).unwrap();
    };
    commit(&repo, "one");
    let one = head(&repo);
    git(&repo, ["tag", "-a", "-m", "v1", "v1"]).unwrap();
    push(&["main", "main:topic", "v1"]);
    project.updates_the_store();
    assert_eq!(commit_at(store, "refs/heads/topic"), Some(one.clone()));
    assert_eq!(commit_at(store, "refs/tags/v1^{commit}"), Some(one.clone()));
    assert_eq!(
        git(store, ["symbolic-ref", "HEAD"]).unwrap(),
        "refs/heads/main"
    );

    git(&repo, ["reset", "--quiet", "--hard", "HEAD~1"]).unwrap();
    commit(&repo, "instead");
    push(&["main", ":topic", ":v1"]);
    push(&["main:topic/under"]);
    project.updates_the_store();
    let (of_the_store, of_the_remote) = (refs(store).unwrap(), refs(&remote).unwrap());
    assert_eq!(of_the_store, of_the_remote);
    assert!(has(store, &one), "a room may still borrow it");
}

#[test]
fn what_someone_else_pushed_is_fetched_first() {
    let project = Project::new();
    let other = project.fixture.dir.join("other");
    let remote = project.fixture.dir.join("remote.git");
    let clone = ["clone", "--quiet", remote.to_str().unwrap(), "other"];
    git(&project.fixture.dir, clone).unwrap();
    give_identity(&other);
    commit(&other, "theirs");
    git(&other, ["push", "--quiet"]).unwrap();
    project.updates_the_store();
    assert_eq!(commit_at(&project.store, "HEAD"), Some(head(&other)));
}

#[test]
fn a_store_that_was_cut_short_is_made_again() {
    let project = Project::new();
    let store = &project.store;
    let was = refs(store).unwrap();
    git(store, ["update-ref", "-d", "refs/heads/main"]).unwrap();
    project.updates_the_store();
    assert_eq!(refs(store).unwrap(), was);

    fs::remove_dir_all(store).unwrap();
    let unfinished = store.with_extension("making");
    fs::create_dir_all(unfinished.join("objects")).unwrap();
    project.updates_the_store();
    assert_eq!(refs(store).unwrap(), was);
    assert!(!unfinished.exists());
}

#[test]
fn callers_at_once_share_one_store() {
    let project = Project::new();
    let store = project.fixture.dir.join("stores/acme/new.git");
    std::thread::scope(|scope| {
        let ask = || bring_up_to_date(&store, &project.repo(), None);
        let all: Vec<_> = (0..6).map(|_| scope.spawn(ask)).collect();
        for one in all {
            one.join().unwrap().unwrap();
        }
    });
    assert_eq!(refs(&store).unwrap(), refs(&project.store).unwrap());
}

#[test]
fn an_unreachable_remote_is_an_error_and_changes_nothing() {
    let project = Project::new();
    let was = refs(&project.store).unwrap();
    let gone = ["remote", "set-url", "origin", "/nowhere"];
    git(&project.repo(), gone).unwrap();
    assert!(bring_up_to_date(&project.store, &project.repo(), None).is_err());
    assert_eq!(refs(&project.store).unwrap(), was);
}

#[test]
fn branches_that_differ_only_by_case_dont_stop_a_store_on_a_mac() {
    let project = Project::new();
    git(&project.repo(), ["push", "--quiet", "origin", "main:Topic"]).unwrap();
    let github = git(&project.repo(), ["remote", "get-url", "origin"]).unwrap();
    git(Path::new(&github), ["pack-refs", "--all"]).unwrap();
    let packed = Path::new(&github).join("packed-refs");
    let also = format!("{} refs/heads/topic\n", head(&project.repo()));
    fs::write(&packed, fs::read_to_string(&packed).unwrap() + &also).unwrap();
    let config = ["config", "core.ignoreCase"];
    let named = |ignores: &str| {
        git(&project.store, config.iter().chain(&[ignores])).unwrap();
        project.updates_the_store();
        let all = refs(&project.store).unwrap();
        all.into_keys().filter(|name| name.contains("opic")).count()
    };
    assert_eq!(named("true"), 1);
    if cfg!(target_os = "linux") {
        assert_eq!(named("false"), 2, "a disk that keeps them apart has both");
    }
}

#[test]
fn many_small_packs_become_few_and_nothing_is_lost() {
    let project = Project::new();
    let (repo, store) = (project.repo(), &project.store);
    let packs = || {
        let all = fs::read_dir(store.join("objects/pack")).unwrap().flatten();
        all.filter(|file| file.path().extension().is_some_and(|it| it == "pack"))
            .count()
    };
    let mut all = vec![];
    for name in ["a", "b", "c", "d"] {
        commit(&repo, name);
        all.push(head(&repo));
        git(&repo, ["push", "--quiet", "--force", "origin", "main"]).unwrap();
        project.updates_the_store();
        git(&repo, ["reset", "--quiet", "--hard", "HEAD~1"]).unwrap();
    }
    assert_eq!(packs(), 5);
    tidy(store, 5).unwrap();
    assert_eq!(packs(), 5);
    tidy(store, 4).unwrap();
    assert!(packs() < 5);
    assert!(all.iter().all(|commit| has(store, commit)));
}
