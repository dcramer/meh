pub mod bundled_builds;
mod cli_output;
pub mod daemon_builds;
pub mod device_role;
pub mod discovery;
pub mod gateway_migration;
pub mod installer;
pub mod localhost_proxy;
pub mod placement;
pub mod prefs;
pub mod setup;
pub mod single_instance;
pub mod speech;
pub mod ssh;
pub mod update_retry;
pub mod updater;
pub mod wsl;

#[cfg(all(test, unix))]
mod pretend {
    use crate::bundled_builds::BundledBuild;
    use meh_link::build::{Build, sum_of};
    use meh_proto::system::System;
    use std::{
        io::Write as _,
        path::{Path, PathBuf},
        process::{Command, Stdio},
    };

    pub fn program(at: &Path, text: &str) {
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        let never_open_here = "cat > \"$0\" && chmod 755 \"$0\"";
        let mut writing = Command::new("sh")
            .args(["-c", never_open_here])
            .arg(at)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = writing.stdin.take().unwrap();
        input.write_all(text.as_bytes()).unwrap();
        drop(input);
        assert!(writing.wait().unwrap().success());
    }

    pub fn carried(path: PathBuf, version: &str) -> BundledBuild {
        BundledBuild {
            build: Build {
                file: System::OF_THE_MEHD_HERE.mehd().to_owned(),
                version: version.into(),
                sum: sum_of(&path).unwrap(),
                size: 7,
                ..Build::default()
            },
            path,
        }
    }
}

pub fn without_window(command: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = command;
}
