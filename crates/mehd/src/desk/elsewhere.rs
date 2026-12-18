use crate::{
    desk::{Desk, janitor::has_family_that_goes_on},
    words::say,
    worktree::{self, Toward},
};
use meh_link::{
    answer::{Failure, FailureKind, Request, read},
    api::{Ask, Commits, Listed, Report, Threads, ask, order},
};
use meh_proto::id::{ProjectId, ThreadId};
use tokio::sync::oneshot;

impl Desk {
    pub async fn ask<R: Request + Into<Ask>>(&self, request: R) -> Result<R::Reply, Failure> {
        let nobody = || {
            let why = "meh can't reach other devices right now";
            Failure::new(FailureKind::Unreachable, why)
        };
        let gateway = self.gateway().ok_or_else(nobody)?;
        let what = request.into();
        let (reply, answer) = oneshot::channel();
        let ask = self.expect(reply);
        let result = async {
            gateway
                .send(Report::Ask { ask, what })
                .await
                .map_err(|_| nobody())?;
            tokio::select! {
                answer = answer => answer.map_err(|_| nobody())?,
                () = gateway.closed() => Err(nobody()),
            }
        };
        let result = result.await;
        self.answered(ask, None);
        read::<R>(result?)
    }

    pub async fn project_threads(&self, project: ProjectId) -> Result<Threads, String> {
        let elsewhere = self.threads_elsewhere(project).await;
        self.with_own(project, elsewhere.unwrap_or_default())
    }

    async fn threads_elsewhere(&self, project: ProjectId) -> Result<Threads, Failure> {
        let known = self.ask(ask::Threads { project }).await?.into_iter();
        let elsewhere = known.filter(|(_, known)| known.listed.worker != self.own());
        Ok(elsewhere.map(|(id, known)| (id, known.listed)).collect())
    }

    fn with_own(&self, project: ProjectId, mut all: Threads) -> Result<Threads, String> {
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

    pub fn computer(&self, listed: &Listed) -> String {
        let state = self.state();
        state
            .devices
            .get(&listed.worker)
            .map_or_else(|| "another device".to_owned(), |d| d.name.clone())
    }

    pub async fn commits(&self, thread: ThreadId) -> Result<Commits, String> {
        let tree = self.worker().local(thread).map_err(say)?.worktree;
        meh_telemetry::blocking(move || worktree::pack(&tree))
            .await
            .map_err(say)?
            .map_err(say)
    }

    pub async fn bring(
        &self,
        here: ThreadId,
        thread: ThreadId,
        listed: &Listed,
    ) -> Result<String, Failure> {
        let commits = self.ask(order::Commits { thread }).await?;
        let repo = self.worker().local(here).map_err(say)?.repo;
        let computer = worktree::slug(&self.computer(listed));
        let name = format!(
            "{}/{computer}/{}",
            worktree::DEVICES,
            commits.branch.trim_start_matches("meh/")
        );
        let to = name.clone();
        let passage = self.passage(&repo, Toward::Fetching).await;
        let receive = move || worktree::receive(&repo, &commits, Some(&to), passage.as_ref());
        meh_telemetry::blocking(receive)
            .await
            .map_err(say)?
            .map_err(say)?;
        Ok(name)
    }

    pub async fn may_have_family_that_goes_on(&self, thread: ThreadId) -> Result<bool, String> {
        let project = self.worker().project(thread).map_err(say)?;
        let Ok(elsewhere) = self.threads_elsewhere(project).await else {
            return Ok(true);
        };
        let all = self.with_own(project, elsewhere)?;
        Ok(has_family_that_goes_on(&all, thread))
    }
}
