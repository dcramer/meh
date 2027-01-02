mod wire;

pub use wire::{ANSWERS, Answer, CONNECT, Connect, Delivery, StreamEvent};

use crate::{
    Result, Step, View,
    base::{
        Tx,
        stored_values::{ValueKind, load_all, set},
    },
    shared::{account::that_is_on, sign_ins},
};
use aws_lc_rs::hmac;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use meh_link::shared::ToolOwner;
use meh_proto::extension::ExtensionId;
use rand::RngExt as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fmt,
    str::FromStr,
};
use tokio::sync::watch;

const MINUTE_MS: u64 = 60 * 1000;
const KEPT_UNUSED_MS: u64 = 2 * 60 * MINUTE_MS;
const NOTED_EVERY_MS: u64 = 40 * 1000;
const MOST_ADDRESSES: usize = 200;
const MOST_RECENT: usize = 1000;
const CONNECTED: &str = "connected";
const MCP_EVENTS: &str = "mcp_events/";

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Purpose {
    McpEvents { owner: ToolOwner, account: String },
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Address {
    key: String,
    signing_key: String,
    relay: String,
    used_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Relay {
    Missing,
    SignedOut(ExtensionId),
    SignedIn {
        extension: ExtensionId,
        host: String,
    },
}

#[derive(Clone, PartialEq)]
pub struct Target {
    pub extension: ExtensionId,
    pub host: String,
    pub signed_in_for: String,
    pub keys: BTreeMap<Purpose, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    Refused(String),
    Unreachable(String),
}

pub const ADDRESS_KEYS: (&str, &str) = ("kept", "kind = 'webhook_address'");

#[derive(Debug)]
pub struct State {
    addresses: BTreeMap<Purpose, Address>,
    connected_ms: Option<u64>,
    noted_ms: u64,
    urls: BTreeMap<Purpose, String>,
    trouble: Option<Trouble>,
    recent: VecDeque<String>,
    target: watch::Sender<Option<Target>>,
    connections: watch::Sender<u64>,
}

impl fmt::Display for Purpose {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::McpEvents { owner, account } => write!(f, "{MCP_EVENTS}{owner}/{account}"),
        }
    }
}

impl FromStr for Purpose {
    type Err = ();

    fn from_str(text: &str) -> std::result::Result<Self, ()> {
        let its = text.strip_prefix(MCP_EVENTS).ok_or(())?;
        let (owner, account) = its.rsplit_once('/').ok_or(())?;
        Ok(Self::McpEvents {
            owner: owner.parse().map_err(|_| ())?,
            account: account.to_owned(),
        })
    }
}

impl fmt::Debug for Address {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("an address")
    }
}

impl fmt::Debug for Target {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{} addresses at {}", self.keys.len(), self.host)
    }
}

pub fn address_of(key: &str) -> String {
    let key = URL_SAFE_NO_PAD.decode(key).unwrap_or_default();
    URL_SAFE_NO_PAD.encode(Sha256::digest(key))
}

impl Address {
    fn new(relay: &str, now_ms: u64) -> Self {
        let [key, signing_key]: [[u8; 32]; 2] = rand::rng().random();
        Self {
            key: URL_SAFE_NO_PAD.encode(key),
            signing_key: URL_SAFE_NO_PAD.encode(signing_key),
            relay: relay.to_owned(),
            used_ms: now_ms,
        }
    }

    fn id(&self) -> String {
        address_of(&self.key)
    }
}

impl State {
    pub fn targets(&self) -> watch::Receiver<Option<Target>> {
        self.target.subscribe()
    }

    pub fn connections(&self) -> watch::Receiver<u64> {
        self.connections.subscribe()
    }

    pub fn signing_key(&self, purpose: &Purpose, about: &str) -> Option<[u8; 32]> {
        let its = self.addresses.get(purpose)?;
        let key = hmac::Key::new(hmac::HMAC_SHA256, its.signing_key.as_bytes());
        hmac::sign(&key, about.as_bytes()).as_ref().try_into().ok()
    }

    pub fn url(&self, purpose: &Purpose) -> Option<&str> {
        self.urls.get(purpose).map(String::as_str)
    }

    pub fn trouble(&self) -> Option<&Trouble> {
        self.trouble.as_ref()
    }

    pub fn is_connected(&self) -> bool {
        !self.urls.is_empty()
    }

    pub fn whose(&self, address: &str) -> Option<Purpose> {
        let mut all = self.addresses.iter();
        let found = all.find(|(_, its)| its.id() == address);
        found.map(|(purpose, _)| purpose.clone())
    }

    pub fn is_new(&mut self, delivery: &str) -> bool {
        if self.recent.iter().any(|its| its == delivery) {
            return false;
        }
        self.recent.push_back(delivery.to_owned());
        let extra = self.recent.len().saturating_sub(MOST_RECENT);
        self.recent.drain(..extra);
        true
    }

    pub fn last_connected_ms(&self) -> Option<u64> {
        self.connected_ms
    }

