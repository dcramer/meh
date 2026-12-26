mod day;

pub use day::Day;

use crate::{host_environment::is_wsl, log_error, now_ms, outpost::Outpost};
use meh_link::{
    load::{Load, Room, Short},
    pretend,
};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    time::Duration,
};
use sysinfo::System;

const EVERY: Duration = Duration::from_secs(15);
const A_MINUTE: usize = 4;
const WINDOWS_DRIVE: &str = "/mnt/c";

pub async fn measure(outpost: Outpost) {
    let folder = outpost.home().0.clone();
    let Some(mut meter) = log_error("couldn't measure how busy it is", Meter::new(folder)) else {
        return;
    };
    let mut readings = (0..A_MINUTE).cycle();
    loop {
        tokio::time::sleep(meter.wait()).await;
        let is_a_minute_on = readings.next() == Some(0);
        let measured = meh_telemetry::blocking(move || {
            let load = meter.read();
            (meter, load)
        });
        let (back, load) = measured.await.expect("measuring doesn't panic");
        meter = back;
        let uses = match is_a_minute_on {
            true => outpost.runtime().uses().await.ok(),
            false => None,
        };
        let load = Load {
            most_turns: outpost.worker().most_turns(),
            ..pretend::load().unwrap_or(load)
        };
        outpost.set_load(load.clone());
        if let Some(mut uses) = uses {
            uses.keep_only(|thread| outpost.worker().summary(thread).is_ok());
            outpost.has_measured(now_ms(), &load, uses);
        }
    }
}

struct Meter {
    system: System,
    folder: PathBuf,
    busy: VecDeque<f32>,
}

impl Meter {
    fn new(folder: PathBuf) -> Result<Self, sysinfo::Error> {
        let mut system = System::new()?;
        system.refresh_cpu_usage();
        Ok(Self {
            system,
            folder,
            busy: VecDeque::new(),
        })
    }

    fn wait(&self) -> Duration {
        match self.busy.is_empty() {
            true => sysinfo::MINIMUM_CPU_UPDATE_INTERVAL,
            false => EVERY,
        }
    }

    fn read(&mut self) -> Load {
        self.system.refresh_cpu_usage();
        self.system.refresh_memory();
        self.busy.push_back(self.system.global_cpu_usage());
        if self.busy.len() > A_MINUTE {
            self.busy.pop_front();
        }
        let busy = self.busy.iter().sum::<f32>() / self.busy.len() as f32;
        let average = System::load_average().map_or(0., |average| average.five);
        Load {
            cores: self.system.cpus().len() as u32,
            cpu_percent: busy.round().clamp(0., 100.) as u8,
            average: (average * 10.).round() / 10.,
            memory: Room {
                left_bytes: rounded(self.system.available_memory()),
                all_bytes: self.system.total_memory(),
            },
            disk: disk(&self.folder),
            most_turns: 0,
        }
    }
}

pub fn is_disk_low(folder: &Path) -> bool {
    let load = Load {
        disk: disk(folder),
        ..Load::default()
    };
    load.short_of().contains(&Short::Disk)
}

fn disk(folder: &Path) -> Room {
    let own = room(folder).unwrap_or_default();
    let windows = is_wsl().then(|| room(Path::new(WINDOWS_DRIVE))).flatten();
    match windows {
        Some(windows) if windows.left_bytes < own.left_bytes => windows,
        _ => own,
    }
}

fn room(folder: &Path) -> Option<Room> {
    let disk = rustix::fs::statvfs(folder).ok()?;
    Some(Room {
        left_bytes: rounded(disk.f_bavail.saturating_mul(disk.f_frsize)),
        all_bytes: disk.f_blocks.saturating_mul(disk.f_frsize),
    })
}

fn rounded(bytes: u64) -> u64 {
    const STEP: u64 = 50_000_000;
    bytes / STEP * STEP
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_computer_can_be_measured() {
        let mut meter = Meter::new(std::env::temp_dir()).unwrap();
        let load = meter.read();
        assert!(load.cores >= 1, "{load:?}");
        for room in [load.memory, load.disk] {
            assert!(room.all_bytes > 0, "{load:?}");
            assert!(room.left_bytes <= room.all_bytes, "{load:?}");
        }
        assert_eq!(meter.wait(), EVERY, "only the first time is quick");
    }

    #[test]
    fn cpu_use_is_that_of_the_last_minute() {
        let mut meter = Meter::new(std::env::temp_dir()).unwrap();
        meter.busy = VecDeque::from([400.; A_MINUTE]);
        for _ in 0..A_MINUTE {
            meter.read();
        }
        assert_eq!(meter.busy.len(), A_MINUTE);
        assert!(meter.busy.iter().all(|busy| *busy <= 100.));
    }

    #[test]
    fn a_folder_that_is_gone_has_no_room_known() {
        assert_eq!(room(Path::new("/nowhere/at/all")), None);
    }
}
