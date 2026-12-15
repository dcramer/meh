//! Linux inside Windows. mehd doesn't run on Windows itself (AD6), so on a PC the
//! gateway is usually in one of its WSL systems. This finds them, sets one up, and
//! starts it again later.

use crate::setup::{LocalError, complaint, link_in};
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

fn is_gateway(system: &str) -> bool {
    let asked = inside(system, "is-gateway", "-").and_then(|mut child| {
        drop(child.stdin.take());
        child.wait_with_output().map_err(failed)
    });
    asked.is_ok_and(|output| output.status.success())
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

/// Make that system the gateway, or connect to the one it already is. Answers with its
/// link, and the code to pair with.
pub fn set_up(system: &str, code: &Code) -> Result<(String, Code), LocalError> {
    let mut child = inside(system, "up", code.reveal())?;
    // Or it would wait for more of the script.
    drop(child.stdin.take());
    read_set_up(&child.wait_with_output().map_err(failed)?, code)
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

fn inside(system: &str, action: &str, code: &str) -> Result<std::process::Child, LocalError> {
    // For working on meh: a mehd you built, as that system names it.
    let mehd = std::env::var("MEHD").unwrap_or_else(|_| "-".into());
    let mut child = wsl(&["--distribution", system, "--exec", "/bin/sh", "-s", "--"])
        .args([action, &mehd, code])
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

    /// The script, with a stand-in for mehd that says what it was asked.
    #[cfg(unix)]
    fn run(mehd: &str) -> Output {
        use std::os::unix::fs::PermissionsExt as _;
        let name = format!("meh-wsl-{}", DeviceId::new(crate::now_ms()));
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        let program = folder.join("mehd");
        std::fs::write(&program, format!("#!/bin/sh\n{mehd}\n")).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Its login shell adds a folder to the PATH, and has something to say first.
        let shell = folder.join("shell");
        let own = "#!/bin/sh\necho Welcome back\nPATH=/own/tools:$PATH exec sh -c \"$2\"\n";
        std::fs::write(&shell, own).unwrap();
        std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut child = Command::new("sh")
            .args(["-s", "--", "up"])
            .arg(&program)
            .arg("K7Q4M2")
            .env("SHELL", &shell)
            .env("HOME", &folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        input.write_all(SCRIPT.as_bytes()).unwrap();
        drop(input);
        let output = child.wait_with_output().unwrap();
        std::fs::remove_dir_all(folder).unwrap();
        output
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
