use super::super::Agents;
use crate::{
    Step, View,
    base::secrets::{Secret, SecretId, Secrets},
    now_ms,
};
use meh_link::{api::News, shared::State as Settings};
use meh_proto::{extension::TokenBody, id::KeyId, profile::ProviderAccount};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

const SOONEST_MS: u64 = 60 * 1000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProviderSession {
    pub provider: String,
    #[serde(default)]
    pub device_authorization: String,
    pub token_endpoint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revocation_endpoint: Option<String>,
    pub client_id: String,
    #[serde(default)]
    pub body: TokenBody,
    pub identity: ProviderAccount,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<Tokens>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tokens {
    pub access: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh: Option<String>,
    pub ends_ms: u64,
    pub lasts_ms: u64,
}

impl ProviderSession {
    pub fn read(kept: &str) -> Option<Self> {
        serde_json::from_str(kept).ok()
    }

    pub fn kept(&self) -> String {
        serde_json::to_string(self).expect("a provider OAuth session is always valid JSON")
    }

    pub fn access_at(&self, now: u64) -> Option<(&str, u64)> {
        let tokens = self.tokens.as_ref().filter(|t| t.ends_ms > now)?;
        Some((&tokens.access, tokens.ends_ms))
    }

    fn margin_ms(lasts_ms: u64) -> u64 {
        let third = lasts_ms / 3;
        let capped = (20 * 60 * 1000).min(third).max(SOONEST_MS);
        capped.min((lasts_ms / 2).max(1))
    }

    pub fn needs_renewing(&self, now: u64) -> bool {
        let Some(tokens) = self.tokens.as_ref() else {
            return false;
        };
        if tokens.refresh.is_none() {
            return false;
        }
        let margin = Self::margin_ms(tokens.lasts_ms);
        tokens.ends_ms <= now.saturating_add(margin)
    }

    pub fn is_expired_at(&self, now: u64) -> bool {
        self.access_at(now).is_none()
    }

    pub fn next_ms(&self, now: u64) -> Option<u64> {
        let tokens = self.tokens.as_ref()?;
        if tokens.refresh.is_none() {
            return (tokens.ends_ms > now).then_some(tokens.ends_ms);
        }
        let margin = Self::margin_ms(tokens.lasts_ms);
        Some(if self.needs_renewing(now) {
            let remaining = tokens.ends_ms.saturating_sub(now);
            if remaining == 0 {
                now + SOONEST_MS
            } else {
                now + SOONEST_MS.min(remaining).max(remaining / 2)
            }
        } else {
            tokens.ends_ms.saturating_sub(margin)
        })
    }

    pub fn end(&mut self) {
        self.tokens = None;
    }
}

pub(super) fn secret_id(key: KeyId) -> SecretId {
    SecretId::ProviderSession { key }
}

pub(super) fn held(
    state: &Agents,
    secrets: &Secrets,
    key: KeyId,
) -> Option<(Secret, ProviderSession)> {
    let kept = secrets.get(&secret_id(key))?;
    let unsaved = state.provider_oauth.unsaved.get(&key);
    let newer = unsaved.filter(|it| it.was == *kept).map(|it| &it.is);
    let newest = newer.unwrap_or(kept);
    Some((kept.clone(), ProviderSession::read(newest.reveal())?))
}

pub fn current_access(view: &View, key: KeyId) -> Option<(String, u64)> {
    let (_, session) = held(view.mine(), view.secrets(), key)?;
    let (access, ends_ms) = session.access_at(now_ms())?;
    Some((access.to_owned(), ends_ms))
}

pub fn token_to_lend(state: &Agents, secrets: &Secrets, key: KeyId) -> Option<(String, u64)> {
    let (_, session) = held(state, secrets, key)?;
    let (access, ends_ms) = session.access_at(now_ms())?;
    Some((access.to_owned(), ends_ms))
}

pub fn secret_matches(step: &mut Step, key: KeyId, secret: &str) -> bool {
    let kept = step.secrets().get(&secret_id(key)).cloned();
    let Some(kept) = kept else {
        return false;
    };
    let unsaved = step.mine::<Agents>().provider_oauth.unsaved.get(&key);
    let newer = unsaved.filter(|it| it.was == kept).map(|it| &it.is);
    let newest = newer.unwrap_or(&kept);
    ProviderSession::read(newest.reveal())
        .and_then(|session| session.tokens)
        .is_some_and(|tokens| tokens.access == secret)
}

pub fn is_oauth_key(settings: &Settings, key: KeyId) -> bool {
    settings
        .paid_with(key)
        .any(|(_, profile)| profile.account.is_oauth_provider())
}

pub(super) fn sync_expired(view: &mut View) {
    let now = now_ms();
    let state = view.mine::<Agents>();
    let secrets = view.secrets();
    let settings = &view.index().state;
    let expired: BTreeSet<KeyId> = settings
        .keys
        .keys()
        .copied()
        .filter(|key| is_oauth_key(settings, *key))
        .filter(|key| match held(state, secrets, *key) {
            Some((_, session)) => session.is_expired_at(now),
            None => true,
        })
        .collect();
    if view.index().oauth_expired != expired {
        view.show(News::OAuthExpired { keys: expired });
    }
}
