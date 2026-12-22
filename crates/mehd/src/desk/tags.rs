use crate::{patience::output_within, pc::is_wsl, search_path};
use std::{collections::BTreeSet, path::Path, time::Duration};

const LISTS_WITHIN: Duration = Duration::from_secs(60);

pub fn automatic() -> BTreeSet<String> {
    let system = meh_link::pretend::system();
    let system = match system.as_str() {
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
        tags.push("windows");
    }
    if has_gpu() {
        tags.push("gpu");
    }
    tags.into_iter().map(str::to_owned).collect()
}

fn has_gpu() -> bool {
    let lists_one = |program: &str| {
        let output = output_within(LISTS_WITHIN, search_path::command(program).arg("-L"));
        output
            .and_then(Result::ok)
            .is_some_and(|output| output.status.success() && output.stdout.starts_with(b"GPU "))
    };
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
