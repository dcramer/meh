use crate::{
    AccountContext, AcpAdapter, AgentCapabilities, BridgeError, SpawnedAgent, SteeringMode,
    bridge::{BoxFuture, probe_who_via_acp},
};
use meh_harness::{adapter_protocol as wire, param_allowlist::Rules};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::Write as _,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
use tokio::process::Command;

const FOLDER: &str = "${FOLDER}";

pub const ACP_RULES: Rules = &[
    (
        "initialize",
        &["protocolVersion", "clientInfo", "clientCapabilities"],
    ),
    ("authenticate", &["methodId"]),
    ("auth/status", &[]),
    (
        "session/new",
        &["cwd", "mcpServers", "additionalDirectories"],
    ),
    (
        "session/resume",
        &["sessionId", "cwd", "mcpServers", "additionalDirectories"],
    ),
    (
        "session/load",
        &["sessionId", "cwd", "mcpServers", "additionalDirectories"],
    ),
    ("session/close", &["sessionId"]),
    ("session/prompt", &["sessionId", "prompt"]),
    ("session/cancel", &["sessionId"]),
    (
        "session/set_config_option",
        &["sessionId", "configId", "value"],
    ),
    ("session/set_model", &["sessionId", "modelId"]),
    ("_session/steering", &["sessionId", "prompt"]),
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclarativeConfig {
    pub name: String,
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub clear_env: Vec<String>,
    #[serde(default)]
    pub home_env: Option<String>,
    #[serde(default)]
    pub seed_files: BTreeMap<String, String>,
    #[serde(default)]
    pub watched_files: Vec<String>,
    #[serde(default)]
    pub local_ways: Vec<String>,
}

pub struct DeclarativeAdapter {
    config: DeclarativeConfig,
}

impl DeclarativeAdapter {
    pub fn new(config: DeclarativeConfig) -> Self {
        Self { config }
    }

    pub fn config(&self) -> &DeclarativeConfig {
        &self.config
    }

    fn signed_in_folder(&self, keeps_in: &Path, pays: Option<&wire::Pays>) -> Option<PathBuf> {
        match pays {
            Some(wire::Pays::SignedIn {
                folder: Some(folder),
            }) => Some(folder.clone()),
            Some(wire::Pays::SignedIn { folder: None }) => Some(keeps_in.to_owned()),
            _ => None,
        }
    }

    fn build_command(
        &self,
        program: &Path,
        cwd: &Path,
        keeps_in: &Path,
        provider: Option<&wire::Provider>,
        pays: Option<&wire::Pays>,
    ) -> Result<Command, BridgeError> {
        if provider.is_some() {
            return Err(BridgeError::internal(format!(
                "{} doesn't support provider API keys",
                self.config.name
            )));
        }
        let managed = self.signed_in_folder(keeps_in, pays);
        if let Some(folder) = &managed {
            ensure_seed_files(folder, &self.config.seed_files).map_err(|error| {
                BridgeError::internal(format!("couldn't prepare account folder: {error}"))
            })?;
        }
        let mut command = Command::new(program);
        for arg in &self.config.args {
            if let Some(folder) = &managed {
                command.arg(arg.replacen(FOLDER, &folder.to_string_lossy(), 1));
            } else {
                command.arg(arg);
            }
        }
        command.current_dir(cwd);
        for name in &self.config.clear_env {
            let keep = match pays {
                Some(wire::Pays::Local { way: Some(way), .. }) => way == name,
                Some(wire::Pays::Local { way: None, .. }) => self.config.local_ways.contains(name),
                _ => false,
            };
            if !keep {
                command.env_remove(name);
            }
        }
        for (name, value) in &self.config.env {
            command.env(name, value);
        }
        if let Some(home_env) = &self.config.home_env
            && let Some(folder) = &managed
        {
            command.env(home_env, folder);
        }
        Ok(command)
    }
}

pub fn ensure_seed_files(
    folder: &Path,
    seed_files: &BTreeMap<String, String>,
) -> std::io::Result<()> {
    if seed_files.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(folder)?;
    for (name, contents) in seed_files {
        let target = folder.join(name);
        if target.exists() {
            continue;
        }
        let temp = folder.join(format!(
            ".seed.{name}.{}.{}.tmp",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        let write = (|| -> std::io::Result<()> {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)?;
            file.write_all(contents.as_bytes())?;
            file.flush()?;
            drop(file);
            match fs::hard_link(&temp, &target) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
                Err(error) => Err(error),
            }
        })();
        let _ = fs::remove_file(&temp);
        write?;
    }
    Ok(())
}

impl AcpAdapter for DeclarativeAdapter {
    fn name(&self) -> &str {
        &self.config.name
    }

    fn terms_rules(&self) -> Option<Rules> {
        Some(ACP_RULES)
    }

    fn steering_mode(&self, caps: &AgentCapabilities) -> SteeringMode {
        if caps.steering_supported {
            SteeringMode::SessionSteering
        } else {
            SteeringMode::None
        }
    }

    fn verifies_who_on_session_open(&self) -> bool {
        true
    }

    fn watched_files(&self) -> &[String] {
        &self.config.watched_files
    }

    fn spawn_session<'a>(
        &'a self,
        start: &'a wire::Start,
    ) -> BoxFuture<'a, Result<SpawnedAgent, BridgeError>> {
        Box::pin(async move {
            let mut command = self.build_command(
                &start.program,
                &start.folder,
                &start.keeps_in,
                start.provider.as_ref(),
                start.pays.as_ref(),
            )?;
            SpawnedAgent::spawn_command_inheriting_stderr(&self.config.name, &mut command, None)
        })
    }

    fn spawn_probe<'a>(
        &'a self,
        open: &'a wire::Open,
    ) -> BoxFuture<'a, Result<SpawnedAgent, BridgeError>> {
        Box::pin(async move {
            let cwd = std::env::temp_dir();
            let mut command = self.build_command(
                &open.program,
                &cwd,
                &open.keeps_in,
                open.provider.as_ref(),
                open.pays.as_ref(),
            )?;
            SpawnedAgent::spawn_command_inheriting_stderr(&self.config.name, &mut command, None)
        })
    }

    fn local_ways(&self) -> &[String] {
        &self.config.local_ways
    }

    fn who<'a>(
        &'a self,
        ctx: &'a AccountContext,
    ) -> BoxFuture<'a, Result<Option<wire::Who>, BridgeError>> {
        Box::pin(async move {
            match &ctx.pays {
                Some(wire::Pays::SignedIn { .. }) => probe_who_via_acp(self, ctx).await,
                Some(wire::Pays::Local { way, .. }) => {
                    Ok(local_who(way.as_deref(), &self.config.local_ways))
                }
                None => Ok(None),
            }
        })
    }
}

