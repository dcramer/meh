//! Linux inside Windows. mehd doesn't run on Windows itself (AD6), so on a PC the
//! gateway is usually in one of its WSL systems. This finds them, sets one up, and
//! starts it again later.

use crate::setup::{LocalError, brought, complaint, link_in};
use meh_link::{client, pairing::Code};
use serde::{Deserialize, Serialize};
use std::{
    io::{BufRead as _, BufReader, Write as _},
    process::{Command, Output, Stdio},
};

use meh_proto::id::DeviceId;

/// The gateway is in this WSL system on this PC.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InWsl {
    pub gateway: DeviceId,
    pub system: String,
    pub port: u16,
}

impl InWsl {
    /// Windows passes its own localhost on to WSL. WSL's other address is a new one
    /// each time it starts.
    pub fn address(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }
}

/// What runs there. It's sent as input, so nothing has to be quoted for Windows.
const SCRIPT: &str = include_str!("wsl.sh");

/// One you could run agents in.
#[derive(Clone, Debug, PartialEq)]
pub struct System {
    pub name: String,
    /// It's a gateway already.
    pub gateway: bool,
}

/// Your usual one first. Can take a few seconds when WSL isn't running.
pub fn systems() -> Vec<System> {
    // Asking one that's stopped would start it.
    let running = listed(&["--list", "--running", "--quiet"]);
    let known = listed(&["--list", "--quiet"]).into_iter();
    let looked_at = known.map(|name| System {
        gateway: running.contains(&name) && is_gateway(&name),
        name,
    });
    looked_at.collect()
}

/// Put the mehd that came with this app into that system, if it has none or an older one.
fn bring(system: &str) -> Result<(), LocalError> {
    if std::env::var_os("MEHD").is_some() {
        return Ok(());
    }
    let wants = ask(system, "wants", env!("CARGO_PKG_VERSION"))?;
    let wants = String::from_utf8_lossy(&wants.stdout);
    // Without one, as in a build of your own, the script downloads the latest release.
    let Some(brought) = brought(wants.trim()) else {
        return Ok(());
    };
    let size = brought.metadata().map_err(failed)?.len();
    let mut brought = std::fs::File::open(brought).map_err(failed)?;
    // As input rather than by its Windows path, which not every system can open.
    let put = "cd && mkdir -p .local/bin && cat > .local/bin/mehd.new";
    let mut child = wsl(&["--distribution", system, "--exec", "/bin/sh", "-c", put])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    if let Some(mut input) = child.stdin.take() {
        // If that breaks off, what it says is why.
        let _ = std::io::copy(&mut brought, &mut input);
    }
    let output = child.wait_with_output().map_err(failed)?;
    if !output.status.success() {
        return Err(complaint(&output));
    }
    let output = ask(system, "place", &size.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(complaint(&output))
    }
}

fn is_gateway(system: &str) -> bool {
    ask(system, "is-gateway", "-").is_ok_and(|output| output.status.success())
}

fn listed(arguments: &[&str]) -> Vec<String> {
    match wsl(arguments).stdin(Stdio::null()).output() {
        Ok(output) if output.status.success() => read_systems(&output.stdout),
        _ => vec![],
    }
}

fn read_systems(listed: &[u8]) -> Vec<String> {
    // Older versions of WSL answer in UTF-16, whatever they're asked for.
    let plain: Vec<u8> = listed.iter().copied().filter(|byte| *byte != 0).collect();
    let text = String::from_utf8_lossy(&plain);
    text.lines()
        .map(|line| line.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}'))
        // These belong to other programs, and nobody works in them.
        .filter(|name| {
            let tools = ["docker-desktop", "rancher-desktop", "podman-"];
            !name.is_empty() && !tools.iter().any(|tool| name.starts_with(tool))
        })
        .map(str::to_owned)
        .collect()
}

/// Make that system the gateway, or connect to the one it already is. Installs mehd there
/// first if it has to. Answers with its link, and the code to pair with.
pub fn set_up(system: &str, code: &Code) -> Result<(String, Code), LocalError> {
    bring(system)?;
    read_set_up(&ask(system, "up", code.reveal())?, code)
}

fn read_set_up(output: &Output, code: &Code) -> Result<(String, Code), LocalError> {
    let said = String::from_utf8_lossy(&output.stdout);
    let link = link_in(&said).ok_or_else(|| complaint(output))?;
    // One that was running already makes up its own code.
    let own = client::read_invitation(&link).and_then(|(_, code)| code);
    Ok((link, own.unwrap_or_else(|| code.clone())))
}

/// Start that system's mehd if it isn't running, and keep WSL from stopping under it.
/// Windows ends a WSL system once nothing on the Windows side is using it, even with
/// services running in it. So this leaves something behind that uses it for as long as
/// mehd runs, whether or not this app does.
pub fn keep(system: &str) -> Result<(), LocalError> {
    bring(system)?;
    let mut child = inside(system, "keep", "-")?;
    drop(child.stdin.take());
    let mut said = String::new();
    if let Some(output) = child.stdout.take() {
        BufReader::new(output)
            .read_line(&mut said)
            .map_err(failed)?;
    }
    if said.trim() == "running" {
        return Ok(());
    }
    Err(complaint(&child.wait_with_output().map_err(failed)?))
}

fn ask(system: &str, action: &str, more: &str) -> Result<Output, LocalError> {
    let mut child = inside(system, action, more)?;
    // Or it would wait for more of the script.
    drop(child.stdin.take());
    child.wait_with_output().map_err(failed)
}

