use super::LocalDevice;
use meh_daemon_common::{
    mcp::{Refusal, Token},
    mcp_servers::{ServerConfig, ServerSecrets},
    secrets::{account_name, is_chatgpt, is_profile_key, is_provider_key, key_of},
};
use meh_link::{
    api::{Lent, gateway_rpc::Lend},
    shared::{Profile, State},
};
use meh_proto::{extension::OfferedModel, id::ProfileId, profile::Harness};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

pub(super) struct LentKeys(Mutex<Lend>);

impl Default for LentKeys {
    fn default() -> Self {
        Self(Mutex::new(Lend::nothing()))
    }
}

impl LentKeys {
    pub(super) fn is_broken(&self) -> bool {
        self.0.is_poisoned()
    }

    pub(super) fn snapshot(&self) -> Lent {
        self.0.lock().unwrap().lent.clone()
    }
}

#[derive(Default)]
pub(super) struct KeyStatus {
    received: bool,
    refused: BTreeSet<String>,
}

impl KeyStatus {
    pub(super) fn has_received(&self) -> bool {
        self.received
    }

    pub(super) fn is_refused(&self, key: &str) -> bool {
        self.refused.contains(key)
    }

    pub(super) fn set_working(&mut self, key: String, works: bool) {
        match works {
            true => self.refused.remove(&key),
            false => self.refused.insert(key),
        };
    }
}

pub type ServerCredentials = (BTreeMap<String, String>, Option<Token>, Option<u64>);

pub(super) fn server_secrets_from(
    serving: &ServerConfig,
    lent: &Lent,
) -> Result<ServerSecrets, Refusal> {
    serving.secrets(|name| lent.0.get(name).cloned())
}

fn is_agent_token_key(name: &str) -> bool {
    is_chatgpt(name) || is_provider_key(name)
}

impl LocalDevice {
    pub(super) fn lent_key_for_profile(&self, id: ProfileId, profile: &Profile) -> Option<String> {
        let lent = &self.0.lent_keys.0.lock().unwrap().lent.0;
        let by_an_older_gateway = || {
            let mut names = lent.keys();
            let is_one = !names.any(|name| is_profile_key(name));
            is_one.then(|| account_name(profile)).flatten()
        };
        let mut names = key_of(id, profile).into_iter();
        let name = names.find(|name| lent.contains_key(name));
        let name = name.or_else(by_an_older_gateway)?;
        lent.get(&name).cloned()
    }

    pub(super) fn lent_model_offers(
        &self,
        key: &str,
        state: &State,
        of: Harness,
    ) -> Vec<OfferedModel> {
        let Some(agent) = state.extensions.get(of.slug()) else {
            return vec![];
        };
        let lent = self.0.lent_keys.0.lock().unwrap();
        let all = lent.offers.get(key).into_iter().flatten();
        let its = all.filter(|its| agent.runs(&its.apis, its.maker()));
        its.cloned().collect()
    }

    pub fn clear_lent_keys(&self) {
        self.replace_lent_keys(Lend::nothing(), false);
    }

    #[cfg(test)]
    pub(super) fn set_lent_keys_for_test(&self, keys: BTreeMap<String, String>) {
        self.set_lent_keys(Lend {
            lent: Lent(keys),
            ..Lend::nothing()
        });
    }

    pub(super) fn set_lent_keys(&self, lend: Lend) {
        self.replace_lent_keys(lend, true);
    }

    fn replace_lent_keys(&self, lend: Lend, received: bool) {
        let mut held = self.0.held.lock().unwrap();
        let is_lent = |key: &String| lend.lent.0.values().any(|lent| lent == key);
        held.keys.refused.retain(is_lent);
        held.keys.received = received;
        *self.0.lent_keys.0.lock().unwrap() = lend;
        self.match_up(&mut held);
        drop(held);
        self.0.runtime.set_tokens(self.tokens());
        self.0.agents.notify_one();
    }

    pub fn token(&self, name: &str) -> Option<String> {
        let lent = &self.0.lent_keys.0.lock().unwrap().lent;
        is_agent_token_key(name).then(|| lent.0.get(name).cloned())?
    }

    pub fn tokens(&self) -> BTreeMap<String, String> {
        let lent = &self.0.lent_keys.0.lock().unwrap().lent;
        let its = lent.0.iter().filter(|(name, _)| is_agent_token_key(name));
        its.map(|(name, token)| (name.clone(), token.clone()))
            .collect()
    }

    pub(super) fn extend_lent_keys(&self, lent: Lent) {
        self.0.lent_keys.0.lock().unwrap().lent.0.extend(lent.0);
        self.0.runtime.set_tokens(self.tokens());
    }

    pub fn credentials_for_server(
        &self,
        serving: &ServerConfig,
    ) -> Result<ServerCredentials, Refusal> {
        if serving.runs_through_gateway() {
            return Ok(ServerCredentials::default());
        }
        let lend = self.0.lent_keys.0.lock().unwrap();
        let (secrets, token) = server_secrets_from(serving, &lend.lent)?;
        let signed_in_ms = serving.connector_id();
        let signed_in_ms = signed_in_ms.and_then(|id| lend.signed_in_ms.get(&id).copied());
        Ok((secrets, token, signed_in_ms))
    }
}
