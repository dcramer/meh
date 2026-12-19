use crate::{
    harness::{AlsoTakes, one_that_takes},
    runner::Cloud,
};
use meh_link::shared::{Connector, McpServer, Profile, Project};
use meh_proto::{
    id::{ConnectorId, ProfileId, ProjectId},
    profile::{Account, Harness},
};
use std::collections::BTreeMap;

pub const GITHUB: &str = "github";

fn chatgpt() -> String {
    format!("{}-chatgpt-", one_that_takes(AlsoTakes::ChatGptPlan).slug())
}

pub fn profile_key(id: ProfileId) -> String {
    format!("key/{id}")
}

pub fn is_profile_key(name: &str) -> bool {
    name.starts_with("key/")
}

pub fn key_name(harness: Harness, ends: &str) -> String {
    format!("{}{}", harness.slug(), key_ending(ends))
}

pub fn key_ending(ends: &str) -> String {
    let ends: String = ends.chars().filter(char::is_ascii_alphanumeric).collect();
    format!("-key-{ends}")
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
    chatgpt_account(name).is_some()
}

pub fn chatgpt_account(name: &str) -> Option<String> {
    name.strip_prefix(&chatgpt()).map(str::to_owned)
}

pub fn may_be_a_profiles(name: &str) -> bool {
    name != GITHUB && !name.contains('/')
}

pub fn secret_name(project: ProjectId, name: &str) -> String {
    format!("project/{project}/{name}")
}

pub fn key_of(id: ProfileId, profile: &Profile) -> Option<String> {
    match &profile.account {
        Account::ApiKey { .. } => Some(profile_key(id)),
        _ => account_name(profile),
    }
}

pub fn account_name(profile: &Profile) -> Option<String> {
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

pub fn secrets_there(id: ProjectId, project: &Project) -> impl Iterator<Item = String> {
    let servers = project.servers.values();
    let there = servers.filter(|server| server.is_on_the_device());
    there
        .flat_map(server_secrets)
        .map(move |(_, secret)| secret_name(id, &secret))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whats_kept_for_an_account_is_never_called_something_else() {
        assert_eq!(key_name(Harness::ClaudeCode, "4f2a"), "claude-key-4f2a");
        assert_eq!(chatgpt_name("oaiapp_1"), "codex-chatgpt-oaiapp_1");
        assert!(is_chatgpt("codex-chatgpt-oaiapp_1") && !is_chatgpt("codex-key-4f2a"));
        let account = chatgpt_account("codex-chatgpt-oaiapp_1");
        assert_eq!(account.as_deref(), Some("oaiapp_1"));
        let cloud = Cloud {
            project: "acme-1".into(),
            location: "global".into(),
        };
        assert_eq!(cloud_name(&cloud), "antigravity-cloud-acme-1-in-global");
    }
}
