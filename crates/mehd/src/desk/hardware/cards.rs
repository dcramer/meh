use super::{NVIDIAS_DRIVER, THROUGH_WINDOWS, can_open, text};
use meh_link::hardware::Maker;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

const DISPLAYS: &str = "0x03";
const ACCELERATORS: &str = "0x12";
const NODES: &str = "sys/class/kfd/kfd/topology/nodes";
const ON_THE_CARD: [&str; 2] = ["1", "2"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cards {
    pub on_pci: Vec<Card>,
    pub are_all: bool,
    pub is_through_windows: bool,
    pub nvidias_version: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub at: String,
    pub maker: Maker,
    pub vendor: String,
    pub device: String,
    pub revision: String,
    pub driver: Option<String>,
}

pub struct Node {
    pub architecture: String,
    pub memory_bytes: Option<u64>,
}

impl Cards {
    pub fn within(root: &Path) -> Self {
        let (on_pci, are_all) = on_pci(root);
        Self {
            on_pci,
            are_all,
            is_through_windows: root.join(THROUGH_WINDOWS).exists(),
            nvidias_version: nvidias_version(root),
        }
    }
}

fn on_pci(root: &Path) -> (Vec<Card>, bool) {
    let Ok(all) = fs::read_dir(root.join("sys/bus/pci/devices")) else {
        return (vec![], false);
    };
    let (mut cards, mut are_all) = (vec![], true);
    for at in all {
        match at.map(|at| at.path()) {
            Ok(folder) => match card(&folder) {
                Some(IsA::Gpu(card)) => cards.push(card),
                Some(IsA::Other) => {}
                None => are_all &= !folder.exists(),
            },
            Err(_) => are_all = false,
        }
    }
    cards.sort_by(|a, b| a.at.cmp(&b.at));
    (cards, are_all)
}

enum IsA {
    Gpu(Card),
    Other,
}

fn card(folder: &Path) -> Option<IsA> {
    let hex = |name: &str| {
        let said = text(folder.join(name))?;
        Some(said.trim_start_matches("0x").to_lowercase())
    };
    let class = text(folder.join("class"))?;
    if !class.starts_with(DISPLAYS) && !class.starts_with(ACCELERATORS) {
        return Some(IsA::Other);
    }
    let vendor = hex("vendor")?;
    let maker = match vendor.as_str() {
        "10de" => Maker::Nvidia,
        "1002" => Maker::Amd,
        "8086" => Maker::Intel,
        _ => return Some(IsA::Other),
    };
    if class.starts_with(ACCELERATORS) && maker == Maker::Intel {
        return Some(IsA::Other);
    }
    let driver = fs::read_link(folder.join("driver")).ok();
    let driver = driver.and_then(|driver| Some(driver.file_name()?.to_str()?.to_owned()));
    Some(IsA::Gpu(Card {
        at: folder.file_name()?.to_str()?.to_owned(),
        maker,
        vendor,
        device: hex("device")?,
        revision: hex("revision").unwrap_or_default(),
        driver,
    }))
}

fn nvidias_version(root: &Path) -> Option<String> {
    let about = text(root.join("proc/driver/nvidia/version"))?;
    let is_a_version = |word: &&str| {
        let mut parts = word.split('.');
        word.contains('.') && parts.all(|part| part.parse::<u32>().is_ok())
    };
    let words = about.lines().next()?.split_whitespace();
    words.into_iter().find(is_a_version).map(str::to_owned)
}

fn facts(path: &Path) -> HashMap<String, String> {
    let all = text(path).unwrap_or_default();
    let all = all.lines().filter_map(|line| line.split_once(' '));
    all.map(|(name, value)| (name.to_owned(), value.trim().to_owned()))
        .collect()
}

fn folders(at: PathBuf) -> impl Iterator<Item = PathBuf> {
    let all = fs::read_dir(at).into_iter().flatten().flatten();
    all.map(|entry| entry.path())
}

impl Card {
    fn folder(&self, root: &Path) -> PathBuf {
        root.join("sys/bus/pci/devices").join(&self.at)
    }

    pub fn has_nvidias_driver(&self) -> bool {
        self.maker == Maker::Nvidia && self.driver.as_deref() == Some(NVIDIAS_DRIVER)
    }

    pub fn can_draw(&self, root: &Path) -> bool {
        folders(self.folder(root).join("drm")).any(|at| {
            let name = at.file_name().and_then(|name| name.to_str());
            let name = name.filter(|name| name.starts_with("renderD"));
            name.is_some_and(|name| can_open(&root.join("dev/dri").join(name)))
        })
    }

    pub fn own_memory_bytes(&self, root: &Path) -> Option<u64> {
        let own = text(self.folder(root).join("mem_info_vram_total"))?;
        own.parse().ok()
    }

    pub fn node(&self, root: &Path) -> Option<Node> {
        folders(root.join(NODES)).find_map(|at| {
            let its = facts(&at.join("properties"));
            let number = |name: &str| its.get(name)?.parse::<u32>().ok();
            let version = number("gfx_target_version").filter(|version| *version > 0)?;
            let at_pci = address(number("domain").unwrap_or(0), number("location_id")?);
            (at_pci == self.at).then(|| Node {
                architecture: architecture(version),
                memory_bytes: on_the_card(&at),
            })
        })
    }
}

fn on_the_card(node: &Path) -> Option<u64> {
    let bytes = |bank: PathBuf| {
        let its = facts(&bank.join("properties"));
        let is_on_the_card = ON_THE_CARD.contains(&its.get("heap_type")?.as_str());
        let bytes = its.get("size_in_bytes")?.parse::<u64>().ok()?;
        Some(if is_on_the_card { bytes } else { 0 })
    };
    let all = folders(node.join("mem_banks")).map(bytes);
    all.sum::<Option<u64>>().filter(|bytes| *bytes > 0)
}

fn address(domain: u32, location: u32) -> String {
    let (bus, slot, function) = (location >> 8 & 0xff, location >> 3 & 0x1f, location & 7);
    format!("{domain:04x}:{bus:02x}:{slot:02x}.{function}")
}

fn architecture(version: u32) -> String {
    let (major, minor, step) = (version / 10_000, version / 100 % 100, version % 100);
    format!("gfx{major}{minor:x}{step:x}")
}
