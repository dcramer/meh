mod cards;
mod names;
mod nvidia;

use super::{Outpost, tags};
use crate::{log_error, search_path};
use cards::{Card, Cards};
use meh_link::hardware::{Compute, Gpu, Hardware, Maker, RunsOn, Use, whole_gb};
use nvidia::{Asks, Heard, Listed, Nvidia};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};
use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};

const HELLO_WAITS: Duration = Duration::from_secs(10);
const NO_DRIVER: &str = "none";
const NVIDIAS_DRIVER: &str = "nvidia";
const TO_COMPUTE_ON_AMD: &str = "dev/kfd";
const TO_REACH_NVIDIA: &str = "dev/nvidiactl";
const THROUGH_WINDOWS: &str = "dev/dxg";

type OnPath = dyn Fn(&str) -> Option<PathBuf> + Send;

struct Finder {
    is_on_a_mac: bool,
    root: PathBuf,
    on_path: Box<OnPath>,
    heard: Option<Heard>,
    unasked: Option<Asks>,
    is_asking: bool,
}

impl Finder {
    fn new() -> Self {
        Self {
            is_on_a_mac: cfg!(target_os = "macos"),
            ..Self::within(Path::new("/"), Box::new(search_path::found))
        }
    }

    fn within(root: &Path, on_path: Box<OnPath>) -> Self {
        Self {
            is_on_a_mac: false,
            root: root.to_owned(),
            on_path,
            heard: None,
            unasked: None,
            is_asking: false,
        }
    }

    fn look(&mut self) -> Hardware {
        match self.is_on_a_mac {
            true => of_this_mac(),
            false => self.of_this_linux(),
        }
    }

    fn of_this_linux(&mut self) -> Hardware {
        let cards = Cards::within(&self.root);
        self.heard = self.heard.take().filter(|heard| heard.cards == cards);
        let program = nvidia::program(&self.root, &self.on_path);
        let nvidia = match (&self.heard, &program) {
            (Some(heard), _) => &heard.nvidia,
            (None, Some(_)) => &Nvidia::HasntAnswered,
            (None, None) => &Nvidia::CantSay,
        };
        let still_looking = *nvidia == Nvidia::HasntAnswered;
        let hardware = Hardware {
            system: system(&self.root),
            cpu: cpu(&self.root),
            gpus: gpus(&self.root, &cards, nvidia).map(counted),
            still_looking,
        };
        let program = program.filter(|_| still_looking);
        self.unasked = program.map(|program| Asks { program, cards });
        hardware
    }

    fn asks(&mut self) -> Option<Asks> {
        let asks = self.unasked.take().filter(|_| !self.is_asking)?;
        self.is_asking = true;
        Some(asks)
    }

    fn hears(&mut self, heard: Heard) {
        self.heard = Some(heard);
        self.is_asking = false;
    }

    fn doubts_what_it_didnt_find(&mut self) {
        self.heard = self.heard.take().filter(Heard::has_every_card);
    }
}

pub(super) struct OwnHardware(Mutex<Finder>);

impl OwnHardware {
    pub(super) fn first_look() -> (Self, Hardware) {
        let mut finder = Finder::new();
        let hardware = finder.look();
        (Self(Mutex::new(finder)), hardware)
    }
}

impl Outpost {
    pub(super) async fn looks_at_its_hardware(&self) {
        if let Some(asks) = self.looks(None).await {
            let answer = tokio::spawn(self.clone().asks_nvidia(asks));
            let _ = tokio::time::timeout(HELLO_WAITS, answer).await;
        }
    }

    async fn asks_nvidia(self, mut asks: Asks) {
        while let Some(again) = self.looks(Some(asks.answer().await)).await {
            asks = again;
        }
    }

