use super::{
    StoreError,
    db::{Stored, Tx},
};
use crate::secrets::{
    GITHUB, chatgpt_name, connector_secret, connector_sign_in, is_chatgpt, is_sign_in, key_name,
    secret_name,
};
use meh_proto::{
    id::{ConnectorId, DeviceId, ProjectId},
    profile::Harness,
};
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
    GitHub,
    Key {
        harness: Harness,
        ends: String,
    },
    ChatGpt {
        account: String,
    },
    Project {
        project: ProjectId,
        name: String,
    },
    Connector {
        connector: ConnectorId,
        name: String,
    },
    SignIn {
        connector: ConnectorId,
    },
}

impl fmt::Display for SecretId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&match self {
            Self::GitHub => GITHUB.to_owned(),
            Self::Key { harness, ends } => key_name(*harness, ends),
            Self::ChatGpt { account } => chatgpt_name(account),
            Self::Project { project, name } => secret_name(*project, name),
            Self::Connector { connector, name } => connector_secret(*connector, name),
            Self::SignIn { connector } => connector_sign_in(*connector),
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
struct Kept {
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
    nobodys: All,
    ending: BTreeMap<EndingId, Ending>,
}

fn ending(db: &Connection) -> Stored<BTreeMap<EndingId, Ending>> {
    let mut all = db.prepare("SELECT id, name, value, since_ms FROM ending")?;
    let rows = all.query_map([], |row| {
        let its = Ending {
            name: row.get(1)?,
            value: Secret(row.get(2)?),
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
            let given: Option<String> = row.get(3)?;
            let kept = Kept {
                value: Secret(row.get(1)?),
                since_ms: row.get::<_, Option<i64>>(2)?.map(|at| at as u64),
                given: given.and_then(|given| Given::read(&given)),
            };
            Ok((row.get(0)?, kept))
        })?;
        Ok(Self {
            held: rows.collect::<rusqlite::Result<_>>()?,
            nobodys: All::new(),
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

    pub fn waits(&self, name: &str) -> bool {
        self.nobodys.contains_key(name)
    }

    pub fn chatgpts(&self) -> Vec<(String, Secret)> {
        let its = self.held.iter().filter(|(name, _)| is_chatgpt(name));
        its.map(|(name, kept)| (name.clone(), kept.value.clone()))
            .collect()
    }

    pub fn take(&mut self, changed: Changed) {
        put(&mut self.held, changed.held);
        put(&mut self.nobodys, changed.nobodys);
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
    nobodys: Changes,
    ending: Changes<EndingId, Ending>,
    pub forgotten: Vec<(String, Secret)>,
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
    nobodys: Changes,
    ending: Changes<EndingId, Ending>,
    forgotten: Vec<(String, Secret)>,
}

impl<'a> StagedSecrets<'a> {
    pub fn new(before: &'a Secrets, now_ms: u64) -> Self {
        Self {
            before,
            now_ms,
            held: Changes::new(),
            nobodys: Changes::new(),
            ending: Changes::new(),
            forgotten: vec![],
        }
    }

    pub fn get(&self, id: &SecretId) -> Option<&Secret> {
        self.called(&id.to_string())
    }

    pub fn called(&self, name: &str) -> Option<&Secret> {
        self.held(name).map(|kept| &kept.value)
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
        self.nobodys.insert(name.clone(), None);
        self.held.insert(name, Some(kept));
        Ok(())
    }

    fn is_no_longer(&mut self, name: &str, instead: Option<&Secret>) -> Option<EndingId> {
        let before = self.called(name).filter(|_| is_sign_in(name));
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

    pub fn must_end(&mut self, id: &SecretId, value: String) -> EndingId {
        self.ends(id.to_string(), Secret(value))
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

    pub fn set_once_its_named(
        &mut self,
        id: &SecretId,
        value: String,
        given: Option<Given>,
    ) -> Stored<()> {
        let kept = self.kept(value, given)?;
        self.nobodys.insert(id.to_string(), Some(kept));
        Ok(())
    }

    pub fn remove(&mut self, id: &SecretId) -> Option<EndingId> {
        let name = id.to_string();
        let ending = self.is_no_longer(&name, None);
        self.nobodys.insert(name.clone(), None);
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
        let mut nobodys = self.nobodys.iter();
        held.any(|it| is_new(&self.before.held, it))
            || nobodys.any(|it| is_new(&self.before.nobodys, it))
            || self
                .ending
                .iter()
                .any(|(id, its)| self.before.ending.get(id) != its.as_ref())
    }

    pub fn keep_only(&mut self, is_named: impl Fn(&str) -> bool) {
        let mut nobodys = self.before.nobodys.clone();
        put(&mut nobodys, self.nobodys.clone());
        for (name, kept) in nobodys {
            if is_named(&name) {
                self.nobodys.insert(name.clone(), None);
                self.held.insert(name, Some(kept));
            }
        }
        let names = self.before.held.keys().chain(self.held.keys());
        let unused = names.filter(|name| !is_named(name)).cloned();
        for name in unused.collect::<BTreeSet<_>>() {
            self.is_no_longer(&name, None);
            if let Some(kept) = self.held(&name).filter(|_| !is_sign_in(&name)).cloned() {
                self.forgotten.push((name.clone(), kept.value));
            }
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
                    "INSERT OR REPLACE INTO secrets (name, value, since_ms, given)
                     VALUES (?1, ?2, ?3, ?4)",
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
                    "INSERT INTO ending (id, name, value, since_ms) VALUES (?1, ?2, ?3, ?4)",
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
            nobodys: self.nobodys,
            ending: self.ending,
            forgotten: self.forgotten,
            takes_away,
        })
    }
}
