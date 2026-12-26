use super::*;
use crate::gateway::{bench::remote_repository::RemoteRepository, shared::github::Places};
use meh_testing::{Committed, Folder};

struct Home {
    repository: RemoteRepository,
    github: GitHub,
    folder: Folder,
}

impl Home {
    async fn new() -> Self {
        let (repository, at) = RemoteRepository::starts(7, "acme/tools").await;
        let folder = Folder::new();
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
        self.github.clone_of(7, "acme/tools").await.unwrap()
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

#[test]
fn the_token_is_only_sent_to_github_and_never_in_an_argument() {
    let places = Places {
        site: "https://github.com".to_owned(),
        api: String::new(),
    };
    let github = GitHub::new(places, "/dev/null".into());
    github.use_token(Ok(meh_link::api::Hidden("gho-1".to_owned())));
    let command = Remote::of(&github, "acme/tools").command(Path::new("/dev/null"));
    let secret = STANDARD.encode("x-access-token:gho-1");
    let holds = |text: &std::ffi::OsStr| text.to_string_lossy().contains(&secret);
    assert!(!command.get_args().any(holds));
    let settings = Remote::of(&github, "acme/tools").settings();
    let with_it = settings.iter().filter(|(_, value)| value.contains(&secret));
    let names: Vec<_> = with_it.map(|(name, _)| &**name).collect();
    assert_eq!(names, ["http.https://github.com/.extraHeader"]);
    let has = |name: &str, is: &str| settings.contains(&(name.to_owned(), is.to_owned()));
    assert!(has("protocol.allow", "never") && has("protocol.https.allow", "always"));
    assert!(has("http.followRedirects", "false"));
}
