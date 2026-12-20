use super::{Gateway, GatewayError, components::github, together::reports};
use meh_link::{
    answer::{Answer, Failure, FailureKind, answer, answer_now, fine, written},
    api::{
        Ask, Index, Listed, UsableProfile, What,
        agents::{self, EVERY_DEVICE_TAKES, Has, Offered, has},
        ask::{self, KnownComputer, KnownThread},
        order,
    },
    pairing::DeviceKind,
    place::{self, Computer},
    search::Searched,
    shared::Where,
};
use meh_proto::{
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    profile::Model,
};
use std::{collections::BTreeMap, time::Duration};

fn usable_models(
    index: &Index,
    asker: DeviceId,
    project: ProjectId,
    profile: ProfileId,
) -> Vec<Model> {
    let offered = agents::offered(index, project, profile, &Where::Anywhere);
    if offered.is_empty() {
        return vec![whatever_the_agent_picks()];
    }
    let is_there = |its: &Offered| has(index, asker, profile, &its.model.id) != Has::No;
    let first = agents::first_choice(&offered, is_there).map(|its| its.model.id.clone());
    let marked = |its: Offered| Model {
        is_default: first.as_ref() == Some(&its.model.id),
        ..its.model
    };
    offered.into_iter().map(marked).collect()
}

fn whatever_the_agent_picks() -> Model {
    Model {
        id: EVERY_DEVICE_TAKES.to_owned(),
        name: EVERY_DEVICE_TAKES.to_owned(),
        description: String::new(),
        efforts: vec![],
        default_effort: None,
        is_default: true,
        is_older: false,
    }
}

impl Gateway {
    pub(super) async fn answer(&self, worker: DeviceId, what: Ask) -> Answer {
        self.may_ask(worker, &what)?;
        match what {
            Ask::Computers(computers) => {
                answer_now(computers, |its| fine(self.known_computers(its.project)))
            }
            Ask::Profiles(profiles) => answer_now(profiles, |its| {
                fine(self.profiles(worker, its.project, its.only))
            }),
            Ask::Threads(threads) => {
                answer_now(threads, |its| fine(self.known_threads(its.project)))
            }
            Ask::Start(start) => {
                answer(start, async |its: ask::Start| {
                    let ask::Start {
                        start,
                        from,
                        parcel,
                    } = its;
                    let did = format!("started subthread {}", start.id);
                    self.note(&self.core(), worker, &did, false);
                    self.begin(None, *start, Some(from), parcel).await
                })
                .await
            }
            Ask::Thread(ask::Thread {
                thread,
                command,
                parcel,
            }) => {
                let worker = self.worker_of(thread)?;
                Ok(self
                    .pass_to_thread(worker, None, thread, command.into(), parcel)
                    .await?)
            }
            Ask::Describe(describe) => self.relay_to_thread(describe.thread, describe).await,
            Ask::Commits(commits) => self.relay_to_thread(commits.thread, commits).await,
            Ask::ParcelPart(part) => self.relay_to_thread(part.thread, part).await,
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
                    github::change(self, worker, &its.pr, its.change).await
                })
                .await
            }
            Ask::GitHubToken(token) => answer_now(token, |_| fine(())),
            Ask::TurnsUsed(used) => answer_now(used, |its| {
                let book = self.core().parts.usage.clone();
                let had = book.take(worker, &its.ledger, &its.turns);
                had.map_err(|error| Failure::from(GatewayError::from(error)))
            }),
            Ask::Measured(measured) => answer_now(measured, |its| {
                self.with(|core| reports::has_measured(core, worker, &its))
                    .map_err(Failure::from)
            }),
        }
    }

    fn profiles(
        &self,
        asker: DeviceId,
        project: ProjectId,
        only: Option<ProfileId>,
    ) -> Vec<UsableProfile> {
        let core = self.core();
        let all = place::profiles(&core.index, project).into_iter();
        let all = all.filter(|(id, _)| only.is_none_or(|only| only == *id));
        let usable = |(id, devices): (ProfileId, Vec<DeviceId>)| {
            let profile = &core.index.state.profiles[&id];
            let models = usable_models(&core.index, asker, project, id);
            let nobody_said = "no device it's signed in on has listed its models yet";
            let has_said = core.index.models.contains_key(&id);
            let no_models_because = (!has_said).then(|| nobody_said.to_owned());
            UsableProfile {
                id,
                name: profile.name.clone(),
                harness: profile.harness,
                devices: devices.iter().map(|its| core.device_name(*its)).collect(),
                no_models_because,
                models,
            }
        };
        all.map(usable).collect()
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
            takes_files: core.takes_files(its.id),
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
            let branch = worker.and_then(|its| its.threads.branches.get(id)).cloned();
            let known = KnownThread {
                listed: listed.clone(),
                branch,
                hears_once: worker.is_some_and(|its| its.threads.hears_once),
            };
            (*id, known)
        };
        its.map(known).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::agents::ModelsOf;

    #[test]
    fn an_agents_default_is_a_model_that_its_own_device_has() {
        let mut index = Index::default();
        let (project, profile) = (ProjectId::made_at(1), ProfileId::made_at(1));
        let [laptop, gpu, older] = [1, 2, 3].map(DeviceId::made_at);
        let defaults = |index: &Index, asker| {
            let models = usable_models(index, asker, project, profile);
            let defaults = models.into_iter().filter(|its| its.is_default);
            defaults.map(|its| its.id).collect::<Vec<_>>()
        };
        assert_eq!(defaults(&index, gpu), ["default"], "nobody said any");
        let model = |id: &str, only_on| Offered {
            model: Model {
                id: id.into(),
                is_default: id == "big-2",
                ..whatever_the_agent_picks()
            },
            only_on,
        };
        let newest = model("big-2", Some([laptop].into()));
        let models = ModelsOf {
            said_by: [laptop, gpu].into(),
            all: vec![newest, model("big-1", None)],
        };
        index.models.insert(profile, models);
        assert_eq!(defaults(&index, laptop), ["big-2"]);
        assert_eq!(defaults(&index, gpu), ["big-1"]);
        assert_eq!(defaults(&index, older), ["big-2"], "it may have it");
    }
}
