use crate::{
    git::{GitError, Result},
    git_proxy::{GitProxy, ProxyUse},
    remote_git::{GIVES_UP, Read},
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, PoisonError},
    time::{Duration, Instant},
};

const ENDS_WITHIN: Duration = Duration::from_secs(10 * 60);

struct Fetched {
    used: Option<ProxyUse>,
    began: Instant,
    failed: Option<String>,
}

type Last = Arc<Mutex<Option<Fetched>>>;

static LAST: LazyLock<Mutex<HashMap<PathBuf, Last>>> = LazyLock::new(Mutex::default);

pub fn fetch(repo: &Path, git_proxy: Option<&GitProxy>) -> Result<()> {
    let args = [&GIVES_UP[..], &["fetch", "--quiet", "origin"]].concat();
    let fetch = Read {
        dir: repo,
        remote: "origin",
        clones_to: None,
        limit: Some(ENDS_WITHIN),
    };
    let used = git_proxy.map(|its| its.used);
    one_for_all_who_wait(repo, used, || fetch.run(&args, git_proxy).map(drop))
}

fn one_for_all_who_wait(
    repo: &Path,
    used: Option<ProxyUse>,
    fetch: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let asked = Instant::now();
    let repo = repo.canonicalize().unwrap_or_else(|_| repo.to_owned());
    let last = {
        let mut all = LAST.lock().unwrap_or_else(PoisonError::into_inner);
        all.entry(repo).or_default().clone()
    };
    let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
    let is_ours = |last: &&Fetched| last.began >= asked && last.used == used;
    if let Some(since) = last.as_ref().filter(is_ours) {
        return match &since.failed {
            Some(why) => Err(GitError::Git(why.clone())),
            None => Ok(()),
        };
    }
    let began = Instant::now();
    let fetched = fetch();
    let failed = fetched.as_ref().err().map(ToString::to_string);
    *last = Some(Fetched {
        used,
        began,
        failed,
    });
    fetched
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn who_asks_during_a_fetch_shares_the_next_one_and_never_gets_an_older_one() {
        let folder = meh_testing::TestDir::new();
        let fetches = AtomicUsize::new(0);
        let fetch = || {
            fetches.fetch_add(1, Ordering::SeqCst);
            Err(GitError::Git("offline".to_owned()))
        };
        let key = folder.canonicalize().unwrap();
        let waiting = || LAST.lock().unwrap().get(&key).map_or(0, Arc::strong_count);
        std::thread::scope(|scope| {
            let first = one_for_all_who_wait(&folder, None, || {
                for _ in 0..5 {
                    scope.spawn(|| {
                        let shared = one_for_all_who_wait(&folder, None, fetch);
                        assert_eq!(shared.unwrap_err().to_string(), "offline");
                    });
                }
                meh_testing::blocks_until(waiting, |waiting| *waiting == 7);
                Ok(())
            });
            first.unwrap();
        });
        assert_eq!(fetches.load(Ordering::SeqCst), 1);
        one_for_all_who_wait(&folder, None, fetch).unwrap_err();
        assert_eq!(fetches.load(Ordering::SeqCst), 2, "nobody gets an old one");
    }

    #[test]
    fn a_fetch_isnt_shared_with_who_gets_in_another_way() {
        let folder = meh_testing::TestDir::new();
        let key = folder.canonicalize().unwrap();
        let waiting = || LAST.lock().unwrap().get(&key).map_or(0, Arc::strong_count);
        let ways = [ProxyUse::Always, ProxyUse::IfTheComputersGitCant];
        std::thread::scope(|scope| {
            let first = one_for_all_who_wait(&folder, None, || {
                for used in ways {
                    let folder = &folder;
                    scope.spawn(move || {
                        let said = || Err(GitError::Git(format!("{used:?}")));
                        let own = one_for_all_who_wait(folder, Some(used), said);
                        assert_eq!(own.unwrap_err().to_string(), format!("{used:?}"));
                    });
                }
                meh_testing::blocks_until(waiting, |waiting| *waiting == 4);
                Ok(())
            });
            first.unwrap();
        });
    }
}
