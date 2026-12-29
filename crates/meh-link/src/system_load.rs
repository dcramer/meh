use crate::{
    api::Threads,
    storage_usage::{CleanUp, HostStorage, ThreadStorage},
};
use meh_proto::id::ThreadId;
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

const GB: u64 = 1_000_000_000;
const GIB: u64 = 1 << 30;
const LOW_DISK: u64 = 20 * GB;
const BUSY_CPU: u8 = 90;
const WAITING_PER_CORE: f64 = 1.5;
pub const MOMENT_MS: u64 = 15 * 60 * 1000;
pub const MOMENTS: usize = 24 * 4;
pub const DAY_MS: u64 = MOMENTS as u64 * MOMENT_MS;

pub const MOST_TURNS: u32 = 100;

pub fn usual_turns(cores: u32) -> u32 {
    cores.clamp(4, 16)
}

pub fn turns(text: &str) -> Result<u32, String> {
    let turns = text.trim().parse().ok();
    let turns = turns.filter(|turns| (1..=MOST_TURNS).contains(turns));
    turns.ok_or_else(|| format!("Type a number from 1 to {MOST_TURNS}."))
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SystemLoad {
    pub cores: u32,
    pub cpu_percent: u8,
    pub average: f64,
    pub memory: Capacity,
    pub disk: Capacity,
    pub most_turns: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capacity {
    pub left_bytes: u64,
    pub all_bytes: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LoadReport {
    pub load: SystemLoad,
    pub moments: Vec<LoadSample>,
    pub threads: Vec<ThreadLoad>,
    pub own: Option<HostStorage>,
    pub cleaned: Vec<CleanUp>,
    pub not_on_the_list: Threads,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LoadSample {
    pub at_ms: u64,
    pub cpu_percent: u8,
    pub threads_cpu_percent: Option<u8>,
    pub memory_bytes: u64,
    pub threads_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadLoad {
    pub thread: ThreadId,
    #[serde(default)]
    pub cpu_percent: Option<u8>,
    #[serde(default)]
    pub memory_bytes: u64,
    #[serde(default)]
    pub taken: ThreadStorage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goes_at_ms: Option<u64>,
}

pub fn moment_of(at_ms: u64) -> u64 {
    at_ms / MOMENT_MS * MOMENT_MS
}

pub fn day_until(now_ms: u64) -> RangeInclusive<u64> {
    let last = moment_of(now_ms);
    (last + MOMENT_MS).saturating_sub(DAY_MS)..=last
}

impl Capacity {
    pub fn used_bytes(self) -> u64 {
        self.all_bytes.saturating_sub(self.left_bytes)
    }

    pub fn percent_used(self) -> u8 {
        let percent = self.used_bytes().saturating_mul(100) / self.all_bytes.max(1);
        percent.min(100) as u8
    }

    fn has_a_tenth_left(self) -> bool {
        self.left_bytes >= self.all_bytes / 10
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourcePressure {
    Disk,
    Memory,
    Cpu,
}

impl ResourcePressure {
    pub fn words(self) -> &'static str {
        match self {
            Self::Disk => "Low disk",
            Self::Memory => "Low memory",
            Self::Cpu => "High load",
        }
    }
}

impl SystemLoad {
    fn is_short_of(&self, what: ResourcePressure) -> bool {
        match what {
            ResourcePressure::Disk => {
                !self.disk.has_a_tenth_left() && self.disk.left_bytes < LOW_DISK
            }
            ResourcePressure::Memory => !self.memory.has_a_tenth_left(),
            ResourcePressure::Cpu => {
                let most = f64::from(self.cores) * WAITING_PER_CORE;
                self.cpu_percent >= BUSY_CPU && self.average > most
            }
        }
    }

    pub fn short_of(&self) -> Vec<ResourcePressure> {
        let all = [
            ResourcePressure::Disk,
            ResourcePressure::Memory,
            ResourcePressure::Cpu,
        ];
        all.into_iter().filter(|it| self.is_short_of(*it)).collect()
    }

    pub fn memory_left(&self) -> String {
        memory_size(self.memory.left_bytes)
    }

    pub fn memory_in_all(&self) -> String {
        memory_size(self.memory.all_bytes.next_multiple_of(GIB))
    }

    pub fn disk_left(&self) -> String {
        disk_size(self.disk.left_bytes)
    }

    pub fn disk_in_all(&self) -> String {
        disk_size(self.disk.all_bytes)
    }
}

pub fn memory_size(bytes: u64) -> String {
    size(bytes, GIB)
}

pub fn disk_size(bytes: u64) -> String {
    size(bytes, GB)
}

fn size(bytes: u64, unit: u64) -> String {
    let (tenths, name) = match bytes.saturating_mul(10) / unit {
        many @ 10_000.. => (many / 1_000, "TB"),
        few => (few, "GB"),
    };
    let (whole, tenth) = (tenths / 10, tenths % 10);
    match whole < 10 && tenth > 0 {
        true => format!("{whole}.{tenth} {name}"),
        false => format!("{whole} {name}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quiet() -> SystemLoad {
        SystemLoad {
            cores: 16,
            cpu_percent: 23,
            average: 4.2,
            memory: Capacity {
                left_bytes: 41 * GIB,
                all_bytes: 62 * GIB + GIB / 2,
            },
            disk: Capacity {
                left_bytes: 395 * GB,
                all_bytes: 1_000 * GB,
            },
            most_turns: 16,
        }
    }

    fn room(left: u64, all: u64) -> Capacity {
        Capacity {
            left_bytes: left * GB,
            all_bytes: all * GB,
        }
    }

    #[test]
    fn a_limit_is_a_number_from_one_to_a_hundred() {
        assert_eq!(turns(" 24 "), Ok(24));
        assert!(["", "0", "101", "many"].iter().all(|it| turns(it).is_err()));
        assert_eq!([2, 12, 64].map(usual_turns), [4, 12, 16]);
    }

    #[test]
    fn a_device_with_room_for_everything_is_short_of_nothing() {
        assert_eq!(quiet().short_of(), []);
        assert_eq!(SystemLoad::default().short_of(), [], "it never measured");
    }

    #[test]
    fn a_busy_cpu_is_only_short_when_work_is_waiting_for_it() {
        let load = |cpu_percent, average| SystemLoad {
            cpu_percent,
            average,
            ..quiet()
        };
        assert_eq!(load(100, 16.).short_of(), [], "it keeps up");
        assert_eq!(load(30, 41.).short_of(), [], "it waits for something else");
        assert_eq!(load(98, 41.).short_of(), [ResourcePressure::Cpu]);
    }

    #[test]
    fn disk_is_low_at_20_gb_or_at_a_tenth_of_a_small_one() {
        let disk = |left, all| SystemLoad {
            disk: room(left, all),
            ..quiet()
        };
        assert_eq!(disk(9, 1_000).short_of(), [ResourcePressure::Disk]);
        assert_eq!(disk(60, 1_000).short_of(), [], "a tenth isn't low there");
        assert_eq!(disk(9, 64).short_of(), [], "it's a small disk");
        assert_eq!(disk(5, 64).short_of(), [ResourcePressure::Disk]);
    }

    #[test]
    fn what_a_person_can_fix_is_named_first() {
        let all = SystemLoad {
            cpu_percent: 98,
            average: 41.,
            memory: room(3, 64),
            disk: room(9, 1_000),
            ..quiet()
        };
        assert_eq!(
            all.short_of(),
            [
                ResourcePressure::Disk,
                ResourcePressure::Memory,
                ResourcePressure::Cpu
            ]
        );
    }

    #[test]
    fn sizes_are_short_and_memory_is_counted_the_way_its_sold() {
        assert_eq!(quiet().memory_left(), "41 GB");
        assert_eq!(quiet().memory_in_all(), "63 GB");
        assert_eq!(quiet().disk_in_all(), "1 TB");
        assert_eq!(disk_size(1_560 * GB), "1.5 TB");
        assert_eq!(disk_size(3_140_000_000), "3.1 GB");
        assert_eq!(disk_size(3_000_000_000), "3 GB");
        assert_eq!(disk_size(40_000_000), "0 GB");
        assert_eq!(room(395, 1_000).percent_used(), 60);
        assert_eq!(room(0, 0).percent_used(), 0);
    }
}
