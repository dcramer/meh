use super::*;
use crate::{shared::github::Places, test_harness::remote_repository::RemoteRepository};
use meh_daemon_common::git_credentials;
use meh_link::api::Hidden;
use meh_testing::{Committed, TestDir};
use std::time::Duration;

const ITS: &str = "acme/tools";
const ALL: SignInUse = SignInUse::Always;
const FIRST: Committed<'static> = Committed::File("a", "1");
const SECOND: Committed<'static> = Committed::File("a", "2");
const GIVES: &str = "!f() { echo username=dana; echo password=its-secret; }; f";
const FAILS: &str = "!exit 1; :";
const HANGS: &str = "!sleep 600; :";
const DANA: (&str, &str) = ("dana", "its-secret");
const TOKEN: (&str, &str) = ("x-access-token", "gho-1");

struct Home {
    repository: RemoteRepository,
    github: GitHub,
    folder: TestDir,
}

impl Home {
    async fn new() -> Self {
        let (repository, at) = RemoteRepository::starts(7, "Acme/tools").await;
        repository.commits(&[FIRST]);
        let folder = TestDir::new();
        let site = at.clone();
        let github = GitHub::new(Places { site, api: at }, folder.join("clones"));
        Self {
            repository,
            github,
            folder,
        }
    }

    async fn with_helper(helper: &str) -> Self {
        let home = Self::new().await;
        let config = format!("[credential]\nhelper = \"{helper}\"\n");
        home.folder.write("gitconfig", &config);
        let config = home.folder.join("gitconfig");
        let limit = Duration::from_millis(if helper == HANGS { 100 } else { 10_000 });
        let helper = git_credentials::CredentialHelper::with_config(&config, limit);
        home.github.use_credential_helper(helper);
        home
    }

    fn signs_in(&self) {
        let token = Hidden(TOKEN.1.to_owned());
        self.github.use_token(Ok(token));
    }

    async fn looks(&self, known: &KnownRepository) -> Result<KnownRepository> {
        self.looks_with(known, ALL).await
    }

    async fn looks_with(
        &self,
        known: &KnownRepository,
        sign_in: SignInUse,
    ) -> Result<KnownRepository> {
        self.github.look(ITS, known, sign_in, false).await
    }

    async fn first(&self) -> KnownRepository {
        let known = self.looks(&KnownRepository::default()).await.unwrap();
        self.repository.requests();
        known
    }

    fn commit(&self) -> String {
        self.repository.there().commit.clone()
    }
}

fn another(looked: Result<KnownRepository>) -> bool {
    matches!(looked, Err(LookError::AnotherRepository(_)))
}