    async fn looks(&self, heard: Option<Heard>) -> Option<Asks> {
        let outpost = self.clone();
        let looked = meh_telemetry::blocking(move || {
            let mut finder = outpost.0.hardware.0.lock().unwrap();
            match heard {
                Some(heard) => finder.hears(heard),
                None => finder.doubts_what_it_didnt_find(),
            }
            let hardware = finder.look();
            outpost.set_info(|info| {
                info.tags = tags::automatic(&hardware);
                info.hardware = Some(hardware);
            });
            finder.asks()
        });
        log_error("couldn't look at the hardware", looked.await)?
    }
}

fn of_this_mac() -> Hardware {
    let wanted = RefreshKind::nothing()
        .with_cpu(CpuRefreshKind::nothing())
        .with_memory(MemoryRefreshKind::nothing().with_ram());
    let system = System::new_with_specifics(wanted).ok();
    let chip = system.as_ref().and_then(|system| system.cpus().first());
    let chip = chip.and_then(|chip| known(chip.brand()));
    let memory = system.map(|system| system.total_memory());
    let version = System::os_version().ok();
    Hardware {
        system: version.map(|version| format!("macOS {version}")),
        gpus: cfg!(target_arch = "aarch64").then(|| vec![apples(chip.clone(), memory)]),
        cpu: chip,
        still_looking: false,
    }
}

fn apples(chip: Option<String>, memory: Option<u64>) -> Gpu {
    Gpu {
        maker: Some(Maker::Apple),
        name: chip,
        memory_gb: memory.map(whole_gb),
        shares_system_memory: Some(true),
        driver: Some("apple".to_owned()),
        driver_runs_on: Some(RunsOn::Macos),
        compute: Some(Compute::Metal),
        threads_can_use_it_for: Some(vec![Use::Compute, Use::Drawing]),
        ..Gpu::default()
    }
}