    pub fn connected(&mut self, urls: BTreeMap<Purpose, String>) {
        (self.urls, self.trouble) = (urls, None);
        self.connections.send_modify(|count| *count += 1);
    }

    pub fn disconnected(&mut self, why: Option<Trouble>) {
        self.urls.clear();
        self.trouble = why.or(self.trouble.take());
        self.connections.send_modify(|count| *count += 1);
    }

    pub fn rests(&mut self) {
        self.disconnected(None);
        self.trouble = None;
    }

    pub fn is_to_note(&mut self, now_ms: u64) -> bool {
        self.connected_ms = Some(now_ms);
        now_ms >= self.noted_ms + NOTED_EVERY_MS
    }
}

pub fn load(tx: &Tx) -> Result<State> {
    let connected: BTreeMap<String, u64> = load_all(tx, ValueKind::WebhooksConnected)?;
    Ok(State {
        addresses: load_all(tx, ValueKind::WebhookAddress)?,
        connected_ms: connected.get(CONNECTED).copied(),
        noted_ms: 0,
        urls: BTreeMap::new(),
        trouble: None,
        recent: VecDeque::new(),
        target: watch::Sender::new(None),
        connections: watch::Sender::new(0),
    })
}

pub fn note_connected(step: &mut Step) -> Result<()> {
    let now_ms = step.now_ms();
    set(
        step.tx(),
        ValueKind::WebhooksConnected,
        &CONNECTED,
        Some(&now_ms),
    )?;
    step.change(move |state: &mut State| state.noted_ms = now_ms);
    Ok(())
}

fn put(step: &mut Step, purpose: Purpose, address: Option<Address>) -> Result<()> {
    set(
        step.tx(),
        ValueKind::WebhookAddress,
        &purpose,
        address.as_ref(),
    )?;
    step.change(move |state: &mut State| {
        match address {
            Some(address) => state.addresses.insert(purpose, address),
            None => state.addresses.remove(&purpose),
        };
    });
    Ok(())
}

pub fn keep(step: &mut Step, used: &BTreeSet<Purpose>, relay: &str) -> Result<()> {
    let (now_ms, all) = (step.now_ms(), &step.mine::<State>().addresses);
    let is_old = |its: &Address, after_ms: u64| now_ms > its.used_ms + after_ms;
    let mut changed = vec![];
    for purpose in used {
        let address = match all.get(purpose).filter(|its| its.relay == relay) {
            Some(its) if !is_old(its, KEPT_UNUSED_MS / 4) => continue,
            Some(its) => Address {
                used_ms: now_ms,
                ..its.clone()
            },
            None => Address::new(relay, now_ms),
        };
        changed.push((purpose.clone(), Some(address)));
    }
    let unused = all.iter().filter(|(purpose, _)| !used.contains(purpose));
    let gone = unused.filter(|(_, its)| is_old(its, KEPT_UNUSED_MS));
    changed.extend(gone.map(|(purpose, _)| (purpose.clone(), None)));
    for (purpose, address) in changed {
        put(step, purpose, address)?;
    }
    Ok(())
}

pub fn relay(view: &View) -> Relay {
    let settings = &view.index().state;
    let mut signed_out = None;
    for id in settings.extensions.keys() {
        let Ok(id) = id.parse::<ExtensionId>() else {
            continue;
        };
        let Ok(ours) = that_is_on(settings, id) else {
            continue;
        };
        let Some(host) = ours.webhook_relay_host() else {
            continue;
        };
        if sign_ins::lasts(view, id.into()) {
            return Relay::SignedIn {
                extension: id,
                host: host.to_owned(),
            };
        }
        signed_out = signed_out.or(Some(id));
    }
    signed_out.map_or(Relay::Missing, Relay::SignedOut)
}

pub fn aim(view: &mut View) -> bool {
    let target = match relay(view) {
        Relay::SignedIn { extension, host } => {
            let signed_in_for = view.index().state.resource_sign_in(extension);
            let addresses = &view.mine::<State>().addresses;
            let its = addresses.iter().filter(|(_, its)| its.relay == host);
            let mut newest: Vec<_> = its.collect();
            newest.sort_by_key(|(_, its)| std::cmp::Reverse(its.used_ms));
            let keys = newest.into_iter().take(MOST_ADDRESSES);
            let keys: BTreeMap<_, _> = keys
                .map(|(purpose, its)| (purpose.clone(), its.key.clone()))
                .collect();
            signed_in_for
                .filter(|_| !keys.is_empty())
                .map(|signed_in_for| Target {
                    extension,
                    host,
                    signed_in_for,
                    keys,
                })
        }
        Relay::Missing | Relay::SignedOut(_) => None,
    };
    let is_wanted = target.is_some();
    let state = view.mine_mut::<State>();
    let has_changed = state.target.send_if_modified(|now| {
        let has_changed = *now != target;
        *now = target;
        has_changed
    });
    if has_changed {
        state.trouble = None;
    }
    is_wanted
}

#[cfg(test)]
mod tests;
