use crate::search_path;
use meh_link::release::Version;
use meh_proto::profile::Harness;
use std::{
    io::ErrorKind,
    path::Path,
    process::{Output, Stdio},
    time::Duration,
};
use tokio::process::Command;

const PATIENCE: Duration = Duration::from_secs(20);
const A_MOMENT: Duration = Duration::from_millis(20);

const KEEPS_TO_ONE_ACCOUNT_AND_SAYS_A_SESSION_IS_GONE: Version = Version::new(2, 1, 334);
const ONE_PROCESS_LEAVES_ANOTHERS_THREADS_ALONE: Version = Version::new(1, 5, 28);

pub fn oldest(of: Harness) -> Version {
    match of {
        Harness::ClaudeCode => KEEPS_TO_ONE_ACCOUNT_AND_SAYS_A_SESSION_IS_GONE,
        Harness::Codex => Version::new(0, 150, 0),
        Harness::Antigravity => ONE_PROCESS_LEAVES_ANOTHERS_THREADS_ALONE,
    }
}

pub fn read(said: &str) -> Option<Version> {
    said.split_whitespace().find_map(|word| {
        let release = word.split(['-', '+']).next()?;
        release.parse().ok()
    })
}

pub async fn version(program: &Path) -> Option<Version> {
    let asked = tokio::time::timeout(PATIENCE, ask_once_written(program));
    let said = asked.await.ok()?.ok();
    let said = said.filter(|said| said.status.success())?;
    read(&String::from_utf8_lossy(&said.stdout))
}

async fn ask_once_written(program: &Path) -> std::io::Result<Output> {
    loop {
        let mut asked = Command::new(program);
        asked
            .arg("--version")
            .envs(search_path::latest())
            .stdin(Stdio::null())
            .kill_on_drop(true);
        match asked.output().await {
            Err(error) if error.kind() == ErrorKind::ExecutableFileBusy => {
                tokio::time::sleep(A_MOMENT).await;
            }
            said => return said,
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    pub fn pretend(folder: &Path, name: &str, says: &str) {
        std::fs::create_dir_all(folder).unwrap();
        let file = folder.join(name);
        let beside = folder.join(format!("{name}.new"));
        std::fs::write(&beside, format!("#!/bin/sh\n{says}\n")).unwrap();
        std::fs::set_permissions(&beside, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::rename(beside, file).unwrap();
    }

    #[test]
    fn every_agent_says_its_version_in_its_own_way() {
        let read = |said| read(said).map(|version| version.to_string());
        assert_eq!(read("2.1.348 (Claude Code)").as_deref(), Some("2.1.348"));
        assert_eq!(read("codex-cli 0.178.0\n").as_deref(), Some("0.178.0"));
        assert_eq!(
            read("codex-cli 0.180.0-alpha.2").as_deref(),
            Some("0.180.0")
        );
        assert_eq!(read("1.5.32\n").as_deref(), Some("1.5.32"));
        assert_eq!(read("Volta error: Node is not available"), None);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn one_thats_still_being_written_is_asked_once_it_is() {
        let folder = std::env::temp_dir().join(format!("meh-own-{:x}", rand::random::<u64>()));
        pretend(&folder, "codex", "echo codex-cli 0.178.0");
        let program = folder.join("codex");
        let writing = std::fs::OpenOptions::new().append(true).open(&program);
        let refused = std::process::Command::new(&program).output().unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::ExecutableFileBusy);
        let written = async {
            tokio::time::sleep(A_MOMENT * 3).await;
            drop(writing.unwrap());
        };
        let (found, ()) = tokio::join!(version(&program), written);
        assert_eq!(found.unwrap().to_string(), "0.178.0");
        std::fs::remove_dir_all(folder).unwrap();
    }
}
