use crate::{
    gateway_client::GatewayClient,
    git_proxy::{GitProxy, ProxyUse},
    install::Asks,
    local_device::{LocalDevice, NO_GATEWAY},
    repository::Toward,
    search_path,
    worker::WorkerError,
};
use meh_daemon_common::formatting::error_string;
use meh_link::{
    api::{HeardPr, worker_rpc},
    rpc::RpcError,
    shared::GITHUB_IS_OFF,
};
use meh_proto::{
    cached::Cached,
    event::PullRequest,
    id::{ThreadId, WaitId},
    pr::{NewPr, PrChange, PrDetail, PrId},
    thread::Summary,
};
use meh_thread::{ExternalUpdate, Looked, PrSnapshot, clock_stepped_back, is_known};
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opened {
    Now,
    Before,
}

pub(super) type AllHeard = HashMap<(ThreadId, String), Heard>;

struct News<'a> {
    pr: &'a Cached<PrDetail>,
    looked_for: Option<&'a Vec<WaitId>>,
}

fn key(thread: ThreadId, pr: &PrDetail) -> (ThreadId, String) {
    (thread, pr.lasting_name().into_owned())
}

pub(super) fn open_from<'a>(its: &'a [PrDetail], branch: &str) -> Option<&'a PrDetail> {
    let mut its = its.iter();
    its.find(|pr| pr.is_open() && pr.branch == branch)
}

impl LocalDevice {
    pub fn known_prs(&self, thread: ThreadId) -> Vec<PrDetail> {
        let its = self.worker().pull_requests(thread).unwrap_or_default();
        its.into_iter().map(|its| its.known).collect()
    }

    pub fn known_pr(&self, thread: ThreadId, pr: &PullRequest) -> Option<PrDetail> {
        let mut its = self.known_prs(thread).into_iter();
        its.find(|its| its.short().is_the_same_as(pr))
    }

    pub async fn pr_at_hand(&self, thread: ThreadId) -> Result<Option<PullRequest>, RpcError> {
        let summary = self.worker().summary(thread).map_err(error_string)?;
        if let Some(only) = summary.works_on() {
            return Ok(Some(only.clone()));
        }
        let branch = self.checked_out_branch(thread).await;
        let its = branch.and_then(|branch| self.open_pr_from(thread, &branch));
        Ok(its.map(|its| its.short()).or(summary.pr))
    }

    pub(super) async fn checked_out_branch(&self, thread: ThreadId) -> Option<String> {
        let habitat = self.worker().habitat(thread).ok()?;
        habitat.checked_out().await.ok().flatten()?.1
    }

    pub(super) fn open_pr_from(&self, thread: ThreadId, branch: &str) -> Option<PrDetail> {
        let its = self.known_prs(thread);
        open_from(&its, branch).cloned()
    }

    pub fn repository_of(&self, thread: ThreadId) -> Option<String> {
        let project = self.worker().project(thread).ok()?;
        self.state().projects.get(&project)?.on_github()
    }

    pub fn uses_github(&self) -> Result<(), RpcError> {
        match self.state().github_is_off() {
            true => Err(GITHUB_IS_OFF.into()),
            false => Ok(()),
        }
    }

    pub fn gateway_client(&self) -> Option<GatewayClient> {
        self.0.gateway_client.lock().unwrap().clone()
    }

    pub fn asks_for_agents(&self) -> Asks {
        let local_device = Arc::downgrade(&self.0);
        Box::new(move |asked| {
            let gateway_client = local_device
                .upgrade()
                .and_then(|local_device| LocalDevice(local_device).gateway_client());
            Box::pin(async move { gateway_client.ok_or(NO_GATEWAY)?.agent_file(asked).await })
        })
    }

    pub fn set_gateway_client(&self, gateway_client: GatewayClient) {
        *self.0.gateway_client.lock().unwrap() = Some(gateway_client);
    }

    pub(super) async fn git_proxy(
        &self,
        folder: &Path,
        toward: Toward,
        used: ProxyUse,
    ) -> Option<GitProxy> {
        search_path::first().await;
        GitProxy::start(self.gateway_client()?, folder, toward, used).await
    }

