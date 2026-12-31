use crate::search_path;
use meh_daemon_common::temp_dir::TempDir;
use meh_link::release::Version;
use meh_proto::extension::{Agent, Discover, Installed};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader},
    process::Command,
    time::timeout,
};

const FOLDER_PLACEHOLDER: &str = "${FOLDER}";
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_PROBE_BYTES: u64 = 256 * 1024;
const MAX_PROBE_LINES: usize = 64;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentInstallSpec {
    pub program: Option<Installed>,
    pub discover: Option<Discover>,
    pub acp_probe: Option<AcpIdentityProbe>,
}

impl AgentInstallSpec {
    pub fn from_agent(agent: &Agent) -> Option<Self> {
        let home_env = agent
            .sign_in
            .as_ref()
            .and_then(|sign_in| sign_in.home_env.clone());
        let acp_probe = agent.acp.as_ref().map(|acp| AcpIdentityProbe {
            args: acp.args.clone(),
            env: acp.env.clone(),
            clear_env: acp.clear_env.clone(),
            home_env,
            seed_files: acp.seed_files.clone(),
            agent_info_name: acp.agent_info_name.clone(),
        });
        if agent.program.is_none() && agent.discover.is_none() {
            return None;
        }
        Some(Self {
            program: agent.program.clone(),
            discover: agent.discover.clone(),
            acp_probe,
        })
    }

    pub fn from_installed(program: Installed) -> Self {
        Self {
            program: Some(program),
            discover: None,
            acp_probe: None,
        }
    }

    pub fn has_discover(&self) -> bool {
        self.discover.is_some()
    }

    pub fn can_install(&self) -> bool {
        self.program.is_some()
    }

