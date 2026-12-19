use super::{
    Core, Gateway, GatewayError, Keep, Result, adding,
    agents::leftover,
    ages, builds,
    components::github,
    connectors::tools,
    following::Wake,
    new_projects::may_say_the_remote_of,
    restarting::hold_whats_held,
    save::{Step, While},
    shared::devices::others_on_its_computer,
    together::reports,
};
use crate::{log_error, now_ms};
use meh_link::{
    api::{KnownProject, Listed, News, Report, ThreadCommand, ThreadNews, WorkerInfo, order},
    shared::Profile,
};
use meh_proto::{
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    quota::Reading,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct Brought {
    projects: BTreeMap<ProjectId, KnownProject>,
    profiles: BTreeMap<ProfileId, Profile>,
    used: BTreeSet<ProfileId>,
}

#[derive(Default)]
struct WentWrong(Option<GatewayError>);

impl WentWrong {
    fn unless(&mut self, done: Result<()>) {
        if let Err(error) = done {
            self.0.get_or_insert(error);
        }
    }

    fn or_not(self) -> Result<()> {
        self.0.map_or(Ok(()), Err)
    }
}

impl Core {
    fn deleted_on_its_computer(&self, worker: DeviceId) -> Result<BTreeSet<ThreadId>> {
        let mut deleted = BTreeSet::new();
        for one in others_on_its_computer(&self.index, worker) {
            deleted.extend(self.store.deletions(one)?);
        }
        deleted.extend(self.store.deletions(worker)?);
        Ok(deleted)
    }

    fn deletes(&mut self, on: DeviceId, thread: ThreadId) {
        let command = ThreadCommand::Delete.into();
        let _ = self.send(on, None, order::Thread { thread, command });
    }
}

impl Gateway {
    pub(super) fn is_deleted_elsewhere_too(
        &self,
        core: &mut Core,
        thread: ThreadId,
        worker: DeviceId,
    ) -> Result<()> {
        let have_it = core.copies.of(thread).map(|its| its.worker);
        let listed = core.index.threads.get(&thread).map(|its| its.worker);
        let have_it: BTreeSet<_> = have_it.chain(listed).filter(|on| *on != worker).collect();
        let mut may_have_it = others_on_its_computer(&core.index, worker);
        may_have_it.extend(&have_it);
        core.store.delete_there(thread, &may_have_it)?;
        if listed.is_some_and(|on| on != worker) {
            self.forget(core, thread)?;
        }
        for on in have_it {
            core.copies.isnt_there(thread, on);
            core.deletes(on, thread);
        }
        Ok(())
    }

    pub(super) fn take(&self, core: &mut Core, worker: DeviceId, report: Report) -> Result<()> {
        let owns = |core: &Core, thread: ThreadId| {
            core.index
                .threads
                .get(&thread)
                .is_none_or(|listed| listed.worker == worker)
        };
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
                let mut went_wrong = WentWrong::default();
                let gone =
                    core.index.threads.iter().filter(|(id, listed)| {
                        listed.worker == worker && !threads.contains_key(id)
                    });
                let gone: Vec<_> = gone.map(|(id, _)| *id).collect();
                for thread in gone {
                    went_wrong.unless(self.is_gone_from(core, thread, worker));
                }
                for thread in core.store.deletions(worker)? {
                    if !threads.contains_key(&thread) {
                        went_wrong.unless(core.store.deleted(thread, worker).map_err(Into::into));
                    }
                }
                let deleted = core.deleted_on_its_computer(worker)?;
                let mut copies = BTreeMap::new();
                for (thread, (project, summary)) in threads {
                    let listed = Listed {
                        worker,
                        project,
                        summary,
                    };
                    if !owns(core, thread) {
                        copies.insert(thread, listed);
                    } else if deleted.contains(&thread) {
                        core.store.delete_there(thread, &[worker])?;
                        core.deletes(worker, thread);
                    } else {
                        went_wrong.unless(self.list(core, thread, listed));
                    }
                }
                core.copies.are_only(worker, copies);
                let watched = core.watches.keys().copied().filter(|id| {
                    core.index
                        .threads
                        .get(id)
                        .is_some_and(|listed| listed.worker == worker)
                });
                for thread in watched.collect::<Vec<_>>() {
                    let _ = core.send(
                        worker,
                        None,
                        order::Watch {
                            thread,
                            watch: true,
                        },
                    );
                }
                self.archive_along(core, |_, child| child.worker == worker);
                github::catch_up(&mut core.view(), worker);
                self.wake(core, worker, &Wake::Back);
                self.said_what_it_has(core, worker);
                went_wrong.or_not()?;
            }
            Report::Info { info } => {
                self.said_of_itself(core, worker, info, Brought::default(), Keep::Soon)?;
                self.said_what_it_has(core, worker);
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
                let listed = Listed {
                    worker,
                    project,
                    summary: *summary,
                };
                let is_new = !core.index.threads.contains_key(&thread);
                if !owns(core, thread) {
                    core.copies.is_there(thread, listed);
                } else if is_new && core.deleted_on_its_computer(worker)?.contains(&thread) {
                    core.store.delete_there(thread, &[worker])?;
                    core.deletes(worker, thread);
                } else {
                    self.list(core, thread, listed)?;
                }
            }
            Report::ThreadGone { thread } => {
                core.store.deleted(thread, worker)?;
                core.copies.isnt_there(thread, worker);
                if owns(core, thread) {
                    self.forget(core, thread)?;
                }
            }
            Report::Event { thread, event } if owns(core, thread) => {
                if let Some(watched) = core.watches.get(&thread) {
                    let _ = watched.wake.send(Wake::News(ThreadNews::Event { event }));
                }
            }
            Report::Live { thread, live } if owns(core, thread) => {
                if let Some(watched) = core.watches.get(&thread) {
                    let _ = watched.wake.send(Wake::News(ThreadNews::Live { live }));
                }
            }
            Report::Quota { profile, readings } => self.quota(core, profile, readings),
            Report::Models { models } => {
                let saved = reports::models(core, worker, models, now_ms());
                log_error("couldn't save which models a device has", saved);
            }
            Report::Ask { ask, what } => {
                let gateway = self.clone();
                tokio::spawn(async move {
                    let result = gateway.answer(worker, what).await;
                    let _ = gateway
                        .core()
                        .send(worker, None, order::Answered { ask, result });
                });
            }
            Report::Terminal { terminal, chunk } => {
                if let Some(watchers) = core.terminals.get(&terminal) {
                    let _ = watchers.send(chunk);
                }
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
        reports::is_followed(&mut core.view());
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
        let is_new = !step.index().workers.contains_key(&worker);
        let devices = &step.settings().devices;
        let has_no_group = devices.get(&worker).is_none_or(|its| its.group.is_none());
        let brings_its_history = (is_new && has_no_group) || worker == self.0.own;
        let brought_later = adding::take_in(step, worker, brings_its_history, brought.projects)?;
        reports::cleaned(step, &mut info);
        tools::nobody_looked_in_the_future(step, worker, &mut info);
        leftover::heard(step, worker, &info)?;
        hold_whats_held(step, worker, &info)?;
        builds::heard(step, worker, &info)?;
        ages::is_current(step, worker, &info.update.release, step.now_ms())?;
        for (id, remote) in &info.projects.remotes {
            let project = step.settings().projects.get(id);
            let has_none = project.is_some_and(|its| its.remote.is_none() && !its.is_for_chats);
            if has_none
                && !brought_later.contains(id)
                && may_say_the_remote_of(step, worker, *id)
                && !self.is_only_for_others(step.settings(), worker, remote)
            {
                step.edit(|state| {
                    if let Some(project) = state.projects.get_mut(id) {
                        project.remote = Some(remote.clone());
                    }
                    Ok(())
                })?;
            }
        }
        adding::take_in_profiles(step, worker, brought.profiles, &brought.used)?;
        reports::worker_is(step, worker, info)
    }

    pub(super) fn list(&self, core: &mut Core, thread: ThreadId, mut listed: Listed) -> Result<()> {
        core.show_if_held(thread, &mut listed);
        if core.index.threads.get(&thread) == Some(&listed) {
            return Ok(());
        }
        core.store.put_thread(thread, &listed)?;
        let archived = |listed: &Listed| listed.summary.archived.is_some();
        let is = archived(&listed);
        let before = core.index.threads.get(&thread).cloned();
        let was = before.as_ref().is_some_and(archived);
        let now = listed.summary.clone();
        core.index.show(News::Thread {
            thread,
            listed: Box::new(listed),
        });
        let before = before.as_ref().map(|before| &before.summary);
        github::thread_changed(&mut core.view(), before, Some(&now));
        self.thread_changed(core, thread, before)?;
        if is && !was {
            self.archive_along(core, |parent, _| parent == thread);
        }
        Ok(())
    }

    fn archive_along(&self, core: &mut Core, among: impl Fn(ThreadId, &Listed) -> bool) {
        let threads = &core.index.threads;
        let due = threads.iter().filter_map(|(id, child)| {
            let above = child.summary.parent?;
            let parent = threads.get(&above)?;
            let before = child.summary.last_active_ms <= parent.summary.archived_at_ms?;
            let left = parent.worker != child.worker && child.summary.archived.is_none();
            (before && left && among(above, child)).then_some((child.worker, *id))
        });
        for (worker, thread) in due.collect::<Vec<_>>() {
            let _ = core.send(worker, None, order::ArchiveWithParent { thread });
        }
    }

    fn is_gone_from(&self, core: &mut Core, thread: ThreadId, worker: DeviceId) -> Result<()> {
        let elsewhere = |its: &&Listed| its.worker != worker;
        let Some(its) = core.copies.of(thread).find(elsewhere).cloned() else {
            return self.forget(core, thread);
        };
        core.copies.isnt_there(thread, its.worker);
        self.list(core, thread, its)
    }

    fn forget(&self, core: &mut Core, thread: ThreadId) -> Result<()> {
        core.store.remove_thread(thread)?;
        self.unlist(core, thread);
        Ok(())
    }

    pub(super) fn unlist(&self, core: &mut Core, thread: ThreadId) {
        self.forget_notifications(core, thread);
        if let Some(watched) = core.watches.get(&thread) {
            let _ = watched.wake.send(Wake::News(ThreadNews::Gone));
        }
        let before = core.index.threads.get(&thread).cloned();
        core.index.show(News::ThreadGone { thread });
        let before = before.as_ref().map(|before| &before.summary);
        github::thread_changed(&mut core.view(), before, None);
    }

    fn quota(&self, core: &mut Core, profile: ProfileId, readings: Vec<Reading>) {
        log_error(
            "couldn't keep a usage reading",
            core.parts.usage.read(profile, &readings),
        );
        let mut held = core.index.quotas.get(&profile).cloned().unwrap_or_default();
        for new in readings {
            match held
                .iter_mut()
                .find(|r| r.limit == new.limit && r.window == new.window)
            {
                Some(old) if old.as_of_ms > new.as_of_ms => {}
                Some(old) => *old = new,
                None => held.push(new),
            }
        }
        let readings = held;
        if let Err(error) = core.store.put_quota(profile, &readings) {
            meh_telemetry::report!(error, "couldn't save a quota");
        }
        core.index.show(News::Quota { profile, readings });
    }
}

#[cfg(test)]
mod tests;
