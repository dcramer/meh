mod requests;
#[cfg(test)]
mod tests;

pub use requests::routes;

use super::{
    Core, Gateway, GatewayError, Keep, Result,
    base::work::Still,
    components::agents,
    save::While,
    shared::{access::Moving, devices::another_name, settings::StagedSettings, sign_ins},
    store,
};
use crate::{home::Home, log_error, update::trial};
use meh_link::{
    answer::read,
    api::{Hidden, Lent, Moved, News, moving::Expected, order, work::Kind},
    pairing::{Bytes, DeviceKind, Introduction},
    release::Version,
};
use meh_proto::id::DeviceId;
use std::{path::Path, sync::MutexGuard, time::Duration};

impl Gateway {
    pub fn may_move(&self, app: DeviceId, to: DeviceId) -> Result<(String, String)> {
        let mut core = self.core();
        core.view().beyond_doubt(app)?;
        let refuse = |why: String| Err(GatewayError::Worker(why.into()));
        let (own, name) = (core.device_name(self.0.own), core.device_name(to));
        if to == self.0.own {
            return refuse(format!("{own} is the gateway already"));
        }
        if !core.links.contains_key(&to) {
            return Err(GatewayError::Offline(name));
        }
        let release = core
            .index
            .workers
            .get(&to)
            .map(|info| info.update.release.parse::<Version>());
        if matches!(release, Some(Ok(release)) if release < Version::own()) {
            return refuse(format!(
                "{name} runs an older meh than {own}. Update it first"
            ));
        }
        let mut threads = core.index.threads.values();
        let running = threads.find(|listed| {
            let here = listed.worker == to || listed.worker == self.0.own;
            here && listed.status.is_running
        });
        if let Some(listed) = running {
            let at = core.device_name(listed.worker);
            return refuse(format!(
                "{at} is running a thread. Wait for it to finish, or stop it"
            ));
        }
        Ok((own, name))
    }

    pub fn is_shut_in_wsl(&self, device: DeviceId) -> bool {
        let core = self.core();
        let its = core.index.workers.get(&device);
        let wsl = its.and_then(|info| info.wsl.as_ref());
        wsl.is_some_and(|wsl| wsl.is_shut_in)
    }

    pub fn may_move_out(&self, app: DeviceId) -> Result<String> {
        let mut core = self.changing()?;
        core.view().beyond_doubt(app)?;
        let own = core.device_name(self.0.own);
        let mut threads = core.index.threads.values();
        if threads.any(|listed| listed.worker == self.0.own && listed.status.is_running) {
            return Err(GatewayError::Worker(
                format!("{own} is running a thread. Wait for it to finish, or stop it").into(),
            ));
        }
        Ok(own)
    }

