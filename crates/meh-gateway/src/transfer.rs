mod send;
#[cfg(test)]
mod tests;

pub use send::OutgoingTransfer;

use super::{
    Core, Gateway, GatewayError, Keep, Result,
    base::work::Still,
    components::{agents, updates},
    save::While,
    shared::{access::Moving, devices::another_name, settings::StagedSettings, sign_ins},
    store,
};
use crate::{log_error, now_ms};
use meh_daemon_common::{
    blocking_mutex::block_in_place, config::Config, database_copy::DatabaseCopy, home::Home,
    update::rollback,
};
use meh_link::{
    api::{
        Hidden, Moved, News,
        background_jobs::JobKind,
        gateway_migration::{BlockingThread, BlockingThreads, Expected, SlowMove},
        gateway_rpc,
    },
    listen::{Entrance, Through, for_others, from_afar_first},
    pairing::{Bytes, DeviceKind, Introduction},
    release::{BuildNumber, Version},
    rpc::{RpcError, RpcErrorKind},
};
use meh_proto::id::DeviceId;
use std::{path::Path, sync::MutexGuard, time::Duration};
use tokio::sync::oneshot;

impl Core {
    fn take_start_wait(&mut self) -> Option<oneshot::Sender<()>> {
        let waited = self.waits_for_start.take();
        if self.index.slow_move.is_some() {
            self.index.publish(News::SlowMove { slow_move: None });
        }
        waited
    }
}

const SIGN_INS: [JobKind; 3] = [
    JobKind::SignIns,
    JobKind::FinishedSignIns,
    JobKind::EndingSignIns,
];

pub struct IncomingTransfer {
    gateway: Gateway,
    from: DeviceId,
    ticket: Hidden,
}

impl IncomingTransfer {
    pub fn begin(gateway: &Gateway, from: DeviceId, ticket: Hidden) -> Result<Self> {
        gateway.core().access.begins_to_arrive(from, &ticket)?;
        let gateway = gateway.clone();
        Ok(Self {
            gateway,
            from,
            ticket,
        })
    }

    pub fn from(&self) -> DeviceId {
        self.from
    }

    pub fn accept(&self) -> Result<()> {
        let mut core = self.gateway.core();
        core.access.takes_from(self.from, &self.ticket)
    }
}

impl Drop for IncomingTransfer {
    fn drop(&mut self) {
        self.gateway.core().access.arrives_no_more(&self.ticket);
    }
}

impl Gateway {
    fn blocking_threads(&self, core: &Core, devices: &[DeviceId]) -> Vec<BlockingThread> {
        let running =
            core.index.threads.iter().filter(|(_, listed)| {
                listed.summary.blocks_move() && devices.contains(&listed.worker)
            });
        running
            .map(|(thread, listed)| BlockingThread {
                thread: *thread,
                title: if core.index.is_listed(*thread) {
                    listed.summary.title.clone()
                } else {
                    String::new()
                },
                device: listed.worker,
                device_name: core.device_name(listed.worker),
            })
            .collect()
    }

    pub fn hide_unlisted_blocker_titles(&self, error: GatewayError) -> GatewayError {
        let GatewayError::Worker(failure) = error else {
            return error;
        };
        if failure.blocked_by.is_empty() {
            return GatewayError::Worker(failure);
        }
        let core = self.core();
        let blocked_by = failure
            .blocked_by
            .into_iter()
            .map(|mut blocked| {
                if !core.index.is_listed(blocked.thread) {
                    blocked.title.clear();
                }
                blocked
            })
            .collect();
        GatewayError::Worker(RpcError {
            kind: failure.kind,
            words: failure.words,
            blocked_by,
        })
    }