fn inside(system: &str, action: &str, more: &str) -> Result<std::process::Child, LocalError> {
    // For working on meh: a mehd you built, as that system names it.
    let mehd = std::env::var("MEHD").unwrap_or_else(|_| "-".into());
    let mut child = wsl(&["--distribution", system, "--exec", "/bin/sh", "-s", "--"])
        .args([action, &mehd, more])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    if let Some(input) = &mut child.stdin {
        // If it didn't start, its own words say more than a broken pipe.
        let _ = input.write_all(SCRIPT.as_bytes());
    }
    Ok(child)
}

fn wsl(arguments: &[&str]) -> Command {
    let mut command = Command::new("wsl.exe");
    command.args(arguments).env("WSL_UTF8", "1");
    crate::without_window(&mut command);
    command
}

fn failed(error: std::io::Error) -> LocalError {
    LocalError::Run {
        program: "WSL".into(),
        error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_systems_people_work_in_are_offered() {
        let listed = "Ubuntu\r\ndocker-desktop\r\ndocker-desktop-data\r\nDebian\r\n";
        assert_eq!(read_systems(listed.as_bytes()), ["Ubuntu", "Debian"]);
        let wide: Vec<u8> = listed.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(read_systems(&wide), ["Ubuntu", "Debian"]);
        assert!(read_systems(b"\r\n").is_empty());
    }

    #[cfg(unix)]
    fn write_program(at: &std::path::Path, does: &str) {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, format!("#!/bin/sh\n{does}\n")).unwrap();
        std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    fn new_home() -> std::path::PathBuf {
        let name = format!("meh-wsl-{}", DeviceId::new(crate::now_ms()));
        std::env::temp_dir().join(name)
    }

    /// The script, with a stand-in for mehd that says what it was asked.
    #[cfg(unix)]
    fn run(mehd: &str) -> Output {
        let folder = new_home();
        let program = folder.join("mehd");
        write_program(&program, mehd);
        let output = run_in(&folder, "up", program.to_str().unwrap(), "K7Q4M2");
        std::fs::remove_dir_all(folder).unwrap();
        output
    }

    #[cfg(unix)]
    fn run_in(folder: &std::path::Path, action: &str, mehd: &str, more: &str) -> Output {
        // Its login shell adds a folder to the PATH, and has something to say first.
        let shell = folder.join("shell");
        write_program(
            &shell,
            "echo Welcome back\nPATH=/own/tools:$PATH exec sh -c \"$2\"",
        );
        let mut child = Command::new("sh")
            .args(["-s", "--", action, mehd, more])
            .env("SHELL", &shell)
            .env("HOME", folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        input.write_all(SCRIPT.as_bytes()).unwrap();
        drop(input);
        child.wait_with_output().unwrap()
    }

    /// Only where no mehd runs, because a running one is never replaced.
    #[test]
    #[cfg(target_os = "linux")]
    fn the_apps_mehd_goes_where_there_is_none_or_an_older_one() {
        let running = Command::new("pgrep").args(["-x", "mehd"]).output();
        if running.is_ok_and(|output| output.status.success()) {
            return;
        }
        let home = new_home();
        std::fs::create_dir_all(home.join(".local/bin")).unwrap();
        let said = |output: Output| String::from_utf8(output.stdout).unwrap();
        let wants = |version: &str| said(run_in(&home, "wants", "-", version));
        assert!(wants("0.9.0").starts_with("mehd-linux-"));

        let new = home.join(".local/bin/mehd.new");
        let place = |missing: u64| {
            write_program(&new, "echo meh 0.9.0");
            let size = new.metadata().unwrap().len() + missing;
            run_in(&home, "place", "-", &size.to_string())
        };
        // Only part of it arrived.
        assert!(!place(1).status.success());
        assert!(!new.exists());
        assert!(place(0).status.success());
        assert!(home.join(".local/bin/meh").exists());

        assert_eq!(wants("0.9.0"), "");
        assert_eq!(wants("0.8.12"), "");
        assert!(wants("0.10.0").starts_with("mehd-linux-"));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn a_new_gateway_gets_the_code_and_your_own_path() {
        let code: Code = "K7Q4M2".parse().unwrap();
        let output = run(
            r#"[ "$1" = gateway ] || exit 1; case $PATH in /own/tools:*) echo "meh: $3, https://10.0.0.2:7433" ;; esac"#,
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("K7Q4M2"));
        let (link, used) = read_set_up(&output, &code).unwrap();
        assert_eq!(
            (link.as_str(), used.reveal()),
            ("https://10.0.0.2:7433", "K7Q4M2")
        );
    }

    #[test]
    #[cfg(unix)]
    fn a_gateway_that_is_running_is_left_running() {
        let code: Code = "K7Q4M2".parse().unwrap();
        let output = run(
            r#"[ "$1" = code ] || { echo "restarted it" >&2; exit 1; }; printf 'https://10.0.0.2:7433/#ABC234\n\nIt works once\n'"#,
        );
        let (link, used) = read_set_up(&output, &code).unwrap();
        assert_eq!(
            (link.as_str(), used.reveal()),
            ("https://10.0.0.2:7433/#ABC234", "ABC234")
        );
    }

    #[test]
    #[cfg(unix)]
    fn what_mehd_says_is_wrong_is_passed_on() {
        let code: Code = "K7Q4M2".parse().unwrap();
        let output = run(r#"echo "meh: this computer belongs to atlas ($1)" >&2; exit 1"#);
        let error = read_set_up(&output, &code).unwrap_err().to_string();
        assert_eq!(error, "this computer belongs to atlas (gateway)");
    }
}
