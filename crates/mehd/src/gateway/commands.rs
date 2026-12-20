use super::{
    Core, Gateway, GatewayError, Keep, Result,
    components::{
        agents::{is_set_up_again, key_works, sets_up},
        github::note_click,
        notifications, threads,
    },
    following::PAGE,
    restarting::Relayed,
    save::While,
    shared::{
        access::Caller,
        api::{Relay, relayed, words_for},
    },
    store,
    together::threads::read_thread,
};
use crate::{desk::extensions::wanted_by, log_error, now_ms, worker::WorkerError};
use meh_link::{
    answer::{Failure, FailureKind, Request, read},
    api::{
        Commits, ForThread, Listed, StartThread, ThreadCommand, WorkerCommand, agents, family,
        for_worker, order,
        parcels::Parcel,
        threads::{ChooseModel, PinThread, RenameThread},
    },
    place,
    shared::Where,
};
use meh_proto::{
    event::{Archived, Event, EventKind},
    id::{DeviceId, MessageId, ThreadId},
};
use serde_json::Value;

pub(super) fn note_deleted(core: &mut Core, thread: ThreadId, on: DeviceId) -> Result<()> {
    core.save(While::ItMoves, Keep::ForSure, |step| {
        threads::is_deleted(step, thread, on)
    })
}

impl Core {
    pub(super) fn takes_files(&self, worker: DeviceId) -> bool {
        let its = self.index.workers.get(&worker);
        its.is_some_and(|its| its.threads.takes_files)
    }

    fn may_get(&self, worker: DeviceId, parcel: Option<&Parcel>) -> Result<()> {
        if parcel.is_none() || self.takes_files(worker) {
            return Ok(());
        }
        let why = format!(
            "{} needs an update before it can get files",
            self.device_name(worker)
        );
        Err(Failure::new(FailureKind::TooOld, why).into())
    }
}

fn didnt_start(core: &mut Core, thread: ThreadId) -> Result<()> {
    core.save(While::ItMoves, Keep::ForSure, |step| {
        threads::didnt_start(step, thread)
    })
}

impl Gateway {
    pub async fn start(&self, device: DeviceId, start: StartThread) -> Result<ThreadId> {
        self.audit(
            &mut self.core(),
            device,
            &format!("started thread {}", start.id),
            false,
        );
        let id = start.id;
        self.begin(Some(device), start, None, None).await?;
        Ok(id)
    }

    pub(super) async fn begin(
        &self,
        device: Option<DeviceId>,
        mut start: StartThread,
        from: Option<Commits>,
        parcel: Option<Parcel>,
    ) -> Result<DeviceId> {
        let id = start.id;
        let extension = match &start.on {
            Where::Tag { tag } => wanted_by(tag, &self.core().index.state),
            Where::Anywhere | Where::Computer { .. } => None,
        };
        let (worker, is_new) = self.place(&start)?;
        start.on = Where::Computer { id: worker };
        start.choice = agents::resolved(&self.core().index, worker, start.profile, start.choice);
        let may_get = self.core().may_get(worker, parcel.as_ref());
        let order = order::Start {
            start: Box::new(start),
            from,
            extension,
            parcel,
        };
        let Relayed {
            answer,
            may_have_arrived,
        } = match may_get {
            Ok(()) => {
                self.relay_once_its_back(worker, device, order, |_| true)
                    .await
            }
            Err(too_old) => Relayed {
                answer: Err(too_old),
                may_have_arrived: false,
            },
        };
        let mut core = self.core();
        let is_the_last = core.parts.threads.has_ended(id);
        let noted = match &answer {
            Err(GatewayError::Worker(why)) if why.kind == FailureKind::Gone => {
                note_deleted(&mut core, id, worker)
            }
            Err(GatewayError::Worker(_)) if is_the_last => didnt_start(&mut core, id),
            Err(_) if is_the_last && is_new && !may_have_arrived => didnt_start(&mut core, id),
            _ => Ok(()),
        };
        log_error("couldn't note that a thread didn't start", noted);
        drop(core);
        read::<order::Start>(answer?)?;
        Ok(worker)
    }

