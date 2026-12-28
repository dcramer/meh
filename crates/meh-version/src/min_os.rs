const OLDEST_MACOS: &str = "14";
#[cfg(any(test, target_os = "macos"))]
const ITS_DARWIN: u32 = 23;

pub fn unsupported_os_message() -> Option<String> {
    #[cfg(target_os = "macos")]
    let is_too_old = darwin().is_some_and(|darwin| darwin < ITS_DARWIN);
    #[cfg(not(target_os = "macos"))]
    let is_too_old = false;
    is_too_old.then(|| format!("meh now needs macOS {OLDEST_MACOS} or newer"))
}

#[cfg(target_os = "macos")]
fn darwin() -> Option<u32> {
    let mut its = std::mem::MaybeUninit::<libc::utsname>::zeroed();
    let its = unsafe {
        if libc::uname(its.as_mut_ptr()) != 0 {
            return None;
        }
        its.assume_init()
    };
    let release: Vec<u8> = its
        .release
        .iter()
        .map(|byte| byte.cast_unsigned())
        .collect();
    first_number(
        std::ffi::CStr::from_bytes_until_nul(&release)
            .ok()?
            .to_str()
            .ok()?,
    )
}

#[cfg(any(test, target_os = "macos"))]
fn first_number(release: &str) -> Option<u32> {
    release.split('.').next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_mac_before_macos_14_is_too_old() {
        let is_too_old = |release| first_number(release).is_some_and(|its| its < ITS_DARWIN);
        for old in ["21.6.0", "22.6.0"] {
            assert!(is_too_old(old), "{old}");
        }
        for fine in ["23.0.0", "24.6.0", "27.3.0", "", "x"] {
            assert!(!is_too_old(fine), "{fine}");
        }
        assert_eq!(unsupported_os_message(), None);
    }

    #[test]
    fn its_the_macos_that_programs_are_built_for() {
        let built_for = include_str!("../../../scripts/oldest-macos.sh");
        let its = format!("MACOSX_DEPLOYMENT_TARGET={OLDEST_MACOS}.0\n");
        assert!(built_for.starts_with(&its), "{built_for}");
        let opens_on = include_str!("../../meh-app/macos/Info.plist");
        let its = format!("<key>LSMinimumSystemVersion</key><string>{OLDEST_MACOS}.0</string>");
        assert!(opens_on.contains(&its), "{opens_on}");
    }
}
