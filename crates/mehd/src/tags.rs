//! What this computer is, as tags nobody has to add (WR2).

use std::{collections::BTreeSet, path::Path, process::Command};

pub fn automatic() -> BTreeSet<String> {
    let system = match std::env::consts::OS {
        "macos" => "mac",
        other => other,
    };
    let chip = match std::env::consts::ARCH {
        "x86_64" => "x86-64",
        "aarch64" => "arm64",
        other => other,
    };
    let mut tags = vec![system, chip];
    if is_wsl() {
        // There's no mehd for Windows itself, so this can't mean anything else (WR8).
        tags.push("windows");
    }
    if has_gpu() {
        tags.push("gpu");
    }
    tags.into_iter().map(str::to_owned).collect()
}

fn is_wsl() -> bool {
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    kernel.to_lowercase().contains("microsoft")
}

/// One that programs can compute on: NVIDIA's, or AMD's with its compute driver.
///
/// A Mac's built-in one doesn't count. Otherwise every Mac would have the tag, and
/// automatic tags can't be removed. Anyone who wants it there can add it.
fn has_gpu() -> bool {
    let lists_one = |program: &str| {
        let output = Command::new(program).arg("-L").output();
        output.is_ok_and(|output| output.status.success() && output.stdout.starts_with(b"GPU "))
    };
    // WSL keeps it off the PATH that services get.
    Path::new("/dev/kfd").exists()
        || lists_one("nvidia-smi")
        || lists_one("/usr/lib/wsl/lib/nvidia-smi")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_automatic_tag_is_one_somebody_could_type() {
        let tags = automatic();
        assert!(tags.len() >= 2, "{tags:?}");
        for tag in tags {
            assert_eq!(meh_link::place::tag(&tag).as_ref(), Ok(&tag));
        }
    }
}
