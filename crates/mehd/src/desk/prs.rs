use crate::{
    desk::Desk,
    log_error,
    passage::{Passage, Way},
    search_path,
    words::say,
    worker::WorkerError,
    worktree::{self, Toward, Worktree},
};
use meh_link::{
    answer::Failure,
    api::{Report, Why, ask},
};
use meh_proto::{
    event::{Awaited, Checks, EventKind},
    id::ThreadId,
    known::Known,
    pr::{NewPr, PrChange, PrDetail, PrId, github_repository},
    thread::{Doing, Summary},
};
use std::{path::Path, time::Duration};

const RECENT: Duration = Duration::from_secs(60);

fn key(thread: ThreadId) -> String {
    format!("pr/{thread}")
}

fn told(thread: ThreadId) -> String {
    format!("pr-failure-told/{thread}")
}

fn failing(pr: &PrDetail) -> bool {
    pr.is_open() && pr.checks_state() == Checks::Failing
}

fn pr_of(summary: &Summary) -> Option<PrId> {
    PrId::of_url(&summary.pr.as_ref()?.url)
}

impl Desk {
    pub fn known_pr(&self, thread: ThreadId) -> Option<PrDetail> {
        self.worker()
            .setting::<Option<PrDetail>>(&key(thread))
            .ok()
            .flatten()
    }

    pub fn is_on_github(&self, thread: ThreadId) -> bool {
        let Ok(project) = self.worker().project(thread) else {
            return false;
        };
        let state = self.state();
        let remote = state
            .projects
            .get(&project)
            .and_then(|it| it.remote.as_deref());
        remote.and_then(github_repository).is_some()
    }

    pub fn reach_through(&self, way: Way) {
        *self.0.way.lock().unwrap() = Some(way);
    }

    pub(super) async fn passage(&self, folder: &Path, toward: Toward) -> Option<Passage> {
        let way = self.0.way.lock().unwrap().clone()?;
        let folder = folder.to_owned();
        let find = move || worktree::on_github(&folder, &toward);
        let remote = meh_telemetry::blocking(find).await.ok().flatten()?;
        if !way.carries(&remote.repository).await {
            return None;
        }
        let passage = Passage::open(way, remote).await;
        log_error("couldn't open a way to GitHub", passage)
    }

    async fn push(&self, tree: &Worktree) -> Result<(), String> {
        let passage = self.passage(&tree.path, Toward::Pushing).await;
        let tree = tree.clone();
        search_path::now().await;
        meh_telemetry::blocking(move || worktree::push(&tree, passage.as_ref()))
            .await
            .map_err(say)?
            .map_err(say)
    }

    pub async fn open_pr(
        &self,
        thread: ThreadId,
        title: &str,
        body: &str,
        draft: bool,
    ) -> Result<PrDetail, Failure> {
        let tree = self.worker().local(thread).map_err(say)?.worktree;
        let known = self.known_pr(thread).filter(PrDetail::is_open);
        self.push(&tree).await?;
        if known.is_some() {
            let pr = self.pr_at_most(thread, Duration::ZERO).await?;
            return Ok(pr.ok_or("this thread has no pull request")?.is);
        }
        let on_github = |remote: &str| {
            let url = worktree::remote_called(&tree.path, remote)?;
            github_repository(&url)
        };
        let from = on_github("origin").ok_or("this project's origin isn't on GitHub")?;
        let new = Box::new(NewPr {
            repository: on_github("upstream").unwrap_or_else(|| from.clone()),
            from,
            branch: tree.branch,
            title: title.to_owned(),
            body: body.to_owned(),
            draft,
        });
        let opened = self.ask(ask::OpenPr { new }).await?;
        self.take_pr(thread, &opened).await.map_err(say)?;
        Ok(opened.is)
    }

    pub async fn read_pr(&self, thread: ThreadId) -> Result<Option<Known<PrDetail>>, Failure> {
        self.pr_at_most(thread, RECENT).await
    }

    pub async fn pr_at_most(
        &self,
        thread: ThreadId,
        old: Duration,
    ) -> Result<Option<Known<PrDetail>>, Failure> {
        let Some(pr) = pr_of(&self.worker().summary(thread).map_err(say)?) else {
            return Ok(None);
        };
        let at_most_ms = old.as_millis() as u64;
        let known = self.ask(ask::Pr { pr, at_most_ms }).await?;
        self.take_pr(thread, &known).await.map_err(say)?;
        Ok(Some(known))
    }

    pub async fn change_pr(&self, thread: ThreadId, change: PrChange) -> Result<PrDetail, Failure> {
        let pr = pr_of(&self.worker().summary(thread).map_err(say)?);
        let pr = pr.ok_or("this thread has no pull request")?;
        let known = self.ask(ask::ChangePr { pr, change }).await?;
        self.take_pr(thread, &known).await.map_err(say)?;
        Ok(known.is)
    }