    fn place(&self, start: &StartThread) -> Result<(DeviceId, bool)> {
        let mut core = self.changing()?;
        let listed = core.index.threads.get(&start.id);
        let placed = match listed {
            Some(listed) => Some(listed.worker),
            None => core.parts.threads.placed_on(start.id)?,
        };
        let worker = match placed {
            Some(worker) => worker,
            None => {
                let picked = place::pick_or_wait_for_a_sign_in(
                    &core.index,
                    start.project,
                    start.profile,
                    Some(&start.choice.model),
                    &start.on,
                );
                let worker = picked.map_err(Failure::from)?;
                core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                    threads::goes_to(step, start.id, worker)
                })?;
                worker
            }
        };
        core.parts.threads.begins(start.id);
        Ok((worker, placed.is_none()))
    }

    pub async fn command(
        &self,
        device: DeviceId,
        thread: ThreadId,
        command: ForThread,
    ) -> Result<Value> {
        let caller = self.may_command(device, &command)?;
        let command = match command {
            ForThread::ThreadCommand(ThreadCommand::Choose { choice }) => {
                return threads::choose_model(self.clone(), caller, ChooseModel { thread, choice })
                    .await
                    .map(|()| Value::Null);
            }
            ForThread::ThreadCommand(ThreadCommand::Rename { title }) => {
                return self.done(caller, RenameThread { thread, title }).await;
            }
            ForThread::ThreadCommand(ThreadCommand::Pin { pinned }) => {
                return self.done(caller, PinThread { thread, pinned }).await;
            }
            command => command,
        };
        let worker = self.worker_of(thread)?;
        note_click(&mut self.core().view(), worker, thread, &command);
        match command {
            ForThread::ThreadCommand(ThreadCommand::Send { .. }) => {
                self.core().only_up_to_date(worker)?;
            }
            ForThread::ThreadCommand(ThreadCommand::Read { upto }) => {
                read_thread(self, &caller, thread, upto).await?;
                return Ok(Value::Null);
            }
            ForThread::ThreadCommand(ThreadCommand::Unread) => {
                let is_done = self.core().save(While::ItsTheGateway, Keep::Soon, |step| {
                    notifications::put_back(step, thread)
                })?;
                if is_done {
                    return Ok(Value::Null);
                }
            }
            _ => {}
        }
        {
            let core = &mut self.core();
            if let Some(words) = words_for(&core.index, thread, &command) {
                self.audit(core, device, &words.did, words.goes_on);
            }
        }
        let deleting = command == ThreadCommand::Delete.into();
        let below: Vec<_> = if deleting || command == ThreadCommand::Restore.into() {
            let threads = &self.core().index.threads;
            let below = family(threads, thread)
                .into_iter()
                .map(|id| (id, &threads[&id]));
            let follows =
                |child: &Listed| deleting || child.summary.archived == Some(Archived::WithParent);
            below
                .filter(|(_, child)| follows(child))
                .map(|(id, child)| (id, child.worker))
                .collect()
        } else {
            vec![]
        };
        let result = self
            .tell_thread(worker, device, thread, command.clone())
            .await?;
        for (child, worker) in below {
            if let Err(error) = self
                .tell_thread(worker, device, child, command.clone())
                .await
            {
                tracing::warn!("exception.message" = %error, "gen_ai.conversation.id" = %child, "a subthread didn't follow its parent");
            }
        }
        Ok(result)
    }

    async fn done<To>(&self, caller: Caller, asked: impl Relay<To, Answer = ()>) -> Result<Value> {
        relayed(self.clone(), caller, asked)
            .await
            .map(|()| Value::Null)
    }

    async fn tell_thread(
        &self,
        mut worker: DeviceId,
        device: DeviceId,
        thread: ThreadId,
        command: ForThread,
    ) -> Result<Value> {
        let deleting = command == ThreadCommand::Delete.into();
        loop {
            let asked = self.pass_to_thread(worker, device, thread, command.clone(), None);
            match asked.await {
                Err(GatewayError::Offline(_)) if deleting => {}
                Ok(done) if deleting => {
                    let core = &mut self.core();
                    let deleted = self.is_deleted_elsewhere_too(core, thread, worker);
                    log_error("couldn't note where else a thread has to go", deleted);
                    return Ok(done);
                }
                result => return result,
            }
            let mut core = self.core();
            let its = core.index.threads.get(&thread).map(|listed| listed.worker);
            match its {
                Some(now) if now != worker => worker = now,
                Some(_) => {
                    note_deleted(&mut core, thread, worker)?;
                    core.save(While::ItMoves, Keep::ForSure, |step| {
                        store::has_to_delete(step.tx(), thread, worker)
                            .map_err(store::StoreError::from)?;
                        threads::forget(step.tx(), thread)?;
                        notifications::forget(step, thread)
                    })?;
                    self.unlist(&mut core, thread);
                    self.is_deleted_elsewhere_too(&mut core, thread, worker)?;
                    return Ok(Value::Null);
                }
                None => return Ok(Value::Null),
            }
        }
    }

    fn hears_once(core: &Core, worker: DeviceId) -> bool {
        let its = core.index.workers.get(&worker);
        its.is_some_and(|its| its.threads.hears_once)
    }

    async fn is_settled_already(
        &self,
        writer: DeviceId,
        thread: ThreadId,
        message: MessageId,
        seen: u64,
    ) -> Result<bool> {
        let mut since = vec![];
        let mut after = seen;
        loop {
            let page = self.events(writer, thread, after, PAGE, true).await?;
            let Some(last) = page.last() else { break };
            after = last.seq;
            since.extend(page);
        }
        let is_it = |event: &Event| matches!(&event.kind, EventKind::UserMessage { id, .. } if *id == message);
        if since.iter().any(is_it) {
            return Ok(true);
        }
        let open = {
            let core = self.core();
            let its = core.index.threads.get(&thread);
            its.and_then(|its| its.summary.question)
        };
        match meh_thread::too_late(&since, writer, open) {
            Some(why) => Err(Failure::from(WorkerError::TooLate(why)).into()),
            None => Ok(false),
        }
    }

    pub(super) async fn pass_to_thread(
        &self,
        worker: DeviceId,
        device: impl Into<Option<DeviceId>>,
        thread: ThreadId,
        mut command: ForThread,
        parcel: Option<Parcel>,
    ) -> Result<Value> {
        self.core().may_get(worker, parcel.as_ref())?;
        let device = device.into();
        let hears_once = Self::hears_once(&self.core(), worker);
        let mut waited = None;
        let message = match &mut command {
            ForThread::ThreadCommand(ThreadCommand::Send { id, seen, .. }) => {
                waited = device.zip(*seen);
                Some(*id.get_or_insert_with(|| MessageId::made_at(now_ms())))
            }
            ForThread::ThreadCommand(
                ThreadCommand::Edit { message, .. } | ThreadCommand::Remove { message },
            ) if !hears_once => {
                let sending = self.core().sending.of(*message);
                drop(sending.lock().await);
                None
            }
            _ => None,
        };
        let order = order::Thread {
            thread,
            command,
            parcel,
        };
        let Some(message) = message else {
            return self.relay(worker, device, order).await;
        };
        let sending = self.core().sending.of(message);
        let _alone = sending.lock().await;
        if let Some((writer, seen)) = waited.filter(|_| !hears_once)
            && self
                .is_settled_already(writer, thread, message, seen)
                .await?
        {
            return Ok(Value::Null);
        }
        let is_safe_twice = move |core: &Core| device.is_some() || Self::hears_once(core, worker);
        let sent = self.relay_once_its_back(worker, device, order, is_safe_twice);
        sent.await.answer
    }

    pub async fn ask_worker<R: Request + Into<WorkerCommand>>(
        &self,
        device: impl Into<Option<DeviceId>>,
        worker: DeviceId,
        request: R,
    ) -> Result<R::Reply> {
        let command = request.into();
        let answer = self
            .relay(worker, device, order::Worker { command })
            .await?;
        Ok(read::<R>(answer)?)
    }

    pub async fn command_worker(
        &self,
        device: DeviceId,
        worker: DeviceId,
        command: WorkerCommand,
    ) -> Result<Value> {
        if matches!(&command, WorkerCommand::UseAgent(its) if !its.on) {
            return Ok(Value::Null);
        }
        if let Some(of) = sets_up(&command) {
            let mut core = self.core();
            core.save(While::ItMoves, Keep::ForSure, |step| {
                is_set_up_again(step, worker, of)
            })?;
        }
        if let Some(did) = command.describe() {
            let core = &mut self.core();
            let what = format!("{did} on {}", core.device_name(worker));
            self.audit(core, device, &what, command.is_ongoing());
        }
        let key = match &command {
            WorkerCommand::SetKey(for_worker::SetKey { harness, key }) => {
                Some((*harness, key.0.trim().to_owned()))
            }
            _ => None,
        };
        let reply = self
            .relay(worker, device, order::Worker { command })
            .await?;
        if let Some((harness, key)) = key {
            let mut core = self.changing()?;
            core.save(While::ItsTheGateway, Keep::ForSure, |step| {
                key_works(step, device, worker, harness, key)
            })?;
        }
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::{
        bench::{Bench, Laptop, Worker, allow, with_a_thread},
        store::Store,
    };
    use meh_link::api::What;
    use meh_proto::profile::Harness;

    #[tokio::test]
    async fn only_the_gateway_decides_that_a_device_lets_an_agent_go() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let laptop = Laptop::joins(gateway);
        let mut atlas = Worker::joins(gateway, 2);
        let harness = Harness::Codex;
        let off = for_worker::UseAgent { harness, on: false };
        let told = gateway.command_worker(laptop.id, atlas.id, off.into());
        assert_eq!(told.await.unwrap(), Value::Null);
        assert!(atlas.wasnt_asked(|what| matches!(what, What::Worker(_))));
        assert!(bench.audited().iter().all(|did| !did.contains("Codex")));
    }

    #[tokio::test]
    async fn a_thread_that_couldnt_be_deleted_isnt_deleted_later() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let (worker, link, thread) = with_a_thread(&bench);
        gateway.unlink(worker, link);
        let before = bench.shown();
        let delete = || gateway.command(gateway.id(), thread, ThreadCommand::Delete.into());
        let deletions = || {
            let store = Store::open(&bench.database()).unwrap();
            store.deletions(worker).unwrap()
        };
        let database = bench.refuse("DELETE ON threads");
        let error = delete().await.unwrap_err();
        assert!(error.to_string().contains("disk full"), "{error}");
        allow(&database);
        assert_eq!(bench.shown(), before);
        assert_eq!(bench.after_a_restart(), before);
        assert!(deletions().is_empty());

        delete().await.unwrap();
        assert!(gateway.index().threads.is_empty());
        assert_eq!(bench.after_a_restart(), bench.shown());
        assert_eq!(deletions(), [thread]);
    }
}