    pub fn expect(&self, app: DeviceId, from: DeviceId) -> Result<Expected> {
        let mut core = self.changing()?;
        core.view().beyond_doubt(app)?;
        if trial::is_on(&Home(self.0.folder.clone())) {
            let why = "it was just updated. Try again in a few minutes";
            return Err(GatewayError::Worker(why.into()));
        }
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
            ticket,
        })
    }

    pub fn takes_from(&self, from: DeviceId, ticket: &Hidden) -> Result<()> {
        self.core().access.takes_from(from, ticket)
    }

    pub fn let_nobody_in(&self) {
        self.core().moves(Moving::Taking);
    }

    pub fn waits_for(&self, from: DeviceId) -> bool {
        matches!(self.core().access.moving(), Moving::From(it) if *it == from)
    }

    pub fn is_known_in(&self, folder: &Path) -> Result<()> {
        let settings = store::look(&folder.join("gateway.db"))?;
        let this = settings.state().devices.get(&self.0.own);
        match this {
            Some(this) if this.key == self.0.key.public() => Ok(()),
            _ => Err(GatewayError::NotPaired),
        }
    }

    pub fn all_it_keeps_for(&self, new: &Moved) -> Result<(String, Bytes)> {
        let core = self.core();
        let state = core.settings.state();
        if let Some(known) = state.devices.get(&new.gateway) {
            if known.key != new.key {
                return Err(GatewayError::NotPaired);
            }
            let name = known.name.clone();
            let database = core.store.copy(&self.0.folder)?;
            return Ok((name, Bytes(database)));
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
        let database = core.store.copy_with(&self.0.folder, with_it)?;
        Ok((name, Bytes(database)))
    }

    pub fn is_at(&self, addresses: Vec<String>) -> Result<()> {
        let certificate = Bytes(self.certificate().fingerprint().to_vec());
        let its = meh_link::shared::Gateway {
            addresses,
            certificate,
        };
        self.leads_to(self.0.own, Some(its))
    }

    pub fn isnt_the_gateway(&self, before: DeviceId) -> Result<()> {
        self.leads_to(before, None)
    }

    fn leads_to(&self, id: DeviceId, its: Option<meh_link::shared::Gateway>) -> Result<()> {
        self.core().save(While::ItMoves, Keep::ForSure, |step| {
            step.edit(|state| {
                if let Some(device) = state.devices.get_mut(&id) {
                    device.gateway = its;
                }
                Ok(())
            })
        })
    }

    pub fn hold(&self, name: &str) -> Result<()> {
        let to = Moving::To(name.to_owned());
        self.changing()?.moves(to);
        Ok(())
    }

    pub fn only(&self, before: DeviceId) {
        self.core().moves(Moving::From(before));
    }

    pub fn carry_on(&self) {
        let mut core = self.core();
        core.moves(Moving::No);
        core.view().work(|work| work.wakes().notify_one());
    }

    fn begins_nothing(&self) -> Still {
        let finish = [Kind::SignIns, Kind::FinishedSignIns, Kind::EndingSignIns];
        self.core().view().work(|work| work.hold_still(&finish))
    }

    pub async fn stops_within(&self, limit: Duration) -> Still {
        let mut still = self.begins_nothing();
        let finished = tokio::time::timeout(limit, still.waits()).await;
        log_error("sign-ins took too long to finish", finished);
        log_error(
            "couldn't save sign-ins before stopping",
            self.keeps_unsaved(),
        );
        still
    }

    pub async fn stands_still(&self) -> Result<Still> {
        let still = self.begins_nothing().stands().await;
        self.keeps_unsaved()?;
        Ok(still)
    }

    fn keeps_unsaved(&self) -> Result<()> {
        let saved = [agents::keep_unsaved(self), sign_ins::keep_unsaved(self)];
        saved.into_iter().collect()
    }

    pub fn holds_what_cant_go_back(&self) -> Still {
        let kinds = [Kind::SignIns, Kind::EndingSignIns, Kind::ExtensionUpdates];
        self.core().view().work(|work| work.hold(&kinds))
    }

    pub fn note_move(&self, device: DeviceId, name: &str) {
        let what = format!("asked for {name} to be the gateway");
        self.audit(&mut self.core(), device, &what, false);
    }

    pub fn all_it_keeps(&self) -> Result<Bytes> {
        Ok(Bytes(self.core().store.copy(&self.0.folder)?))
    }

    pub async fn hand(
        &self,
        worker: DeviceId,
        to: Moved,
        database: Bytes,
        within: Duration,
    ) -> Result<()> {
        let what = order::TakeOver {
            to: Box::new(to),
            database,
            secrets: Lent::default(),
        };
        let answer = self.relay_within(worker, self.0.own, what.into(), within);
        Ok(read::<order::TakeOver>(answer.await?)?)
    }

    pub fn step_down(&self, to: Moved) {
        self.core().moves(Moving::Done(Box::new(to)));
    }

    pub fn point_to(&self, to: Moved) {
        let to = Box::new(to);
        let core = &mut self.core();
        core.moves(Moving::Done(to.clone()));
        for worker in core.links.keys().copied().collect::<Vec<_>>() {
            let _ = core.send(worker, None, order::Moved { to: to.clone() });
        }
        core.index.show(News::Moved { to });
    }

    pub(super) fn changing(&self) -> Result<MutexGuard<'_, Core>> {
        let core = self.core();
        core.access.is_the_gateway()?;
        Ok(core)
    }
}