    fn transfer_target(&self, core: &mut Core, to: DeviceId) -> Result<(String, String)> {
        let refuse = |why: String| Err(GatewayError::Worker(why.into()));
        let (own, name) = (core.device_name(self.0.own), core.device_name(to));
        if to == self.0.own {
            return refuse(format!("{own} is the gateway already"));
        }
        if !core.links.contains_key(&to) {
            return Err(GatewayError::Offline(name));
        }
        if !updates::could_go_on(&core.view(), to) {
            return refuse(format!(
                "{name} doesn't run the same meh as {own}. Update it first"
            ));
        }
        self.check_not_on_trial(&own)?;
        Ok((own, name))
    }

    pub fn move_blockers(&self, app: DeviceId, to: DeviceId) -> Result<BlockingThreads> {
        let mut core = self.core();
        core.view().beyond_doubt(app)?;
        self.transfer_target(&mut core, to)?;
        let threads = self.blocking_threads(&core, &[self.0.own, to]);
        Ok(BlockingThreads { threads })
    }

    pub fn check_transfer_to(&self, app: DeviceId, to: DeviceId) -> Result<(String, String)> {
        let mut core = self.core();
        core.view().beyond_doubt(app)?;
        let (own, name) = self.transfer_target(&mut core, to)?;
        let blocked = self.blocking_threads(&core, &[self.0.own, to]);
        if let Some(first) = blocked.first() {
            let at = &first.device_name;
            let why = format!("{at} is running a thread. Wait for it to finish, or stop it");
            let failure = RpcError::new(RpcErrorKind::Other, why).with_blocked_by(blocked);
            return Err(GatewayError::Worker(failure));
        }
        Ok((own, name))
    }

    fn check_not_on_trial(&self, own: &str) -> Result<()> {
        if !rollback::is_on_trial(&Home(self.0.folder.clone())) {
            return Ok(());
        }
        let why = format!("{own} was just updated. Try again in a few minutes");
        Err(GatewayError::Worker(why.into()))
    }

    pub fn is_shut_in_wsl(&self, device: DeviceId) -> bool {
        let core = self.core();
        let its = core.index.workers.get(&device);
        let wsl = its.and_then(|info| info.wsl.as_ref());
        wsl.is_some_and(|wsl| wsl.is_shut_in)
    }

    pub fn check_transfer(&self, app: DeviceId) -> Result<String> {
        let mut core = self.changing()?;
        core.view().beyond_doubt(app)?;
        let own = core.device_name(self.0.own);
        self.check_not_on_trial(&own)?;
        let blocked = self.blocking_threads(&core, &[self.0.own]);
        if let Some(first) = blocked.first() {
            let at = &first.device_name;
            let why = format!("{at} is running a thread. Wait for it to finish, or stop it");
            let failure = RpcError::new(RpcErrorKind::Other, why).with_blocked_by(blocked);
            return Err(GatewayError::Worker(failure));
        }
        Ok(own)
    }

    pub fn issue_ticket(&self, app: DeviceId, from: DeviceId) -> Result<Expected> {
        let mut core = self.changing()?;
        core.view().beyond_doubt(app)?;
        self.check_not_on_trial("it")?;
        let own = core.settings.state().devices.get(&self.0.own);
        let to = own.and_then(|own| {
            let gateway = own.gateway.as_ref()?;
            Some(Moved {
                gateway: self.0.own,
                key: self.0.key.public(),
                name: own.name.clone(),
                addresses: gateway.addresses.clone(),
                certificate: gateway.certificate.clone(),
            })
        });
        let to = to.ok_or_else(|| GatewayError::Worker("it hasn't started yet".into()))?;
        let ticket = core.access.expect(app, from);
        self.audit(&mut core, app, "asked to take over another gateway", false);
        Ok(Expected {
            to,
            release: Version::own().to_string(),
            number: Some(BuildNumber::own()),
            ticket,
        })
    }

    pub fn reject_everyone(&self) {
        self.core().moves(Moving::Taking);
    }

    pub fn is_waiting_for(&self, from: DeviceId) -> bool {
        matches!(self.core().access.moving(), Moving::From(it) if *it == from)
    }

