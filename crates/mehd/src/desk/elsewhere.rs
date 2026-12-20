use crate::{
    desk::{Desk, janitor::has_family_to_stay_for},
    repository::{self, Toward},
    words::say,
    worktree,
};
use meh_link::{
    answer::{Answer, Failure, FailureKind, Request, read},
    api::{Ask, Commits, Listed, Report, There, Threads, ask, order},
};
use meh_proto::{
    id::{ProjectId, ThreadId},
    thread::Summary,
};
use std::time::Duration;
use tokio::{sync::oneshot, time::Instant};

const BACK_WITHIN: Duration = Duration::from_secs(2 * 60);
const LOOKS_EVERY: Duration = Duration::from_millis(250);

enum Unanswered {
    NotAsked,
    MayHaveArrived,
}

fn nobody() -> Failure {
    let why = "meh can't reach other devices right now";
    Failure::new(FailureKind::Unreachable, why)
}

fn may_have_arrived() -> Failure {
    let why = "meh lost the other device before it answered. It may have done that, so look before \
               you try again";
    Failure::new(FailureKind::Unreachable, why)
}

fn but_may_have_arrived(why: &Failure) -> Failure {
    let text = format!("{why}. An earlier try may have arrived, so look before you try again");
    Failure::new(why.kind, text)
}

impl Desk {
    pub async fn hears_once(&self, thread: ThreadId, project: ProjectId) -> bool {
        let known = self.ask(ask::Threads { project }).await;
        known.is_ok_and(|all| all.get(&thread).is_some_and(|its| its.hears_once))
    }

    pub async fn ask<R: Request + Into<Ask>>(&self, request: R) -> Result<R::Reply, Failure> {
        let answer = self.try_to_ask(request.into()).await;
        read::<R>(answer.map_err(|_| nobody())??)
    }

    pub async fn ask_until_answered<R: Request + Into<Ask>>(
        &self,
        request: R,
    ) -> Result<R::Reply, Failure> {
        let what = request.into();
        let gives_up = Instant::now() + BACK_WITHIN;
        let mut may_have_it = false;
        loop {
            match self.try_to_ask(what.clone()).await {
                Ok(Err(slow)) if slow.kind == FailureKind::TimedOut => {
                    return Err(may_have_arrived());
                }
                Ok(Err(lost)) if may_have_it && lost.kind == FailureKind::Unreachable => {}
                Ok(Err(why)) if may_have_it => return Err(but_may_have_arrived(&why)),
                Ok(answer) => return read::<R>(answer?),
                Err(Unanswered::MayHaveArrived) => may_have_it = true,
                Err(Unanswered::NotAsked) if !may_have_it => return Err(nobody()),
                Err(Unanswered::NotAsked) => {}
            }
            if Instant::now() >= gives_up {
                return Err(may_have_arrived());
            }
            tokio::time::sleep(LOOKS_EVERY).await;
        }
    }

    async fn try_to_ask(&self, what: Ask) -> Result<Answer, Unanswered> {
        let gateway = self.gateway().ok_or(Unanswered::NotAsked)?;
        let (reply, answer) = oneshot::channel();
        let ask = self.expect(reply);
        let sent = gateway.send(Report::Ask { ask, what }).await;
        let answer = match sent {
            Err(_) => Err(Unanswered::NotAsked),
            Ok(()) => tokio::select! {
                answer = answer => answer.map_err(|_| Unanswered::MayHaveArrived),
                () = gateway.closed() => Err(Unanswered::MayHaveArrived),
            },
        };
        self.answered(ask, None);
        answer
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
        all.extend(here.map(|(id, (project, summary))| (id, self.listed(id, project, summary))));
        Ok(all)
    }

    pub fn listed(&self, thread: ThreadId, project: ProjectId, summary: Summary) -> Listed {
        let line = self.worker().room().borrow().waits_for_room();
        let there = There {
            held: line.and_then(|line| line.holds(thread)),
            ..There::default()
        };
        Listed::new(self.own(), project, summary).with(there, false)
    }

    pub fn computer(&self, listed: &Listed) -> String {
        let state = self.state();
        state
            .devices
            .get(&listed.worker)
            .map_or_else(|| "another device".to_owned(), |d| d.name.clone())
    }

    pub async fn commits(&self, thread: ThreadId) -> Result<Commits, String> {
        let local = self.worker().local(thread).map_err(say)?;
        meh_telemetry::blocking(move || repository::pack(&local.repo, &local.worktree.branch))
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
            repository::DEVICES,
            commits.branch.trim_start_matches("meh/")
        );
        let to = name.clone();
        let passage = self.passage(&repo, Toward::Fetching).await;
        let receive = move || repository::receive(&repo, &commits, Some(&to), passage.as_ref());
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
        Ok(has_family_to_stay_for(&all, thread))
    }
}
