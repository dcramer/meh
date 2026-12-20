use super::{
    Core, Gateway, Keep, Result, ages, builds,
    components::{
        projects::{self, Reported},
        threads,
    },
    connectors::tools,
    save::{Step, While},
    together::{
        for_agents, reports,
        threads::{happened, is_gone, says, says_hello},
    },
};
use crate::{log_error, now_ms};
use meh_link::{
    api::{KnownProject, Listed, News, Report, ThreadNews, WorkerInfo, order},
    shared::Profile,
};
use meh_proto::id::{DeviceId, ProfileId, ProjectId};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct Brought {
    projects: BTreeMap<ProjectId, KnownProject>,
    profiles: BTreeMap<ProfileId, Profile>,
    used: BTreeSet<ProfileId>,
}

impl Gateway {
    pub(super) fn take(&self, core: &mut Core, worker: DeviceId, report: Report) -> Result<()> {
        match report {
            Report::Hello {
                info,
                threads,
                projects,
                profiles,
            } => {
                let used = threads.values().map(|(_, summary)| summary.profile);
                let brought = Brought {
                    projects,
                    used: used.collect(),
                    profiles,
                };
                self.said_of_itself(core, worker, info, brought, Keep::ForSure)?;
                says_hello(core, worker, threads)?;
            }
            Report::Info { info } => {
                self.said_of_itself(core, worker, info, Brought::default(), Keep::Soon)?;
            }
            Report::Load { load } => {
                core.index.show(News::Load { worker, load });
            }
            Report::Answer { order, result } => {
                let link = core.links.get_mut(worker);
                if let Some(reply) = link.and_then(|link| link.pending.remove(&order)) {
                    let _ = reply.send(result);
                }
            }
            Report::Thread {
                thread,
                project,
                summary,
            } => {
                says(core, thread, Listed::new(worker, project, *summary))?;
            }
            Report::ThreadGone { thread } => {
                is_gone(core, worker, thread)?;
            }
            Report::Event { thread, event } => {
                happened(core, worker, thread, ThreadNews::Event { event });
            }
            Report::Live { thread, live } => {
                happened(core, worker, thread, ThreadNews::Live { live });
            }
            Report::Quota { profile, readings } => {
                let saved = reports::quota(core, profile, readings);
                log_error("couldn't save how much of a limit was used", saved);
            }
            Report::Models { models } => {
                let saved = reports::models(core, worker, models, now_ms());
                log_error("couldn't save which models a device has", saved);
            }
            Report::Ask { ask, what } => {
                let gateway = self.clone();
                tokio::spawn(async move {
                    let result = for_agents::answers(&gateway, worker, what).await;
                    let _ = gateway
                        .core()
                        .send(worker, None, order::Answered { ask, result });
                });
            }
            Report::Terminal { terminal, chunk } => {
                threads::has_output(&core.view(), worker, &terminal, chunk);
            }
            _ => {}
        }
        Ok(())
    }

    fn said_of_itself(
        &self,
        core: &mut Core,
        worker: DeviceId,
        info: WorkerInfo,
        brought: Brought,
        keep: Keep,
    ) -> Result<()> {
        core.save(While::ItMoves, keep, |step| {
            self.take_in(step, worker, info, brought)
        })?;
        reports::is_followed(&mut core.view(), worker);
        self.0.builds_changed.notify_one();
        core.lend();
        self.ask_for_new_tools(core);
        Ok(())
    }

    fn take_in(
        &self,
        step: &mut Step,
        worker: DeviceId,
        mut info: WorkerInfo,
        brought: Brought,
    ) -> Result<()> {
        let reported = Reported {
            device: worker,
            is_new: !step.index().workers.contains_key(&worker),
            known: brought.projects,
            remotes: &info.projects.remotes,
        };
        let github = &self.0.github;
        projects::heard(step, reported, &|name| github.now_called(name))?;
        reports::cleaned(step, &mut info);
        tools::nobody_looked_in_the_future(step, worker, &mut info);
        builds::heard(step, worker, &info)?;
        ages::is_current(step, worker, &info.update.release, step.now_ms())?;
        reports::brings_profiles(step, worker, brought.profiles, &brought.used)?;
        reports::worker_is(step, worker, info)
    }
}

#[cfg(test)]
mod tests;
