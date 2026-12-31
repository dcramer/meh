use super::{LocalDevice, accounts::provider_of};
use crate::{
    adapter::Reply,
    gateway_client::GatewayClient,
    habitat::{
        HabitatLocation,
        sandbox::{
            SandboxContext,
            egress_proxy::{BlockedRequest, EgressProxyConfig, ProxyHost},
        },
    },
    harness::model_service::GetsToItsModels,
};
use meh_daemon_common::{formatting::error_string, internet};
use meh_proto::id::{ProfileId, ThreadId};
use std::{path::PathBuf, sync::OnceLock};
use url::{Host, Url};

const DISALLOWED_SANDBOX_URL_ERROR: &str =
    "a thread in a sandbox only opens its own dev server, or a site on the internet over https";
const NOT_STARTED_ERROR: &str = "meh is still starting";

impl LocalDevice {
    pub(super) fn model_service_for_profile(
        &self,
        id: ProfileId,
    ) -> Result<GetsToItsModels, String> {
        let held = self.0.held.lock().unwrap();
        let profile = held.settings.state().profile(id)?;
        let provider = provider_of(held.settings.state(), &profile.account);
        let described = &held.described;
        let its =
            described.gets_to_its_models(profile.harness, &profile.account, provider.as_ref());
        its.ok_or_else(|| {
            let agent = profile.harness.name();
            format!("{agent} can't work in a sandbox yet with this account")
        })
    }

    fn proxy_config(&self, thread: ThreadId) -> Result<EgressProxyConfig, String> {
        let local = self.0.worker.local(thread).map_err(error_string)?;
        let HabitatLocation::Sandbox(instance) = local.lives_in else {
            return Err("that thread has no sandbox".to_owned());
        };
        let profile = self.0.worker.summary(thread).map_err(error_string)?.profile;
        Ok(EgressProxyConfig {
            thread,
            profile,
            repository: instance.repository,
            dev_server_port: local.port,
            models: self.model_service_for_profile(profile)?,
        })
    }

    pub async fn check_sandbox_url(&self, thread: ThreadId, address: &str) -> Result<(), String> {
        if !self.0.worker.is_sandboxed(thread).map_err(error_string)? {
            return Ok(());
        }
        let port = self.0.worker.local(thread).map_err(error_string)?.port;
        let has_preview_host = self.0.runtime.preview_host(thread).is_some();
        let its_own = |its: &Url| {
            let here = matches!(its.host_str(), Some("localhost" | "127.0.0.1"));
            has_preview_host
                && its.scheme() == "http"
                && here
                && its.port_or_known_default() == port
        };
        let leads_out = async |its: &Url| match its.host() {
            Some(Host::Domain(name)) if its.scheme() == "https" => {
                internet::only_leads_out(name).await
            }
            _ => false,
        };
        match Url::parse(address) {
            Ok(its) if its_own(&its) || leads_out(&its).await => Ok(()),
            _ => Err(DISALLOWED_SANDBOX_URL_ERROR.to_owned()),
        }
    }

    fn model_key(&self, id: ProfileId) -> Result<String, String> {
        let profile = self
            .0
            .held
            .lock()
            .unwrap()
            .settings
            .state()
            .profiles
            .get(&id)
            .cloned();
        let key = profile.and_then(|profile| self.lent_key_for_profile(id, &profile));
        key.ok_or_else(|| "this device has no sign-in for that profile".to_owned())
    }

    fn is_oauth_provider_expired(&self, id: ProfileId) -> bool {
        let (has_received, profile) = {
            let held = self.0.held.lock().unwrap();
            (
                held.keys.has_received(),
                held.settings.state().profiles.get(&id).cloned(),
            )
        };
        if !has_received {
            return false;
        }
        profile.is_some_and(|profile| {
            profile.account.is_oauth_provider() && self.lent_key_for_profile(id, &profile).is_none()
        })
    }
}

#[derive(Default)]
pub struct SandboxHost {
    local_device: OnceLock<LocalDevice>,
}

impl SandboxHost {
    pub fn connect(&self, local_device: LocalDevice) {
        let _ = self.local_device.set(local_device);
    }
}

impl ProxyHost for SandboxHost {
    fn gateway_client(&self) -> Option<GatewayClient> {
        self.local_device.get()?.gateway_client()
    }

    fn branch(&self, thread: ThreadId) -> Option<String> {
        let local = self.local_device.get()?.worker().local(thread).ok()?;
        Some(local.worktree.branch)
    }

    fn model_key(&self, profile: ProfileId) -> Reply<'_, String> {
        let local_device = self
            .local_device
            .get()
            .ok_or_else(|| NOT_STARTED_ERROR.to_owned());
        let key = local_device.and_then(|local_device| local_device.model_key(profile));
        Box::pin(async { key })
    }

    fn model_key_expired(&self, profile: ProfileId) -> bool {
        self.local_device
            .get()
            .is_some_and(|local_device| local_device.is_oauth_provider_expired(profile))
    }

    fn on_blocked(&self, thread: ThreadId, blocked: BlockedRequest) {
        let BlockedRequest { host, port, why } = blocked;
        tracing::info!(thread = %thread, "server.address" = host, "server.port" = port, %why, "a sandbox was kept in");
    }

    fn on_git_push(&self, thread: ThreadId) {
        if let Some(local_device) = self.local_device.get() {
            tokio::spawn(local_device.clone().hears_of_a_push(thread));
        }
    }
}

impl SandboxContext for SandboxHost {
    fn proxy_config(&self, thread: ThreadId) -> Result<EgressProxyConfig, String> {
        self.local_device
            .get()
            .ok_or(NOT_STARTED_ERROR)?
            .proxy_config(thread)
    }

    fn extension_read_paths(&self, thread: ThreadId) -> Vec<PathBuf> {
        let Some(local_device) = self.local_device.get() else {
            return vec![];
        };
        let active: std::collections::BTreeSet<String> = local_device
            .servers(thread)
            .into_iter()
            .filter_map(|serving| match serving.source {
                meh_daemon_common::mcp_servers::ServerSource::Extension { id, .. } => {
                    Some(id.to_string())
                }
                _ => None,
            })
            .collect();
        local_device
            .0
            .installed_extensions
            .read_in_sandboxes(&local_device.state(), &active)
    }
}
