#[cfg(test)]
mod tests;

use crate::gateway::{GatewayError, Result};
use meh_link::{
    api::{Moved, Scope},
    pairing::DeviceKind,
    shared::{State, shares},
};
use meh_proto::id::{DeviceId, ProjectId};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use tokio::sync::watch;

const TOKEN_LIFE: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    App,
    Script,
    Phone,
    Worker,
    Gateway,
}

impl Role {
    fn scopes(self) -> &'static [Scope] {
        use Scope::{Admin, App, Member, Operate, Read, Work};
        match self {
            Self::App => &[Read, Operate, Admin, App, Member],
            Self::Script => &[Read, Operate, Admin, Member],
            Self::Phone => &[Read, Operate, Member],
            Self::Worker => &[Work, Member],
            Self::Gateway => &[Read, Operate, Admin, Work, Member],
        }
    }

    fn why_not(self, scopes: &[Scope]) -> &'static str {
        match self {
            _ if scopes == [Scope::Work] => "only a worker can take orders",
            Self::Worker => "only a client can do that. This device just runs threads",
            Self::Phone => {
                "a phone can only use threads and start new projects. Do this in the desktop app"
            }
            Self::App | Self::Script | Self::Gateway => "only the desktop app can do that",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Caller(DeviceId);

impl Caller {
    pub fn device(&self) -> DeviceId {
        self.0
    }
}

pub enum Moving {
    No,
    Taking,
    From(DeviceId),
    To(String),
    Done(Box<Moved>),
}

pub struct Access {
    own: DeviceId,
    name: String,
    moving: Moving,
    tokens: HashMap<String, (DeviceId, Instant)>,
    sessions: HashMap<DeviceId, watch::Sender<()>>,
}

impl Access {
    pub fn new(own: DeviceId, name: String) -> Self {
        Self {
            own,
            name,
            moving: Moving::No,
            tokens: HashMap::new(),
            sessions: HashMap::new(),
        }
    }

    pub fn gives(&mut self, device: DeviceId, token: String) -> Duration {
        let now = Instant::now();
        self.tokens.retain(|_, (_, until)| *until > now);
        self.tokens.insert(token, (device, now + TOKEN_LIFE));
        TOKEN_LIFE
    }

    pub fn who_has(&mut self, token: &str) -> Result<(DeviceId, watch::Receiver<()>)> {
        let its = self.tokens.get(token);
        let its = its.filter(|(_, until)| *until > Instant::now());
        let (device, _) = *its.ok_or(GatewayError::SignedOut)?;
        let session = self.sessions.entry(device);
        let session = session.or_insert_with(|| watch::channel(()).0);
        Ok((device, session.subscribe()))
    }

    pub fn ends_for_who_is_out(&mut self, settings: &State) {
        self.tokens
            .retain(|_, (device, _)| is_in(settings, *device));
        self.sessions.retain(|device, _| is_in(settings, *device));
    }

    pub fn own(&self) -> DeviceId {
        self.own
    }

    pub fn moving(&self) -> &Moving {
        &self.moving
    }

    pub fn moves(&mut self, moving: Moving) {
        self.moving = moving;
    }

    pub fn is_the_gateway(&self) -> Result<()> {
        match &self.moving {
            Moving::No => Ok(()),
            Moving::Taking | Moving::From(_) => Err(GatewayError::Moving(self.name.clone())),
            Moving::To(name) => Err(GatewayError::Moving(name.clone())),
            Moving::Done(to) => Err(GatewayError::Moved(to.clone())),
        }
    }

    pub fn admits(&self, settings: &State, device: DeviceId, scopes: &[Scope]) -> Result<Caller> {
        match &self.moving {
            Moving::From(before) if *before == device => {}
            Moving::To(_) if scopes == [Scope::Work] => {}
            _ => self.is_the_gateway()?,
        }
        not_suspended(settings, device)?;
        self.may(settings, device, scopes)
    }

    pub fn may(&self, settings: &State, device: DeviceId, scopes: &[Scope]) -> Result<Caller> {
        let role = self.role(settings, device)?;
        match scopes.iter().any(|scope| role.scopes().contains(scope)) {
            true => Ok(Caller(device)),
            false => Err(GatewayError::Worker(role.why_not(scopes).into())),
        }
    }

    fn role(&self, settings: &State, device: DeviceId) -> Result<Role> {
        let its = settings.devices.get(&device);
        let kind = its.ok_or(GatewayError::NotPaired)?.kind;
        Ok(match kind {
            _ if device == self.own => Role::Gateway,
            DeviceKind::App => Role::App,
            DeviceKind::Script => Role::Script,
            DeviceKind::Phone => Role::Phone,
            DeviceKind::Computer => Role::Worker,
        })
    }

    pub fn beyond_doubt(&self, settings: &State, device: DeviceId) -> Result<()> {
        let its = settings.devices.get(&device);
        let is_trusted = its.is_some_and(|its| its.concerns.is_empty());
        if device == self.own || is_trusted {
            return Ok(());
        }
        let why = "there's a question about this device itself. Answer it on another one of yours, or connect this one again with a code from your gateway";
        Err(GatewayError::Worker(why.into()))
    }

    pub fn not_the_gateway(&self, device: DeviceId) -> Result<()> {
        if device != self.own {
            return Ok(());
        }
        let why = "that's your gateway. Make another device the gateway first";
        Err(GatewayError::Worker(why.into()))
    }
}

pub fn not_itself(caller: DeviceId, device: DeviceId) -> Result<()> {
    if caller != device {
        return Ok(());
    }
    let why = "a device can't do that to itself. Do it on another one of yours";
    Err(GatewayError::Worker(why.into()))
}

pub fn not_suspended(settings: &State, device: DeviceId) -> Result<()> {
    let its = settings.devices.get(&device);
    match its.is_some_and(|its| its.suspended.is_some()) {
        true => Err(GatewayError::Suspended),
        false => Ok(()),
    }
}

pub fn is_in(settings: &State, device: DeviceId) -> bool {
    let its = settings.devices.get(&device);
    its.is_some_and(|its| its.suspended.is_none())
}

pub fn is_for(settings: &State, device: DeviceId, project: ProjectId) -> bool {
    let Some(device) = settings.devices.get(&device) else {
        return false;
    };
    match settings.projects.get(&project) {
        Some(project) => shares(&project.group, &device.group),
        None => device.group.is_none(),
    }
}
