use crate::{
    harness::Described,
    local_device::LocalDevice,
    runner::{AdapterSpec, SignInSpec},
};
use meh_acp::DeclarativeConfig;
use meh_daemon_common::native_agents::uses_adapter;
use meh_link::shared::State;
use meh_proto::{
    extension::{Acp, Agent, in_root, ours_in},
    profile::Harness,
};
use std::path::{Path, PathBuf};

const NODE: &str = "node";
const ACP_CONFIG_FILE: &str = "acp.json";
static NEXT_TEMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

async fn write_declarative_adapter(
    of: Harness,
    agent: &Agent,
    acp: &Acp,
    root: &Path,
    keeps_in: PathBuf,
    program: PathBuf,
) -> Result<AdapterSpec, String> {
    let config = DeclarativeConfig {
        name: of.name().to_owned(),
        args: acp.args.clone(),
        env: acp.env.clone(),
        clear_env: acp.clear_env.clone(),
        home_env: agent
            .sign_in
            .as_ref()
            .and_then(|sign_in| sign_in.home_env.clone()),
        seed_files: acp.seed_files.clone(),
        watched_files: agent
            .sign_in
            .as_ref()
            .map(|sign_in| sign_in.watched_files.clone())
            .unwrap_or_default(),
        local_ways: agent.set_up_there().map(str::to_owned).collect(),
    };
    let config_path = root.join(ACP_CONFIG_FILE);
    let json = serde_json::to_vec(&config)
        .map_err(|error| format!("couldn't encode ACP config: {error}"))?;
    let temp_path = root.join(format!(
        ".{ACP_CONFIG_FILE}.{}.{}.tmp",
        std::process::id(),
        NEXT_TEMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    tokio::fs::write(&temp_path, json)
        .await
        .map_err(|error| format!("couldn't write ACP config: {error}"))?;
    if let Err(error) = tokio::fs::rename(&temp_path, &config_path).await {
        let _ = tokio::fs::remove_file(&temp_path).await;
        return Err(format!("couldn't place ACP config: {error}"));
    }
    Ok(AdapterSpec {
        name: of.name().to_owned(),
        command: program,
        args: vec![
            "acp-bridge".to_owned(),
            config_path.to_string_lossy().into_owned(),
        ],
        keeps_in,
        in_a_sandbox: false,
        protocol: agent.protocol(),
        ways: agent.set_up_there().map(str::to_owned).collect(),
        one_a_device: agent.sign_in.as_ref().is_some_and(|its| its.single_account),
    })
}

impl LocalDevice {
    pub(in crate::local_device) fn described(&self, state: &State) -> Described {
        let used = self.0.installed_extensions.in_use(state);
        let all = state
            .agents()
            .filter(|of| uses_adapter(*of))
            .filter_map(|of| {
                let agent = ours_in(&used.get(of.slug())?.manifest).ok()?.agent?;
                Some((of, agent))
            });
        Described::by_extensions(all)
    }

    pub async fn adapter(&self, of: Harness, sign_in: &SignInSpec) -> Result<AdapterSpec, String> {
        let state = self.state();
        let keeps_in = sign_in.folder(&*self.described(&state).accounts(of));
        let id = of.slug();
        let package = self.0.installed_extensions.in_use(&state).remove(id);
        let package = package.filter(|_| state.has_on(id));
        let package = package.ok_or_else(|| format!("{} was removed", of.name()))?;
        let none = || format!("{} has no adapter", of.name());
        let agent = ours_in(&package.manifest)?
            .agent
            .filter(Agent::uses_adapter)
            .ok_or_else(none)?;
        let root = self.root_of(id, &package.mark());
        self.unpack_extension(package, &root).await?;
        let protocol = agent.protocol();
        let ways = agent.set_up_there().map(str::to_owned).collect();
        let one_a_device = agent.sign_in.as_ref().is_some_and(|its| its.single_account);
        if let Some(acp) = &agent.acp {
            return write_declarative_adapter(of, &agent, acp, &root, keeps_in, self.program()?)
                .await;
        }
        let adapter = agent.adapter.as_ref().ok_or_else(none)?;
        let within = root.to_string_lossy();
        let command = match &*adapter.command {
            NODE => self.0.catalog.node().await?,
            command => in_root(command, &within).into(),
        };
        Ok(AdapterSpec {
            name: of.name().to_owned(),
            command,
            args: adapter
                .args
                .iter()
                .map(|arg| in_root(arg, &within))
                .collect(),
            keeps_in,
            in_a_sandbox: false,
            protocol,
            ways,
            one_a_device,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::extension::API;
    use serde_json::json;

    #[tokio::test]
    async fn declarative_acp_adapter_writes_config_and_launches_mehd_acp_bridge() {
        let root = meh_testing::TestDir::new();
        let kept = root.join("kept");
        let manifest = json!({
            "name": "acme",
            "description": "",
            "extensions": {"tools.meh": {
                "api": API,
                "name": "Acme",
                "agent": {
                    "program": {"npm": "@acme/cli-${SYSTEM}", "since": "1.0.0", "file": "bin/acme.br"},
                    "acp": {
                        "args": ["--acp", "--stdio"],
                        "env": {"ACME_AUTO_UPDATE": "false"},
                        "clear_env": ["ACME_API_KEY"],
                        "seed_files": {"settings.json": "{}"}
                    },
                    "sign_in": {
                        "at": {
                            "name": "Acme",
                            "hosts": ["acme.dev"],
                            "code": "shown_there"
                        },
                        "login_args": ["login"],
                        "home_env": "ACME_HOME",
                        "watched_files": ["config.json"],
                        "single_account": true
                    },
                    "sandbox": false
                }
            }}
        })
        .to_string();
        let agent = ours_in(&manifest).unwrap().agent.unwrap();
        let acp = agent.acp.as_ref().unwrap();
        let harness = agent.harness("acme").unwrap();

        let spec = write_declarative_adapter(
            harness,
            &agent,
            acp,
            &root,
            kept.clone(),
            PathBuf::from("/usr/local/bin/mehd"),
        )
        .await
        .unwrap();
        assert_eq!(spec.protocol, 2);
        assert!(spec.one_a_device);
        assert_eq!(spec.command, PathBuf::from("/usr/local/bin/mehd"));
        assert_eq!(spec.keeps_in, kept);
        assert_eq!(spec.args[0], "acp-bridge");
        let config_path = PathBuf::from(&spec.args[1]);
        assert_eq!(config_path, root.join(ACP_CONFIG_FILE));
        let parsed: DeclarativeConfig =
            serde_json::from_slice(&std::fs::read(&config_path).unwrap()).unwrap();
        assert_eq!(parsed.args, ["--acp", "--stdio"]);
        assert_eq!(parsed.home_env.as_deref(), Some("ACME_HOME"));
        assert_eq!(parsed.clear_env, ["ACME_API_KEY"]);
        assert_eq!(parsed.watched_files, ["config.json"]);
    }
}