    pub fn since(&self) -> Option<Version> {
        let program_since = self
            .program
            .as_ref()
            .and_then(|its| its.since.parse::<Version>().ok());
        let discover_since = self
            .discover
            .as_ref()
            .and_then(|its| its.since.as_deref())
            .and_then(|text| text.parse::<Version>().ok());
        match (program_since, discover_since) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        }
    }

    pub fn from_url(&self) -> Option<String> {
        self.discover.as_ref()?.from.clone()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct AcpIdentityProbe {
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub clear_env: Vec<String>,
    pub home_env: Option<String>,
    pub seed_files: BTreeMap<String, String>,
    pub agent_info_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct BinaryStamp {
    pub canonical: PathBuf,
    pub modified_ns: u128,
    pub len: u64,
}

impl BinaryStamp {
    pub fn key(&self, version: Version) -> String {
        format!(
            "{version}@{}:{}:{}",
            self.canonical.display(),
            self.modified_ns,
            self.len
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Discovered {
    Ready {
        path: PathBuf,
        stamp: BinaryStamp,
        version: Version,
    },
    TooOld {
        path: PathBuf,
        stamp: BinaryStamp,
        version: Version,
    },
    Missing,
}

pub fn stamp_of(path: &Path) -> Option<BinaryStamp> {
    let canonical = std::fs::canonicalize(path).ok()?;
    let meta = std::fs::metadata(&canonical).ok()?;
    if !meta.is_file() || meta.permissions().mode() & 0o111 == 0 {
        return None;
    }
    let modified_ns = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |dur| dur.as_nanos());
    Some(BinaryStamp {
        canonical,
        modified_ns,
        len: meta.len(),
    })
}

pub fn candidates(
    discover: &Discover,
    path_env: Option<&str>,
    home: &Path,
    managed_root: &Path,
) -> Vec<(PathBuf, BinaryStamp)> {
    let managed_canonical = std::fs::canonicalize(managed_root).ok();
    let mut dirs = Vec::new();
    if let Some(path_env) = path_env {
        dirs.extend(std::env::split_paths(path_env).filter(|dir| dir.is_absolute()));
    }
    if !home.as_os_str().is_empty() {
        for extra in &discover.extra_paths {
            if let Some(rest) = extra.strip_prefix("~/") {
                dirs.push(home.join(rest));
            }
        }
    }
    let mut seen = BTreeSet::new();
    let mut found = Vec::new();
    for dir in dirs {
        for name in &discover.programs {
            let candidate = dir.join(name);
            if candidate.starts_with(managed_root) {
                continue;
            }
            let Some(stamp) = stamp_of(&candidate) else {
                continue;
            };
            if managed_canonical
                .as_ref()
                .is_some_and(|root| stamp.canonical.starts_with(root))
            {
                continue;
            }
            if seen.insert(stamp.canonical.clone()) {
                found.push((candidate, stamp));
            }
        }
    }
    found
}

pub async fn probe_agent_info(program: &Path, probe: &AcpIdentityProbe) -> bool {
    let needs_folder = probe
        .args
        .iter()
        .any(|arg| arg.contains(FOLDER_PLACEHOLDER))
        || probe.home_env.is_some();
    let temp = if needs_folder {
        let Ok(dir) = TempDir::new() else {
            return false;
        };
        if !probe.seed_files.is_empty()
            && meh_acp::ensure_seed_files(&dir, &probe.seed_files).is_err()
        {
            return false;
        }
        Some(dir)
    } else {
        None
    };
    let args: Vec<String> = match &temp {
        Some(dir) => {
            let folder = dir.to_string_lossy();
            probe
                .args
                .iter()
                .map(|arg| arg.replace(FOLDER_PLACEHOLDER, &folder))
                .collect()
        }
        None => probe.args.clone(),
    };
    let mut cmd = Command::new(program);
    cmd.args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    if let Some((var, value)) = search_path::latest() {
        cmd.env(var, value);
    }
    for var in &probe.clear_env {
        cmd.env_remove(var);
    }
    for (var, value) in &probe.env {
        cmd.env(var, value);
    }
    if let (Some(home_env), Some(dir)) = (&probe.home_env, &temp) {
        cmd.env(home_env, &**dir);
    }
    let Ok(mut child) = cmd.spawn() else {
        return false;
    };
    let matched = timeout(PROBE_TIMEOUT, async {
        let mut stdin = child.stdin.take()?;
        let stdout = child.stdout.take()?;
        let init = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": 1,
                "clientInfo": {
                    "name": "meh",
                    "version": meh_link::release::VERSION,
                }
            }
        });
        let mut line = serde_json::to_string(&init).ok()?;
        line.push('\n');
        stdin.write_all(line.as_bytes()).await.ok()?;
        stdin.flush().await.ok()?;
        let mut reader = BufReader::new(stdout.take(MAX_PROBE_BYTES));
        let mut buf = String::new();
        for _ in 0..MAX_PROBE_LINES {
            buf.clear();
            let read = reader.read_line(&mut buf).await.ok()?;
            if read == 0 {
                break;
            }
            let Ok(value) = serde_json::from_str::<Value>(buf.trim()) else {
                continue;
            };
            if value.get("id") == Some(&json!(1)) {
                return Some(match &probe.agent_info_name {
                    Some(expected) => {
                        value
                            .pointer("/result/agentInfo/name")
                            .and_then(Value::as_str)
                            == Some(expected.as_str())
                    }
                    None => value
                        .pointer("/result/protocolVersion")
                        .is_some_and(Value::is_number),
                });
            }
        }
        Some(false)
    })
    .await
    .ok()
    .flatten()
    .unwrap_or(false);
    let _ = child.kill().await;
    let _ = child.wait().await;
    drop(temp);
    matched
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).unwrap();
        path
    }

    #[tokio::test]
    async fn probe_agent_info_isolates_home_env_seeds_files_and_verifies_acp_without_name() {
        let dir = meh_testing::TestDir::new();
        let marker = dir.join("seen-home");
        let acp_no_name = write_script(
            dir.as_path(),
            "acp-no-name",
            &format!(
                r#"printf '%s|%s' "$ACME_HOME" "$(cat "$ACME_HOME/settings.json" 2>/dev/null)" > "{}"
read line
echo '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":1}}}}'"#,
                marker.display()
            ),
        );
        let probe = AcpIdentityProbe {
            args: vec!["--acp".into()],
            env: BTreeMap::new(),
            clear_env: vec![],
            home_env: Some("ACME_HOME".into()),
            seed_files: [("settings.json".into(), "seeded".into())].into(),
            agent_info_name: None,
        };
        assert!(probe_agent_info(&acp_no_name, &probe).await);
        let seen = std::fs::read_to_string(&marker).unwrap();
        let (home_used, seeded) = seen.split_once('|').unwrap();
        assert!(!home_used.is_empty());
        assert_eq!(seeded, "seeded");
        assert!(
            !Path::new(home_used).exists(),
            "temp home_env folder must be cleaned up after probe"
        );

        let non_acp = write_script(dir.as_path(), "non-acp", "echo 'usage: unrelated tool'");
        assert!(!probe_agent_info(&non_acp, &probe).await);
    }
}
