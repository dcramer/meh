use crate::timed_command;
use meh_link::{
    api::{DEFAULT_PORT, InWsl},
    dev_overrides,
    listen::{Entrance, Through, entrances},
};
use std::{net::IpAddr, process::Command, sync::LazyLock};

pub fn is_wsl() -> bool {
    if dev_overrides::name().is_some() {
        return std::env::var_os("WSL_DISTRO_NAME").is_some();
    }
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    kernel.to_lowercase().contains("microsoft")
}

pub fn wsl_distro() -> Option<String> {
    if !is_wsl() {
        return None;
    }
    let named = std::env::var("WSL_DISTRO_NAME").ok();
    let named = named.filter(|name| !name.is_empty());
    named.or_else(|| {
        parse_wsl_distro_from_unc(&run_stdout(Command::new("wslpath").args(["-w", "/"]))?)
    })
}

pub fn wsl_session_path() -> Option<String> {
    let mut finds = Command::new("wslpath");
    let wsl = run_stdout(finds.args(["-u", r"C:\Windows\System32\wsl.exe"]))?;
    let mut asks = Command::new(wsl.trim());
    let line = ["-d", &wsl_distro()?, "-e", "printenv", "PATH"];
    let path = run_stdout(asks.args(line))?.trim().to_owned();
    let is_a_path = path.starts_with('/') && !path.contains(char::is_control);
    is_a_path.then_some(path)
}

pub fn wsl_info() -> Option<InWsl> {
    Some(InWsl {
        system: wsl_distro()?,
        pc: host_name(),
        is_shut_in: is_wsl_network_isolated(&[], &entrances(&[], DEFAULT_PORT)),
    })
}

pub fn is_wsl_network_isolated(listen: &[IpAddr], entrances: &[Entrance]) -> bool {
    static ISOLATED_NETWORK: LazyLock<bool> = LazyLock::new(|| {
        let mode =
            || run_stdout(Command::new("wslinfo").arg("--networking-mode")).unwrap_or_default();
        is_wsl() && is_isolated_wsl_mode(mode().trim())
    });
    *ISOLATED_NETWORK && !is_reachable(listen, entrances)
}

fn is_reachable(listen: &[IpAddr], entrances: &[Entrance]) -> bool {
    !listen.is_empty()
        || entrances
            .iter()
            .any(|entrance| entrance.through == Through::Vpn)
}

pub fn host_name() -> String {
    let name = dev_overrides::name().or_else(|| run_stdout(&mut Command::new("hostname")));
    let name = name.unwrap_or_default();
    let name = name.trim();
    match name.split('.').next().filter(|name| !name.is_empty()) {
        Some(name) => name.to_owned(),
        None => "device".to_owned(),
    }
}

pub fn default_device_name() -> String {
    format_device_name(wsl_distro(), host_name())
}

fn format_device_name(distro: Option<String>, host: String) -> String {
    match distro {
        Some(distro) => format!("{distro} on {host}"),
        None => host,
    }
}

fn is_isolated_wsl_mode(mode: &str) -> bool {
    !["mirrored", "bridged"].contains(&mode)
}

fn parse_wsl_distro_from_unc(root: &str) -> Option<String> {
    let mut parts = root.trim().trim_start_matches('\\').split('\\');
    let share = parts.next()?;
    let distro = parts.next().filter(|distro| !distro.is_empty())?;
    share
        .to_lowercase()
        .starts_with("wsl")
        .then(|| distro.to_owned())
}

fn run_stdout(command: &mut Command) -> Option<String> {
    let output = timed_command::soon(command)?.ok()?;
    let is_fine = output.status.success();
    is_fine.then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_system_in_wsl_is_named_after_itself_and_its_pc() {
        let new = "\\\\wsl.localhost\\Ubuntu-24.04\\\n";
        assert_eq!(
            parse_wsl_distro_from_unc(new).as_deref(),
            Some("Ubuntu-24.04")
        );
        assert_eq!(
            parse_wsl_distro_from_unc("\\\\wsl$\\Debian\\").as_deref(),
            Some("Debian")
        );
        assert_eq!(parse_wsl_distro_from_unc("C:\\"), None);
        assert_eq!(parse_wsl_distro_from_unc(""), None);
        assert_eq!(
            format_device_name(parse_wsl_distro_from_unc(new), "desk".into()),
            "Ubuntu-24.04 on desk"
        );
        assert_eq!(format_device_name(None, "forge".into()), "forge");
    }

    #[test]
    fn only_some_networks_let_others_into_wsl() {
        assert!(is_isolated_wsl_mode("nat"));
        assert!(is_isolated_wsl_mode("virtioproxy"));
        assert!(is_isolated_wsl_mode(""));
        assert!(!is_isolated_wsl_mode("mirrored"));
        let entrance = |through, at: &str| Entrance {
            through,
            at: at.parse().unwrap(),
        };
        let own = [
            entrance(Through::Network, "172.22.16.4:7433"),
            entrance(Through::Itself, "127.0.0.1:7433"),
        ];
        assert!(!is_reachable(&[], &own));
        assert!(is_reachable(&["172.22.16.4".parse().unwrap()], &own));
        let vpn = entrance(Through::Vpn, "10.8.0.2:7433");
        assert!(is_reachable(&[], &[vpn, own[0], own[1]]));
    }
}
