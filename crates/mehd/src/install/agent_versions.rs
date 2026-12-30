use crate::{search_path, timed_command::answer_within};
use meh_link::release::Version;
use std::{path::Path, process::Command, time::Duration};

const PATIENCE: Duration = Duration::from_secs(20);

pub fn read(said: &str) -> Option<Version> {
    said.split_whitespace().find_map(|word| {
        let word = word.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
        let word = word
            .strip_prefix('v')
            .or_else(|| word.strip_prefix('V'))
            .unwrap_or(word);
        let release = word.split(['-', '+']).next()?;
        release.parse().ok()
    })
}

pub async fn version(program: &Path) -> Option<Version> {
    let mut asked = Command::new(program);
    asked.arg("--version").envs(search_path::latest());
    let said = answer_within(PATIENCE, asked).await?.ok();
    let said = said.filter(|said| said.status.success())?;
    read(&String::from_utf8_lossy(&said.stdout))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(read("acme v1.0.116\n").as_deref(), Some("1.0.116"));
        assert_eq!(read("Acme CLI 1.0.129.\n").as_deref(), Some("1.0.129"));
        assert_eq!(read("acme 1.2\n"), None);
        assert_eq!(read("Volta error: Node is not available"), None);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn one_thats_still_being_written_is_asked_once_it_is() {
        let folder = meh_testing::TestDir::new();
        meh_testing::write_stub_script(&folder, "codex", "echo codex-cli 0.178.0");
        let program = folder.join("codex");
        let writing = std::fs::OpenOptions::new().append(true).open(&program);
        let refused = std::process::Command::new(&program).output().unwrap_err();
        assert_eq!(refused.kind(), std::io::ErrorKind::ExecutableFileBusy);
        let written = async { drop(writing.unwrap()) };
        let (found, ()) = tokio::join!(biased; version(&program), written);
        assert_eq!(found.unwrap().to_string(), "0.178.0");
    }
}
