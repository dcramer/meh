mod history;

pub use history::LoadHistory;

use crate::{local_device::LocalDevice, log_error, now_ms};
use meh_daemon_common::host_environment::is_wsl;
use meh_link::{
    dev_overrides,
    system_load::{Capacity, ResourcePressure, SystemLoad},
};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    time::Duration,
};
use sysinfo::System;

const SAMPLE_INTERVAL: Duration = Duration::from_secs(15);
const SAMPLES_PER_MINUTE: usize = 4;
const WINDOWS_DRIVE: &str = "/mnt/c";

pub async fn measure(local_device: LocalDevice) {
    let folder = local_device.home().0.clone();
    let Some(mut sampler) = log_error("couldn't measure how busy it is", Sampler::new(folder))
    else {
        return;
    };
    let mut readings = (0..SAMPLES_PER_MINUTE).cycle();
    loop {
        tokio::time::sleep(sampler.wait()).await;
        let is_a_minute_on = readings.next() == Some(0);
        let measured = meh_telemetry::blocking(move || {
            let load = sampler.read();
            (sampler, load)
        });
        let (back, load) = measured.await.expect("measuring doesn't panic");
        sampler = back;
        let uses = match is_a_minute_on {
            true => local_device.runtime().uses().await.ok(),
            false => None,
        };
        let load = SystemLoad {
            most_turns: local_device.worker().most_turns(),
            ..dev_overrides::load().unwrap_or(load)
        };
        local_device.set_load(load.clone());
        if let Some(mut uses) = uses {
            uses.keep_only(|thread| local_device.worker().summary(thread).is_ok());
            local_device.has_measured(now_ms(), &load, uses);
        }
    }
}

struct Sampler {
    system: System,
    folder: PathBuf,
    cpu_samples: VecDeque<f32>,
}

impl Sampler {
    fn new(folder: PathBuf) -> Result<Self, sysinfo::Error> {
        let mut system = System::new()?;
        system.refresh_cpu_usage();
        Ok(Self {
            system,
            folder,
            cpu_samples: VecDeque::new(),
        })
    }

    fn wait(&self) -> Duration {
        match self.cpu_samples.is_empty() {
            true => sysinfo::MINIMUM_CPU_UPDATE_INTERVAL,
            false => SAMPLE_INTERVAL,
        }
    }

    fn read(&mut self) -> SystemLoad {
        self.system.refresh_cpu_usage();
        self.system.refresh_memory();
        self.cpu_samples.push_back(self.system.global_cpu_usage());
        if self.cpu_samples.len() > SAMPLES_PER_MINUTE {
            self.cpu_samples.pop_front();
        }
        let cpu = self.cpu_samples.iter().sum::<f32>() / self.cpu_samples.len() as f32;
        let average = System::load_average().map_or(0., |average| average.five);
        SystemLoad {
            cores: self.system.cpus().len() as u32,
            cpu_percent: cpu.round().clamp(0., 100.) as u8,
            average: (average * 10.).round() / 10.,
            memory: Capacity {
                left_bytes: round_bytes(self.system.available_memory()),
                all_bytes: self.system.total_memory(),
            },
            disk: disk_usage(&self.folder),
            most_turns: 0,
        }
    }
}

pub fn is_disk_low(folder: &Path) -> bool {
    let load = SystemLoad {
        disk: disk_usage(folder),
        ..SystemLoad::default()
    };
    load.short_of().contains(&ResourcePressure::Disk)
}

fn disk_usage(folder: &Path) -> Capacity {
    let own = filesystem_space(folder).unwrap_or_default();
    let windows = is_wsl()
        .then(|| filesystem_space(Path::new(WINDOWS_DRIVE)))
        .flatten();
    match windows {
        Some(windows) if windows.left_bytes < own.left_bytes => windows,
        _ => own,
    }
}

fn filesystem_space(folder: &Path) -> Option<Capacity> {
    let disk = rustix::fs::statvfs(folder).ok()?;
    Some(Capacity {
        left_bytes: round_bytes(disk.f_bavail.saturating_mul(disk.f_frsize)),
        all_bytes: disk.f_blocks.saturating_mul(disk.f_frsize),
    })
}

fn round_bytes(bytes: u64) -> u64 {
    const STEP: u64 = 50_000_000;
    bytes / STEP * STEP
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_computer_can_be_measured() {
        let mut sampler = Sampler::new(std::env::temp_dir()).unwrap();
        let load = sampler.read();
        assert!(load.cores >= 1, "{load:?}");
        for room in [load.memory, load.disk] {
            assert!(room.all_bytes > 0, "{load:?}");
            assert!(room.left_bytes <= room.all_bytes, "{load:?}");
        }
        assert_eq!(
            sampler.wait(),
            SAMPLE_INTERVAL,
            "only the first time is quick"
        );
    }

    #[test]
    fn cpu_use_is_that_of_the_last_minute() {
        let mut sampler = Sampler::new(std::env::temp_dir()).unwrap();
        sampler.cpu_samples = VecDeque::from([400.; SAMPLES_PER_MINUTE]);
        for _ in 0..SAMPLES_PER_MINUTE {
            sampler.read();
        }
        assert_eq!(sampler.cpu_samples.len(), SAMPLES_PER_MINUTE);
        assert!(sampler.cpu_samples.iter().all(|cpu| *cpu <= 100.));
    }

    #[test]
    fn a_folder_that_is_gone_has_no_room_known() {
        assert_eq!(filesystem_space(Path::new("/nowhere/at/all")), None);
    }
}
