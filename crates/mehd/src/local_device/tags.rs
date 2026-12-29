use meh_daemon_common::host_environment::is_wsl;
use meh_link::hardware::{self, Hardware};
use std::collections::BTreeSet;

pub fn automatic(hardware: &Hardware) -> BTreeSet<String> {
    let system = meh_link::dev_overrides::system();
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
    if hardware.threads_can_run_cuda_or_rocm() {
        tags.push(hardware::TAG);
    }
    tags.into_iter().map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::hardware::{Compute, Gpu, Use};

    #[test]
    fn every_automatic_tag_is_one_somebody_could_type() {
        let gpu = |uses: &[Use]| Hardware {
            gpus: Some(vec![Gpu {
                compute: Some(Compute::Rocm),
                threads_can_use_it_for: Some(uses.to_vec()),
                ..Gpu::default()
            }]),
            ..Hardware::default()
        };
        let tags = automatic(&gpu(&[Use::Compute]));
        assert!(tags.len() >= 3 && tags.contains("gpu"), "{tags:?}");
        for tag in tags {
            assert_eq!(meh_link::placement::tag(&tag).as_ref(), Ok(&tag));
        }
        let tags = automatic(&gpu(&[]));
        assert!(!tags.contains("gpu"), "threads can't open it: {tags:?}");
    }
}
