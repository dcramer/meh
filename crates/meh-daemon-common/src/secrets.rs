use crate::{
    native_agents::{AdditionalAccountKind, agent_accepting},
    now_ms,
    packs::sum_of,
};
use meh_harness::Cloud;
use meh_link::{
    api::Heard,
    shared::{Connector, McpServer, Profile, ToolOwner},
};
use meh_proto::{
    id::{ConnectorId, KeyId, ProfileId},
    profile::{Account, Harness},
};
use std::{collections::BTreeMap, sync::Arc};

pub const EXPORT_KEY: &str = "export/";
const PROVIDER_KEYS: &str = "provider/";
const PROVIDER_SESSIONS: &str = "provider-session/";

fn chatgpt() -> String {
    format!(
        "{}-chatgpt-",
        agent_accepting(AdditionalAccountKind::ChatGptPlan).slug()
    )
}

pub fn profile_key(id: ProfileId) -> String {
    format!("key/{id}")
}

pub fn provider_key(key: KeyId) -> String {
    format!("{PROVIDER_KEYS}{key}")
}

pub fn is_provider_key(name: &str) -> bool {
    name.starts_with(PROVIDER_KEYS)
}

pub fn provider_session(key: KeyId) -> String {
    format!("{PROVIDER_SESSIONS}{key}")
}

pub fn is_provider_session(name: &str) -> bool {
    name.starts_with(PROVIDER_SESSIONS)
}

pub fn provider_session_key(name: &str) -> Option<KeyId> {
    name.strip_prefix(PROVIDER_SESSIONS)?.parse().ok()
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
        agent_accepting(AdditionalAccountKind::CloudProject).slug(),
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

pub fn is_of_a_known_kind(name: &str) -> bool {
    match name.split_once('/') {
        Some((kind, _)) => {
            name == EXPORT_KEY
                || [
                    "key",
                    "provider",
                    "provider-session",
                    "connector",
                    "sign-in",
                    "account",
                    "project",
                ]
                .contains(&kind)
        }
        None => {
            let its = |agent: &Harness| name.strip_prefix(agent.slug());
            let its = Harness::IN_MEH.iter().filter_map(its);
            its.into_iter().any(|its| its.starts_with('-'))
        }
    }
}

pub fn may_be_a_profiles(name: &str) -> bool {
    !name.contains('/') || is_provider_key(name) || is_provider_session(name)
}

pub fn key_of(id: ProfileId, profile: &Profile) -> Option<String> {
    match &profile.account {
        Account::ApiKey { .. } => Some(profile_key(id)),
        Account::Provider { key, .. } => Some(provider_key(*key)),
        _ => account_name(profile),
    }
}

pub fn stored_secret_of(id: ProfileId, profile: &Profile) -> Option<String> {
    match &profile.account {
        Account::Provider {
            key,
            account: Some(_),
            ..
        } => Some(provider_session(*key)),
        _ => key_of(id, profile),
    }
}

pub fn account_name(profile: &Profile) -> Option<String> {
    match &profile.account {
        Account::ApiKey { ends, .. } => Some(key_name(profile.harness, ends)),
        Account::Provider { key, .. } => Some(format!("{}-with-{key}", profile.harness.slug())),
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

pub fn connector_secret(id: ConnectorId, name: &str) -> String {
    format!("connector/{id}/{name}")
}

pub fn sign_in(whose: ToolOwner) -> String {
    match whose {
        ToolOwner::Connector(id) => format!("sign-in/{id}"),
        ToolOwner::Extension(id) => format!("account/{id}"),
    }
}

pub fn whose_sign_in(name: &str) -> Option<ToolOwner> {
    let whose = name.split_once('/')?.1.parse().ok()?;
    (sign_in(whose) == name).then_some(whose)
}

pub type Hears = Arc<dyn Fn(Heard) + Send + Sync>;

pub fn mark_of(token: &str) -> String {
    sum_of(token.as_bytes())
}

pub fn heard(token: &str, is_let_in: bool) -> Heard {
    Heard {
        mark: mark_of(token),
        is_let_in,
        at_ms: now_ms(),
    }
}

pub fn signs_in(connector: &Connector) -> bool {
    matches!(connector.server, McpServer::Http { sign_in: true, .. })
}

pub fn connector_secrets(
    id: ConnectorId,
    connector: &Connector,
) -> impl Iterator<Item = String> + use<> {
    let all = server_secrets(&connector.server).into_values();
    let signs_in = signs_in(connector).then(|| sign_in(id.into()));
    all.map(move |secret| connector_secret(id, &secret))
        .chain(signs_in)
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
        let key = KeyId::made_at(7);
        let session = provider_session(key);
        assert!(is_provider_session(&session));
        assert_eq!(provider_session_key(&session), Some(key));
        assert!(is_of_a_known_kind(&session));
        assert!(may_be_a_profiles(&session));
    }
}
