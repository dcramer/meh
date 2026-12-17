use crate::{
    desk::Desk,
    github::{self, GitHubError, MergeMethod},
    log_error,
    words::say,
    worker::WorkerError,
    worktree,
};
use meh_link::api::{Report, Why};
use meh_proto::{
    event::{Awaited, Checks, EventKind, PrState},
    id::ThreadId,
    pr::{PrCard, PrDetail},
    thread::Summary,
};
use std::{collections::HashMap, path::PathBuf, time::Duration};

const EVERY: Duration = Duration::from_secs(60);

fn key(thread: ThreadId) -> String {
    format!("pr/{thread}")
}

fn told(thread: ThreadId) -> String {
    format!("pr-failure-told/{thread}")
}

fn failing(pr: &PrDetail) -> bool {
    pr.is_open() && pr.checks_state() == Checks::Failing
}

impl Desk {
    pub fn pr_card(&self, thread: ThreadId, summary: &Summary) -> Option<PrCard> {
        let number = summary.pr.as_ref()?.number;
        let mut cards = self.0.pr_cards.lock().unwrap();
        let read = || self.known_pr(thread).map(|pr| pr.card());
        let card = cards.entry(thread).or_insert_with(read);
        card.clone().filter(|card| card.number == number)
    }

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
        match self.known_pr(thread) {
            Some(known) => Ok(Some(known)),
            None => self.refresh_pr(thread, pr.number).await,
        }
    }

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

    pub async fn heard(&self, thread: ThreadId, pr: &PrDetail) -> Result<(), WorkerError> {
        let old = self.known_pr(thread);
        let before = self.worker().summary(thread)?;
        let is_logged = before.pr.as_ref() == Some(&pr.short());
        if old.as_ref() == Some(pr) && is_logged {
            return Ok(());
        }
        self.worker().set_setting(&key(thread), pr)?;
        let card = Some(pr.card());
        let last = self.0.pr_cards.lock().unwrap().insert(thread, card.clone());
        if last != Some(card) {
            self.worker().pr_card_changed(thread);
        }
        if !failing(pr) {
            self.worker().set_setting(&told(thread), &None::<String>)?;
        }
        let news = pr.news(old.as_ref());
        let silently = (news.is_empty() && !is_logged).then(String::new);
        for note in news.iter().cloned().chain(silently) {
            let pr = pr.short();
            let kind = EventKind::PrChanged { pr, note };
            self.worker().record(thread, kind).await?;
        }
        let (Some(old), false) = (old, news.is_empty()) else {
            return Ok(());
        };
        let news = news.join(" ");
        let waits = before.waits;
        let hears_reviews = waits.iter().any(|wait| wait.what == Awaited::Review);
        if pr.is_open()
            && pr.asks_for_changes_since(&old)
            && !hears_reviews
            && before.archived.is_none()
        {
            self.tell_you(thread, news.clone()).await?;
        }
        let checks = pr.has_new_results_since(&old);
        if waits.iter().any(|wait| match wait.what {
            Awaited::Checks => checks,
            Awaited::Review => !checks,
            _ => false,
        }) {
            return Ok(());
        }
        if failing(pr) && (checks || !failing(&old)) {
            let how = "Fix only the failures this pull request caused, and never skip a check.";
            self.worker().wake(thread, format!("{news} {how}")).await?;
        } else {
            self.worker().note(thread, news).await?;
        }
        Ok(())
    }

    async fn tell_you(&self, thread: ThreadId, text: String) -> Result<(), WorkerError> {
        self.worker().unread(thread).await?;
        let why = Why::Failed;
        self.report(Report::Alert { thread, why, text });
        Ok(())
    }

    fn untold_failure(&self, thread: ThreadId) -> Result<Option<PrDetail>, WorkerError> {
        let summary = self.worker().summary(thread)?;
        let goes_on = summary.running || summary.due || !summary.waits.is_empty();
        if goes_on || summary.question.is_some() || summary.archived.is_some() {
            return Ok(None);
        }
        let told: Option<String> = self.worker().setting(&told(thread))?;
        let pr = self.known_pr(thread).filter(failing);
        Ok(pr.filter(|pr| told.as_ref() != Some(&pr.head)))
    }

    pub async fn tell_if_checks_still_fail(&self, thread: ThreadId) -> Result<(), WorkerError> {
        let Some(pr) = self.untold_failure(thread)? else {
            return Ok(());
        };
        if let Err(error) = self.refresh_pr(thread, pr.number).await {
            tracing::warn!(
                "exception.message" = error,
                "couldn't check a pull request after a turn"
            );
        }
        let now = self.untold_failure(thread)?;
        let Some(pr) = now.filter(|now| !now.has_new_results_since(&pr)) else {
            return Ok(());
        };
        let tree = self.worker().local(thread)?.worktree;
        let is_on_its_way = worktree::pushed(&tree, &pr.branch).is_some_and(|sent| sent != pr.head);
        if is_on_its_way {
            return Ok(());
        }
        self.worker().set_setting(&told(thread), &Some(&pr.head))?;
        let failed = pr.failed_checks().join(", ");
        let text = format!("Checks still fail on #{}: {failed}.", pr.number);
        self.tell_you(thread, text).await
    }

    async fn check_prs(&self) -> Result<(), WorkerError> {
        let mut by_repo: HashMap<PathBuf, Vec<(ThreadId, u64)>> = HashMap::new();
        for (thread, (_, summary)) in self.worker().all()? {
            let Some(pr) = summary
                .pr
                .filter(|pr| matches!(pr.state, PrState::Draft | PrState::Open))
            else {
                continue;
            };
            let repo = self.worker().local(thread)?.repo;
            by_repo.entry(repo).or_default().push((thread, pr.number));
        }
        for (repo, threads) in by_repo {
            for some in threads.chunks(20) {
                let numbers: Vec<_> = some.iter().map(|(_, number)| *number).collect();
                let found = match github::read(&repo, &numbers).await {
                    Ok(found) => found,
                    Err(GitHubError::NoGh | GitHubError::SignedOut) => continue,
                    Err(error) => {
                        tracing::warn!("exception.message" = %error, "couldn't check a repository's pull requests");
                        continue;
                    }
                };
                for pr in &found {
                    for (thread, _) in some.iter().filter(|(_, number)| *number == pr.number) {
                        self.heard(*thread, pr).await?;
                    }
                }
            }
        }
        Ok(())
    }

    pub async fn watch_prs(self) {
        loop {
            log_error("couldn't check pull requests", self.check_prs().await);
            tokio::time::sleep(EVERY).await;
        }
    }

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
        Ok((self.worker().local(thread).map_err(say)?.repo, number))
    }
}
