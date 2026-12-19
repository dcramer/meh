use super::{Core, Gateway, GatewayError, Result, pairing::another_name, secret, store::Store};
use crate::now_ms;
use meh_link::{
    api::{Expected, Lent, Moved, News, order},
    pairing::{Bytes, DeviceKind, Introduction},
    release::Version,
    shared::{Op, Refused, Shared},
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

pub(super) enum Moving {
    No,
    Taking,
    From(DeviceId),
    To(String),
    Done(Box<Moved>),
}

impl Gateway {
    pub fn may_move(&self, device: DeviceId, to: DeviceId) -> Result<(String, String)> {
        let core = self.core();
        let refuse = |why: String| Err(GatewayError::Worker(why.into()));
        core.only_an_app(device)?;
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
            .map(|info| info.release.parse::<Version>());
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
        core.only_an_app(app)?;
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
        core.only_an_app(app)?;
        let own = core.shared.state().devices.get(&self.0.own);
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
        let ticket = secret();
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
        core.moving = Moving::Taking;
        Ok(())
    }

    pub fn let_nobody_in(&self) {
        self.core().moving = Moving::Taking;
    }

    pub fn waits_for(&self, from: DeviceId) -> bool {
        matches!(self.core().moving, Moving::From(it) if it == from)
    }

    pub fn is_known_in(&self, folder: &Path) -> Result<()> {
        let store = Store::open(&folder.join("gateway.db"))?;
        let shared = Shared::load(self.0.own, store.changes()?)?;
        let this = shared.state().devices.get(&self.0.own);
        match this {
            Some(this) if this.key == self.0.key.public() => Ok(()),
            _ => Err(GatewayError::NotPaired),
        }
    }

    pub fn all_it_keeps_for(&self, new: &Moved) -> Result<(String, Bytes, Lent)> {
        let mut core = self.core();
        let secrets = Lent(core.secrets.all());
        let state = core.shared.state();
        if let Some(known) = state.devices.get(&new.gateway) {
            if known.key != new.key {
                return Err(GatewayError::NotPaired);
            }
            let name = known.name.clone();
            let database = core.store.copy(&self.0.folder)?;
            return Ok((name, Bytes(database), secrets));
        }
        if core.shared.is_gone(new.gateway) {
            return Err(Refused::Removed.into());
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
        let op = Op::Device { device };
        let slot = op.slot();
        let signed = core.shared.sign(op, &self.0.key, now_ms());
        let database = core.store.copy_with(&self.0.folder, &slot, &signed)?;
        Ok((name, Bytes(database), secrets))
    }

    pub fn hold(&self, name: &str) -> Result<()> {
        self.changing()?.moving = Moving::To(name.to_owned());
        Ok(())
    }

    pub fn only(&self, before: DeviceId) {
        self.core().moving = Moving::From(before);
    }

    pub fn carry_on(&self) {
        self.core().moving = Moving::No;
    }

    pub async fn renewing(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.0.renewing.lock().await
    }

    pub fn note_move(&self, device: DeviceId, name: &str) {
        let what = format!("asked for {name} to be the gateway");
        self.audit(&mut self.core(), device, &what, false);
    }

    pub fn all_it_keeps(&self) -> Result<(Bytes, Lent)> {
        let core = self.core();
        let database = core.store.copy(&self.0.folder)?;
        Ok((Bytes(database), Lent(core.secrets.all())))
    }

    pub async fn hand(
        &self,
        worker: DeviceId,
        to: Moved,
        database: Bytes,
        secrets: Lent,
    ) -> Result<()> {
        let what = order::TakeOver {
            to: Box::new(to),
            database,
            secrets,
        };
        self.order(worker, self.0.own, what).await
    }

    pub fn step_down(&self, to: Moved) {
        self.core().moving = Moving::Done(Box::new(to));
    }

    pub fn point_to(&self, to: Moved) {
        let to = Box::new(to);
        let core = &mut self.core();
        core.moving = Moving::Done(to.clone());
        for worker in core.links.keys().copied().collect::<Vec<_>>() {
            let _ = core.send(worker, None, order::Moved { to: to.clone() });
        }
        core.index.show(News::Moved { to });
    }

    pub(super) fn admits(&self, device: DeviceId, link: bool) -> Result<()> {
        let core = self.core();
        if link && !core.is_worker(device) {
            let why = "only a worker can take orders";
            return Err(GatewayError::Worker(why.into()));
        }
        match &core.moving {
            Moving::From(before) if *before == device => Ok(()),
            Moving::To(_) if link => Ok(()),
            moving => self.stays(moving),
        }
    }

    pub(super) fn stays(&self, moving: &Moving) -> Result<()> {
        match moving {
            Moving::No => Ok(()),
            Moving::Taking | Moving::From(_) => Err(GatewayError::Moving(self.0.name.clone())),
            Moving::To(name) => Err(GatewayError::Moving(name.clone())),
            Moving::Done(to) => Err(GatewayError::Moved(to.clone())),
        }
    }

    pub(super) fn changing(&self) -> Result<MutexGuard<'_, Core>> {
        let core = self.core();
        self.stays(&core.moving)?;
        Ok(core)
    }
}
