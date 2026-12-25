use crate::{
    git::{GitError, Result, git_within},
    git_proxy::GitProxy,
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, PoisonError},
    time::{Duration, Instant},
};

const GIVES_UP: [&str; 4] = ["-c", "http.lowSpeedLimit=1", "-c", "http.lowSpeedTime=10"];

const ENDS_WITHIN: Duration = Duration::from_secs(10 * 60);

struct Fetched {
    began: Instant,
    failed: Option<String>,
}

type Last = Arc<Mutex<Option<Fetched>>>;

static LAST: LazyLock<Mutex<HashMap<PathBuf, Last>>> = LazyLock::new(Mutex::default);

pub fn fetch(repo: &Path, git_proxy: Option<&GitProxy>) -> Result<()> {
    let args = GIVES_UP.into_iter().chain(["fetch", "--quiet", "origin"]);
    one_for_all_who_wait(repo, || {
        git_within(ENDS_WITHIN, repo, args, git_proxy).map(drop)
    })
}

fn one_for_all_who_wait(repo: &Path, fetch: impl FnOnce() -> Result<()>) -> Result<()> {
    let asked = Instant::now();
    let repo = repo.canonicalize().unwrap_or_else(|_| repo.to_owned());
    let last = {
        let mut all = LAST.lock().unwrap_or_else(PoisonError::into_inner);
        all.entry(repo).or_default().clone()
    };
    let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(since) = last.as_ref().filter(|last| last.began >= asked) {
        return match &since.failed {
            Some(why) => Err(GitError::Git(why.clone())),
            None => Ok(()),
        };
    }
    let began = Instant::now();
    let fetched = fetch();
    let failed = fetched.as_ref().err().map(ToString::to_string);
    *last = Some(Fetched { began, failed });
    fetched
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn who_asks_during_a_fetch_shares_the_next_one_and_never_gets_an_older_one() {
        let folder = meh_testing::Folder::new();
        let fetches = AtomicUsize::new(0);
        let fetch = || {
            fetches.fetch_add(1, Ordering::SeqCst);
            Err(GitError::Git("offline".to_owned()))
        };
        let key = folder.canonicalize().unwrap();
        let waiting = || LAST.lock().unwrap().get(&key).map_or(0, Arc::strong_count);
        std::thread::scope(|scope| {
            let first = one_for_all_who_wait(&folder, || {
                for _ in 0..5 {
                    scope.spawn(|| {
                        let shared = one_for_all_who_wait(&folder, fetch);
                        assert_eq!(shared.unwrap_err().to_string(), "offline");
                    });
                }
                meh_testing::blocks_until(waiting, |waiting| *waiting == 7);
                Ok(())
            });
            first.unwrap();
        });
        assert_eq!(fetches.load(Ordering::SeqCst), 1);
        one_for_all_who_wait(&folder, fetch).unwrap_err();
        assert_eq!(fetches.load(Ordering::SeqCst), 2, "nobody gets an old one");
    }
}
