use super::file_name;
use meh_link::{
    build::{Build, sum_of},
    release::Version,
};
use rustix::io::Errno;
use std::{
    io,
    os::unix::{fs::PermissionsExt, process::ExitStatusExt},
    path::Path,
    process::Output,
    time::Duration,
};

const ANSWERS_WITHIN: Duration = Duration::from_secs(60);
const SHELL_CANT_RUN_IT: i32 = 126;
const LOADER_LACKS_SOMETHING: i32 = 127;
const MACOS_BAD_CPU_TYPE: i32 = 86;

#[derive(Debug, thiserror::Error)]
pub enum Broken {
    #[error("it's for another kind of computer")]
    OtherKind,
    #[error("it needs something this device doesn't have")]
    Lacks,
    #[error("this device doesn't let it run")]
    NotAllowed,
    #[error("it doesn't answer")]
    Silent,
    #[error("it was killed by signal {0}")]
    Killed(i32),
    #[error("it stopped with code {0}")]
    Stopped(i32),
    #[error("{0}")]
    Said(String),
    #[error("it isn't mehd")]
    NotMehd,
    #[error("it's {}, not {}", .is.name(), .wanted.name())]
    OtherVersion { is: Version, wanted: Version },
    #[error(transparent)]
    Io(#[from] io::Error),
}

impl Broken {
    fn unstarted(error: io::Error) -> Self {
        let is_other_kind = Errno::from_io_error(&error) == Some(Errno::NOEXEC)
            || (cfg!(target_os = "macos") && error.raw_os_error() == Some(MACOS_BAD_CPU_TYPE));
        match error.kind() {
            _ if is_other_kind => Self::OtherKind,
            io::ErrorKind::NotFound => Self::Lacks,
            io::ErrorKind::PermissionDenied => Self::NotAllowed,
            _ => Self::Io(error),
        }
    }