    pub async fn take_prs(&self, pr: &Known<PrDetail>) -> Result<(), WorkerError> {
        let id = PrId::of_url(&pr.is.url);
        for (thread, (_, summary)) in self.worker().all()? {
            if id.is_some() && pr_of(&summary) == id {
                self.take_pr(thread, pr).await?;
            }
        }
        Ok(())
    }

    async fn take_pr(&self, thread: ThreadId, pr: &Known<PrDetail>) -> Result<(), WorkerError> {
        let mut heard = self.0.heard_prs.lock().await;
        let last = heard.entry(thread).or_default();
        if pr.as_of_ms < *last {
            return Ok(());
        }
        *last = pr.as_of_ms;
        self.heard(thread, &pr.is).await
    }

    pub async fn heard(&self, thread: ThreadId, pr: &PrDetail) -> Result<(), WorkerError> {
        let old = self.known_pr(thread);
        let before = self.worker().summary(thread)?;
        let is_logged = before.pr.as_ref() == Some(&pr.short());
        if old.as_ref() == Some(pr) && is_logged {
            return Ok(());
        }
        self.worker().set_setting(&key(thread), pr)?;
        if !failing(pr) {
            self.worker().set_setting(&told(thread), &None::<String>)?;
        }
        let news = pr.news(old.as_ref());
        let silently = (news.is_empty() && !is_logged).then(String::new);
        let changed = news.iter().cloned().chain(silently).map(|note| {
            let pr = pr.short();
            EventKind::PrChanged { pr, note }
        });
        let changed: Vec<_> = changed.collect();
        let (Some(old), false) = (old, news.is_empty()) else {
            for changed in changed {
                self.worker().record(thread, changed).await?;
            }
            return Ok(());
        };
        let news = news.join(" ");
        let waits = before.waits;
        let hears_reviews = waits.iter().any(|wait| wait.what == Awaited::Review);
        let asks_you = pr.is_open()
            && pr.asks_for_changes_since(&old)
            && !hears_reviews
            && before.archived.is_none();
        let checks = pr.has_new_results_since(&old);
        let is_awaited = waits.iter().any(|wait| match wait.what {
            Awaited::Checks => checks,
            Awaited::Review => !checks,
            _ => false,
        });
        if is_awaited {
            for changed in changed {
                self.worker().record(thread, changed).await?;
            }
        } else {
            let fails = failing(pr) && (checks || !failing(&old));
            let worker = self.worker();
            worker
                .pull_request_changed(thread, changed, news.clone(), fails)
                .await?;
        }
        if asks_you {
            self.tell_you(thread, news).await?;
        }
        Ok(())
    }

    async fn tell_you(&self, thread: ThreadId, text: String) -> Result<(), WorkerError> {
        self.worker().unread_because(thread, text.clone()).await?;
        let why = Why::Failed;
        self.report(Report::Alert { thread, why, text });
        Ok(())
    }

    fn untold_failure(&self, thread: ThreadId) -> Result<Option<PrDetail>, WorkerError> {
        let summary = self.worker().summary(thread)?;
        if !has_given_up(&summary) {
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
        let looked = self.pr_at_most(thread, Duration::ZERO).await;
        log_error("couldn't check a pull request after a turn", looked);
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
}

fn has_given_up(summary: &Summary) -> bool {
    summary.now().doing == Doing::Over
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn given_up(change: serde_json::Value) -> bool {
        let mut summary = json!({
            "seq": 1, "title": "t", "profile": meh_proto::id::ProfileId::made_at(1),
            "choice": {"model": "m", "effort": null}, "parent": null, "running": false,
            "question": null, "waiting_since_ms": null, "paused_until_ms": null,
            "auto_resume": false, "failed": false, "pr": null, "last_active_ms": 1,
            "usage": meh_proto::event::Usage::default(),
        });
        let changes = change.as_object().unwrap().clone();
        summary.as_object_mut().unwrap().extend(changes);
        has_given_up(&serde_json::from_value(summary).unwrap())
    }

    #[test]
    fn an_agent_has_given_up_on_checks_only_when_nothing_more_can_come() {
        assert!(given_up(json!({})));
        assert!(given_up(json!({"failed": true})));
        let task = json!([{"id": "b", "subject": "Run the tests"}]);
        let waits = json!([{"id": meh_proto::id::WaitId::made_at(1), "for": {"what": "checks"}, "text": "checks", "until_ms": 9}]);
        for may_go_on in [
            json!({"running": true}),
            json!({"due": true}),
            json!({"background": task}),
            json!({"waits": waits}),
            json!({"wake_ups": [{"id": "c", "at_ms": 9}]}),
            json!({"sign_in": "Sign in"}),
            json!({"paused_until_ms": 9}),
            json!({"question": meh_proto::id::QuestionId::made_at(1)}),
            json!({"archived": "by_hand"}),
        ] {
            assert!(!given_up(may_go_on.clone()), "{may_go_on}");
        }
    }
}