    pub async fn open_pr(
        &self,
        thread: ThreadId,
        title: &str,
        body: &str,
        draft: bool,
    ) -> Result<(PrDetail, Opened), RpcError> {
        self.open_pr_for_tool(thread, Some(title), Some(body), draft)
            .await
    }

    pub async fn open_pr_for_tool(
        &self,
        thread: ThreadId,
        title: Option<&str>,
        body: Option<&str>,
        draft: bool,
    ) -> Result<(PrDetail, Opened), RpcError> {
        self.uses_github()?;
        let has_creation_args = title.is_some_and(|t| !t.trim().is_empty()) && body.is_some();
        if !has_creation_args {
            let cached = match self.checked_out_branch(thread).await {
                Some(branch) => self.open_pr_from(thread, &branch),
                None => None,
            };
            let Some(known) = cached else {
                return Err("title and body are required when opening a new pull request".into());
            };
            let id = known.id().ok_or("this thread has no pull request")?;
            let live = self.pr_at_most(thread, id, Duration::ZERO).await?;
            if let Some(trouble) = live.trouble {
                let number = live.is.number;
                return Err(format!(
                    "meh can't tell if #{number} is still open before pushing: {trouble}. Pass \
                     title and body or try again later."
                )
                .into());
            }
            if !live.is.is_open() {
                let number = live.is.number;
                return Err(format!(
                    "#{number} is no longer open; pass title and body to open a new pull request"
                )
                .into());
            }
        }
        let habitat = self.worker().habitat(thread).map_err(error_string)?;
        let pushed = habitat
            .push(self.gateway_client())
            .await
            .map_err(error_string)?;
        for repository in pushed.without_the_gateway {
            self.tells_of_a_push(thread, repository, pushed.branch.clone());
        }
        if let Some(known) = self.open_pr_from(thread, &pushed.branch) {
            let id = known.id().ok_or("this thread has no pull request")?;
            let known = self.pr_at_most(thread, id, Duration::ZERO).await?;
            if let Some(trouble) = known.trouble {
                let number = known.is.number;
                return Err(format!(
                    "Your commits were pushed, but meh can't tell if #{number} is still open: \
                     {trouble}. Call pr_open again later."
                )
                .into());
            }
            if known.is.is_open() {
                return Ok((known.is, Opened::Before));
            }
            if !has_creation_args {
                let number = known.is.number;
                return Err(format!(
                    "Your commits were pushed, but #{number} is no longer open; call pr_open with \
                     title and body to open a new pull request."
                )
                .into());
            }
        }
        let (Some(title), Some(body)) = (title.filter(|t| !t.trim().is_empty()), body) else {
            return Err(
                "Your commits were pushed, but title and body are required to open a new pull \
                 request."
                    .into(),
            );
        };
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
        let opened = self.ask(worker_rpc::OpenPr { new }).await?;
        self.take_pr(thread, &opened).await.map_err(error_string)?;
        Ok((opened.is, Opened::Now))
    }

    fn tells_of_a_push(&self, thread: ThreadId, repository: String, branch: String) {
        let its = self.clone();
        let pushed = worker_rpc::Pushed {
            thread,
            repository,
            branch,
        };
        tokio::spawn(async move {
            if let Err(error) = its.ask(pushed).await {
                tracing::warn!("exception.message" = %error, "the gateway didn't log a push");
            }
        });
    }

    pub async fn read_pr(&self, thread: ThreadId, pr: PrId) -> Result<Cached<PrDetail>, RpcError> {
        self.pr_at_most(thread, pr, RECENT).await
    }

    pub async fn pr_at_most(
        &self,
        thread: ThreadId,
        pr: PrId,
        old: Duration,
    ) -> Result<Cached<PrDetail>, RpcError> {
        self.uses_github()?;
        let at_most_ms = old.as_millis() as u64;
        let known = self.ask(worker_rpc::Pr { pr, at_most_ms }).await?;
        self.take_pr(thread, &known).await.map_err(error_string)?;
        Ok(known)
    }

    pub async fn change_pr(
        &self,
        thread: ThreadId,
        pr: PrId,
        change: PrChange,
    ) -> Result<PrDetail, RpcError> {
        self.uses_github()?;
        let known = self.ask(worker_rpc::ChangePr { pr, change }).await?;
        self.take_pr(thread, &known).await.map_err(error_string)?;
        Ok(known.is)
    }