    pub fn check_is_known_in(&self, folder: &Path) -> Result<()> {
        let settings = store::look(&crate::base::GatewayStorage::new(folder).database())?;
        let this = settings.state().devices.get(&self.0.own);
        match this {
            Some(this) if this.key == self.0.key.public() => Ok(()),
            _ => Err(GatewayError::NotPaired),
        }
    }

    pub fn copy_database_for(&self, new: &Moved) -> Result<(String, DatabaseCopy)> {
        let database = DatabaseCopy::empty(&self.0.folder)?;
        let core = self.core();
        let state = core.settings.state();
        if let Some(known) = state.devices.get(&new.gateway) {
            if known.key != new.key {
                return Err(GatewayError::NotPaired);
            }
            let name = known.name.clone();
            core.store.copy(database.path())?;
            return Ok((name, database));
        }
        let mut device = Introduction {
            id: new.gateway,
            key: new.key,
            name: new.name.clone(),
            kind: DeviceKind::Computer,
        };
        if let Some(name) = another_name(state, &device) {
            device.name = name;
        }
        let name = device.name.clone();
        let mut with_it = StagedSettings::new(&core.settings);
        with_it.edit(|state| {
            state.add_device(device);
            Ok(())
        })?;
        core.store.copy_with(database.path(), with_it)?;
        Ok((name, database))
    }

    pub fn save_addresses(&self, entrances: &[Entrance]) -> Result<()> {
        let own = self
            .core()
            .settings
            .state()
            .devices
            .get(&self.0.own)
            .cloned();
        let certificate = Bytes(self.certificate().fingerprint().to_vec());
        let through = |through| {
            let those = entrances.iter().filter(|it| it.through == through);
            from_afar_first(those.copied())
        };
        let its = meh_link::shared::Gateway {
            addresses: for_others(&from_afar_first(entrances.iter().copied())),
            on_a_vpn: through(Through::Vpn),
            only_lead_out: through(Through::OnlyOut),
            certificate,
        };
        if own.and_then(|own| own.gateway).as_ref() != Some(&its) {
            self.core().save(While::ItMoves, Keep::ForSure, |step| {
                step.edit(|state| {
                    if let Some(own) = state.devices.get_mut(&self.0.own) {
                        own.gateway = Some(its);
                    }
                    Ok(())
                })
            })?;
        }
        let is_moving = !matches!(self.core().access.moving(), Moving::No);
        if !is_moving {
            let cleared = self.clear_other_gateways();
            log_error("couldn't clear another gateway's address", cleared);
        }
        Ok(())
    }

    pub fn clear_other_gateways(&self) -> Result<()> {
        let mut core = self.core();
        let own = self.0.own;
        let mut devices = core.settings.state().devices.iter();
        if !devices.any(|(id, device)| *id != own && device.gateway.is_some()) {
            return Ok(());
        }
        core.save(While::ItMoves, Keep::ForSure, |step| {
            step.edit(|state| {
                let others = state.devices.iter_mut().filter(|(id, _)| **id != own);
                others.for_each(|(_, device)| device.gateway = None);
                Ok(())
            })
        })
    }

    pub fn freeze(&self, name: &str) -> Result<()> {
        let to = Moving::To(name.to_owned());
        self.changing()?.moves(to);
        Ok(())
    }

    pub fn accept_only(&self, before: DeviceId) {
        self.core().moves(Moving::From(before));
    }

    pub fn unfreeze(&self) {
        let mut core = self.core();
        core.was_cancelled = false;
        core.moves(Moving::No);
        core.view().work(|work| work.wakes().notify_one());
    }

    fn hold_work(&self) -> Still {
        self.core().view().work(|work| work.hold_still(&SIGN_INS))
    }

    pub async fn finishes_sign_ins(&self, limit: Duration) {
        let one_running = || self.core().view().work(|work| work.one_running(&SIGN_INS));
        let all_end = async {
            while let Some(running) = one_running() {
                let _ = running.ends().await;
            }
            crate::components::agents::wait_in_flight_provider_refreshes(self).await;
        };
        let finished = tokio::time::timeout(limit, all_end).await;
        log_error("sign-ins took too long to finish", finished);
    }

