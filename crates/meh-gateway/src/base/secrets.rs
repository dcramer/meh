use super::{
    StoreError,
    db::{Stored, Tx, text},
};
use meh_daemon_common::secrets::{
    EXPORT_KEY, chatgpt_account, chatgpt_name, connector_secret, is_chatgpt, is_provider_session,
    profile_key, provider_key, provider_session, provider_session_key, sign_in, whose_sign_in,
};
use meh_link::shared::ToolOwner;
use meh_proto::id::{ConnectorId, DeviceId, KeyId, ProfileId};
use rusqlite::{Connection, params};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

#[cfg(test)]
mod tests;

pub const TABLES: &str = "CREATE TABLE secrets (
    name TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    since_ms INTEGER,
    given TEXT
) STRICT, WITHOUT ROWID;";

pub const ENDING: &str = "CREATE TABLE ending (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    value TEXT NOT NULL,
    since_ms INTEGER NOT NULL
) STRICT;";

const LONGEST: usize = 16 * 1024;
const YOU: &str = "you";

#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: String) -> Self {
        Self(value)
    }

    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a secret")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecretId {
    Export,
    Key {
        profile: ProfileId,
    },
    Provider {
        key: KeyId,
    },
    ProviderSession {
        key: KeyId,
    },
    ChatGpt {
        account: String,
    },
    Connector {
        connector: ConnectorId,
        name: String,
    },
    SignIn {
        whose: ToolOwner,
    },
}

