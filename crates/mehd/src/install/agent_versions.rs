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

pub const TAKES_SERVERS_ON_STDIN: Version = Version::new(2, 1, 326);
pub const TAKES_SETTINGS_ON_STDIN: Version = Version::new(2, 1, 327);
const ONE_PROCESS_LEAVES_ANOTHERS_THREADS_ALONE: Version = Version::new(1, 5, 28);

struct Needs {
    alias: &'static str,
    model: &'static str,
    version: Version,
}

const CLAUDE_MODELS: [Needs; 5] = [
    Needs {
        alias: "opus",
        model: "claude-opus-5-5",
        version: Version::new(2, 1, 280),
    },
    Needs {
        alias: "sonnet",
        model: "claude-sonnet-5-5",
        version: Version::new(2, 1, 284),
    },
    Needs {
        alias: "haiku",
        model: "claude-haiku-5-5",
        version: Version::new(2, 1, 293),
    },
    Needs {
        alias: "fable",
        model: "claude-fable-5-2",
        version: Version::new(2, 1, 321),
    },
    Needs {
        alias: "claude-fable-5-1",
        model: "claude-fable-5-1",
        version: Version::new(2, 1, 257),
    },
];

pub fn oldest(of: Harness) -> Version {
    match of {
        Harness::ClaudeCode => Version::new(2, 1, 219),
        Harness::Codex => Version::new(0, 150, 0),
        Harness::Antigravity => ONE_PROCESS_LEAVES_ANOTHERS_THREADS_ALONE,
    }
}

fn needs(of: Harness, model: &str) -> Option<&'static Needs> {
    let model = model.trim_end_matches("[1m]");
    let is_it = |needs: &&Needs| model == needs.alias || model.starts_with(needs.model);
    CLAUDE_MODELS
        .iter()
        .find(is_it)
        .filter(|_| of == Harness::ClaudeCode)
}

pub fn needed(of: Harness, model: Option<&str>) -> Version {
    let model = model.and_then(|model| needs(of, model));
    model.map_or(oldest(of), |needs| needs.version)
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

    #[test]
    fn a_new_model_needs_a_new_agent_however_its_asked_for() {
        let claude = |model| needed(Harness::ClaudeCode, Some(model)).to_string();
        for model in ["opus", "opus[1m]", "claude-opus-5-5", "claude-opus-5-5[1m]"] {
            assert_eq!(claude(model), "2.1.280", "{model}");
        }
        assert_eq!(claude("claude-haiku-5-5-20261101"), "2.1.293");
        for model in ["default", "claude-opus-5", "something-new"] {
            assert_eq!(claude(model), "2.1.219", "{model}");
        }
        let codex = needed(Harness::Codex, Some("opus"));
        assert_eq!(codex, oldest(Harness::Codex));
    }

    #[test]
    fn no_model_needs_less_than_meh_does() {
        for needs in &CLAUDE_MODELS {
            assert!(needs.version >= oldest(Harness::ClaudeCode));
        }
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
