use crate::{
    adapter::Cloud,
    aside::aside,
    harness::{AlsoTakes, one_that_takes},
};
use meh_link::{
    keys::replace_private,
    shared::{Connector, McpServer, Profile, Project, State},
};
use meh_proto::{
    id::{ConnectorId, ProjectId},
    profile::{Account, Harness},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
};

pub const GITHUB: &str = "github";

fn chatgpt() -> String {
    format!("{}-chatgpt-", one_that_takes(AlsoTakes::ChatGptPlan).slug())
}

pub fn key_name(harness: Harness, ends: &str) -> String {
    let ends: String = ends.chars().filter(char::is_ascii_alphanumeric).collect();
    format!("{}-key-{ends}", harness.slug())
}

pub fn cloud_name(cloud: &Cloud) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    let part = |text: &str| text.replace(|c| !safe(c), "_");
    format!(
        "{}-cloud-{}-in-{}",
        one_that_takes(AlsoTakes::CloudProject).slug(),
        part(&cloud.project),
        part(&cloud.location)
    )
}

pub fn chatgpt_name(id: &str) -> String {
    let safe = |c: &char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    format!(
        "{}{}",
        chatgpt(),
        id.chars().filter(safe).collect::<String>()
    )
}

pub fn is_chatgpt(name: &str) -> bool {
    name.starts_with(&chatgpt())
}

pub fn secret_name(project: ProjectId, name: &str) -> String {
    format!("project/{project}/{name}")
}

pub fn key_of(profile: &Profile) -> Option<String> {
    match &profile.account {
        Account::ApiKey { ends, .. } => Some(key_name(profile.harness, ends)),
        Account::ChatGpt { id, .. } => Some(chatgpt_name(id)),
        Account::Subscription { .. } | Account::AgentPlatform { .. } | Account::OnDevice { .. } => {
            None
        }
    }
}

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

    pub fn keep(&self, state: &State, new: &BTreeMap<String, String>) -> io::Result<()> {
        let used = used(state);
        let new = new.iter().filter(|(name, _)| used.contains(*name));
        self.edit(|held| held.extend(new.map(|(name, value)| (name.clone(), value.clone()))))
    }

    pub fn forget_unused(&self, state: &State) -> io::Result<()> {
        let used = used(state);
        self.edit(|held| held.retain(|name, _| used.contains(name)))
    }

    pub fn set(&self, name: &str, value: &str) -> io::Result<()> {
        self.edit(|held| {
            if value.is_empty() {
                held.remove(name);
            } else {
                held.insert(name.to_owned(), value.to_owned());
            }
        })
    }

    fn edit(&self, edit: impl FnOnce(&mut BTreeMap<String, String>)) -> io::Result<()> {
        let mut held = self.held.lock().unwrap();
        let mut new = held.clone();
        edit(&mut new);
        if new == *held {
            return Ok(());
        }
        let bytes = serde_json::to_vec(&new)?;
        aside(|| replace_private(&self.path, &bytes))?;
        *held = new;
        Ok(())
    }
}

pub fn used(state: &State) -> BTreeSet<String> {
    let keys = state.profiles.values().filter_map(key_of);
    let servers = state.projects.iter();
    let servers = servers.flat_map(|(id, project)| project_secrets(*id, project));
    let connectors = state.connectors.iter();
    let connectors = connectors.flat_map(|(id, connector)| connector_secrets(*id, connector));
    let github = std::iter::once(GITHUB.to_owned());
    let used = keys.chain(servers).chain(connectors).chain(github);
    used.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn whats_kept_for_an_account_is_never_called_something_else() {
        assert_eq!(key_name(Harness::ClaudeCode, "4f2a"), "claude-key-4f2a");
        assert_eq!(chatgpt_name("oaiapp_1"), "codex-chatgpt-oaiapp_1");
        assert!(is_chatgpt("codex-chatgpt-oaiapp_1") && !is_chatgpt("codex-key-4f2a"));
        let cloud = Cloud {
            project: "acme-1".into(),
            location: "global".into(),
        };
        assert_eq!(cloud_name(&cloud), "antigravity-cloud-acme-1-in-global");
    }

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
