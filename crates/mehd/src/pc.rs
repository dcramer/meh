use crate::patience;
use meh_link::{
    api::{DEFAULT_PORT, InWsl},
    listen::{Entrance, Through, entrances},
    pretend,
};
use std::{net::IpAddr, process::Command, sync::LazyLock};

pub fn is_wsl() -> bool {
    if pretend::name().is_some() {
        return std::env::var_os("WSL_DISTRO_NAME").is_some();
    }
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    kernel.to_lowercase().contains("microsoft")
}

pub fn system() -> Option<String> {
    if !is_wsl() {
        return None;
    }
    let named = std::env::var("WSL_DISTRO_NAME").ok();
    let named = named.filter(|name| !name.is_empty());
    named.or_else(|| system_in(&said(Command::new("wslpath").args(["-w", "/"]))?))
}

pub fn path_of_a_new_session() -> Option<String> {
    let mut finds = Command::new("wslpath");
    let wsl = said(finds.args(["-u", r"C:\Windows\System32\wsl.exe"]))?;
    let mut asks = Command::new(wsl.trim());
    let line = ["-d", &system()?, "-e", "printenv", "PATH"];
    let path = said(asks.args(line))?.trim().to_owned();
    let is_a_path = path.starts_with('/') && !path.contains(char::is_control);
    is_a_path.then_some(path)
}

pub fn here() -> Option<InWsl> {
    Some(InWsl {
        system: system()?,
        pc: host_name(),
        is_shut_in: is_shut_in(&[], &entrances(&[], DEFAULT_PORT)),
    })
}

pub fn is_shut_in(listen: &[IpAddr], own: &[Entrance]) -> bool {
    static BY_ITS_NETWORK: LazyLock<bool> = LazyLock::new(|| {
        let mode = || said(Command::new("wslinfo").arg("--networking-mode")).unwrap_or_default();
        is_wsl() && shuts_in(mode().trim())
    });
    *BY_ITS_NETWORK && !can_be_reached(listen, own)
}

fn can_be_reached(listen: &[IpAddr], own: &[Entrance]) -> bool {
    !listen.is_empty() || own.iter().any(|entrance| entrance.through == Through::Vpn)
}

pub fn host_name() -> String {
    let name = pretend::name().or_else(|| said(&mut Command::new("hostname")));
    let name = name.unwrap_or_default();
    let name = name.trim();
    match name.split('.').next().filter(|name| !name.is_empty()) {
        Some(name) => name.to_owned(),
        None => "device".to_owned(),
    }
}

pub fn own_name() -> String {
    named(system(), host_name())
}

fn named(system: Option<String>, host: String) -> String {
    match system {
        Some(system) => format!("{system} on {host}"),
        None => host,
    }
}

fn shuts_in(mode: &str) -> bool {
    !["mirrored", "bridged"].contains(&mode)
}

fn system_in(root: &str) -> Option<String> {
    let mut parts = root.trim().trim_start_matches('\\').split('\\');
    let share = parts.next()?;
    let system = parts.next().filter(|system| !system.is_empty())?;
    share
        .to_lowercase()
        .starts_with("wsl")
        .then(|| system.to_owned())
}

fn said(command: &mut Command) -> Option<String> {
    let output = patience::soon(command)?.ok()?;
    let is_fine = output.status.success();
    is_fine.then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_system_in_wsl_is_named_after_itself_and_its_pc() {
        let new = "\\\\wsl.localhost\\Ubuntu-24.04\\\n";
        assert_eq!(system_in(new).as_deref(), Some("Ubuntu-24.04"));
        assert_eq!(system_in("\\\\wsl$\\Debian\\").as_deref(), Some("Debian"));
        assert_eq!(system_in("C:\\"), None);
        assert_eq!(system_in(""), None);
        assert_eq!(named(system_in(new), "desk".into()), "Ubuntu-24.04 on desk");
        assert_eq!(named(None, "forge".into()), "forge");
    }

    #[test]
    fn only_some_networks_let_others_into_wsl() {
        assert!(shuts_in("nat"));
        assert!(shuts_in("virtioproxy"));
        assert!(shuts_in(""));
        assert!(!shuts_in("mirrored"));
        let entrance = |through, at: &str| Entrance {
            through,
            at: at.parse().unwrap(),
        };
        let own = [
            entrance(Through::Network, "172.22.16.4:7433"),
            entrance(Through::Itself, "127.0.0.1:7433"),
        ];
        assert!(!can_be_reached(&[], &own));
        assert!(can_be_reached(&["172.22.16.4".parse().unwrap()], &own));
        let vpn = entrance(Through::Vpn, "10.8.0.2:7433");
        assert!(can_be_reached(&[], &[vpn, own[0], own[1]]));
    }
}