    pub async fn take_prs(&self, each: &[HeardPr]) -> Result<(), WorkerError> {
        let mut told = Ok(());
        let mut of_each = BTreeMap::<ThreadId, Vec<News<'_>>>::new();
        for HeardPr { pr, looked_for } in each {
            let number = pr.is.number;
            for (thread, summary) in self.worker().look_up(|reads| reads.with_pr(number))? {
                if self.is_its_own(thread, &summary, &pr.is)? {
                    let looked_for = looked_for.get(&thread);
                    let news = News { pr, looked_for };
                    of_each.entry(thread).or_default().push(news);
                }
            }
        }
        for (thread, news) in of_each {
            let mut heard = self.0.heard_prs.lock().await;
            told = told.and(self.hears(&mut heard, thread, &news).await);
        }
        told
    }

    fn is_its_own(
        &self,
        thread: ThreadId,
        summary: &Summary,
        pr: &PrDetail,
    ) -> Result<bool, WorkerError> {
        let known = self.worker().pull_requests(thread)?;
        let id = pr.id();
        Ok(known.iter().any(|its| its.known.is_the_same_as(pr))
            || (id.is_some() && summary.pull_requests().any(|its| its.id() == id)))
    }

    pub async fn take_pr(
        &self,
        thread: ThreadId,
        pr: &Cached<PrDetail>,
    ) -> Result<(), WorkerError> {
        let mut heard = self.0.heard_prs.lock().await;
        let news = News {
            pr,
            looked_for: None,
        };
        self.hears(&mut heard, thread, &[news]).await
    }