fn known(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn text(path: impl AsRef<Path>) -> Option<String> {
    known(&String::from_utf8_lossy(&fs::read(path).ok()?))
}

fn system(root: &Path) -> Option<String> {
    let about = text(root.join("etc/os-release"))?;
    let name = about
        .lines()
        .find_map(|line| line.strip_prefix("PRETTY_NAME="))?;
    known(name.trim_matches(['"', '\'']))
}

fn cpu(root: &Path) -> Option<String> {
    let about = text(root.join("proc/cpuinfo"))?;
    let mut facts = about.lines().filter_map(|line| line.split_once(':'));
    let (_, name) = facts.find(|(fact, _)| fact.trim() == "model name")?;
    known(name)
}

fn can_open(path: &Path) -> bool {
    use rustix::fs::{Access, access};
    access(path, Access::READ_OK | Access::WRITE_OK).is_ok()
}

fn uses(computes: bool, draws: bool) -> Vec<Use> {
    let all = [(Use::Compute, computes), (Use::Drawing, draws)];
    let all = all.into_iter().filter(|(_, can)| *can);
    all.map(|(what, _)| what).collect()
}

fn gpus(root: &Path, cards: &Cards, nvidia: &Nvidia) -> Option<Vec<Gpu>> {
    let mut gpus: Vec<_> = cards
        .on_pci
        .iter()
        .map(|card| match card.maker {
            Maker::Nvidia => nvidias(root, card, cards, nvidia),
            Maker::Amd => amds(root, card),
            Maker::Apple | Maker::Intel => intels(root, card),
        })
        .collect();
    let is_on_pci = |listed: &&Listed| {
        let mut on_pci = cards.on_pci.iter();
        on_pci.any(|card| Some(&card.at) == listed.at.as_ref())
    };
    let elsewhere = nvidia.listed().iter().filter(|listed| !is_on_pci(listed));
    gpus.extend(elsewhere.map(|listed| only_listed(root, cards, listed)));
    if cards.is_through_windows && nvidia.listed().is_empty() {
        gpus.push(Gpu {
            driver_runs_on: Some(RunsOn::Windows),
            ..Gpu::default()
        });
    }
    let are_all = cards.are_all && *nvidia != Nvidia::HasntAnswered;
    (are_all || !gpus.is_empty()).then_some(gpus)
}

fn on_linux(root: &Path, card: &Card) -> Gpu {
    let driver = card.driver.clone();
    Gpu {
        maker: Some(card.maker),
        name: Some(names::of(root, card)),
        driver: Some(driver.unwrap_or_else(|| NO_DRIVER.to_owned())),
        driver_runs_on: Some(RunsOn::Linux),
        ..Gpu::default()
    }
}

fn nvidias(root: &Path, card: &Card, cards: &Cards, nvidia: &Nvidia) -> Gpu {
    let its = on_linux(root, card);
    if !card.has_nvidias_driver() {
        return Gpu {
            compute: Some(Compute::None),
            threads_can_use_it_for: Some(uses(false, card.can_draw(root))),
            ..its
        };
    }
    let listed = nvidia.lists(card);
    let own = names::nvidias_number(root, card).map(|number| format!("dev/nvidia{number}"));
    let mut needed = own.iter().map(String::as_str).chain([TO_REACH_NVIDIA]);
    let opens = needed.all(|path| can_open(&root.join(path)));
    let memory_gb = listed.and_then(|listed| listed.memory_gb);
    Gpu {
        memory_gb,
        shares_system_memory: memory_gb.map(|_| false),
        driver_version: cards.nvidias_version.clone(),
        compute: Some(Compute::Cuda),
        threads_can_use_it_for: nvidia
            .is_known()
            .then(|| uses(listed.is_some() && opens, opens)),
        ..its
    }
}

fn only_listed(root: &Path, cards: &Cards, listed: &Listed) -> Gpu {
    let (runs_on, through) = match cards.is_through_windows {
        true => (RunsOn::Windows, THROUGH_WINDOWS),
        false => (RunsOn::Linux, TO_REACH_NVIDIA),
    };
    let through = root.join(through);
    let opens = can_open(&through);
    let is_shut = !opens && through.exists();
    Gpu {
        maker: Some(Maker::Nvidia),
        name: listed.name.clone(),
        memory_gb: listed.memory_gb,
        shares_system_memory: listed.memory_gb.map(|_| false),
        driver: Some(NVIDIAS_DRIVER.to_owned()),
        driver_version: cards.nvidias_version.clone(),
        driver_runs_on: Some(runs_on),
        compute: Some(Compute::Cuda),
        threads_can_use_it_for: Some(uses(!is_shut, opens)),
        ..Gpu::default()
    }
}

fn amds(root: &Path, card: &Card) -> Gpu {
    let node = card.node(root);
    let draws = card.can_draw(root);
    let computes = node.is_some() && draws && can_open(&root.join(TO_COMPUTE_ON_AMD));
    let bytes = node.as_ref().and_then(|node| node.memory_bytes);
    let own_bytes = card.own_memory_bytes(root);
    Gpu {
        architecture: node.as_ref().map(|node| node.architecture.clone()),
        memory_gb: bytes.map(whole_gb),
        shares_system_memory: bytes.zip(own_bytes).map(|(all, own)| all > own),
        compute: Some(node.map_or(Compute::None, |_| Compute::Rocm)),
        threads_can_use_it_for: Some(uses(computes, draws)),
        ..on_linux(root, card)
    }
}

fn intels(root: &Path, card: &Card) -> Gpu {
    Gpu {
        threads_can_use_it_for: Some(uses(false, card.can_draw(root))),
        ..on_linux(root, card)
    }
}

fn counted(gpus: Vec<Gpu>) -> Vec<Gpu> {
    let mut kinds: Vec<(Gpu, u32)> = vec![];
    for gpu in gpus {
        match kinds.iter_mut().find(|(kind, _)| *kind == gpu) {
            Some((_, count)) => *count += 1,
            None => kinds.push((gpu, 1)),
        }
    }
    let kinds = kinds.into_iter();
    kinds
        .map(|(gpu, count)| Gpu {
            count: (count > 1).then_some(count),
            ..gpu
        })
        .collect()
}

#[cfg(test)]
mod tests;
