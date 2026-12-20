pub mod browser;
pub mod carried;
pub mod catching_up;
pub mod claim;
pub mod giving;
pub mod installer;
pub mod licenses;
pub mod moving;
pub mod nearby;
pub mod newer;
pub mod placement;
pub mod prefs;
mod said;
pub mod setup;
pub mod speech;
pub mod ssh;
pub mod standing;
pub mod updater;
pub mod wsl;

#[cfg(all(test, unix))]
mod pretend {
    use std::{
        io::Write as _,
        path::Path,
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