    pub async fn stops_within(&self, limit: Duration) -> Still {
        let mut still = self.hold_work();
        let all_end = async {
            still.waits().await;
            crate::components::agents::wait_in_flight_provider_refreshes(self).await;
        };
        let finished = tokio::time::timeout(limit, all_end).await;
        log_error("sign-ins took too long to finish", finished);
        log_error(
            "couldn't save sign-ins before stopping",
            self.save_unsaved(),
        );
        still
    }

    pub async fn pause_work(&self) -> Result<Still> {
        let still = self.hold_work().stands().await;
        self.save_unsaved()?;
        Ok(still)
    }

    fn save_unsaved(&self) -> Result<()> {
        let saved = [agents::keep_unsaved(self), sign_ins::keep_unsaved(self)];
        saved.into_iter().collect()
    }

    pub fn holds_what_cant_go_back(&self) -> Still {
        let kinds = [
            JobKind::SignIns,
            JobKind::FinishedSignIns,
            JobKind::EndingSignIns,
            JobKind::ExtensionUpdates,
            JobKind::InstallCount,
            JobKind::ExpiringThreads,
            JobKind::Permissions,
            JobKind::PermissionOutcomes,
            JobKind::Tidying,
            JobKind::Automations,
            JobKind::EventPolls,
            JobKind::EventDeliveries,
            JobKind::EventAutomations,
            JobKind::WebhookRelay,
        ];
        self.core().view().work(|work| work.hold(&kinds))
    }

    pub fn begin_start_wait(&self) -> oneshot::Receiver<()> {
        let (cancel, cancelled) = oneshot::channel();
        self.core().waits_for_start = Some(cancel);
        cancelled
    }

    pub fn report_slow_start(&self, to: DeviceId, name: &str) {
        let mut core = self.core();
        if core.waits_for_start.is_some() {
            let slow_move = Some(SlowMove {
                to,
                name: name.to_owned(),
                since_ms: now_ms(),
            });
            core.index.publish(News::SlowMove { slow_move });
        }
    }

    pub fn end_start_wait(&self) -> bool {
        self.core().take_start_wait().is_some()
    }

    pub fn cancel_transfer(&self, app: DeviceId) -> Result<()> {
        let mut core = self.core();
        core.view().beyond_doubt(app)?;
        if core.waits_for_start.is_none() {
            return match core.was_cancelled {
                true => Ok(()),
                false => core.access.is_the_gateway(),
            };
        }
        block_in_place(|| Config::clear_transfer_target(&Home(self.0.folder.clone())))?;
        self.audit(&mut core, app, "canceled moving the gateway", false);
        if let Some(cancel) = core.take_start_wait() {
            core.was_cancelled = true;
            let _ = cancel.send(());
        }
        Ok(())
    }

    pub fn audit_transfer(&self, device: DeviceId, name: &str) {
        let what = format!("asked for {name} to be the gateway");
        self.audit(&mut self.core(), device, &what, false);
    }

    pub fn copy_database(&self) -> Result<DatabaseCopy> {
        let database = DatabaseCopy::empty(&self.0.folder)?;
        self.core().store.copy(database.path())?;
        Ok(database)
    }

    pub fn mark_transferred(&self, to: Moved) {
        self.core().moves(Moving::Done(Box::new(to)));
    }

    pub fn redirect_to(&self, to: Moved) {
        let to = Box::new(to);
        let core = &mut self.core();
        core.moves(Moving::Done(to.clone()));
        for worker in core.links.keys().copied().collect::<Vec<_>>() {
            core.view()
                .send(worker, gateway_rpc::Moved { to: to.clone() });
        }
        core.index.publish(News::Moved { to });
    }

    pub(super) fn changing(&self) -> Result<MutexGuard<'_, Core>> {
        let core = self.core();
        core.access.is_the_gateway()?;
        Ok(core)
    }
}