    async fn hears(
        &self,
        heard: &mut AllHeard,
        thread: ThreadId,
        news: &[News<'_>],
    ) -> Result<(), WorkerError> {
        let its = self.worker().pull_requests(thread)?;
        let summary = self.worker().summary(thread)?;
        let mut seen = vec![];
        for News { pr, looked_for } in news {
            let known = its.iter().find(|its| its.known.is_the_same_as(&pr.is));
            let last = heard.entry(key(thread, &pr.is)).or_default();
            let is_newer =
                pr.as_of_ms >= last.as_of_ms || clock_stepped_back(pr.as_of_ms, last.as_of_ms);
            if is_newer {
                last.as_of_ms = pr.as_of_ms;
            }
            let is_news = !is_known(&pr.is, known, &summary);
            let is_to_tell = is_news || last.may_be_unsaved || !summary.waits.is_empty();
            let now = if is_newer && is_to_tell {
                &pr.is
            } else if let (Some(_), Some(known)) = (looked_for, known) {
                &known.known
            } else {
                continue;
            };
            let outdated = self.worker().outdated(thread, now).await?;
            let looked = looked_for.map(|waits| Looked {
                at_ms: pr.as_of_ms,
                waits: waits.clone(),
            });
            seen.push(PrSnapshot {
                pr: Box::new(now.clone()),
                outdated,
                at_ms: Some(pr.as_of_ms),
                looked,
            });
        }
        if seen.is_empty() {
            return Ok(());
        }
        let keys: Vec<_> = seen.iter().map(|seen| key(thread, &seen.pr)).collect();
        for key in &keys {
            heard.entry(key.clone()).or_default().may_be_unsaved = true;
        }
        self.worker()
            .know(thread, ExternalUpdate::PullRequests(seen))
            .await?;
        for key in keys {
            heard.entry(key).or_default().may_be_unsaved = false;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::simulation::pull_requests::sample_open_pr;
    use meh_proto::event::{Archived, PrState};
    use std::sync::atomic::{AtomicBool, Ordering};

    #[tokio::test]
    async fn an_archived_thread_isnt_told_again_what_it_knows_of_its_pull_request() {
        let folder = meh_testing::TestDir::new();
        let local_device = crate::test_worker::local_device(&folder);
        let thread = crate::local_device::tests::with_a_thread(&local_device, &folder).await;
        let looked = |as_of_ms, is| Cached {
            is,
            as_of_ms,
            trouble: None,
        };
        local_device
            .take_pr(thread, &looked(1, sample_open_pr()))
            .await
            .unwrap();
        local_device
            .archive(thread, Archived::ByHand)
            .await
            .unwrap();
        local_device.worker().stop().await;

        local_device
            .take_pr(thread, &looked(2, sample_open_pr()))
            .await
            .unwrap();
        let renamed = PrDetail {
            title: "Fix it for good".into(),
            ..sample_open_pr()
        };
        let told = local_device.take_pr(thread, &looked(3, renamed)).await;
        assert!(matches!(told, Err(WorkerError::Gone)), "{told:?}");
    }

    #[tokio::test]
    async fn a_look_that_comes_late_is_left_out_but_not_what_comes_once_a_clock_was_set_back() {
        let folder = meh_testing::TestDir::new();
        let local_device = crate::test_worker::local_device(&folder);
        let thread = crate::local_device::tests::with_a_thread(&local_device, &folder).await;
        let minute = 60_000;
        for (as_of_ms, state, is) in [
            (100 * minute, PrState::Open, PrState::Open),
            (99 * minute, PrState::Closed, PrState::Open),
            (10 * minute, PrState::Closed, PrState::Closed),
            (11 * minute, PrState::Open, PrState::Open),
        ] {
            let looked = Cached {
                is: PrDetail {
                    state,
                    ..sample_open_pr()
                },
                as_of_ms,
                trouble: None,
            };
            local_device.take_pr(thread, &looked).await.unwrap();
            assert_eq!(local_device.known_prs(thread)[0].state, is, "{as_of_ms}");
        }
    }

    #[tokio::test]
    async fn newer_news_of_several_never_leaves_older_news_of_one_behind_it() {
        let folder = meh_testing::TestDir::new();
        let local_device = crate::test_worker::local_device(&folder);
        let thread = crate::local_device::tests::with_a_thread(&local_device, &folder).await;
        let of = |number, as_of_ms, state| Cached {
            is: PrDetail {
                number,
                url: format!("https://github.com/acme/api/pull/{number}"),
                state,
                ..sample_open_pr()
            },
            as_of_ms,
            trouble: None,
        };
        for number in [1, 2] {
            let pr = of(number, 1, PrState::Open);
            local_device.take_pr(thread, &pr).await.unwrap();
        }
        let is_locked = Arc::new(AtomicBool::new(true));
        local_device
            .worker()
            .writes_find_it_locked(is_locked.clone());
        for number in [1, 2] {
            let pr = of(number, 2, PrState::Closed);
            local_device.take_pr(thread, &pr).await.unwrap_err();
        }
        let both = [1, 2].map(|number| HeardPr {
            pr: Box::new(of(number, 3, PrState::Open)),
            looked_for: BTreeMap::new(),
        });
        local_device.take_prs(&both).await.unwrap();
        is_locked.store(false, Ordering::SeqCst);
        local_device.worker().writes_again().await;
        let is_open = |pr: &PrDetail| pr.state == PrState::Open;
        assert!(local_device.known_prs(thread).iter().all(is_open));
        let summary = local_device.worker().summary(thread).unwrap();
        assert_eq!(summary.open_pull_requests().count(), 2);
    }

    #[tokio::test]
    async fn what_a_thread_couldnt_save_doesnt_come_back_over_what_is_newer() {
        let folder = meh_testing::TestDir::new();
        let local_device = crate::test_worker::local_device(&folder);
        let thread = crate::local_device::tests::with_a_thread(&local_device, &folder).await;
        let looked = |as_of_ms, state| Cached {
            is: PrDetail {
                state,
                ..sample_open_pr()
            },
            as_of_ms,
            trouble: None,
        };
        let state = || local_device.known_prs(thread)[0].state;
        let takes = async |its| local_device.take_pr(thread, &its).await;
        takes(looked(1, PrState::Open)).await.unwrap();

        let is_locked = Arc::new(AtomicBool::new(true));
        local_device
            .worker()
            .writes_find_it_locked(is_locked.clone());
        takes(looked(2, PrState::Closed)).await.unwrap_err();
        assert_eq!(state(), PrState::Open);
        is_locked.store(false, Ordering::SeqCst);
        takes(looked(3, PrState::Open)).await.unwrap();
        local_device.worker().writes_again().await;
        assert_eq!(state(), PrState::Open);
    }
}
