use super::{Core, Gateway, GatewayError, Keep, Result, save::While, secret};
use crate::now_ms;
use meh_link::{
    api::{Index, NewCode, PairFinish, PairFinished, PairStart, PairStarted, Scope, WorkerInfo},
    concern::Concern,
    pairing::{Code, DeviceKind, Introduction, Offer, PairError, Welcome},
    shared::{Refused, State},
};
use meh_proto::id::DeviceId;

pub(super) struct LetIn {
    offer: Offer,
    by: Option<DeviceId>,
    only: Option<DeviceKind>,
}

impl Core {
    fn code_counts(&self) -> Result<()> {
        let let_in = self.offer.as_ref().ok_or(PairError::Expired)?;
        match let_in.by.map(|by| self.beyond_doubt(by)) {
            Some(Err(_)) => Err(PairError::Expired.into()),
            None | Some(Ok(())) => Ok(()),
        }
    }
}

impl Gateway {
    pub fn offer(&self, code: Code) {
        self.only_take(Offer::new(code, now_ms()), None, None);
    }

    pub fn accept_code(&self, device: DeviceId, code: Code) -> Result<()> {
        self.asked_for_code(device)?;
        self.only_take(Offer::from_device(code, now_ms()), Some(device), None);
        Ok(())
    }

    fn only_take(&self, offer: Offer, by: Option<DeviceId>, only: Option<DeviceKind>) {
        let mut core = self.core();
        core.offer = Some(LetIn { offer, by, only });
        core.attempts.clear();
    }

    fn asked_for_code(&self, device: DeviceId) -> Result<()> {
        let mut core = self.core();
        core.may(device, Scope::Admin)?;
        core.beyond_doubt(device)?;
        self.audit(&mut core, device, "asked to add a device", false);
        Ok(())
    }

    pub fn new_code(&self) -> NewCode {
        self.shown_code(None, None)
    }

    pub fn new_code_for(&self, device: DeviceId, only: Option<DeviceKind>) -> Result<NewCode> {
        self.asked_for_code(device)?;
        Ok(self.shown_code(Some(device), only))
    }

    fn shown_code(&self, by: Option<DeviceId>, only: Option<DeviceKind>) -> NewCode {
        let code = Code::generate();
        let shown = code.reveal().to_owned();
        self.only_take(Offer::new(code, now_ms()), by, only);
        let core = self.core();
        let addresses = core
            .settings
            .state()
            .devices
            .get(&self.0.own)
            .and_then(|device| device.gateway.as_ref())
            .map_or_else(Vec::new, |gateway| gateway.addresses.clone());
        let expires_ms = now_ms() + meh_link::pairing::CODE_LIFETIME_MS;
        NewCode {
            code: shown,
            expires_ms,
            addresses,
        }
    }

    pub fn pair_start(&self, start: &PairStart) -> Result<PairStarted> {
        let mut core = self.changing()?;
        core.code_counts()?;
        let let_in = core.offer.as_mut().ok_or(PairError::Expired)?;
        let (attempt, message) = let_in
            .offer
            .answer(&start.message, start.own_code, now_ms())?;
        let id = secret();
        core.attempts.insert(id.clone(), attempt);
        Ok(PairStarted {
            attempt: id,
            message,
        })
    }

    pub fn pair_finish(&self, finish: &PairFinish) -> Result<PairFinished> {
        let mut core = self.changing()?;
        core.code_counts()?;
        let attempt = core
            .attempts
            .remove(&finish.attempt)
            .ok_or(PairError::Expired)?;
        let let_in = core.offer.as_ref().ok_or(PairError::Expired)?;
        let (is_from_here, only) = (let_in.by.is_none(), let_in.only);
        let own = self.0.certificate.fingerprint();
        let (gateway, key) = (self.0.own, self.0.key.public());
        let device = finish.introduction.clone();
        let another = another_name(&core.index.state, &device);
        let welcome = Welcome {
            gateway,
            key,
            name: self.0.name.clone(),
            you_are: another.clone(),
        };
        let confirmation = attempt.accept(own, &device, &finish.confirmation, &welcome)?;
        if let Some(name) = already_there(&core.index, finish.machine.as_deref()) {
            return Err(GatewayError::SetUpAlready(name));
        }
        if only.is_some_and(|only| only != device.kind) {
            let why = "that code lets in another kind of device. Get a new one from the app";
            return Err(GatewayError::Worker(why.into()));
        }
        let id = device.id;
        let what = format!("paired the {} {}", kind_of(device.kind), device.name);
        let name = another.unwrap_or_else(|| device.name.clone());
        let is_asked_about = !is_from_here || core.has_somebody_to_tell();
        core.save_by(Some(id), While::ItsTheGateway, Keep::ForSure, |step| {
            step.log(what);
            let now_ms = step.now_ms();
            step.edit(|state| {
                if state.devices.contains_key(&id) {
                    return Err(Refused::Removed.into());
                }
                state.add_device(Introduction { name, ..device });
                if let Some(its) = state.devices.get_mut(&id).filter(|_| is_asked_about) {
                    its.concerns.insert(Concern::Joined, now_ms);
                }
                Ok(())
            })
        })?;
        if is_asked_about {
            let concern = Concern::Joined.name();
            tracing::warn!(device = %id, concern, "a device needs a look");
        }
        core.offer = None;
        core.attempts.clear();
        Ok(PairFinished {
            welcome,
            confirmation,
        })
    }

