use crate::{
    home::{Home, home_folder},
    host_environment,
    timed_command::output_within,
};
use meh_link::icons::sum_of;
use std::{path::Path, process::Command, time::Duration};

const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);

pub fn read(home: &Home) -> Option<String> {
    let is_custom_home = home.0 != home_folder().join(".meh");
    if is_custom_home {
        return None;
    }
    let raw = if cfg!(target_os = "macos") {
        read_macos_uuid()
    } else {
        read_linux_id(Path::new("/etc/machine-id"))
    };
    raw.map(|raw| hash_id(&with_wsl_distro(raw, host_environment::wsl_distro())))
}

fn with_wsl_distro(raw: String, distro: Option<String>) -> String {
    match distro {
        Some(distro) => format!("{raw} {distro}"),
        None => raw,
    }
}

fn read_linux_id(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let id = text.trim();
    (id.len() == 32).then(|| id.to_owned())
}

fn read_macos_uuid() -> Option<String> {
    let mut command = Command::new("/usr/sbin/ioreg");
    command.args(["-rd1", "-c", "IOPlatformExpertDevice"]);
    let output = output_within(COMMAND_TIMEOUT, &mut command)?.ok()?;
    parse_ioreg_uuid(&String::from_utf8_lossy(&output.stdout))
}

fn parse_ioreg_uuid(text: &str) -> Option<String> {
    let line = text.lines().find(|line| line.contains("IOPlatformUUID"))?;
    let id = line.rsplit('"').nth(1)?;
    (id.len() == 36).then(|| id.to_owned())
}

fn hash_id(raw: &str) -> String {
    sum_of(format!("meh device {raw}").as_bytes())[..32].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_id_is_never_sent_as_it_is() {
        let raw = "0123456789abcdef0123456789abcdef";
        let sent = hash_id(raw);
        assert_eq!(sent.len(), 32);
        assert_ne!(sent, raw);
        assert_eq!(sent, hash_id(raw));
    }

    #[test]
    fn a_copied_wsl_system_is_a_device_of_its_own() {
        let raw = || "0123456789abcdef0123456789abcdef".to_owned();
        let of = |distro: &str| with_wsl_distro(raw(), Some(distro.to_owned()));
        assert_ne!(of("Ubuntu"), of("client-a"));
        assert_eq!(with_wsl_distro(raw(), None), raw());
    }

    #[test]
    fn a_mac_has_one_in_its_registry() {
        let text = "    \"IOPlatformSerialNumber\" = \"C02\"\n    \"IOPlatformUUID\" = \"564D4F6E-1111-2222-3333-444455556666\"\n";
        let id = "564D4F6E-1111-2222-3333-444455556666";
        assert_eq!(parse_ioreg_uuid(text).as_deref(), Some(id));
        assert_eq!(parse_ioreg_uuid("nothing"), None);
    }

    #[test]
    fn a_copy_in_a_folder_of_its_own_is_a_device_of_its_own() {
        assert_eq!(read(&Home("/somewhere/else".into())), None);
    }
}
