//! Threads on other computers: how a thread here starts them, reads them, hears
//! from them and gets their commits (WR7).
//!
//! Everything goes through the gateway this computer is linked to. Without one,
//! threads here still work with each other.

use crate::{
    desk::{Answer, Desk, blocking, log_error, say},
    follow::awaits,
    worker::WorkerError,
    worktree,
};
use meh_link::api::{Ask, Commits, Finished, Listed, Report, Threads, family};
use meh_proto::{
    event::EventKind,
    id::{ProjectId, ThreadId},
};
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::oneshot;

/// Subthreads that finished while their parent's computer was away.
const UNTOLD: &str = "untold";
const MOST_UNTOLD: usize = 100;

impl Desk {
    /// Ask the gateway something, and wait for the answer.
    pub async fn ask(&self, what: Ask) -> Answer {
        let nobody = "meh can't reach other computers right now";
        let gateway = self.gateway().ok_or(nobody)?;
        let (reply, answer) = oneshot::channel();
        let ask = self.expect(reply);
        let result = async {
            gateway
                .send(Report::Ask { ask, what })
                .await
                .map_err(|_| nobody)?;
            tokio::select! {
                answer = answer => answer.map_err(|_| nobody)?,
                () = gateway.closed() => Err(nobody.to_owned()),
            }
        };
        let result = result.await;
        self.answered(ask, None);
        result
    }

    async fn ask_for<T: DeserializeOwned>(&self, what: Ask) -> Result<T, String> {
        serde_json::from_value(self.ask(what).await?).map_err(say)
    }

    /// Every thread in a project. Only this computer's if there's no gateway.
    pub async fn project_threads(&self, project: ProjectId) -> Result<Threads, String> {
        let mut all: Threads = self
            .ask_for(Ask::Threads { project })
            .await
            .unwrap_or_default();
        // What's known here is newer.
        all.retain(|_, listed| listed.worker != self.own());
        let here = self
            .worker()
            .all()
            .map_err(say)?
            .into_iter()
            .filter(|(_, (its, _))| *its == project);
        let listed = |(id, (project, summary))| {
            (
                id,
                Listed {
                    worker: self.own(),
                    project,
                    summary,
                },
            )
        };
        all.extend(here.map(listed));
        Ok(all)
    }

    /// A thread's own computer, by the name people know.
    pub fn computer(&self, listed: &Listed) -> String {
        let state = self.state();
        state
            .devices
            .get(&listed.worker)
            .map_or_else(|| "another computer".to_owned(), |d| d.name.clone())
    }

    /// What a thread here has committed.
    pub async fn commits(&self, thread: ThreadId) -> Result<Commits, String> {
        let tree = self.worker().local(thread).map_err(say)?.worktree;
        blocking(move || worktree::pack(&tree)).await?.map_err(say)
    }

    /// Make another computer's thread's commits a branch in this thread's repository,
    /// and say what it's called.
    pub async fn bring(
        &self,
        here: ThreadId,
        thread: ThreadId,
        listed: &Listed,
    ) -> Result<String, String> {
        let commits: Commits = self.ask_for(Ask::Commits { thread }).await?;
        let repo = self.worker().local(here).map_err(say)?.repo;
        let computer = worktree::slug(&self.computer(listed));
        let name = format!(
            "{}/{computer}/{}",
            worktree::COMPUTERS,
            commits.branch.trim_start_matches("meh/")
        );
        let to = name.clone();
        blocking(move || worktree::receive(&repo, &commits, Some(&to)))
            .await?
            .map_err(say)?;
        Ok(name)
    }

    /// Tell a parent on another computer. If it can't be reached, [`Desk::tell_untold`]
    /// tries again.
    pub async fn tell_elsewhere(&self, finished: Finished) -> Result<(), WorkerError> {
        {
            let _one_at_a_time = self.untold().await;
            let mut untold: Vec<Finished> = self.worker().setting(UNTOLD)?;
            // Only the latest matters.
            untold.retain(|other| other.thread != finished.thread);
            untold.push(finished);
            let extra = untold.len().saturating_sub(MOST_UNTOLD);
            untold.drain(..extra);
            self.worker().set_setting(UNTOLD, &untold)?;
        }
        self.tell_untold().await
    }

    pub async fn tell_untold(&self) -> Result<(), WorkerError> {
        let _one_at_a_time = self.untold().await;
        let untold: Vec<Finished> = self.worker().setting(UNTOLD)?;
        if untold.is_empty() {
            return Ok(());
        }
        let mut left = vec![];
        for finished in untold {
            // Answers even if the parent is gone, since then there's nobody to tell.
            if self
                .ask(Ask::Finished {
                    finished: finished.clone(),
                })
                .await
                .is_err()
            {
                left.push(finished);
            }
        }
        self.worker().set_setting(UNTOLD, &left)
    }

    /// A subthread on another computer finished a turn.
    pub async fn child_finished(&self, finished: Finished) -> Answer {
        let Finished {
            thread,
            parent,
            title,
            summary,
        } = finished;
        let own = self.worker().summary(parent).map_err(say)?;
        if !own.running && !awaits(&own, thread) {
            let project = self.worker().project(parent).map_err(say)?;
            let listed = self.project_threads(project).await?.remove(&thread);
            let work = match &listed {
                Some(listed) => match self.bring(parent, thread, listed).await {
                    Ok(branch) => format!("\nIts commits are here as {branch}."),
                    Err(error) => format!("\nIts commits couldn't be fetched: {error}"),
                },
                None => String::new(),
            };
            let note = format!("Your subthread \"{title}\" finished: {summary}{work}");
            self.worker().note(parent, note).await.map_err(say)?;
        }
        let kind = EventKind::SubthreadFinished { thread, summary };
        self.worker().record(parent, kind).await.map_err(say)?;
        Ok(Value::Null)
    }

    /// Whether anything under a thread is running, on any computer (R5).
    pub async fn has_busy_family(&self, thread: ThreadId) -> bool {
        let Ok(project) = self.worker().project(thread) else {
            return false;
        };
        let all = log_error("couldn't list threads", self.project_threads(project).await)
            .unwrap_or_default();
        family(&all, thread)
            .iter()
            .any(|id| all[id].summary.running)
    }
}
