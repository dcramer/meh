use crate::{
    desk::{Desk, NO_GATEWAY},
    install::Asks,
    passage::Passage,
    repository::Toward,
    way::Way,
    words::say,
    worker::WorkerError,
};
use meh_link::{answer::Failure, api::ask, shared::GITHUB_IS_OFF};
use meh_proto::{
    id::{ThreadId, WaitId},
    known::Known,
    pr::{NewPr, PrChange, PrDetail, PrId},
    remote::github_repository,
    thread::Summary,
};
use meh_thread::{Fact, is_known};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::Arc,
    time::Duration,
};

const RECENT: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(super) struct Heard {
    as_of_ms: u64,
    may_be_unsaved: bool,
}

fn pr_of(summary: &Summary) -> Option<PrId> {
    PrId::of_url(&summary.pr.as_ref()?.url)
}

impl Desk {
    pub fn known_pr(&self, thread: ThreadId) -> Option<PrDetail> {
        let its = self.worker().pull_request(thread).ok().flatten();
        its.map(|its| its.known)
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

    pub fn uses_github(&self) -> Result<(), Failure> {
        match self.state().github_is_off() {
            true => Err(GITHUB_IS_OFF.into()),
            false => Ok(()),
        }
    }

    pub fn way(&self) -> Option<Way> {
        self.0.way.lock().unwrap().clone()
    }

    pub fn asks_for_agents(&self) -> Asks {
        let desk = Arc::downgrade(&self.0);
        Box::new(move |asked| {
            let way = desk.upgrade().and_then(|desk| Desk(desk).way());
            Box::pin(async move { way.ok_or(NO_GATEWAY)?.agent(asked).await })
        })
    }

    pub fn reach_through(&self, way: Way) {
        *self.0.way.lock().unwrap() = Some(way);
    }

    pub(super) async fn passage(&self, folder: &Path, toward: Toward) -> Option<Passage> {
        Passage::toward(self.way()?, folder, toward).await
    }

    pub async fn open_pr(
        &self,
        thread: ThreadId,
        title: &str,
        body: &str,
        draft: bool,
    ) -> Result<PrDetail, Failure> {
        self.uses_github()?;
        let habitat = self.worker().habitat(thread).map_err(say)?;
        let known = self.known_pr(thread).filter(PrDetail::is_open);
        let pushed = habitat.push(self.way()).await.map_err(say)?;
        if known.is_some() {
            let pr = self.pr_at_most(thread, Duration::ZERO).await?;
            return Ok(pr.ok_or("this thread has no pull request")?.is);
        }
        let from = pushed.origin;
        let from = from.ok_or("this project's origin isn't on GitHub")?;
        let new = Box::new(NewPr {
            repository: pushed.upstream.unwrap_or_else(|| from.clone()),
            from,
            branch: pushed.branch,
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
        self.uses_github()?;
        let Some(pr) = pr_of(&self.worker().summary(thread).map_err(say)?) else {
            return Ok(None);
        };
        let at_most_ms = old.as_millis() as u64;
        let known = self.ask(ask::Pr { pr, at_most_ms }).await?;
        self.take_pr(thread, &known).await.map_err(say)?;
        Ok(Some(known))
    }

    pub async fn change_pr(&self, thread: ThreadId, change: PrChange) -> Result<PrDetail, Failure> {
        self.uses_github()?;
        let pr = pr_of(&self.worker().summary(thread).map_err(say)?);
        let pr = pr.ok_or("this thread has no pull request")?;
        let known = self.ask(ask::ChangePr { pr, change }).await?;
        self.take_pr(thread, &known).await.map_err(say)?;
        Ok(known.is)
    }

    pub async fn take_prs(
        &self,
        pr: &Known<PrDetail>,
        looked_for: &BTreeMap<ThreadId, Vec<WaitId>>,
    ) -> Result<(), WorkerError> {
        let number = pr.is.number;
        let its = self.worker().look_up(|reads| reads.with_pr(number))?;
        let mut told = Ok(());
        for (thread, summary) in its {
            let took = self.takes_its(thread, &summary, pr, looked_for.get(&thread));
            told = told.and(took.await);
        }
        told
    }

    async fn takes_its(
        &self,
        thread: ThreadId,
        summary: &Summary,
        pr: &Known<PrDetail>,
        looked_for: Option<&Vec<WaitId>>,
    ) -> Result<(), WorkerError> {
        let id = PrId::of_url(&pr.is.url);
        let known = self.worker().pull_request(thread)?;
        let is_known = known.is_some_and(|its| its.known.is_the_same_as(&pr.is));
        if !is_known && (id.is_none() || pr_of(summary) != id) {
            return Ok(());
        }
        self.take_pr(thread, pr).await?;
        match looked_for {
            Some(waits) => {
                let waits = waits.clone();
                self.tell_that_it_looked(thread, waits, pr.as_of_ms).await
            }
            None => Ok(()),
        }
    }

    pub async fn take_pr(&self, thread: ThreadId, pr: &Known<PrDetail>) -> Result<(), WorkerError> {
        let mut heard = self.0.heard_prs.lock().await;
        self.hears(&mut heard, thread, pr).await
    }

    pub async fn take_found(
        &self,
        thread: ThreadId,
        pr: &Known<PrDetail>,
    ) -> Result<(), WorkerError> {
        let mut heard = self.0.heard_prs.lock().await;
        let its = self.known_pr(thread).filter(PrDetail::is_open);
        if its.is_some_and(|its| !its.is_the_same_as(&pr.is)) {
            return Ok(());
        }
        self.hears(&mut heard, thread, pr).await
    }

    async fn hears(
        &self,
        heard: &mut HashMap<ThreadId, Heard>,
        thread: ThreadId,
        pr: &Known<PrDetail>,
    ) -> Result<(), WorkerError> {
        let last = heard.entry(thread).or_default();
        if pr.as_of_ms < last.as_of_ms {
            return Ok(());
        }
        last.as_of_ms = pr.as_of_ms;
        let (its, summary) = (
            self.worker().pull_request(thread)?,
            self.worker().summary(thread)?,
        );
        let is_news = !is_known(&pr.is, its.as_ref(), &summary);
        if !is_news && !last.may_be_unsaved && summary.waits.is_empty() {
            return Ok(());
        }
        let outdated = self.worker().outdated(thread, &pr.is).await?;
        let pr = Box::new(pr.is.clone());
        let fact = Fact::PullRequest { pr, outdated };
        last.may_be_unsaved = true;
        self.worker().know(thread, fact).await?;
        last.may_be_unsaved = false;
        Ok(())
    }

    async fn tell_that_it_looked(
        &self,
        thread: ThreadId,
        waits: Vec<WaitId>,
        at_ms: u64,
    ) -> Result<(), WorkerError> {
        let _one_at_a_time = self.0.heard_prs.lock().await;
        let Some(its) = self.worker().pull_request(thread)? else {
            return Ok(());
        };
        let outdated = self.worker().outdated(thread, &its.known).await?;
        let looked = Fact::Looked {
            at_ms,
            waits,
            outdated,
        };
        self.worker().know(thread, looked).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::pull_requests::opened;
    use meh_proto::event::{Archived, PrState};
    use std::sync::atomic::{AtomicBool, Ordering};

    #[tokio::test]
    async fn an_archived_thread_isnt_told_again_what_it_knows_of_its_pull_request() {
        let folder = meh_testing::Folder::new();
        let desk = crate::no_agents::desk(&folder);
        let thread = crate::desk::tests::with_a_thread(&desk, &folder).await;
        let looked = |as_of_ms, is| Known {
            is,
            as_of_ms,
            trouble: None,
        };
        desk.take_pr(thread, &looked(1, opened())).await.unwrap();
        desk.archive(thread, Archived::ByHand).await.unwrap();
        desk.worker().stop().await;

        desk.take_pr(thread, &looked(2, opened())).await.unwrap();
        let renamed = PrDetail {
            title: "Fix it for good".into(),
            ..opened()
        };
        let told = desk.take_pr(thread, &looked(3, renamed)).await;
        assert!(matches!(told, Err(WorkerError::Gone)), "{told:?}");
    }

    #[tokio::test]
    async fn what_a_thread_couldnt_save_doesnt_come_back_over_what_is_newer() {
        let folder = meh_testing::Folder::new();
        let desk = crate::no_agents::desk(&folder);
        let thread = crate::desk::tests::with_a_thread(&desk, &folder).await;
        let looked = |as_of_ms, state| Known {
            is: PrDetail { state, ..opened() },
            as_of_ms,
            trouble: None,
        };
        let state = || desk.known_pr(thread).unwrap().state;
        let takes = async |its| desk.take_pr(thread, &its).await;
        takes(looked(1, PrState::Open)).await.unwrap();

        let is_locked = Arc::new(AtomicBool::new(true));
        desk.worker().writes_find_it_locked(is_locked.clone());
        takes(looked(2, PrState::Closed)).await.unwrap_err();
        assert_eq!(state(), PrState::Open);
        is_locked.store(false, Ordering::SeqCst);
        takes(looked(3, PrState::Open)).await.unwrap();
        desk.worker().writes_again().await;
        assert_eq!(state(), PrState::Open);
    }
}
