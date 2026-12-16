use crate::{agent_versions, desk::home_folder};
use meh_link::release::Version;
use meh_proto::profile::Harness;
use std::{
    collections::HashMap,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Mutex,
    time::{Duration, SystemTime},
};
use tokio::process::Command;

const PATIENCE: Duration = Duration::from_secs(20);

const USUAL: [&str; 5] = [
    ".local/bin",
    ".claude/local",
    ".bun/bin",
    ".npm-global/bin",
    ".volta/bin",
];

const SHARED: [&str; 3] = [
    "/opt/homebrew/bin",
    "/usr/local/bin",
    "/home/linuxbrew/.linuxbrew/bin",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Own {
    pub path: PathBuf,
    pub version: Version,
}

type Stamp = (PathBuf, SystemTime, u64);

#[derive(Debug)]
pub struct OwnAgents {
    folders: Vec<PathBuf>,
    asked: Mutex<HashMap<PathBuf, (Stamp, Option<Version>)>>,
}

impl Default for OwnAgents {
    fn default() -> Self {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let home = home_folder();
        let usual = USUAL.iter().map(|folder| home.join(folder));
        let all = std::env::split_paths(&path)
            .chain(usual)
            .chain(SHARED.map(PathBuf::from));
        Self::among(all.filter(|folder| !is_on_windows(folder)).collect())
    }
}

impl OwnAgents {
    pub fn among(folders: Vec<PathBuf>) -> Self {
        Self {
            folders,
            asked: Mutex::default(),
        }
    }

    pub fn ask_again(&self) {
        self.asked.lock().unwrap().clear();
    }

    pub async fn find(&self, of: Harness) -> Option<Own> {
        for folder in &self.folders {
            let path = folder.join(program_name(of));
            let Some(stamp) = stamp(&path) else {
                continue;
            };
            let known = self.asked.lock().unwrap().get(&path).cloned();
            let version = match known {
                Some((then, version)) if then == stamp => version,
                _ => {
                    let version = version(&path).await;
                    let mut asked = self.asked.lock().unwrap();
                    asked.insert(path.clone(), (stamp, version));
                    version
                }
            };
            if let Some(version) = version {
                return Some(Own { path, version });
            }
        }
        None
    }
}

pub fn program_name(of: Harness) -> &'static str {
    match of {
        Harness::ClaudeCode => "claude",
        Harness::Codex => "codex",
        Harness::Antigravity => "agy",
    }
}

fn is_on_windows(folder: &Path) -> bool {
    let mut parts = folder.strip_prefix("/mnt").into_iter().flatten();
    parts.next().is_some_and(|drive| drive.len() == 1)
}

fn stamp(path: &Path) -> Option<Stamp> {
    let real = path.canonicalize().ok()?;
    let about = real.metadata().ok()?;
    let can_run = about.is_file() && about.permissions().mode() & 0o111 != 0;
    can_run.then_some((real, about.modified().ok()?, about.len()))
}

pub async fn version(program: &Path) -> Option<Version> {
    let mut asked = Command::new(program);
    asked
        .arg("--version")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let said = tokio::time::timeout(PATIENCE, asked.output()).await;
    let said = said.ok()?.ok().filter(|said| said.status.success())?;
    agent_versions::read(&String::from_utf8_lossy(&said.stdout))
}

pub fn how_to_update(of: Harness, own: &Path) -> String {
    let real = own.canonicalize().unwrap_or_else(|_| own.to_owned());
    let is_in = |folder: &str| real.components().any(|part| part.as_os_str() == folder);
    let itself = format!("{} update", program_name(of));
    let (package, formula) = match of {
        Harness::ClaudeCode => ("@anthropic-ai/claude-code", "claude-code"),
        Harness::Codex => ("@openai/codex", "codex"),
        Harness::Antigravity => return itself,
    };
    if is_in("node_modules") {
        format!("npm install -g {package}@latest")
    } else if is_in("Cellar") || is_in("Caskroom") {
        format!("brew upgrade {formula}")
    } else {
        itself
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn pretend(folder: &Path, name: &str, says: &str) {
        std::fs::create_dir_all(folder).unwrap();
        let file = folder.join(name);
        let beside = folder.join(format!("{name}.new"));
        std::fs::write(&beside, format!("#!/bin/sh\n{says}\n")).unwrap();
        std::fs::set_permissions(&beside, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::rename(beside, file).unwrap();
    }

    #[tokio::test]
    async fn the_first_one_that_starts_is_yours() {
        let all = std::env::temp_dir().join(format!("meh-own-{:x}", rand::random::<u64>()));
        let [broken, good, later] = ["broken", "good", "later"].map(|name| all.join(name));
        pretend(&broken, "claude", "echo no node here >&2; exit 1");
        pretend(&good, "claude", "echo '2.1.300 (Claude Code)'");
        pretend(&later, "claude", "echo '2.1.348 (Claude Code)'");
        let own = OwnAgents::among(vec![all.join("nothing"), broken, good.clone(), later]);
        let found = own.find(Harness::ClaudeCode).await.unwrap();
        assert_eq!(found.path, good.join("claude"));
        assert_eq!(found.version.to_string(), "2.1.300");
        assert_eq!(own.find(Harness::Codex).await, None);

        pretend(&good, "claude", "echo '2.1.348 (Claude Code), updated'");
        let found = own.find(Harness::ClaudeCode).await.unwrap();
        assert_eq!(found.version.to_string(), "2.1.348", "it updated itself");
        std::fs::remove_dir_all(all).unwrap();
    }

    #[test]
    fn a_program_on_the_windows_side_isnt_one_for_linux() {
        assert!(is_on_windows(Path::new(
            "/mnt/c/Users/sam/AppData/Roaming/npm"
        )));
        assert!(!is_on_windows(Path::new("/mnt/data/bin")));
        assert!(!is_on_windows(Path::new("/usr/bin")));
    }

    #[test]
    fn updating_goes_the_way_it_was_installed() {
        let how = |of, path: &str| how_to_update(of, Path::new(path));
        let claude = Harness::ClaudeCode;
        assert_eq!(how(claude, "/home/sam/.local/bin/claude"), "claude update");
        assert_eq!(
            how(
                claude,
                "/usr/lib/node_modules/@anthropic-ai/claude-code/claude"
            ),
            "npm install -g @anthropic-ai/claude-code@latest"
        );
        assert_eq!(
            how(Harness::Codex, "/opt/homebrew/Caskroom/codex/0.170.0/codex"),
            "brew upgrade codex"
        );
        assert_eq!(
            how(Harness::Antigravity, "/home/sam/.local/bin/agy"),
            "agy update"
        );
    }
}