    fn ended(output: &Output) -> Self {
        let said = String::from_utf8_lossy(&output.stderr);
        let first = said.trim().lines().next();
        let is_from_a_loader =
            |said: &str| said.starts_with("dyld[") || said.contains("' not found (required by ");
        match (output.status.code(), first) {
            (Some(SHELL_CANT_RUN_IT), _) => Self::OtherKind,
            (Some(LOADER_LACKS_SOMETHING), _) => Self::Lacks,
            (_, Some(first)) if is_from_a_loader(first) => Self::Lacks,
            (_, Some(first)) => Self::Said(first.to_owned()),
            (Some(code), None) => Self::Stopped(code),
            (None, None) => Self::Killed(output.status.signal().unwrap_or_default()),
        }
    }
}

async fn asks_its_version(program: &Path) -> Result<Output, Broken> {
    const TRIES: u32 = 20;
    let mut tries = 1..TRIES;
    loop {
        let mut asked = tokio::process::Command::new(program);
        let said = asked.arg("--version").kill_on_drop(true).output();
        let said = tokio::time::timeout(ANSWERS_WITHIN, said).await;
        match said.map_err(|_| Broken::Silent)? {
            Err(error)
                if error.kind() == io::ErrorKind::ExecutableFileBusy && tries.next().is_some() =>
            {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            said => return said.map_err(Broken::unstarted),
        }
    }
}

fn read(output: &Output) -> Result<(Version, String), Broken> {
    if !output.status.success() {
        return Err(Broken::ended(output));
    }
    let said = String::from_utf8_lossy(&output.stdout);
    let said = said.trim().strip_prefix("mehd ").ok_or(Broken::NotMehd)?;
    let version = said.parse().map_err(|()| Broken::NotMehd)?;
    Ok((version, said.to_owned()))
}

async fn says_it_is(program: &Path) -> Result<(Version, String), Broken> {
    let output = asks_its_version(program).await?;
    let read = read(&output);
    if let Err(broken) = &read {
        let [stdout, stderr] =
            [&output.stdout, &output.stderr].map(|it| String::from_utf8_lossy(it));
        let status = output.status;
        tracing::warn!(%status, %stdout, %stderr, "a mehd can't be used: {broken}");
    }
    read
}

pub async fn build_at(program: &Path) -> Result<Build, Broken> {
    let program = &program.canonicalize()?;
    let (_, version) = says_it_is(program).await?;
    Ok(Build {
        file: file_name(),
        version,
        sum: sum_of(program)?,
        size: program.metadata()?.len(),
        proof: None,
    })
}

pub async fn starts(program: &Path, wanted: Version) -> Result<(), Broken> {
    tokio::fs::set_permissions(program, PermissionsExt::from_mode(0o755)).await?;
    match says_it_is(program).await? {
        (is, _) if is == wanted => Ok(()),
        (is, _) => Err(Broken::OtherVersion { is, wanted }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::UpdateError;
    use std::path::PathBuf;

    fn program(holds: impl AsRef<[u8]>) -> PathBuf {
        let name = format!("meh-starts-{:x}", rand::random::<u64>());
        let program = std::env::temp_dir().join(name);
        std::fs::write(&program, holds).unwrap();
        program
    }

    async fn why_not(holds: impl AsRef<[u8]>) -> String {
        let program = program(holds);
        let wanted = "99.0.0-dev.7".parse().unwrap();
        let broken = starts(&program, wanted).await.unwrap_err();
        std::fs::remove_file(program).unwrap();
        broken.to_string()
    }

    fn of_a_computer_nobody_has() -> Vec<u8> {
        let mut elf = b"\x7fELF\x02\x01\x01".to_vec();
        elf.resize(16, 0);
        elf.extend([2, 0, 0xff, 0xff, 1, 0, 0, 0]);
        elf.resize(4096, 0);
        elf
    }

    #[tokio::test]
    async fn one_that_doesnt_start_says_why() {
        for (does, why) in [
            ("exit 3", "it stopped with code 3"),
            ("echo mehd 99.0.0-dev.7; exit 3", "it stopped with code 3"),
            ("echo; echo no room >&2; echo more >&2; exit 1", "no room"),
            ("kill -9 $$", "it was killed by signal 9"),
            ("echo no luck >&2; kill -6 $$", "no luck"),
            (
                "echo 'dyld[7]: Library not loaded: a' >&2; kill -6 $$",
                "it needs something this device doesn't have",
            ),
            (
                "echo \"mehd: libc.so.6: version 'A' not found (required by mehd)\" >&2; exit 1",
                "it needs something this device doesn't have",
            ),
            (
                "echo cannot execute binary file >&2; exit 126",
                "it's for another kind of computer",
            ),
            (
                "echo no libc >&2; exit 127",
                "it needs something this device doesn't have",
            ),
            ("exit 0", "it isn't mehd"),
            ("echo git version 99.0.0-dev.7", "it isn't mehd"),
            ("echo mehd newest", "it isn't mehd"),
            ("echo mehd 99.0.0-dev.8+abc", "it's build 8, not build 7"),
            (
                "echo careful >&2; echo mehd 99.0.0",
                "it's 99.0.0, not build 7",
            ),
        ] {
            assert_eq!(why_not(format!("#!/bin/sh\n{does}\n")).await, why, "{does}");
        }
        assert_eq!(
            why_not("#!/nowhere/sh\n").await,
            "it needs something this device doesn't have"
        );
        assert_eq!(
            why_not(of_a_computer_nobody_has()).await,
            "it's for another kind of computer"
        );
    }

    #[test]
    fn what_the_device_cant_do_isnt_blamed_on_the_new_version() {
        let says = |error: Errno| UpdateError::from(Broken::unstarted(error.into())).to_string();
        assert_eq!(
            says(Errno::ACCESS),
            "the new version can't be used: this device doesn't let it run"
        );
        let full = io::Error::from(Errno::MFILE).to_string();
        assert_eq!(says(Errno::MFILE), full);
    }

    #[tokio::test(start_paused = true)]
    async fn one_that_never_answers_says_so() {
        let never = why_not("#!/bin/sh\nexec sleep 600\n").await;
        assert_eq!(never, "it doesn't answer");
    }

    #[tokio::test]
    #[cfg(target_os = "linux")]
    async fn a_program_thats_still_being_closed_is_tried_again() {
        let program = program("#!/bin/sh\necho mehd 99.0.0\n");
        std::fs::set_permissions(&program, PermissionsExt::from_mode(0o755)).unwrap();
        let open = std::fs::OpenOptions::new().append(true).open(&program);
        let closes = async { drop(open) };
        let (said, ()) = tokio::join!(biased; asks_its_version(&program), closes);
        assert_eq!(said.unwrap().stdout, b"mehd 99.0.0\n");
        std::fs::remove_file(program).unwrap();
    }
}
