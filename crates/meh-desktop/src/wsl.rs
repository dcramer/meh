use crate::{
    carried, said,
    setup::{Joining, LocalError, complaint},
    standing::{self, Standing},
};
use meh_link::{client, pairing::Code};
use serde::{Deserialize, Serialize};
use std::{
    io::{BufRead as _, BufReader, Write as _},
    process::{Command, Output, Stdio},
};

use meh_proto::id::DeviceId;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InWsl {
    pub gateway: DeviceId,
    pub system: String,
    pub port: u16,
}

impl InWsl {
    pub fn address(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Awake {
    pub device: DeviceId,
    pub system: String,
}

const SCRIPT: &str = concat!(include_str!("path.sh"), include_str!("wsl.sh"));

#[derive(Clone, Debug, PartialEq)]
pub struct System {
    pub name: String,
    pub standing: Option<Standing>,
    pub device: Option<DeviceId>,
    pub is_running: bool,
    pub is_default: bool,
}

impl System {
    pub fn is_gateway(&self) -> bool {
        self.standing == Some(Standing::Gateway)
    }
}

pub fn is_here() -> bool {
    cfg!(windows) || (cfg!(debug_assertions) && std::env::var_os("MEH_PRETEND_WSL").is_some())
}

pub fn systems() -> Vec<System> {
    let running = listed(&["--list", "--running", "--quiet"]);
    let default = wsl(&["--list", "--verbose"]).stdin(Stdio::null()).output();
    let default = default.ok().and_then(|it| read_default(&it.stdout));
    let known = listed(&["--list", "--quiet"]);
    let look_at = |name: &String| {
        let is_running = running.contains(name);
        let (device, standing) = is_running.then(|| standing(name)).flatten().unzip();
        System {
            standing,
            device,
            is_default: default.as_ref() == Some(name),
            is_running,
            name: name.clone(),
        }
    };
    std::thread::scope(|scope| {
        let look_at = &look_at;
        let looking: Vec<_> = known
            .iter()
            .map(|name| scope.spawn(move || look_at(name)))
            .collect();
        let looked = looking.into_iter().filter_map(|it| it.join().ok());
        looked.collect()
    })
}

pub fn devices() -> Vec<Awake> {
    let running = listed(&["--list", "--running", "--quiet"]).into_iter();
    let set_up = running.filter_map(|system| {
        let (device, _) = standing(&system)?;
        Some(Awake { device, system })
    });
    set_up.collect()
}

fn standing(system: &str) -> Option<(DeviceId, Standing)> {
    standing::read(&ask(system, "stands", "-").ok()?.stdout)
}

fn read_joined(said: &[u8]) -> Option<DeviceId> {
    let said = String::from_utf8_lossy(said);
    let last = said.lines().rev().find(|line| !line.trim().is_empty())?;
    last.trim().strip_prefix("worker ")?.parse().ok()
}

fn read_default(listed: &[u8]) -> Option<String> {
    let plain: Vec<u8> = listed.iter().copied().filter(|byte| *byte != 0).collect();
    let text = String::from_utf8_lossy(&plain);
    let line = text
        .lines()
        .find_map(|line| line.trim().strip_prefix('*'))?;
    line.split_whitespace().next().map(str::to_owned)
}

pub fn join(system: &str, to: &Joining, is_back: bool) -> Result<Awake, LocalError> {
    match is_back {
        true => bring_if(system, "renew")?,
        false => bring(system)?,
    }
    let output = ask(system, "join", &to.in_one_word())?;
    let joined = read_joined(&output.stdout).filter(|_| output.status.success());
    let device = joined.ok_or_else(|| complaint(&output))?;
    let system = system.to_owned();
    Ok(Awake { device, system })
}

pub fn worth_keeping(
    known: &[Awake],
    found: Vec<Awake>,
    is_ours: impl Fn(DeviceId) -> bool,
) -> Vec<Awake> {
    let is_found = |system: &str| found.iter().any(|it| it.system == system);
    let mut all: Vec<_> = known.to_vec();
    all.retain(|it| !is_found(&it.system));
    all.extend(found);
    all.retain(|it| is_ours(it.device));
    all
}

pub fn renew(system: &str) -> Result<(), LocalError> {
    bring_if(system, "renew")?;
    let output = ask(system, "again", "-")?;
    match output.status.success() {
        true => Ok(()),
        false => Err(complaint(&output)),
    }
}

fn bring(system: &str) -> Result<(), LocalError> {
    bring_if(system, "wants")
}

fn bring_if(system: &str, asks: &str) -> Result<(), LocalError> {
    if std::env::var_os("MEHD").is_some() {
        return Ok(());
    }
    let wants = ask(system, asks, &carried::version())?;
    let wants = String::from_utf8_lossy(&wants.stdout);
    let Some(brought) = carried::find(wants.trim()) else {
        return Ok(());
    };
    let size = brought.metadata().map_err(failed)?.len();
    let mut brought = std::fs::File::open(brought).map_err(failed)?;
    let put = "cd && mkdir -p .local/bin && cat > .local/bin/mehd.new";
    let mut child = wsl(&["--distribution", system, "--exec", "/bin/sh", "-c", put])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    if let Some(mut input) = child.stdin.take() {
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

fn listed(arguments: &[&str]) -> Vec<String> {
    match wsl(arguments).stdin(Stdio::null()).output() {
        Ok(output) if output.status.success() => read_systems(&output.stdout),
        _ => vec![],
    }
}

fn read_systems(listed: &[u8]) -> Vec<String> {
    let plain: Vec<u8> = listed.iter().copied().filter(|byte| *byte != 0).collect();
    let text = String::from_utf8_lossy(&plain);
    text.lines()
        .map(|line| line.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}'))
        .filter(|name| {
            let tools = ["docker-desktop", "rancher-desktop", "podman-"];
            !name.is_empty() && !tools.iter().any(|tool| name.starts_with(tool))
        })
        .map(str::to_owned)
        .collect()
}

pub fn set_up(system: &str, code: &Code, leaves: bool) -> Result<(String, Code), LocalError> {
    bring(system)?;
    let action = if leaves { "switch" } else { "up" };
    read_set_up(&ask(system, action, code.reveal())?, code)
}

fn read_set_up(output: &Output, code: &Code) -> Result<(String, Code), LocalError> {
    let said = String::from_utf8_lossy(&output.stdout);
    let link = said::link(&said).ok_or_else(|| complaint(output))?;
    let own = client::read_invitation(&link).and_then(|(_, code)| code);
    Ok((link, own.unwrap_or_else(|| code.clone())))
}

pub fn keep(system: &str) -> Result<(), LocalError> {
    bring(system)?;
    keep_awake(system)
}

pub fn keep_awake(system: &str) -> Result<(), LocalError> {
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
    drop(child.stdin.take());
    child.wait_with_output().map_err(failed)
}

fn inside(system: &str, action: &str, more: &str) -> Result<std::process::Child, LocalError> {
    let mehd = std::env::var("MEHD").unwrap_or_else(|_| "-".into());
    let mut child = wsl(&["--distribution", system, "--exec", "/bin/sh", "-s", "--"])
        .args([action, &mehd, more])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(failed)?;
    if let Some(input) = &mut child.stdin {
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
    #[cfg(unix)]
    use meh_link::{client::Paired, keys::DeviceKey, pairing::Bytes, problem::Reason};

    #[test]
    fn only_systems_people_work_in_are_offered() {
        let listed = "Ubuntu\r\ndocker-desktop\r\ndocker-desktop-data\r\nDebian\r\n";
        assert_eq!(read_systems(listed.as_bytes()), ["Ubuntu", "Debian"]);
        let wide: Vec<u8> = listed.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(read_systems(&wide), ["Ubuntu", "Debian"]);
        assert!(read_systems(b"\r\n").is_empty());
    }

    #[test]
    fn the_default_system_is_the_one_with_a_star() {
        let listed = "  NAME              STATE           VERSION\r\n  Debian            Stopped         2\r\n* Ubuntu-24.04      Running         2\r\n";
        let named = Some("Ubuntu-24.04".to_owned());
        assert_eq!(read_default(listed.as_bytes()), named);
        let wide: Vec<u8> = listed.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(read_default(&wide), named);
        assert_eq!(read_default(b""), None);
    }

    #[test]
    #[cfg(unix)]
    fn a_system_joins_at_the_first_address_that_answers() {
        let home = new_home();
        let mehd = home.join("mehd");
        let device = DeviceId::made_at(meh_client::now_ms());
        let gateway = DeviceId::made_at(1);
        let to = Joining {
            gateway,
            code: "K7Q4M2".into(),
            addresses: vec!["far:1".into(), "atlas:7433".into()],
        };
        let config = |of: DeviceId| {
            format!(
                "{{\n  \"device\": \"{device}\",\n  \"role\": {{\n    \"role\": \"worker\",\n    \"paired\": {{\n      \"gateway\": \"{of}\"\n    }}\n  }}\n}}"
            )
        };
        std::fs::create_dir_all(home.join(".meh")).unwrap();
        let does = r#"echo "$*" >> "$HOME/asked"
case $* in
  *far*) echo '{"error":{"exit":"unreachable","text":"it is far"}}' >&2; exit 4 ;;
  *taken*) echo '{"error":{"exit":"failed","reason":{"code":"has_another_gateway","gateway":"office","answers":true},"text":"it belongs to office"}}' >&2; exit 1 ;;
esac
[ ! -e "$HOME/next" ] || mv "$HOME/next" "$HOME/.meh/meh.json"
echo "Joined atlas""#;
        write_program(&mehd, does);
        std::fs::write(home.join("next"), config(gateway)).unwrap();
        let join = |to: &Joining| run_in(&home, "join", mehd.to_str().unwrap(), &to.in_one_word());
        let output = join(&to);
        assert!(output.status.success());
        assert_eq!(read_joined(&output.stdout), Some(device));
        let asked = || std::fs::read_to_string(home.join("asked")).unwrap();
        assert_eq!(
            asked(),
            "setup join far:1 --code K7Q4M2 --json\nsetup join atlas:7433 --code K7Q4M2 --json\n"
        );

        assert!(join(&to).status.success());
        let again = "setup join atlas:7433 --code K7Q4M2 --json --leave\n";
        assert!(asked().ends_with(again), "it belonged to this gateway");

        let taken = Joining {
            addresses: vec!["taken:1".into()],
            ..to
        };
        let refused = complaint(&join(&taken));
        assert_eq!(refused.to_string(), "it belongs to office");
        let whose = Reason::HasAnotherGateway {
            gateway: "office".into(),
            answers: true,
        };
        assert_eq!(refused.reason(), Some(&whose));
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn systems_with_our_devices_are_kept_awake_even_once_they_stop() {
        let [one, two, removed] = [1, 2, 3].map(DeviceId::made_at);
        let awake = |device, system: &str| Awake {
            device,
            system: system.into(),
        };
        let ours = |device| device != removed;
        let first = worth_keeping(
            &[],
            vec![awake(one, "Ubuntu"), awake(removed, "Arch")],
            ours,
        );
        assert_eq!(first, [awake(one, "Ubuntu")]);
        let stopped = worth_keeping(&first, vec![awake(two, "Debian")], ours);
        assert_eq!(stopped, [awake(one, "Ubuntu"), awake(two, "Debian")]);
        let set_up_anew = worth_keeping(&stopped, vec![awake(two, "Ubuntu")], ours);
        assert_eq!(set_up_anew, [awake(two, "Debian"), awake(two, "Ubuntu")]);
        assert!(worth_keeping(&stopped, vec![], |_| false).is_empty());
    }

    #[cfg(unix)]
    fn write_program(at: &std::path::Path, does: &str) {
        crate::pretend::program(at, &format!("#!/bin/sh\n{does}\n"));
    }

    #[cfg(unix)]
    fn new_home() -> std::path::PathBuf {
        let name = format!("meh-wsl-{}", DeviceId::made_at(meh_client::now_ms()));
        std::env::temp_dir().join(name)
    }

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
        let shell = folder.join("shell");
        write_program(
            &shell,
            "echo Welcome back\nPATH=/own/tools:$PATH exec sh -c \"$2\"",
        );
        let mut child = Command::new("sh")
            .args(["-s", "--", action, mehd, more])
            .env("SHELL", &shell)
            .env("HOME", folder)
            .env("MEH_HOME", "")
            .env("MEH_APP_HOME", "")
            .env("XDG_RUNTIME_DIR", folder)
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

    #[test]
    #[cfg(target_os = "linux")]
    fn only_the_mehd_of_this_home_counts_as_running() {
        let home = new_home();
        let own = home.join(".local/bin/mehd");
        write_program(&own, "echo meh 0.8.0");
        let program = home.join("elsewhere/mehd");
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        let mut copy = Command::new("cp");
        let copied = copy.arg("/bin/sleep").arg(&program).status().unwrap();
        assert!(copied.success());
        let mut another = Command::new(&program).arg("60").spawn().unwrap();
        let is_running = || {
            let said = run_in(&home, "wants", "-", "0.9.0").stdout;
            said.is_empty()
        };
        assert!(!is_running());

        let pid = home.join(".meh/run/mehd.pid");
        std::fs::create_dir_all(pid.parent().unwrap()).unwrap();
        std::fs::write(&pid, std::process::id().to_string()).unwrap();
        assert!(!is_running());
        std::fs::write(&pid, another.id().to_string()).unwrap();
        assert!(is_running());
        let anyway = run_in(&home, "renew", "-", "0.9.0").stdout;
        assert!(anyway.starts_with(b"mehd-linux-"));

        another.kill().unwrap();
        another.wait().unwrap();
        assert!(!is_running());
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn one_that_should_run_a_newer_mehd_is_started_again() {
        let home = new_home();
        let program = home.join("built/mehd");
        write_program(&program, r#"echo "$1" >> "$HOME/asked""#);
        let output = run_in(&home, "again", program.to_str().unwrap(), "-");
        assert!(output.status.success());
        let asked = std::fs::read_to_string(home.join("asked")).unwrap();
        assert_eq!(asked, "start\n");
        write_program(&program, "echo 'it is stuck' >&2; exit 1");
        let output = run_in(&home, "again", program.to_str().unwrap(), "-");
        assert!(!output.status.success());
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_apps_mehd_goes_where_there_is_none_or_an_older_one() {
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
        assert!(!place(1).status.success());
        assert!(!new.exists());
        assert!(place(0).status.success());
        assert!(home.join(".local/bin/meh").exists());

        assert_eq!(wants("0.9.0"), "");
        assert_eq!(wants("0.8.12"), "");
        assert!(wants("0.10.0").starts_with("mehd-linux-"));

        write_program(
            &home.join(".local/bin/mehd"),
            "echo meh 0.9.0-dev.99+e3a62bd",
        );
        assert_eq!(wants("0.9.0-dev.98+698edcc"), "");
        assert_eq!(wants("0.9.0-dev.99+698edcc"), "");
        assert!(wants("0.9.0-dev.100+698edcc").starts_with("mehd-linux-"));
        assert!(wants("0.9.0").starts_with("mehd-linux-"));
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn a_new_gateway_gets_the_code_and_your_own_path() {
        let code: Code = "K7Q4M2".parse().unwrap();
        let output = run(
            r#"[ "$1 $2" = "setup gateway" ] || exit 1; case $PATH in /own/tools:*) echo '{"link":"https://10.0.0.2:7433"}'; echo "$4" ;; esac"#,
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
            r#"[ "$1 $2" = "setup code" ] || { echo "restarted it" >&2; exit 1; }; echo '{"link":"https://10.0.0.2:7433/#ABC234"}'"#,
        );
        let (link, used) = read_set_up(&output, &code).unwrap();
        assert_eq!(
            (link.as_str(), used.reveal()),
            ("https://10.0.0.2:7433/#ABC234", "ABC234")
        );
    }

    #[test]
    #[cfg(unix)]
    fn only_a_switch_leaves_the_gateway_before() {
        let home = new_home();
        let mehd = home.join("mehd");
        write_program(&mehd, r#"[ "$2" = gateway ] || exit 1; echo "$@""#);
        let said = |action| {
            let output = run_in(&home, action, mehd.to_str().unwrap(), "K7Q4M2");
            String::from_utf8(output.stdout).unwrap()
        };
        assert_eq!(said("up"), "setup gateway --code K7Q4M2 --json\n");
        assert_eq!(
            said("switch"),
            "setup gateway --code K7Q4M2 --json --leave\n"
        );
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn a_mehd_that_was_removed_is_no_gateway_and_says_so() {
        let home = new_home();
        let mehd = home.join("mehd");
        let settings = home.join(".meh/meh.json");
        std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
        std::fs::write(
            &settings,
            format!(
                "{{\n  \"device\": \"{}\",\n  \"role\": {{ \"role\": \"gateway\" }}\n}}",
                DeviceId::made_at(1)
            ),
        )
        .unwrap();
        let run = |action| run_in(&home, action, mehd.to_str().unwrap(), "-");
        let stands = || standing::read(&run("stands").stdout);
        let is_gateway = || matches!(stands(), Some((_, Standing::Gateway)));

        assert!(!is_gateway());
        let gone = complaint(&run("keep")).to_string();
        assert_eq!(gone, "mehd isn't in WSL any more");

        write_program(&mehd, "exit 0");
        assert!(is_gateway());
        assert_eq!(run("keep").stdout, b"running\n");

        let device = DeviceId::made_at(meh_client::now_ms());
        let paired = DeviceId::made_at(meh_client::now_ms());
        let its = Paired {
            device: paired,
            gateway: DeviceId::made_at(1),
            gateway_key: DeviceKey::generate().public(),
            gateway_name: "atlas".into(),
            addresses: vec![],
            certificate: Bytes(vec![]),
        };
        let role = serde_json::json!({"role": "worker", "paired": its});
        let worker = serde_json::json!({"device": device, "role": role});
        let worker = serde_json::to_string_pretty(&worker).unwrap();
        std::fs::write(&settings, worker).unwrap();
        assert!(!is_gateway());
        assert_eq!(run("keep").stdout, b"running\n", "workers stay up too");
        let is_worker = |it: &(DeviceId, Standing)| it.1.its_gateway().is_some();
        assert_eq!(stands().filter(is_worker).map(|it| it.0), Some(device));
        let undecided = format!("{{\n  \"device\": \"{device}\"\n}}");
        std::fs::write(&settings, undecided).unwrap();
        assert_eq!(stands(), None);

        std::fs::remove_file(&settings).unwrap();
        assert!(!is_gateway());
        let left = complaint(&run("keep")).to_string();
        assert_eq!(left, "meh isn't set up in WSL any more");
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn an_empty_folder_from_windows_counts_as_none() {
        let home = new_home();
        let mehd = home.join("mehd");
        write_program(&mehd, r#"echo "${MEH_HOME-none} ${MEH_APP_HOME-none}""#);
        let output = run_in(&home, "up", mehd.to_str().unwrap(), "K7Q4M2");
        assert_eq!(String::from_utf8_lossy(&output.stdout), "none none\n");
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn what_mehd_says_is_wrong_is_passed_on() {
        let code: Code = "K7Q4M2".parse().unwrap();
        let output =
            run(r#"echo '{"error":{"exit":"failed","text":"no room for a gateway"}}' >&2; exit 1"#);
        let error = read_set_up(&output, &code).unwrap_err().to_string();
        assert_eq!(error, "no room for a gateway");
    }

    #[test]
    #[cfg(unix)]
    fn wsls_own_warnings_are_left_out_unless_they_are_all_there_is() {
        let code: Code = "K7Q4M2".parse().unwrap();
        let warning = "echo 'wsl: Processing /etc/fstab with mount -a failed.' >&2";
        let error = |mehd: &str| read_set_up(&run(mehd), &code).unwrap_err().to_string();
        assert_eq!(
            error(&format!("{warning}; echo 'no room left' >&2; exit 1")),
            "no room left"
        );
        assert_eq!(
            error(&format!("{warning}; exit 1")),
            "wsl: Processing /etc/fstab with mount -a failed"
        );
    }
}
