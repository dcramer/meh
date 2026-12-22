mod challenges;
#[cfg(test)]
mod tests;

pub use challenges::Challenges;

use crate::gateway::{
    GatewayError, Result,
    shared::{api::Room, signing_in::random},
};
use challenges::Used;
use meh_link::{
    api::{Hidden, Moved, Scope, members::SignIn, proof_of_key},
    keys::{PublicKey, Purpose},
    pairing::{Bytes, DeviceKind, Fingerprint},
    shared::{State, shares},
};
use meh_proto::id::{DeviceId, ProjectId};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use tokio::sync::watch;

const TOKEN_LIFE: Duration = Duration::from_secs(10 * 60);
const MOST_TOKENS: usize = 16;
const TICKET_LIFE: Duration = Duration::from_secs(10 * 60);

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
        use Scope::{Admin, App, Install, Member, Operate, Profiles, Read, Work};
        match self {
            Self::App => &[Read, Operate, Profiles, Admin, App, Install, Member],
            Self::Script => &[Read, Operate, Profiles, Admin, Member],
            Self::Phone => &[Read, Operate, Profiles, Member],
            Self::Worker => &[Work, Member],
            Self::Gateway => &[Read, Operate, Profiles, Admin, Work, Install, Member],
        }
    }

    fn why_not(self, scopes: &[Scope]) -> &'static str {
        match self {
            _ if scopes == [Scope::Work] => "only a worker can take orders",
            Self::Worker => "only a client can do that. This device just runs threads",
            Self::Phone => "a phone can't do that. Do it in the desktop app",
            Self::App | Self::Script | Self::Gateway => "only the desktop app can do that",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caller(DeviceId);

impl Caller {
    pub fn device(&self) -> DeviceId {
        self.0
    }
}

#[derive(Clone)]
pub struct Identity {
    pub gateway: DeviceId,
    pub key: PublicKey,
    pub name: String,
    pub certificate: Fingerprint,
}

pub enum Moving {
    No,
    Taking,
    From(DeviceId),
    To(String),
    Done(Box<Moved>),
}

struct Expecting {
    app: DeviceId,
    from: DeviceId,
    ticket: Hidden,
    until: Instant,
    is_arriving: bool,
}

pub struct Access {
    is: Identity,
    moving: Moving,
    expecting: Option<Expecting>,
    challenges: Challenges,
    used_challenges: Used,
    tokens: HashMap<String, (DeviceId, Instant)>,
    sessions: HashMap<DeviceId, watch::Sender<()>>,
    room: Room,
}

impl Access {
    pub fn new(is: Identity, challenges: Challenges) -> Self {
        Self {
            is,
            moving: Moving::No,
            expecting: None,
            challenges,
            used_challenges: Used::default(),
            tokens: HashMap::new(),
            sessions: HashMap::new(),
            room: Room::default(),
        }
    }

    pub fn identity(&self) -> &Identity {
        &self.is
    }

    pub fn challenge(&self) -> Bytes {
        Bytes(self.challenges.make())
    }

    pub fn is_who_it_says(&mut self, settings: &State, says: &SignIn) -> Result<()> {
        if !self.challenges.is_open(&says.challenge.0) {
            return Err(GatewayError::SignedOut);
        }
        let key = match (settings.devices.get(&says.device), &self.moving) {
            (Some(device), _) => device.key,
            (None, Moving::Taking) => return Err(GatewayError::Moving(self.is.name.clone())),
            (None, _) => return Err(GatewayError::NotPaired),
        };
        let proof = proof_of_key(self.is.gateway, &says.challenge);
        key.verify(Purpose::SignIn, &proof, &says.signature.0)
            .map_err(|_| GatewayError::NotPaired)?;
        not_suspended(settings, says.device)?;
        match self.used_challenges.is_new(&says.challenge.0) {
            true => Ok(()),
            false => Err(GatewayError::SignedOut),
        }
    }

    pub fn gives_a_token(&mut self, device: DeviceId) -> (Hidden, Duration) {
        let token = random();
        (Hidden(token.clone()), self.gives(device, token))
    }

    pub fn gives(&mut self, device: DeviceId, token: String) -> Duration {
        let now = Instant::now();
        self.tokens.retain(|_, (_, until)| *until > now);
        let its = self.tokens.iter().filter(|(_, (its, _))| *its == device);
        if its.clone().count() >= MOST_TOKENS {
            let oldest = its.min_by_key(|(_, (_, until))| *until);
            let oldest = oldest.map(|(token, _)| token.clone());
            oldest.and_then(|token| self.tokens.remove(&token));
        }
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
        let app = self.expecting.as_ref().map(|it| it.app);
        let may_ask = |app| is_in(settings, app) && self.beyond_doubt(settings, app).is_ok();
        if !app.is_some_and(may_ask) {
            self.expecting = None;
        }
        self.tokens
            .retain(|_, (device, _)| is_in(settings, *device));
        self.sessions.retain(|device, _| is_in(settings, *device));
    }

    pub fn room(&self) -> Room {
        self.room.clone()
    }

    pub fn own(&self) -> DeviceId {
        self.is.gateway
    }

    pub fn moving(&self) -> &Moving {
        &self.moving
    }

    pub fn moves(&mut self, moving: Moving) {
        self.moving = moving;
    }

    pub fn expect(&mut self, app: DeviceId, from: DeviceId) -> Hidden {
        let ticket = Hidden(random());
        self.expecting = Some(Expecting {
            app,
            from,
            ticket: ticket.clone(),
            until: Instant::now() + TICKET_LIFE,
            is_arriving: false,
        });
        ticket
    }

    pub fn expects(&self, ticket: &Hidden) -> bool {
        let expecting = self.expecting.as_ref();
        expecting
            .is_some_and(|it| it.ticket == *ticket && !it.is_arriving && it.until > Instant::now())
    }

    pub fn begins_to_arrive(&mut self, from: DeviceId, ticket: &Hidden) -> Result<()> {
        self.is_the_gateway()?;
        let is_expected = self.expects(ticket);
        let expected = self.expecting.take_if(|_| is_expected);
        let mut expected = expected
            .filter(|it| it.from == from)
            .ok_or(GatewayError::SignedOut)?;
        expected.is_arriving = true;
        self.expecting = Some(expected);
        Ok(())
    }

    pub fn arrives_no_more(&mut self, ticket: &Hidden) {
        let expecting = self.expecting.as_mut();
        if let Some(its) = expecting.filter(|it| it.ticket == *ticket) {
            its.is_arriving = false;
        }
    }

    pub fn takes_from(&mut self, from: DeviceId, ticket: &Hidden) -> Result<()> {
        self.is_the_gateway()?;
        let arrived = self
            .expecting
            .take_if(|it| it.is_arriving && it.from == from && it.ticket == *ticket);
        arrived.ok_or(GatewayError::SignedOut)?;
        self.moving = Moving::Taking;
        Ok(())
    }

    pub fn is_the_gateway(&self) -> Result<()> {
        match &self.moving {
            Moving::No => Ok(()),
            Moving::Taking | Moving::From(_) => Err(GatewayError::Moving(self.is.name.clone())),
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
            _ if device == self.is.gateway => Role::Gateway,
            DeviceKind::App => Role::App,
            DeviceKind::Script => Role::Script,
            DeviceKind::Phone => Role::Phone,
            DeviceKind::Computer => Role::Worker,
            DeviceKind::Unknown => return Err(not_known()),
        })
    }

    pub fn beyond_doubt(&self, settings: &State, device: DeviceId) -> Result<()> {
        let its = settings.devices.get(&device);
        let is_trusted = its.is_some_and(|its| its.concerns.is_empty());
        if device == self.is.gateway || is_trusted {
            return Ok(());
        }
        let why = "there's a question about this device itself. Answer it on another one of yours, or connect this one again with a code from your gateway";
        Err(GatewayError::Worker(why.into()))
    }

    pub fn not_the_gateway(&self, device: DeviceId) -> Result<()> {
        if device != self.is.gateway {
            return Ok(());
        }
        let why = "that's your gateway. Make another device the gateway first";
        Err(GatewayError::Worker(why.into()))
    }
}

pub fn not_known() -> GatewayError {
    let why = "your gateway doesn't know this kind of device yet. Update the gateway first";
    GatewayError::Worker(why.into())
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
