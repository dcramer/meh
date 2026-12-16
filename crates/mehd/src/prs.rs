//! Follows each thread's pull request, and tells the thread what happens to it.

use crate::{
    desk::{Desk, log_error},
    github::{self, GitHubError, MergeMethod},
    worker::WorkerError,
};
use meh_proto::{
    event::{Awaited, Checks, EventKind, PrState},
    id::ThreadId,
    pr::{CheckState, PrDetail},
};
use std::{collections::HashMap, path::PathBuf, time::Duration};

const USUAL: Duration = Duration::from_secs(60);
/// While checks run, somebody is probably waiting for them.
const SOON: Duration = Duration::from_secs(20);

fn key(thread: ThreadId) -> String {
    format!("pr/{thread}")
}

fn say(error: impl std::fmt::Display) -> String {
    error.to_string()
}

impl Desk {
    /// The last that was heard about a thread's pull request.
    pub fn known_pr(&self, thread: ThreadId) -> Option<PrDetail> {
        self.worker()
            .setting::<Option<PrDetail>>(&key(thread))
            .ok()
            .flatten()
    }

    pub async fn open_pr(
        &self,
        thread: ThreadId,
        title: &str,
        body: &str,
        draft: bool,
    ) -> Result<PrDetail, String> {
        let summary = self.worker().summary(thread).map_err(say)?;
        let tree = self.worker().local(thread).map_err(say)?.worktree;
        // At most one per thread (H1). Asking again means "push what I have now".
        if let Some(pr) = summary
            .pr
            .filter(|pr| matches!(pr.state, PrState::Draft | PrState::Open))
        {
            github::push(&tree.path, &tree.branch).await.map_err(say)?;
            let pr = self.refresh_pr(thread, pr.number).await?;
            return pr.ok_or_else(|| "GitHub can't find this thread's pull request".to_owned());
        }
        let number = github::open(&tree.path, &tree.branch, title, body, draft)
            .await
            .map_err(say)?;
        let pr = self.refresh_pr(thread, number).await?;
        pr.ok_or_else(|| format!("opened #{number}, but GitHub doesn't show it yet"))
    }

    pub async fn read_pr(&self, thread: ThreadId) -> Result<Option<PrDetail>, String> {
        let summary = self.worker().summary(thread).map_err(say)?;
        let Some(pr) = summary.pr else {
            return Ok(None);
        };
        // Fresh enough already: the watcher asks once for everyone (G2).
        match self.known_pr(thread) {
            Some(known) => Ok(Some(known)),
            None => self.refresh_pr(thread, pr.number).await,
        }
    }

    /// Ask GitHub now, after doing something that changes it.
    pub async fn refresh_pr(
        &self,
        thread: ThreadId,
        number: u64,
    ) -> Result<Option<PrDetail>, String> {
        let tree = self.worker().local(thread).map_err(say)?.worktree;
        let found = github::read(&tree.path, &[number]).await.map_err(say)?;
        let Some(pr) = found.into_iter().next() else {
            return Ok(None);
        };
        self.heard(thread, &pr).await.map_err(say)?;
        Ok(Some(pr))
    }

    async fn heard(&self, thread: ThreadId, pr: &PrDetail) -> Result<(), WorkerError> {
        let old = self.known_pr(thread);
        if old.as_ref() == Some(pr) {
            return Ok(());
        }
        self.worker().set_setting(&key(thread), pr)?;
        let news = pr.news(old.as_ref());
        for note in &news {
            let kind = EventKind::PrChanged {
                pr: pr.short(),
                note: note.clone(),
            };
            self.worker().record(thread, kind).await?;
        }
        let (Some(old), false) = (old, news.is_empty()) else {
            // The agent's own pull request opening isn't news to it.
            return Ok(());
        };
        let news = news.join(" ");
        // Then it hears by itself, along with everything else it waited for.
        let waits = self.worker().summary(thread)?.waits;
        let checks = pr.checks_state() != old.checks_state();
        if waits.iter().any(|wait| match wait.what {
            Awaited::Checks => checks,
            Awaited::Review => !checks,
            _ => false,
        }) {
            return Ok(());
        }
        let failing = |pr: &PrDetail| pr.short().checks == Checks::Failing;
        if failing(pr) && !failing(&old) {
            let how = "Fix only the failures this pull request caused, and never skip a check.";
            self.worker().wake(thread, format!("{news} {how}")).await?;
        } else if !self.worker().summary(thread)?.running {
            self.worker().note(thread, news).await?;
        }
        Ok(())
    }

    /// Check on every open pull request, once per repository (G2).
    async fn check_prs(&self) -> Result<bool, WorkerError> {
        let mut waiting = false;
        let mut by_repo: HashMap<PathBuf, Vec<(ThreadId, u64)>> = HashMap::new();
        for (thread, (_, summary)) in self.worker().all()? {
            let Some(pr) = summary
                .pr
                .filter(|pr| matches!(pr.state, PrState::Draft | PrState::Open))
            else {
                continue;
            };
            waiting |= summary
                .waits
                .iter()
                .any(|wait| matches!(wait.what, Awaited::Checks | Awaited::Review));
            let repo = self.worker().local(thread)?.repo;
            by_repo.entry(repo).or_default().push((thread, pr.number));
        }
        for (repo, threads) in by_repo {
            // A long list still has to fit in one question.
            for some in threads.chunks(20) {
                let numbers: Vec<_> = some.iter().map(|(_, number)| *number).collect();
                let found = match github::read(&repo, &numbers).await {
                    Ok(found) => found,
                    // Said in the app, on the computer it's about.
                    Err(GitHubError::NoGh | GitHubError::SignedOut) => continue,
                    Err(error) => {
                        tracing::warn!("exception.message" = %error, "couldn't check a repository's pull requests");
                        continue;
                    }
                };
                for pr in &found {
                    waiting |= pr
                        .checks
                        .iter()
                        .any(|check| check.state == CheckState::Running);
                    for (thread, _) in some.iter().filter(|(_, number)| *number == pr.number) {
                        self.heard(*thread, pr).await?;
                    }
                }
            }
        }
        Ok(waiting)
    }

    pub async fn watch_prs(self) {
        loop {
            let waiting = log_error("couldn't check pull requests", self.check_prs().await);
            tokio::time::sleep(if waiting == Some(true) { SOON } else { USUAL }).await;
        }
    }

    /// Merge the way this repository usually does (FN1).
    pub async fn merge_pr(&self, thread: ThreadId) -> Result<(), String> {
        let (folder, number) = self.pr_place(thread)?;
        let method = self.merge_method(thread).await?;
        github::merge(&folder, number, method).await.map_err(say)?;
        self.refresh_pr(thread, number).await.map(drop)
    }

    pub async fn merge_method(&self, thread: ThreadId) -> Result<MergeMethod, String> {
        github::merge_method(&self.pr_place(thread)?.0)
            .await
            .map_err(say)
    }

    pub fn pr_place(&self, thread: ThreadId) -> Result<(PathBuf, u64), String> {
        let summary = self.worker().summary(thread).map_err(say)?;
        let number = summary.pr.ok_or("this thread has no pull request")?.number;
        // The main checkout, because the thread's own folder may be gone.
        Ok((self.worker().local(thread).map_err(say)?.repo, number))
    }
}
