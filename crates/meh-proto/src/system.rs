#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum System {
    LinuxX64,
    LinuxArm64,
    DarwinX64,
    DarwinArm64,
}

impl System {
    pub const ALL: [Self; 4] = [
        Self::LinuxX64,
        Self::LinuxArm64,
        Self::DarwinX64,
        Self::DarwinArm64,
    ];
    pub const OF_THE_MEHD_HERE: Self =
        Self::of(cfg!(target_os = "macos"), cfg!(target_arch = "aarch64"));
    pub const HERE: Option<Self> = match cfg!(any(target_os = "macos", target_os = "linux"))
        && cfg!(any(target_arch = "aarch64", target_arch = "x86_64"))
    {
        true => Some(Self::OF_THE_MEHD_HERE),
        false => None,
    };

    pub const fn of(is_mac: bool, is_arm: bool) -> Self {
        match (is_mac, is_arm) {
            (false, false) => Self::LinuxX64,
            (false, true) => Self::LinuxArm64,
            (true, false) => Self::DarwinX64,
            (true, true) => Self::DarwinArm64,
        }
    }

    pub const fn mehd(self) -> &'static str {
        match self {
            Self::LinuxX64 => "mehd-linux-x64",
            Self::LinuxArm64 => "mehd-linux-arm64",
            Self::DarwinX64 => "mehd-darwin-x64",
            Self::DarwinArm64 => "mehd-darwin-arm64",
        }
    }

    pub fn name(self) -> &'static str {
        self.mehd().trim_start_matches("mehd-")
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|its| its.name() == name)
    }

    pub fn that_runs(mehd: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|its| its.mehd() == mehd)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_is_found_by_its_name_and_by_its_mehd() {
        for system in System::ALL {
            assert_eq!(System::named(system.name()), Some(system));
            assert_eq!(System::that_runs(system.mehd()), Some(system));
            assert_eq!(System::that_runs(system.name()), None);
        }
        assert_eq!(System::DarwinArm64.name(), "darwin-arm64");
        assert_eq!(System::named("windows-x64"), None);
    }
}
