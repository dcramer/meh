use crate::{
    home::{Home, home_folder},
    patience::output_within,
    pc,
};
use sha2::{Digest, Sha256};
use std::{fmt::Write, path::Path, process::Command, time::Duration};

const ANSWERS_WITHIN: Duration = Duration::from_secs(10);

pub fn id(home: &Home) -> Option<String> {
    let is_its_own_copy = home.0 != home_folder().join(".meh");
    if is_its_own_copy {
        return None;
    }
    let raw = if cfg!(target_os = "macos") {
        from_mac()
    } else {
        from_linux(Path::new("/etc/machine-id"))
    };
    raw.map(|raw| disguised(&with_system(raw, pc::system())))
}

fn with_system(raw: String, system: Option<String>) -> String {
    match system {
        Some(system) => format!("{raw} {system}"),
        None => raw,
    }
}

fn from_linux(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let id = text.trim();
    (id.len() == 32).then(|| id.to_owned())
}

fn from_mac() -> Option<String> {
    let mut asks = Command::new("/usr/sbin/ioreg");
    asks.args(["-rd1", "-c", "IOPlatformExpertDevice"]);
    let asked = output_within(ANSWERS_WITHIN, &mut asks)?.ok()?;
    uuid_in(&String::from_utf8_lossy(&asked.stdout))
}

fn uuid_in(text: &str) -> Option<String> {
    let line = text.lines().find(|line| line.contains("IOPlatformUUID"))?;
    let id = line.rsplit('"').nth(1)?;
    (id.len() == 36).then(|| id.to_owned())
}

fn disguised(raw: &str) -> String {
    let hash = Sha256::digest(format!("meh device {raw}"));
    hash.iter().take(16).fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_id_is_never_sent_as_it_is() {
        let raw = "0123456789abcdef0123456789abcdef";
        let sent = disguised(raw);
        assert_eq!(sent.len(), 32);
        assert_ne!(sent, raw);
        assert_eq!(sent, disguised(raw));
    }

    #[test]
    fn a_copied_wsl_system_is_a_device_of_its_own() {
        let raw = || "0123456789abcdef0123456789abcdef".to_owned();
        let of = |system: &str| with_system(raw(), Some(system.to_owned()));
        assert_ne!(of("Ubuntu"), of("client-a"));
        assert_eq!(with_system(raw(), None), raw());
    }

    #[test]
    fn a_mac_has_one_in_its_registry() {
        let text = "    \"IOPlatformSerialNumber\" = \"C02\"\n    \"IOPlatformUUID\" = \"564D4F6E-1111-2222-3333-444455556666\"\n";
        let id = "564D4F6E-1111-2222-3333-444455556666";
        assert_eq!(uuid_in(text).as_deref(), Some(id));
        assert_eq!(uuid_in("nothing"), None);
    }

    #[test]
    fn a_copy_in_a_folder_of_its_own_is_a_device_of_its_own() {
        assert_eq!(id(&Home("/somewhere/else".into())), None);
    }
}