pub(crate) fn local_who(way: Option<&str>, ways: &[String]) -> Option<wire::Who> {
    let is_set = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    match way {
        Some(name) => is_set(name).then(|| wire::Who::Local(name.to_owned())),
        None => ways
            .iter()
            .find(|name| is_set(name))
            .cloned()
            .map(wire::Who::Local),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt as _;

    #[tokio::test]
    async fn declarative_adapter_applies_env_clear_env_home_env_and_seed_files_only_for_signed_in()
    {
        let dir = meh_testing::TestDir::new();
        let home = dir.join("account");

        let adapter = DeclarativeAdapter::new(DeclarativeConfig {
            name: "Acme".to_owned(),
            args: vec![
                "-c".to_owned(),
                "printf 'HOME=%s|SET=%s|CLEARED=%s|ARG=%s' \"$ACME_HOME\" \"$ACME_FLAG\" \"${HOME:-}\" \"$1\"".to_owned(),
                "sh".to_owned(),
                "${FOLDER}".to_owned(),
            ],
            env: BTreeMap::from([("ACME_FLAG".to_owned(), "yes".to_owned())]),
            clear_env: vec!["HOME".to_owned()],
            home_env: Some("ACME_HOME".to_owned()),
            seed_files: BTreeMap::from([("settings.json".to_owned(), "{}".to_owned())]),
            watched_files: vec!["config.json".to_owned()],
            local_ways: vec![],
        });

        let start = wire::Start {
            protocol: 2,
            program: PathBuf::from("/bin/sh"),
            folder: dir.to_path_buf(),
            keeps_in: home.clone(),
            session: None,
            choice: wire::Choice {
                model: "acme-1".to_owned(),
                effort: None,
            },
            provider: None,
            pays: Some(wire::Pays::SignedIn {
                folder: Some(home.clone()),
            }),
            servers: vec![],
            skills: vec![],
            title: None,
            before: None,
        };

        let mut spawned = adapter.spawn_session(&start).await.unwrap();
        let mut out = String::new();
        spawned.reader.read_to_string(&mut out).await.unwrap();
        if let Some(close) = spawned.closer.take() {
            close().await;
        }

        let home_str = home.to_string_lossy();
        assert_eq!(
            out,
            format!("HOME={home_str}|SET=yes|CLEARED=|ARG={home_str}")
        );
        assert_eq!(
            fs::read_to_string(home.join("settings.json")).unwrap(),
            "{}"
        );
        let leftovers: Vec<_> = fs::read_dir(&home)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());

        let personal = dir.join("personal-acme");
        let local_start = wire::Start {
            keeps_in: personal.clone(),
            pays: Some(wire::Pays::Local {
                way: Some("USER".to_owned()),
                on_a_plan: false,
            }),
            ..start.clone()
        };
        let mut spawned = adapter.spawn_session(&local_start).await.unwrap();
        let mut out = String::new();
        spawned.reader.read_to_string(&mut out).await.unwrap();
        if let Some(close) = spawned.closer.take() {
            close().await;
        }
        assert!(
            !personal.exists(),
            "must never seed personal folder on Local"
        );
        assert!(out.starts_with("HOME=|SET=yes|CLEARED=|"), "{out}");

        let provider_start = wire::Start {
            provider: Some(wire::Provider {
                id: "p1".to_owned(),
                name: "P".to_owned(),
                apis: BTreeMap::new(),
                word: "k".to_owned(),
                models: vec![],
            }),
            pays: None,
            ..start
        };
        assert!(adapter.spawn_session(&provider_start).await.is_err());
    }
}
