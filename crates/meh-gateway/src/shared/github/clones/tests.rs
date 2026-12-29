use super::*;
use crate::{
    shared::github::{Places, Visit, Visited},
    test_harness::remote_repository::RemoteRepository,
};
use meh_link::shared::SignInUse;
use meh_testing::{Committed, TestDir};

struct Home {
    repository: RemoteRepository,
    github: GitHub,
    folder: TestDir,
}

impl Home {
    async fn new() -> Self {
        let (repository, at) = RemoteRepository::starts(7, "acme/tools").await;
        let folder = TestDir::new();
        let site = at.clone();
        let github = GitHub::new(Places { site, api: at }, folder.join("clones"));
        Self {
            repository,
            github,
            folder,
        }
    }

    fn commits(&self, files: &[Committed<'_>]) -> String {
        self.repository.commits(files);
        self.repository.there().commit.clone()
    }

    async fn opens(&self) -> RepositoryClone {
        self.github
            .clone_of(7, "acme/tools", CredentialSource::Anonymous)
            .await
            .unwrap()
    }

    fn clone(&self) -> PathBuf {
        self.folder.join("clones/7")
    }

    fn left(&self) -> usize {
        self.github.clones().all().unwrap().len()
    }
}

fn paths(tree: &[TreeEntry]) -> Vec<(&str, EntryKind)> {
    tree.iter().map(|its| (&*its.path, its.kind)).collect()
}

fn all(tree: &[TreeEntry]) -> BTreeSet<String> {
    tree.iter().map(|its| its.object.clone()).collect()
}

const FILES: [Committed<'static>; 4] = [
    Committed::File("a b/é.md", "one\n\ntwo"),
    Committed::File("empty", ""),
    Committed::Link("link", "a b"),
    Committed::Program("run.sh", "go"),
];

#[tokio::test(flavor = "multi_thread")]
async fn it_lists_a_commit_and_only_brings_the_contents_somebody_asks_for() {
    let home = Home::new().await;
    let commit = home.commits(&FILES);
    let clone = home.opens().await;
    let tree = clone.tree(&commit).await.unwrap();
    let expected = [
        ("a b/é.md", EntryKind::File),
        ("empty", EntryKind::File),
        ("link", EntryKind::Link),
        ("run.sh", EntryKind::Program),
    ];
    assert_eq!(paths(&tree), expected);
    assert_eq!(sizes(&home.clone(), &all(&tree)).unwrap().len(), 0);

    let one = [tree[0].object.clone(), tree[2].object.clone()].into();
    let contents = clone.contents(one, 100).await.unwrap();
    assert_eq!(contents.len(), 2);
    assert_eq!(contents[&tree[0].object], b"one\n\ntwo");
    assert_eq!(contents[&tree[2].object], b"a b");
    assert_eq!(sizes(&home.clone(), &all(&tree)).unwrap().len(), 2);
    let contents = clone.contents(all(&tree), 100).await.unwrap();
    assert_eq!((contents.len(), &*contents[&tree[1].object]), (4, &b""[..]));
    let too_much = clone.contents(all(&tree), 5).await;
    assert_eq!(too_much, Err(CloneError::TooBig));
    assert_eq!(clone.contents([].into(), 0).await.unwrap().len(), 0);
    let config = fs::read_to_string(home.clone().join("config")).unwrap();
    assert!(!config.contains("remote"), "{config}");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_it_has_is_there_without_github_and_an_update_keeps_it() {
    let home = Home::new().await;
    let first = home.commits(&FILES);
    let clone = home.opens().await;
    let before = clone.tree(&first).await.unwrap();
    clone.contents(all(&before), 100).await.unwrap();
    let second = home.commits(&[FILES[0], Committed::File("new", "n")]);
    let after = clone.tree(&second).await.unwrap();
    clone.contents(all(&after), 100).await.unwrap();
    assert_eq!(home.repository.fetches(), 2, "each once");
    home.repository.there().is_gone = true;
    for (commit, tree) in [(first, before), (second, after)] {
        assert_eq!(clone.tree(&commit).await.unwrap(), tree);
        clone.contents(all(&tree), 100).await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_commit_that_isnt_there_differs_from_github_being_away() {
    let home = Home::new().await;
    let commit = home.commits(&FILES);
    let clone = home.opens().await;
    let nowhere = "0123456789".repeat(4);
    for asked in [&*nowhere, "--upload-pack=x", "main", ""] {
        assert_eq!(clone.tree(asked).await, Err(CloneError::NoSuchCommit));
    }
    home.repository.there().is_gone = true;
    let away = clone.tree(&commit).await.unwrap_err();
    assert!(matches!(away, CloneError::ForNow(_)), "{away:?}");
    home.repository.there().is_gone = false;
    clone.tree(&commit).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_or_unfinished_one_is_made_again() {
    let home = Home::new().await;
    let commit = home.commits(&FILES);
    let clone = home.opens().await;
    let tree = clone.tree(&commit).await.unwrap();
    for file in fs::read_dir(home.clone().join("objects/pack")).unwrap() {
        fs::remove_file(file.unwrap().path()).unwrap();
    }
    assert_eq!(clone.tree(&commit).await.unwrap(), tree);
    fs::write(home.clone().join("shallow.lock"), "").unwrap();
    let next = home.commits(&[FILES[1]]);
    assert!(clone.tree(&next).await.is_err());
    assert_eq!(clone.tree(&next).await.unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_what_was_used_lately_stays_and_never_one_in_use() {
    let home = Home::new().await;
    let commit = home.commits(&FILES);
    let clone = home.opens().await;
    clone.tree(&commit).await.unwrap();
    home.folder.write("clones/unfinished-1/HEAD", "");
    let later = SystemTime::now() + KEPT_UNUSED + Duration::from_secs(60);
    home.github.clones().tidy(later).unwrap();
    assert_eq!(home.left(), 1, "it's in use");
    drop(clone);
    home.folder.write("clones/unfinished-2/HEAD", "");
    home.folder.write("clones/.DS_Store", "");
    home.github.clones().tidy(SystemTime::now()).unwrap();
    assert_eq!(home.left(), 3, "one that was just begun stays");
    fs::remove_file(home.folder.join("clones/.DS_Store")).unwrap();
    home.github.clones().tidy(later).unwrap();
    assert_eq!(home.left(), 0);
    home.github.clones().tidy(later).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn one_that_isnt_listed_goes_once_its_not_in_use() {
    let home = Home::new().await;
    let commit = home.commits(&FILES);
    let clone = home.opens().await;
    clone.tree(&commit).await.unwrap();
    let clones = home.github.clones();
    assert!(!clones.remove_unlisted(|_| true).unwrap());
    assert!(clones.remove_unlisted(|_| false).unwrap());
    assert!(home.clone().exists());
    drop(clone);
    assert!(!clones.remove_unlisted(|_| true).unwrap());
    assert!(home.clone().exists());
    assert!(!clones.remove_unlisted(|_| false).unwrap());
    assert_eq!(home.left(), 0);
    home.opens().await.tree(&commit).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn one_is_in_use_until_a_read_that_nobody_waits_for_is_done() {
    let home = Home::new().await;
    home.folder.write("clones/7/HEAD", "");
    let clones = home.github.clones();
    let clone = home.opens().await;
    let (begins, begun) = tokio::sync::oneshot::channel();
    let (ends, ended) = std::sync::mpsc::channel::<()>();
    let reads = tokio::spawn(async move {
        let read = clone.blocking(move |_| {
            begins.send(()).unwrap();
            ended.recv().map_err(io::Error::other)
        });
        read.await
    });
    begun.await.unwrap();
    reads.abort();
    assert!(reads.await.unwrap_err().is_cancelled());
    assert!(clones.remove_unlisted(|_| false).unwrap());
    assert!(home.clone().exists());
    ends.send(()).unwrap();
    drop(home.opens().await);
    assert!(!clones.remove_unlisted(|_| false).unwrap());
    assert!(!home.clone().exists());
}

#[tokio::test]
async fn one_that_cant_be_removed_doesnt_keep_the_others() {
    let home = Home::new().await;
    let clones = home.github.clones();
    for id in [5, 7, 9] {
        home.folder.write(format!("clones/{id}"), "not a folder");
        home.folder.write(format!("clones/{}/HEAD", id + 1), "");
    }
    assert!(clones.remove_unlisted(|_| false).is_err());
    let left = [6, 8, 10].map(|id| home.clone().with_file_name(id.to_string()).exists());
    assert_eq!(left, [false; 3]);
}

#[test]
fn the_token_is_only_sent_to_github_and_never_in_an_argument() {
    let places = Places {
        site: "https://github.com".to_owned(),
        api: String::new(),
    };
    let github = GitHub::new(places, "/dev/null".into());
    let credential = Credential::new("x-access-token", "gho-1");
    let secret = credential.authorization();
    let remote = Remote::of(&github, "acme/tools", Some(credential));
    let command = remote.command(Path::new("/dev/null"));
    let holds = |text: &std::ffi::OsStr| text.to_string_lossy().contains(&secret);
    assert!(!command.get_args().any(holds));
    let settings = remote.settings();
    let askpass = command.get_envs().find(|(name, _)| *name == "GIT_ASKPASS");
    assert_eq!(askpass, Some(("GIT_ASKPASS".as_ref(), Some("".as_ref()))));
    let with_it = settings.iter().filter(|(_, value)| value.contains(&secret));
    let names: Vec<_> = with_it.map(|(name, _)| &**name).collect();
    assert_eq!(names, ["http.https://github.com/.extraHeader"]);
    let has = |name: &str, is: &str| settings.contains(&(name.to_owned(), is.to_owned()));
    assert!(has("protocol.allow", "never") && has("protocol.https.allow", "always"));
    assert!(has("http.followRedirects", "false"));
}

fn visited(home: &Home) -> usize {
    let all = fs::read_dir(home.folder.join("visited-repositories"));
    all.map_or(0, Iterator::count)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_visit_nobody_waits_for_leaves_no_files_once_its_last_read_ends() {
    let home = Home::new().await;
    home.commits(&FILES);
    let (is_reading, reads) = tokio::sync::oneshot::channel();
    let (ends, is_over) = std::sync::mpsc::channel::<()>();
    let (kept, was_there) = std::sync::mpsc::channel();
    let turn = home.github.waits_for_turn(SignInUse::Never).await.unwrap();
    let visit = home.github.visit(
        turn,
        "acme/tools",
        async |Visited { known, clone, .. }| {
            clone.tree(&known.commit).await.unwrap();
            let work = clone.blocking(move |folder| {
                is_reading.send(()).unwrap();
                is_over.recv().unwrap();
                kept.send(fs::write(folder.join("late"), "").is_ok())
                    .unwrap();
                Ok(())
            });
            work.await.unwrap();
            Ok(())
        },
    );
    tokio::select! {
        _ = visit => panic!("it's still reading"),
        begun = reads => begun.unwrap(),
    }
    assert_eq!(visited(&home), 1, "it's still read");
    let next = async {
        let turn = home.github.waits_for_turn(SignInUse::Never).await?;
        let visit = home.github.visit(turn, "acme/tools", async |_| Ok(()));
        visit.await
    };
    let (next, ()) = tokio::join!(next, async { ends.send(()).unwrap() });
    assert_eq!(next.unwrap(), Visit::Read(()));
    assert!(
        was_there.recv().unwrap(),
        "the next one waits for its files"
    );
    let left = async || visited(&home);
    meh_testing::until(left, |left| *left == 0).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_visit_they_said_yes_to_doesnt_wait_for_one_without_a_yes() {
    let home = Home::new().await;
    home.commits(&FILES);
    let github = &home.github;
    let turn = github.waits_for_turn(SignInUse::Never);
    let turn = turn.await.unwrap();
    let visit = github.visit(turn, "acme/tools", async |its| {
        let Visited { known, clone, .. } = its;
        clone.tree(&known.commit).await.unwrap();
        let turn = github.waits_for_turn(SignInUse::Always).await.unwrap();
        let approved = github.visit(turn, "acme/tools", async |its| {
            let tree = its.clone.tree(&its.known.commit).await;
            Ok(tree.unwrap().len())
        });
        assert_eq!(approved.await.unwrap(), Visit::Read(FILES.len()));
        assert_eq!(visited(&home), 1, "only the first's files are left");
        Ok(())
    });
    assert_eq!(visit.await.unwrap(), Visit::Read(()));
    assert_eq!(visited(&home), 0);
}