impl fmt::Display for SecretId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&match self {
            Self::Export => EXPORT_KEY.to_owned(),
            Self::Key { profile } => profile_key(*profile),
            Self::Provider { key } => provider_key(*key),
            Self::ProviderSession { key } => provider_session(*key),
            Self::ChatGpt { account } => chatgpt_name(account),
            Self::Connector { connector, name } => connector_secret(*connector, name),
            Self::SignIn { whose } => sign_in(*whose),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Given {
    ByYou,
    From(DeviceId),
}

impl Given {
    fn read(text: &str) -> Option<Self> {
        match text {
            YOU => Some(Self::ByYou),
            device => device.parse().ok().map(Self::From),
        }
    }
}

impl fmt::Display for Given {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ByYou => f.write_str(YOU),
            Self::From(device) => device.fmt(f),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    value: Secret,
    since_ms: Option<u64>,
    given: Option<Given>,
}

pub type EndingId = u64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ending {
    pub name: String,
    pub value: Secret,
    pub since_ms: u64,
}

type All = BTreeMap<String, Kept>;
type Changes<K = String, V = Kept> = BTreeMap<K, Option<V>>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Secrets {
    held: All,
    ending: BTreeMap<EndingId, Ending>,
}

fn ending(db: &Connection) -> Stored<BTreeMap<EndingId, Ending>> {
    let mut all = db.prepare("SELECT id, name, value, since_ms FROM ending")?;
    let rows = all.query_map([], |row| {
        let its = Ending {
            name: text(row, 1)?,
            value: Secret(text(row, 2)?),
            since_ms: row.get::<_, i64>(3)? as u64,
        };
        Ok((row.get::<_, i64>(0)? as u64, its))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

impl Secrets {
    pub fn load(db: &Connection) -> Stored<Self> {
        let mut all = db.prepare("SELECT name, value, since_ms, given FROM secrets")?;
        let rows = all.query_map([], |row| {
            let kept = Kept {
                value: Secret(text(row, 1)?),
                since_ms: row.get::<_, Option<i64>>(2)?.map(|at| at as u64),
                given: text(row, 3).ok().and_then(|given| Given::read(&given)),
            };
            Ok((text(row, 0)?, kept))
        })?;
        Ok(Self {
            held: rows.collect::<rusqlite::Result<_>>()?,
            ending: ending(db)?,
        })
    }

    pub fn to_end(&self) -> &BTreeMap<EndingId, Ending> {
        &self.ending
    }

    pub fn get(&self, id: &SecretId) -> Option<&Secret> {
        self.called(&id.to_string())
    }

    pub fn called(&self, name: &str) -> Option<&Secret> {
        self.held.get(name).map(|kept| &kept.value)
    }

    pub fn as_kept(&self, id: &SecretId) -> Option<&Kept> {
        self.held.get(&id.to_string())
    }

    pub fn sign_ins(&self) -> impl Iterator<Item = &Secret> {
        let its = self.held.iter();
        let its = its.filter(|(name, _)| whose_sign_in(name).is_some());
        its.map(|(_, kept)| &kept.value)
    }

    pub fn chatgpts(&self) -> impl Iterator<Item = String> {
        self.held.keys().filter_map(|name| chatgpt_account(name))
    }

    pub fn provider_sessions(&self) -> impl Iterator<Item = KeyId> {
        self.held
            .keys()
            .filter_map(|name| provider_session_key(name))
    }

    pub fn take(&mut self, changed: Changed) {
        put(&mut self.held, changed.held);
        put(&mut self.ending, changed.ending);
    }
}

fn put<K: Ord, V>(all: &mut BTreeMap<K, V>, changes: Changes<K, V>) {
    for (name, change) in changes {
        match change {
            Some(kept) => drop(all.insert(name, kept)),
            None => drop(all.remove(&name)),
        }
    }
}

pub struct Changed {
    held: Changes,
    ending: Changes<EndingId, Ending>,
    takes_away: bool,
}

impl Changed {
    pub fn took_any_away(&self) -> bool {
        self.takes_away
    }
}

pub struct StagedSecrets<'a> {
    before: &'a Secrets,
    now_ms: u64,
    held: Changes,
    ending: Changes<EndingId, Ending>,
}

impl<'a> StagedSecrets<'a> {
    pub fn new(before: &'a Secrets, now_ms: u64) -> Self {
        Self {
            before,
            now_ms,
            held: Changes::new(),
            ending: Changes::new(),
        }
    }

    pub fn get(&self, id: &SecretId) -> Option<&Secret> {
        self.called(&id.to_string())
    }

    pub fn called(&self, name: &str) -> Option<&Secret> {
        self.held(name).map(|kept| &kept.value)
    }

    pub fn as_kept(&self, id: &SecretId) -> Option<&Kept> {
        self.held(&id.to_string())
    }

    fn held(&self, name: &str) -> Option<&Kept> {
        match self.held.get(name) {
            Some(change) => change.as_ref(),
            None => self.before.held.get(name),
        }
    }

    pub fn set(&mut self, id: &SecretId, value: String, given: Option<Given>) -> Stored<()> {
        let kept = self.kept(value, given)?;
        let name = id.to_string();
        self.is_no_longer(&name, Some(&kept.value));
        self.held.insert(name, Some(kept));
        Ok(())
    }

    fn is_no_longer(&mut self, name: &str, instead: Option<&Secret>) -> Option<EndingId> {
        let has_to_end = whose_sign_in(name).is_some()
            || ((is_chatgpt(name) || is_provider_session(name)) && instead.is_none());
        let before = self.called(name).filter(|_| has_to_end);
        let before = before.filter(|before| Some(*before) != instead)?.clone();
        Some(self.ends(name.to_owned(), before))
    }

    fn ends(&mut self, name: String, value: Secret) -> EndingId {
        let last = |id: Option<&EndingId>| id.map_or(0, |id| id + 1);
        let id = self.now_ms.max(last(self.before.ending.keys().last()));
        let id = id.max(last(self.ending.keys().last()));
        let since_ms = self.now_ms;
        let ending = Ending {
            name,
            value,
            since_ms,
        };
        self.ending.insert(id, Some(ending));
        id
    }

    pub fn must_end(&mut self, id: &SecretId, value: String) {
        self.ends(id.to_string(), Secret(value));
    }

    pub fn must_end_id(&mut self, id: &SecretId, value: String) -> EndingId {
        self.ends(id.to_string(), Secret(value))
    }

    pub fn renew_to_end(&mut self, id: EndingId, value: String) {
        let its = match self.ending.get(&id) {
            Some(change) => change.as_ref(),
            None => self.before.ending.get(&id),
        };
        if let Some(its) = its.cloned() {
            let value = Secret(value);
            self.ending.insert(id, Some(Ending { value, ..its }));
        }
    }

    pub fn to_end_with(&self, value: &Secret) -> Option<EndingId> {
        let before = self.before.ending.iter();
        let before = before.filter(|(id, _)| !self.ending.contains_key(id));
        let new = self.ending.iter();
        let new = new.filter_map(|(id, its)| Some((id, its.as_ref()?)));
        let mut all = before.chain(new);
        all.find(|(_, its)| its.value == *value).map(|(id, _)| *id)
    }

    pub fn has_ended(&mut self, id: EndingId) {
        self.ending.insert(id, None);
    }

    pub fn renew(&mut self, name: &str, value: String) {
        let Some(before) = self.held(name).cloned() else {
            return;
        };
        let value = Secret(value);
        self.held
            .insert(name.to_owned(), Some(Kept { value, ..before }));
    }

    pub fn remove(&mut self, id: &SecretId) -> Option<EndingId> {
        let name = id.to_string();
        let ending = self.is_no_longer(&name, None);
        self.held.insert(name, None);
        ending
    }

    fn kept(&self, value: String, given: Option<Given>) -> Stored<Kept> {
        if value.len() > LONGEST {
            return Err(StoreError::TooLong);
        }
        Ok(Kept {
            value: Secret(value),
            since_ms: Some(self.now_ms),
            given,
        })
    }

    pub fn differs(&self) -> bool {
        let is_new =
            |all: &All, (name, change): (&String, &Option<Kept>)| all.get(name) != change.as_ref();
        let mut held = self.held.iter();
        held.any(|it| is_new(&self.before.held, it))
            || self
                .ending
                .iter()
                .any(|(id, its)| self.before.ending.get(id) != its.as_ref())
    }

    pub fn keep_only(&mut self, is_named: impl Fn(&str) -> bool) {
        let names = self.before.held.keys().chain(self.held.keys());
        let unused = names.filter(|name| !is_named(name)).cloned();
        for name in unused.collect::<BTreeSet<_>>() {
            self.is_no_longer(&name, None);
            self.held.insert(name, None);
        }
    }

    pub fn write(self, tx: &Tx) -> Stored<Changed> {
        let mut takes_away = false;
        for (name, change) in &self.held {
            let before = self.before.held.get(name);
            takes_away |= before.is_some() && before != change.as_ref();
            match change {
                now if now.as_ref() == before => continue,
                Some(kept) => tx.execute(
                    "INSERT INTO secrets (name, value, since_ms, given)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT (name) DO UPDATE SET value = excluded.value,
                         since_ms = excluded.since_ms, given = excluded.given",
                    params![
                        name,
                        kept.value.0,
                        kept.since_ms.map(|at| at as i64),
                        kept.given.map(|given| given.to_string())
                    ],
                )?,
                None => tx.execute("DELETE FROM secrets WHERE name = ?1", [name])?,
            };
        }
        for (id, change) in &self.ending {
            let was_there = self.before.ending.contains_key(id);
            takes_away |= was_there;
            match change {
                Some(its) => tx.execute(
                    "INSERT INTO ending (id, name, value, since_ms) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT (id) DO UPDATE SET value = excluded.value",
                    params![*id as i64, its.name, its.value.0, its.since_ms as i64],
                )?,
                None if was_there => {
                    tx.execute("DELETE FROM ending WHERE id = ?1", [*id as i64])?
                }
                None => continue,
            };
        }
        Ok(Changed {
            held: self.held,
            ending: self.ending,
            takes_away,
        })
    }
}
