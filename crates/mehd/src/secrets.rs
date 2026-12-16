//! API keys, MCP servers' secrets, and sign-ins to ChatGPT. The gateway keeps them and
//! lends each worker what it has a use for. Apps never get them back.

use meh_link::shared::{Connector, McpServer, Profile, Project, State};
use meh_proto::{
    id::{ConnectorId, ProjectId},
    profile::{Account, Harness},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

const CHATGPT: &str = "codex-chatgpt-";

/// Also the name of the key's own settings folder.
pub fn key_name(harness: Harness, ends: &str) -> String {
    let harness = match harness {
        Harness::ClaudeCode => "claude",
        Harness::Codex => "codex",
    };
    let ends: String = ends.chars().filter(char::is_ascii_alphanumeric).collect();
    format!("{harness}-key-{ends}")
}

/// Where a ChatGPT sign-in is kept. A worker is lent its access token by the same name.
pub fn chatgpt_name(id: &str) -> String {
    let safe = |c: &char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    format!("{CHATGPT}{}", id.chars().filter(safe).collect::<String>())
}

pub fn is_chatgpt(name: &str) -> bool {
    name.starts_with(CHATGPT)
}

pub fn secret_name(project: ProjectId, name: &str) -> String {
    format!("project/{project}/{name}")
}

/// `None` for a subscription that its agent signs in to, which only that agent ever has (M4).
pub fn key_of(profile: &Profile) -> Option<String> {
    match &profile.account {
        Account::ApiKey { ends, .. } => Some(key_name(profile.harness, ends)),
        Account::ChatGpt { id, .. } => Some(chatgpt_name(id)),
        Account::Subscription { .. } => None,
    }
}

/// Where each of a server's secrets goes, and what it's called.
pub fn server_secrets(server: &McpServer) -> BTreeMap<String, String> {
    match server {
        McpServer::Command { secrets, .. } => {
            secrets.iter().map(|s| (s.clone(), s.clone())).collect()
        }
        McpServer::Http { secrets, .. } => secrets.clone(),
    }
}

pub fn project_secrets(id: ProjectId, project: &Project) -> impl Iterator<Item = String> {
    let all = project.servers.values().flat_map(server_secrets);
    all.map(move |(_, secret)| secret_name(id, &secret))
}

pub fn connector_secret(id: ConnectorId, name: &str) -> String {
    format!("connector/{id}/{name}")
}

pub fn connector_sign_in(id: ConnectorId) -> String {
    format!("sign-in/{id}")
}

pub fn is_sign_in(name: &str) -> bool {
    name.starts_with("sign-in/")
}

pub fn signs_in(connector: &Connector) -> bool {
    matches!(connector.server, McpServer::Http { sign_in: true, .. })
}

pub fn connector_secrets(
    id: ConnectorId,
    connector: &Connector,
) -> impl Iterator<Item = String> + use<> {
    let all = server_secrets(&connector.server).into_values();
    let sign_in = signs_in(connector).then(|| connector_sign_in(id));
    all.map(move |secret| connector_secret(id, &secret))
        .chain(sign_in)
}

pub struct Secrets {
    path: PathBuf,
    held: Mutex<BTreeMap<String, String>>,
}

impl Secrets {
    pub fn open(path: &Path) -> io::Result<Self> {
        let held = match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|_| io::Error::other(format!("{} is damaged", path.display())))?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
            Err(error) => return Err(error),
        };
        Ok(Self {
            path: path.to_owned(),
            held: Mutex::new(held),
        })
    }

    pub fn get(&self, name: &str) -> Option<String> {
        self.held.lock().unwrap().get(name).cloned()
    }

    pub fn all(&self) -> BTreeMap<String, String> {
        self.held.lock().unwrap().clone()
    }

    pub fn chatgpts(&self) -> Vec<(String, String)> {
        self.called(is_chatgpt)
    }

    pub fn sign_ins(&self) -> Vec<(String, String)> {
        self.called(is_sign_in)
    }

    fn called(&self, is_it: fn(&str) -> bool) -> Vec<(String, String)> {
        let held = self.held.lock().unwrap();
        let its = held.iter().filter(|(name, _)| is_it(name));
        its.map(|(name, kept)| (name.clone(), kept.clone()))
            .collect()
    }

    /// Keep those that a profile or a server uses, and forget the rest. `new` ones wait
    /// until something does: a key is typed before its profile is made.
    pub fn settle(&self, state: &State, new: &mut BTreeMap<String, String>) -> io::Result<()> {
        let keys = state.profiles.values().filter_map(key_of);
        let servers = state.projects.iter();
        let servers = servers.flat_map(|(id, project)| project_secrets(*id, project));
        let connectors = state.connectors.iter();
        let connectors = connectors.flat_map(|(id, connector)| connector_secrets(*id, connector));
        let used: BTreeSet<String> = keys.chain(servers).chain(connectors).collect();
        let unused = |name: &String| !used.contains(name);
        let held: Vec<_> = self.held.lock().unwrap().keys().cloned().collect();
        for name in held.into_iter().filter(unused) {
            self.set(&name, "")?;
        }
        for name in used {
            if let Some(value) = new.remove(&name) {
                self.set(&name, &value)?;
            }
        }
        Ok(())
    }

    /// An empty value removes it.
    pub fn set(&self, name: &str, value: &str) -> io::Result<()> {
        let mut held = self.held.lock().unwrap();
        let mut new = held.clone();
        if value.is_empty() {
            new.remove(name);
        } else {
            new.insert(name.to_owned(), value.to_owned());
        }
        write_private(&self.path, &serde_json::to_vec(&new)?)?;
        *held = new;
        Ok(())
    }
}

/// Written beside the old file and swapped in, so a crash leaves one or the other,
/// and never readable by anyone else.
pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let new = path.with_extension("new");
    let _ = fs::remove_file(&new);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&new)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(new, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn kept_privately_and_removed_when_emptied() {
        let path = std::env::temp_dir().join(format!("meh-secrets-{}", rand::random::<u64>()));
        let secrets = Secrets::open(&path).unwrap();
        secrets.set("a", "one").unwrap();
        secrets.set("b", "two").unwrap();
        secrets.set("a", "").unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let again = Secrets::open(&path).unwrap();
        assert_eq!(
            (again.get("a"), again.get("b").as_deref()),
            (None, Some("two"))
        );
        fs::write(&path, "damaged").unwrap();
        assert!(
            Secrets::open(&path).is_err(),
            "never replaced without saying so"
        );
        fs::remove_file(path).unwrap();
    }
}
