use super::{Gateway, GatewayError};
use meh_link::{
    answer::{Answer, Failure, FailureKind, answer, answer_now, fine, written},
    api::{
        Ask, Listed, UsableProfile, What,
        ask::{self, KnownComputer, KnownThread},
        for_worker, order,
    },
    pairing::DeviceKind,
    place::{self, Computer},
    search::Searched,
};
use meh_proto::{
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    profile::Model,
};
use std::{collections::BTreeMap, time::Duration};

const MODELS_LIMIT: Duration = Duration::from_secs(30);

impl Gateway {
    pub(super) async fn answer(&self, worker: DeviceId, what: Ask) -> Answer {
        self.may_ask(worker, &what)?;
        match what {
            Ask::Computers(computers) => {
                answer_now(computers, |its| fine(self.known_computers(its.project)))
            }
            Ask::Profiles(profiles) => {
                answer(profiles, async |its| {
                    fine(self.profiles(worker, its.project, its.only).await)
                })
                .await
            }
            Ask::Threads(threads) => {
                answer_now(threads, |its| fine(self.known_threads(its.project)))
            }
            Ask::Start(start) => {
                answer(start, async |ask::Start { start, from }| {
                    let did = format!("started subthread {}", start.id);
                    self.note(&self.core(), worker, &did, false);
                    self.begin(None, *start, Some(from)).await
                })
                .await
            }
            Ask::Thread(ask::Thread { thread, command }) => {
                let worker = self.worker_of(thread)?;
                Ok(self
                    .pass_to_thread(worker, None, thread, command.into())
                    .await?)
            }
            Ask::Describe(describe) => self.relay_to_thread(describe.thread, describe).await,
            Ask::Commits(commits) => self.relay_to_thread(commits.thread, commits).await,
            Ask::Finished(finished) => self.pass_on_news(finished).await,
            Ask::Search(search) => {
                answer(search, async |its| {
                    let mut answers = self.search(None, &its.search);
                    let mut searched = Searched::default();
                    while let Some(results) = answers.recv().await {
                        searched.take(results);
                    }
                    fine(searched)
                })
                .await
            }
            Ask::Pr(pr) => {
                answer(pr, async |its| {
                    let at_most = Duration::from_millis(its.at_most_ms);
                    self.pr_for(worker, &its.pr, at_most).await
                })
                .await
            }
            Ask::OpenPr(open) => answer(open, |its| self.open_pr(worker, *its.new)).await,
            Ask::ChangePr(change) => {
                answer(change, async |its| {
                    self.change_pr(worker, &its.pr, its.change).await
                })
                .await
            }
            Ask::GitHubToken(token) => answer_now(token, |_| fine(())),
            Ask::TurnsUsed(used) => answer_now(used, |its| {
                let had = self.0.usage.take(worker, &its.ledger, &its.turns);
                had.map_err(|error| Failure::from(GatewayError::from(error)))
            }),
            Ask::ThreadUsed(its) => {
                answer_now(its, |its| self.used_by(its.thread).map_err(Failure::from))
            }
            Ask::Measured(measured) => answer_now(measured, |its| {
                self.take_measured(worker, &its).map_err(Failure::from)
            }),
        }
    }

    async fn profiles(
        &self,
        asker: DeviceId,
        project: ProjectId,
        only: Option<ProfileId>,
    ) -> Vec<UsableProfile> {
        let asked: Vec<_> = {
            let core = self.core();
            let all = place::profiles(&core.index, project).into_iter();
            let all = all.filter(|(id, _)| only.is_none_or(|only| only == *id));
            all.map(|(id, devices)| {
                let profile = &core.index.state.profiles[&id];
                let usable = UsableProfile {
                    id,
                    name: profile.name.clone(),
                    harness: profile.harness,
                    devices: devices.iter().map(|its| core.device_name(*its)).collect(),
                    models: vec![],
                    no_models_because: None,
                };
                let is_online = |its: &&DeviceId| core.index.workers[*its].online;
                let mut online = devices.iter().filter(is_online).copied();
                let first = online.clone().next();
                (usable, online.find(|its| *its == asker).or(first))
            })
            .collect()
        };
        let reading = asked.into_iter().map(|(mut usable, on)| {
            let gateway = self.clone();
            tokio::spawn(async move {
                match gateway.models(on, usable.id).await {
                    Ok(models) => usable.models = models,
                    Err(why) => usable.no_models_because = Some(why),
                }
                usable
            })
        });
        let mut all = vec![];
        for one in reading.collect::<Vec<_>>() {
            all.extend(one.await);
        }
        all
    }

    async fn models(
        &self,
        on: Option<DeviceId>,
        profile: ProfileId,
    ) -> std::result::Result<Vec<Model>, String> {
        let on = on.ok_or("every device it's signed in on is offline")?;
        let asked = self.ask_worker(None, on, for_worker::Models { profile });
        let asked = tokio::time::timeout(MODELS_LIMIT, asked).await;
        let slow = |_| GatewayError::TooSlow(self.core().device_name(on)).to_string();
        asked.map_err(slow)?.map_err(|error| error.to_string())
    }

    async fn pass_on_news(&self, news: order::Finished) -> Answer {
        let gives_up_when_told = news.finished.line.is_some();
        match self.relay_to_thread(news.finished.parent, news).await {
            Err(gone) if gone.kind == FailureKind::NoThread && !gives_up_when_told => {
                written::<order::Finished>(())
            }
            answer => answer,
        }
    }

    fn has_heard_from_all(&self) -> bool {
        let core = self.core();
        let mut devices = core.index.state.devices.iter();
        devices.all(|(id, device)| {
            device.kind != DeviceKind::Computer || core.index.workers.contains_key(id)
        })
    }

    async fn relay_to_thread(&self, thread: ThreadId, what: impl Into<What>) -> Answer {
        match self.worker_of(thread) {
            Ok(worker) => Ok(self.relay(worker, None, what).await?),
            Err(_) if !self.has_heard_from_all() => Err(Failure::new(
                FailureKind::Unreachable,
                "a device that may have that thread hasn't linked yet",
            )),
            Err(gone) => Err(gone.into()),
        }
    }

    fn known_computers(&self, project: ProjectId) -> Vec<KnownComputer> {
        let core = self.core();
        let gone = |id: DeviceId| core.index.workers.get(&id)?.gone_ms;
        let all = place::computers(&core.index, project).into_iter();
        let known = |its: Computer| KnownComputer {
            gone_ms: gone(its.id),
            its,
        };
        all.map(known).collect()
    }

    fn known_threads(&self, project: ProjectId) -> BTreeMap<ThreadId, KnownThread> {
        let core = self.core();
        let its = core.index.threads.iter();
        let its = its.filter(|(_, listed)| listed.project == project);
        let known = |(id, listed): (&ThreadId, &Listed)| {
            let worker = core.index.workers.get(&listed.worker);
            let branch = worker.and_then(|its| its.branches.get(id)).cloned();
            let listed = listed.clone();
            (*id, KnownThread { listed, branch })
        };
        its.map(known).collect()
    }
}
