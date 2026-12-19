use super::{
    Core, Gateway, GatewayError, Keep, Result,
    base::work::Still,
    components::{connectors, github},
    random,
    save::While,
    shared::devices::another_name,
    shared::{access::Moving, settings::StagedSettings},
    store,
};
use crate::{home::Home, log_error, update::trial};
use meh_link::{
    api::{Expected, Lent, Moved, News, Scope, order, work::Kind},
    pairing::{Bytes, DeviceKind, Introduction},
    release::Version,
};
use meh_proto::id::DeviceId;
use std::{
    path::Path,
    sync::MutexGuard,
    time::{Duration, Instant},
};

const TICKET_LIFE: Duration = Duration::from_secs(10 * 60);

pub(super) struct Expecting {
    from: DeviceId,
    ticket: String,
    until: Instant,
}

impl Gateway {
    pub fn may_move(&self, device: DeviceId, to: DeviceId) -> Result<(String, String)> {
        let core = self.core();
        let refuse = |why: String| Err(GatewayError::Worker(why.into()));
        core.may(device, Scope::App)?;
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
            here && listed.summary.now().is_running()
        });
        if let Some(listed) = running {
            let at = core.device_name(listed.worker);
            return refuse(format!(
                "{at} is running a thread. Wait for it to finish, or stop it"
            ));
        }
        Ok((own, name))
    }

    pub fn may_move_out(&self, app: DeviceId) -> Result<String> {
        let core = self.changing()?;
        core.may(app, Scope::App)?;
        let own = core.device_name(self.0.own);
        let mut threads = core.index.threads.values();
        if threads.any(|listed| listed.worker == self.0.own && listed.summary.now().is_running()) {
            return Err(GatewayError::Worker(
                format!("{own} is running a thread. Wait for it to finish, or stop it").into(),
            ));
        }
        Ok(own)
    }

    pub fn expect(&self, app: DeviceId, from: DeviceId) -> Result<Expected> {
        let mut core = self.changing()?;
        core.may(app, Scope::App)?;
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
        let ticket = random();
        core.expecting = Some(Expecting {
            from,
            ticket: ticket.clone(),
            until: Instant::now() + TICKET_LIFE,
        });
        self.audit(&mut core, app, "asked to take over another gateway", false);
        Ok(Expected {
            to,
            release: Version::own().to_string(),
            ticket,
        })
    }

    pub fn expects(&self, ticket: &str) -> bool {
        let core = self.core();
        let expecting = core.expecting.as_ref();
        expecting.is_some_and(|it| it.ticket == ticket && it.until > Instant::now())
    }

    pub fn wait_for(&self, from: DeviceId) -> Result<()> {
        let mut core = self.changing()?;
        let expected = core.expecting.take().filter(|it| it.from == from);
        expected.ok_or(GatewayError::SignedOut)?;
        core.access.moves(Moving::Taking);
        Ok(())
    }

    pub fn let_nobody_in(&self) {
        self.core().access.moves(Moving::Taking);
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
        self.changing()?.access.moves(to);
        Ok(())
    }

    pub fn only(&self, before: DeviceId) {
        self.core().access.moves(Moving::From(before));
    }

    pub fn carry_on(&self) {
        let mut core = self.core();
        core.access.moves(Moving::No);
        core.view().work(|work| work.wakes().notify_one());
    }

    fn begins_nothing(&self) -> Still {
        let finish = [Kind::SignIns, Kind::FinishedSignIns];
        self.core().view().work(|work| work.hold_still(&finish))
    }

    pub async fn stops_within(&self, limit: Duration) -> Still {
        let mut still = self.begins_nothing();
        let finishes = async {
            still.waits().await;
            drop(self.0.renewing.lock().await);
        };
        let finished = tokio::time::timeout(limit, finishes).await;
        log_error("sign-ins took too long to finish", finished);
        log_error(
            "couldn't save sign-ins before stopping",
            self.keeps_unsaved(),
        );
        still
    }

    pub async fn stands_still(&self) -> Result<(tokio::sync::MutexGuard<'_, ()>, Still)> {
        let still = self.begins_nothing();
        let stands = (self.0.renewing.lock().await, still.stands().await);
        self.keeps_unsaved()?;
        Ok(stands)
    }

    fn keeps_unsaved(&self) -> Result<()> {
        connectors::keep_unsaved(self).and(github::keep_unsaved(self))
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

    pub async fn hand(&self, worker: DeviceId, to: Moved, database: Bytes) -> Result<()> {
        let what = order::TakeOver {
            to: Box::new(to),
            database,
            secrets: Lent::default(),
        };
        self.order(worker, self.0.own, what).await
    }

    pub fn step_down(&self, to: Moved) {
        self.core().access.moves(Moving::Done(Box::new(to)));
    }

    pub fn point_to(&self, to: Moved) {
        let to = Box::new(to);
        let core = &mut self.core();
        core.access.moves(Moving::Done(to.clone()));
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
