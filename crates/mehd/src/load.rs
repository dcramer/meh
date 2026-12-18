mod day;

use crate::{desk::Desk, log_error, now_ms, pc::is_wsl, processes};
use day::Day;
use meh_link::{
    load::{Load, Room},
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

pub async fn measure(desk: Desk) {
    let folder = desk.home().0.clone();
    let Some(mut meter) = log_error("couldn't measure how busy it is", Meter::new(folder)) else {
        return;
    };
    let mut day = Day::kept(desk.worker());
    let mut readings = (0..A_MINUTE).cycle();
    loop {
        tokio::time::sleep(meter.wait()).await;
        let is_a_minute_on = readings.next() == Some(0);
        let measured = meh_telemetry::blocking(move || {
            let load = meter.read();
            let memory = is_a_minute_on.then(processes::memory_of_each);
            (meter, load, memory)
        });
        let (back, load, memory) = measured.await.expect("measuring doesn't panic");
        meter = back;
        let load = pretend::load().unwrap_or(load);
        if let Some(mut memory) = memory {
            memory.retain(|thread, _| desk.worker().summary(*thread).is_ok());
            if day.add(now_ms(), &load, memory.values().sum()) {
                let kept = day.keep(desk.worker());
                log_error("couldn't keep how busy it was", kept);
            }
            desk.set_day(day.moments().to_vec(), memory);
        }
        let most_turns = desk.worker().most_turns();
        desk.set_load(Load { most_turns, ..load });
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
        std::thread::sleep(meter.wait());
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