fn unproven(looked: Result<KnownRepository>) -> bool {
    matches!(looked, Err(LookError::Unproven { .. }))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_public_one_asks_the_api_once_for_each_new_commit_and_never_in_between() {
    for is_signed_in in [false, true] {
        let home = Home::new().await;
        if is_signed_in {
            home.signs_in();
        }
        let known = home.looks(&KnownRepository::default()).await.unwrap();
        assert_eq!((known.id, known.github_id), (7, Some(7)));
        assert_eq!(
            (&*known.name, &known.commit),
            ("Acme/tools", &home.commit())
        );
        assert_eq!(home.repository.requests(), (1, 1), "the first look");
        assert_eq!(home.looks(&known).await.as_ref(), Ok(&known));
        assert_eq!(home.repository.requests(), (0, 1), "no new permissions");
        home.repository.commits(&[SECOND]);
        let now = home.looks(&known).await.unwrap();
        assert_eq!((now.id, now.commit), (7, home.commit()));
        assert_eq!(home.repository.requests(), (1, 1), "a new commit");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_public_one_is_read_with_a_refused_token() {
    let home = Home::new().await;
    home.signs_in();
    home.repository.refuses(TOKEN.0, TOKEN.1);
    let known = home.first().await;
    assert_eq!((known.github_id, known.source), (Some(7), Some(Anonymous)));
    home.repository.commits(&[SECOND]);
    assert_eq!(home.looks(&known).await.unwrap().commit, home.commit());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_private_one_is_read_as_git_would_and_goes_on_without_the_api() {
    let home = Home::with_helper(GIVES).await;
    home.repository.is_only_readable_with(&[DANA]);
    let known = home.looks(&KnownRepository::default()).await.unwrap();
    assert_eq!(known.source, Some(CredentialHelper));
    assert_eq!((known.github_id, github_id(known.id)), (None, None));
    assert_eq!(home.repository.requests().0, 1, "it may be public");
    assert_eq!(home.looks(&known).await.as_ref(), Ok(&known));
    home.repository.pushes(&[SECOND]);
    let now = home.looks(&known).await.unwrap();
    assert_eq!((now.id, &now.commit), (known.id, &home.commit()));
    assert_eq!(home.repository.requests().0, 0);

    home.repository.commits(&[FIRST, SECOND]);
    assert!(
        unproven(home.looks(&now).await),
        "its history was rewritten"
    );
    home.repository.there().readable_with = None;
    home.repository.pushes(&[FIRST]);
    assert!(unproven(home.looks(&now).await), "it's public now");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_sign_in_is_left_when_git_here_cant_read_it() {
    for helper in [FAILS, HANGS] {
        let home = Home::with_helper(helper).await;
        home.repository.is_only_readable_with(&[TOKEN]);
        let looked = home.looks(&KnownRepository::default()).await;
        let Err(LookError::Error(Error::NotFound(why))) = looked else {
            panic!("{looked:?}");
        };
        assert!(why.contains("git on the gateway's computer can't read"));
        assert!(why.contains("signing in to GitHub"), "{why}");
        home.signs_in();
        let known = home.first().await;
        assert_eq!((known.github_id, known.source), (Some(7), Some(SignIn)));
        home.repository.commits(&[SECOND]);
        assert_eq!(home.looks(&known).await.unwrap().commit, home.commit());
        let only_anonymous = home.looks_with(&known, SignInUse::Never).await;
        let why = only_anonymous.unwrap_err();
        assert!(matches!(why, LookError::Error(Error::NotFound(_))));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_renamed_one_goes_on_and_whoever_takes_its_name_changes_nothing() {
    let home = Home::new().await;
    let known = home.first().await;
    home.repository.is_renamed("Acme/better");
    let renamed = home.looks(&known).await.unwrap();
    assert_eq!((&*renamed.name, renamed.id), ("Acme/better", 7));
    assert_eq!(home.repository.requests().0, 1);
    home.looks(&renamed).await.unwrap();
    assert_eq!(home.repository.requests().0, 0);

    home.repository.is_taken("Acme/tools", 8);
    home.repository.taker_forks_and_commits(&[SECOND]);
    assert_eq!(home.looks(&known).await.unwrap().name, "Acme/better");
    home.repository.commits(&[FIRST, SECOND]);
    let now = home.looks(&known).await.unwrap();
    assert_eq!((&*now.name, now.commit), ("Acme/better", home.commit()));
    home.repository.is_only_readable_with(&[DANA]);
    assert!(another(home.looks(&known).await), "a fork proves nothing");
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_takes_the_name_of_a_private_one_changes_nothing() {
    let home = Home::with_helper(GIVES).await;
    home.repository.is_only_readable_with(&[DANA]);
    let known = home.first().await;
    home.repository.is_renamed("Acme/better");
    let same = home.looks(&known).await.unwrap();
    assert_eq!(same.commit, known.commit);
    home.repository.pushes(&[SECOND]);
    let now = home.looks(&known).await.unwrap();
    assert_eq!((&*now.name, &now.commit), ("Acme/better", &home.commit()));
    home.repository.is_taken("Acme/tools", 8);
    home.repository.taker_commits(&[SECOND]);
    assert!(unproven(home.looks(&known).await));
    home.repository.taker_forks_and_commits(&[FIRST]);
    assert!(unproven(home.looks(&known).await), "somebody had a copy");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_public_fork_isnt_the_private_one_its_from() {
    let home = Home::with_helper(GIVES).await;
    home.repository.is_only_readable_with(&[DANA]);
    let known = home.first().await;
    assert_eq!(
        (known.github_id, known.source),
        (None, Some(CredentialHelper))
    );
    home.repository.there().readable_with = None;
    let anonymously = SignInUse::Never;
    let same = home.looks_with(&known, anonymously).await.unwrap();
    assert_eq!(same, known, "the same commit doesn't say whose it is");
    home.repository.pushes(&[SECOND]);
    assert!(unproven(home.looks_with(&same, anonymously).await));
    assert!(unproven(home.looks(&same).await));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sign_in_thats_refused_doesnt_hold_up_what_git_can_read() {
    let home = Home::with_helper(GIVES).await;
    home.repository.is_only_readable_with(&[DANA]);
    let known = KnownRepository {
        github_id: Some(7),
        ..home.first().await
    };
    home.signs_in();
    home.repository.refuses(TOKEN.0, TOKEN.1);
    home.repository.pushes(&[SECOND]);
    assert_eq!(home.looks(&known).await.unwrap().commit, home.commit());
    home.repository.there().readable_with = None;
    home.repository.pushes(&[FIRST]);
    let looked = home.looks(&known).await;
    assert!(unproven(looked), "nobody said that it's another one");
}

#[tokio::test(flavor = "multi_thread")]
async fn one_added_at_the_limit_is_there_and_waits_with_its_next_commit() {
    let home = Home::new().await;
    let ends_s = crate::now_ms() / 1000 + 600;
    home.repository.there().api_limit_ends_s = Some(ends_s);
    let known = home.first().await;
    assert_eq!((known.github_id, github_id(known.id)), (None, None));
    home.repository.pushes(&[SECOND]);
    let limited = LookError::Error(Error::LimitedAnonymously(Some(ends_s * 1000)));
    assert_eq!(home.looks(&known).await, Err(limited));
    assert_eq!(home.repository.requests().0, 0, "it waits");
    home.signs_in();
    home.repository.there().api_limit_ends_s = None;
    let now = home.looks(&known).await.unwrap();
    assert_eq!((now.id, now.github_id), (known.id, Some(7)));
}
