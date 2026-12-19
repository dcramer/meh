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

const LONGEST: usize = 16 * 1024;
const YOU: &str = "you";

#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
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

type All = BTreeMap<String, Kept>;
type Changes = BTreeMap<String, Option<Kept>>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Secrets {
    held: All,
    nobodys: All,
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
        })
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
        self.those(is_chatgpt)
    }

    pub fn sign_ins(&self) -> Vec<(String, Secret)> {
        self.those(is_sign_in)
    }

    fn those(&self, are: fn(&str) -> bool) -> Vec<(String, Secret)> {
        let its = self.held.iter().filter(|(name, _)| are(name));
        its.map(|(name, kept)| (name.clone(), kept.value.clone()))
            .collect()
    }

    pub fn take(&mut self, changed: Changed) {
        put(&mut self.held, changed.held);
        put(&mut self.nobodys, changed.nobodys);
    }
}

fn put(all: &mut All, changes: Changes) {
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
    forgotten: Vec<(String, Secret)>,
}

impl<'a> StagedSecrets<'a> {
    pub fn new(before: &'a Secrets, now_ms: u64) -> Self {
        Self {
            before,
            now_ms,
            held: Changes::new(),
            nobodys: Changes::new(),
            forgotten: vec![],
        }
    }

    pub fn get(&self, id: &SecretId) -> Option<&Secret> {
        self.held(&id.to_string()).map(|kept| &kept.value)
    }

    fn held(&self, name: &str) -> Option<&Kept> {
        match self.held.get(name) {
            Some(change) => change.as_ref(),
            None => self.before.held.get(name),
        }
    }

    pub fn set(&mut self, id: &SecretId, value: String, given: Option<Given>) -> Stored<()> {
        let kept = self.kept(value, given)?;
        self.nobodys.insert(id.to_string(), None);
        self.held.insert(id.to_string(), Some(kept));
        Ok(())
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

    pub fn remove(&mut self, id: &SecretId) {
        self.nobodys.insert(id.to_string(), None);
        self.held.insert(id.to_string(), None);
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
            if let Some(kept) = self.held(&name).cloned() {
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
        Ok(Changed {
            held: self.held,
            nobodys: self.nobodys,
            forgotten: self.forgotten,
            takes_away,
        })
    }
}