    pub fn is_known_to_nobody(&self) -> bool {
        let own = self.id();
        self.core().index.state.devices.keys().all(|id| *id == own)
    }
}

fn kind_of(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Computer => "device",
        DeviceKind::App => "app",
        DeviceKind::Phone => "phone",
        DeviceKind::Script => "script",
    }
}

fn already_there(index: &Index, machine: Option<&str>) -> Option<String> {
    let machine = machine?;
    let same = |info: &WorkerInfo| info.online && info.machine.as_deref() == Some(machine);
    let (id, _) = index.workers.iter().find(|(_, info)| same(info))?;
    index
        .state
        .devices
        .get(id)
        .map(|device| device.name.clone())
}

pub(super) fn another_name(state: &State, device: &Introduction) -> Option<String> {
    let taken = |name: &str| {
        let mut others = state.devices.iter();
        others
            .any(|(id, other)| *id != device.id && other.kind == device.kind && other.name == name)
    };
    let mut names = (2..).map(|n| format!("{} {n}", device.name));
    taken(&device.name)
        .then(|| names.find(|name| !taken(name)))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::bench::{Bench, Laptop, allow};
    use meh_link::{api::News, keys::DeviceKey, pairing::Joining};

    #[test]
    fn a_device_that_couldnt_be_saved_can_use_its_code_again() {
        let bench = Bench::new();
        let (gateway, before) = (&bench.gateway, bench.shown());
        let code = || "K7Q4M2".parse::<Code>().unwrap();
        gateway.offer(code());
        let device = Introduction {
            id: DeviceId::made_at(2),
            key: DeviceKey::generate().public(),
            name: "atlas".into(),
            kind: DeviceKind::Computer,
        };
        let pair = || {
            let (joining, message) = Joining::start(&code());
            let own_code = false;
            let started = gateway.pair_start(&PairStart { message, own_code })?;
            let seen = gateway.certificate().fingerprint();
            let (_, confirmation) = joining.prove(&started.message, seen, &device)?;
            gateway.pair_finish(&PairFinish {
                attempt: started.attempt,
                introduction: device.clone(),
                confirmation,
                machine: None,
            })
        };
        let database = bench.refuse("INSERT ON settings WHEN NEW.json LIKE '%atlas 2%'");
        let error = pair().unwrap_err();
        assert!(error.to_string().contains("disk full"), "{error}");
        allow(&database);
        assert_eq!(bench.shown(), before);
        assert_eq!(bench.after_a_restart(), before);

        pair().unwrap();
        let state = gateway.index().state;
        assert_eq!(state.devices[&device.id].name, "atlas 2");
        assert_eq!(bench.after_a_restart(), bench.shown());
        assert!(matches!(
            pair().unwrap_err(),
            GatewayError::Pairing(PairError::Expired)
        ));
    }

    #[test]
    fn a_device_is_never_there_without_the_question_about_it() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        Laptop::joins(gateway);
        let code = || "K7Q4M2".parse::<Code>().unwrap();
        gateway.offer(code());
        let device = Introduction {
            id: DeviceId::made_at(2),
            key: DeviceKey::generate().public(),
            name: "gpu-01".into(),
            kind: DeviceKind::Computer,
        };
        let pair = || {
            let (joining, message) = Joining::start(&code());
            let own_code = false;
            let started = gateway.pair_start(&PairStart { message, own_code })?;
            let seen = gateway.certificate().fingerprint();
            let (_, confirmation) = joining.prove(&started.message, seen, &device)?;
            let finished = gateway.pair_finish(&PairFinish {
                attempt: started.attempt,
                introduction: device.clone(),
                confirmation,
                machine: None,
            });
            finished.map(drop)
        };
        let is_asked_about = |state: &State| {
            let its = state.devices.get(&device.id);
            its.map(|its| its.concerns.contains_key(&Concern::Joined))
        };
        let (_, mut news) = gateway.news();
        assert_eq!(bench.refused_at_each_write(pair), 2);
        assert_eq!(bench.audited(), ["paired the device gpu-01"]);
        while let Ok((_, news)) = news.try_recv() {
            if let News::State { state, .. } = news {
                assert_ne!(is_asked_about(&state), Some(false));
            }
        }
        assert_eq!(is_asked_about(&gateway.index().state), Some(true));
    }
}
